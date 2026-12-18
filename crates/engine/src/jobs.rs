use crate::service::Engine;
use crate::util::*;
use rusqlite::{params, OptionalExtension};
use shengji_domain as domain;
use shengji_domain::types::*;
use shengji_domain::{codes, Fault};
use shengji_store::{emit_tx, Store};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub fn create_job(
    store: &Store,
    meeting_id: &str,
    kind: &str,
    model: Model,
    mode: Mode,
    params: serde_json::Value,
    base_rev: i64,
) -> Result<Job, Fault> {
    create_job_with_priority(
        store,
        meeting_id,
        kind,
        model,
        mode,
        params,
        base_rev,
        default_priority(kind),
    )
}

/// Queue priority by job kind (jobs.md §2.1). Automatic post-meeting work runs
/// behind explicit user actions; all interactive ports and retries run at 80.
pub fn default_priority(kind: &str) -> i64 {
    match kind {
        "post_meeting" => 50,
        "minutes" | "minutes_multi" | "proof" | "dedupe" | "reidentify" | "vision" | "import"
        | "title" => 80,
        _ => 50,
    }
}

pub fn create_job_with_priority(
    store: &Store,
    meeting_id: &str,
    kind: &str,
    model: Model,
    mode: Mode,
    params: serde_json::Value,
    base_rev: i64,
    priority: i64,
) -> Result<Job, Fault> {
    let mut params = params;
    let dedupe_key = dedupe_key_for(kind, meeting_id, model, &params);
    let job = store.tx(|tx| {
        // Snapshot the semantic inputs of retryable analysis jobs at enqueue
        // time. Legacy jobs without `inputHash` keep the old availability-only
        // retry validation; new jobs must not silently run on changed inputs.
        if params
            .get("inputHash")
            .and_then(|v| v.as_str())
            .map(|s| s.is_empty())
            .unwrap_or(true)
        {
            if let Some(hash) = snapshot_input_hash(tx, kind, meeting_id, &params)? {
                if let Some(obj) = params.as_object_mut() {
                    obj.insert("inputHash".into(), serde_json::json!(hash));
                }
            }
        }
        if let Some((existing, old_params)) = live_job_by_key(tx, &dedupe_key)? {
            if params_compatible(kind, &existing, &old_params, &params) {
                // A same-request merge from an interactive port should still
                // lift a still-queued automatic job to the interactive priority.
                if existing.stage == JobStage::Queued {
                    let current = existing_priority(tx, &existing.id)?;
                    if priority > current {
                        tx.execute(
                            "UPDATE jobs SET priority=?1, updated_at=?2 WHERE id=?3",
                            params![priority, domain::now_iso(), existing.id],
                        )
                        .map_err(db_fault)?;
                        if let Some(updated) = load_job(tx, &existing.id)? {
                            emit_tx(
                                tx,
                                "job.changed",
                                Some(&updated.meeting_id),
                                Some(&updated.id),
                                Some(updated.attempt),
                                None,
                                serde_json::to_value(&updated)
                                    .unwrap_or(serde_json::Value::Null),
                            )?;
                            return Ok(updated);
                        }
                    }
                }
                return Ok(existing);
            }
            // A mode/refresh upgrade of a still-queued post_meeting job is a
            // merge (jobs.md §1.3); update the stored request and priority.
            if let Some(upgraded) = upgrade_merge(tx, &existing, &old_params, &params, mode, priority)? {
                return Ok(upgraded);
            }
            return Err(Fault::new(
                codes::BUSY,
                "这场会议已有相同类型但参数不同的任务在排队或运行，请等待完成或取消。",
            ));
        }
        // Same (meeting, model) single-writer lock across post_meeting, proof,
        // dedupe, reidentify and minutes; title/vision are outside this lock.
        // Same-kind conflicts for different versions are caught here too now
        // that the global dedupe_key index replaced job_live.
        if is_write_kind(kind) {
            let other: Option<String> = tx
                .query_row(
                    "SELECT id FROM jobs WHERE meeting_id=?1 AND model=?2 AND kind IN ('post_meeting','proof','dedupe','reidentify','minutes') AND stage NOT IN ('failed','cancelled','complete') LIMIT 1",
                    params![meeting_id, model.as_str()],
                    |r| r.get(0),
                )
                .optional()
                .map_err(db_fault)?;
            if other.is_some() {
                return Err(Fault::new(
                    codes::BUSY,
                    "这场会议已有其他处理中的任务，请等待完成或取消。",
                ));
            }
        }
        let id = domain::new_id();
        let now = domain::now_iso();
        let seq = next_enqueue_seq(tx)?;
        tx.execute(
            "INSERT INTO jobs(id,meeting_id,kind,mode,model,stage,attempt,base_rev,params_json,cancel_requested,updated_at,progress,created_at,can_cancel,base_doc_id,priority,enqueue_seq,dedupe_key)
             VALUES(?1,?2,?3,?4,?5,'queued',1,?6,?7,0,?8,0,?8,1,NULL,?9,?10,?11)",
            params![id, meeting_id, kind, mode.as_str(), model.as_str(), base_rev, params.to_string(), now, priority, seq, dedupe_key],
        )
        .map_err(db_fault)?;
        let job = crate::util::load_job(tx, &id)?
            .ok_or_else(|| Fault::new(codes::INTERNAL, "无法创建后台任务"))?;
        emit_tx(
            tx,
            "job.changed",
            Some(meeting_id),
            Some(&id),
            Some(1),
            None,
            serde_json::to_value(&job).unwrap_or(serde_json::Value::Null),
        )?;
        Ok(job)
    })?;
    Ok(job)
}

fn snapshot_audio(
    conn: &rusqlite::Connection,
    meeting_id: &str,
) -> Result<serde_json::Value, Fault> {
    let mut stmt = conn
        .prepare(
            "SELECT track,frames,sample_rate,channels,coalesce(sha256,''),origin_offset
             FROM tracks WHERE meeting_id=?1
             ORDER BY CASE track WHEN 'meeting' THEN 0 ELSE 1 END",
        )
        .map_err(db_fault)?;
    let rows: Vec<serde_json::Value> = stmt
        .query_map(params![meeting_id], |r| {
            Ok(serde_json::json!([
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, i64>(2)?,
                r.get::<_, i64>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, i64>(5)?,
            ]))
        })
        .map_err(db_fault)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(db_fault)?;
    Ok(serde_json::Value::Array(rows))
}

/// Semantic input snapshot for jobs whose retry depends on source content.
/// Keys are deliberately limited to what the worker actually reads:
/// - proof: doc input hash + raw segments + glossary matching fields;
/// - dedupe: doc input hash + echo-relevant segment flags + speakers + audio tracks;
/// - reidentify: same source/audio snapshot (no display names);
/// - title: active doc input hash + title prompt segments (display/hidden),
///   never the title itself or `manual_title` (renaming must not stale a title job);
/// - minutes_multi: question + ordered meeting set + each meeting's active doc
///   identity and transcript content (display changes count, speaker/title
///   display metadata does not, matching jobs.md §5.1/§5.5).
pub fn snapshot_input_hash(
    conn: &rusqlite::Connection,
    kind: &str,
    meeting_id: &str,
    params: &serde_json::Value,
) -> Result<Option<String>, Fault> {
    let version_id = params
        .get("versionId")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let payload = match kind {
        "proof" | "dedupe" | "reidentify" | "title" => {
            // title is enqueued per meeting (allowOverwrite only) and resolves
            // the active doc at execution time; other kinds pin versionId.
            let doc: Option<(String, String, String, String)> = if kind == "title" {
                conn.query_row(
                    "SELECT id,model,coalesce(input_hash,''),meeting_id FROM docs
                     WHERE meeting_id=?1 AND active=1 ORDER BY created_at DESC LIMIT 1",
                    params![meeting_id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                )
                .optional()
                .map_err(db_fault)?
            } else {
                conn.query_row(
                    "SELECT id,model,coalesce(input_hash,''),meeting_id FROM docs WHERE id=?1",
                    params![version_id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                )
                .optional()
                .map_err(db_fault)?
            };
            let Some((doc_id, model, input_hash, doc_meeting)) = doc else {
                return Ok(None);
            };
            if doc_meeting != meeting_id {
                return Ok(None);
            }
            let doc_json = serde_json::json!({
                "id": doc_id.clone(),
                "model": model.clone(),
                "inputHash": input_hash.clone(),
            });
            match kind {
                "proof" => {
                    let mut seg_stmt = conn
                        .prepare(
                            "SELECT id,ordinal,track,start_ms,end_ms,raw
                             FROM segments WHERE doc_id=?1 ORDER BY ordinal,id",
                        )
                        .map_err(db_fault)?;
                    let segments: Vec<serde_json::Value> = seg_stmt
                        .query_map(params![doc_id], |r| {
                            Ok(serde_json::json!([
                                r.get::<_, String>(0)?,
                                r.get::<_, i64>(1)?,
                                r.get::<_, String>(2)?,
                                r.get::<_, i64>(3)?,
                                r.get::<_, i64>(4)?,
                                r.get::<_, String>(5)?,
                            ]))
                        })
                        .map_err(db_fault)?
                        .collect::<Result<Vec<_>, _>>()
                        .map_err(db_fault)?;
                    // Only fields consumed by glossary::apply_to_text: note and
                    // category are display-only and pending batches do not run.
                    let mut term_stmt = conn
                        .prepare(
                            "SELECT id,standard,policy,variants_json,aliases_json,confirmed_json
                             FROM terms ORDER BY id",
                        )
                        .map_err(db_fault)?;
                    let terms: Vec<serde_json::Value> = term_stmt
                        .query_map([], |r| {
                            Ok(serde_json::json!([
                                r.get::<_, String>(0)?,
                                r.get::<_, String>(1)?,
                                r.get::<_, String>(2)?,
                                r.get::<_, String>(3)?,
                                r.get::<_, String>(4)?,
                                r.get::<_, String>(5)?,
                            ]))
                        })
                        .map_err(db_fault)?
                        .collect::<Result<Vec<_>, _>>()
                        .map_err(db_fault)?;
                    serde_json::json!({
                        "kind": "proof",
                        "v": 1,
                        "doc": doc_json,
                        "segments": segments,
                        "terms": terms,
                    })
                }
                "dedupe" | "reidentify" => {
                    let mut seg_stmt = conn
                        .prepare(
                            "SELECT id,ordinal,track,start_ms,end_ms,raw,speaker_id,
                                    speaker_override,needs_review,possible_echo,duplicate,restored,
                                    manual_text IS NOT NULL
                             FROM segments WHERE doc_id=?1 ORDER BY ordinal,id",
                        )
                        .map_err(db_fault)?;
                    let segments: Vec<serde_json::Value> = seg_stmt
                        .query_map(params![doc_id], |r| {
                            Ok(serde_json::json!([
                                r.get::<_, String>(0)?,
                                r.get::<_, i64>(1)?,
                                r.get::<_, String>(2)?,
                                r.get::<_, i64>(3)?,
                                r.get::<_, i64>(4)?,
                                r.get::<_, String>(5)?,
                                r.get::<_, Option<String>>(6)?,
                                r.get::<_, i64>(7)?,
                                r.get::<_, i64>(8)?,
                                r.get::<_, i64>(9)?,
                                r.get::<_, i64>(10)?,
                                r.get::<_, i64>(11)?,
                                r.get::<_, i64>(12)?,
                            ]))
                        })
                        .map_err(db_fault)?
                        .collect::<Result<Vec<_>, _>>()
                        .map_err(db_fault)?;
                    let mut speaker_stmt = conn
                        .prepare(SELECT_SPEAKERS_SNAPSHOT_SQL)
                        .map_err(db_fault)?;
                    let speakers: Vec<serde_json::Value> = speaker_stmt
                        .query_map(params![doc_id], |r| {
                            Ok(serde_json::json!([
                                r.get::<_, String>(0)?,
                                r.get::<_, String>(1)?,
                                r.get::<_, i64>(2)?,
                            ]))
                        })
                        .map_err(db_fault)?
                        .collect::<Result<Vec<_>, _>>()
                        .map_err(db_fault)?;
                    let audio = snapshot_audio(conn, meeting_id)?;
                    serde_json::json!({
                        "kind": kind,
                        "v": 1,
                        "doc": doc_json,
                        "segments": segments,
                        "speakers": speakers,
                        "audio": audio,
                    })
                }
                "title" => {
                    let mut seg_stmt = conn
                        .prepare(
                            "SELECT id,ordinal,track,start_ms,end_ms,raw,
                                    coalesce(manual_text,amount_text,glossary_text,raw),
                                    (duplicate=1 AND restored=0 AND needs_review=0 AND manual_text IS NULL AND speaker_override=0)
                             FROM segments WHERE doc_id=?1 ORDER BY ordinal,id",
                        )
                        .map_err(db_fault)?;
                    let segments: Vec<serde_json::Value> = seg_stmt
                        .query_map(params![doc_id], |r| {
                            Ok(serde_json::json!([
                                r.get::<_, String>(0)?,
                                r.get::<_, i64>(1)?,
                                r.get::<_, String>(2)?,
                                r.get::<_, i64>(3)?,
                                r.get::<_, i64>(4)?,
                                r.get::<_, String>(5)?,
                                r.get::<_, String>(6)?,
                                r.get::<_, i64>(7)?,
                            ]))
                        })
                        .map_err(db_fault)?
                        .collect::<Result<Vec<_>, _>>()
                        .map_err(db_fault)?;
                    serde_json::json!({
                        "kind": "title",
                        "v": 1,
                        "doc": doc_json,
                        "segments": segments,
                    })
                }
                _ => unreachable!(),
            }
        }
        "minutes_multi" => {
            let ids: Vec<String> = params
                .get("meetingIds")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|x| x.as_str().map(|s| s.to_string()))
                        .collect()
                })
                .unwrap_or_default();
            if ids.is_empty() {
                return Ok(None);
            }
            let question = params
                .get("question")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let mut meetings = Vec::with_capacity(ids.len());
            for id in &ids {
                let doc: Option<(String, String, String)> = conn
                    .query_row(
                        "SELECT id,model,coalesce(input_hash,'') FROM docs
                         WHERE meeting_id=?1 AND active=1 ORDER BY created_at DESC LIMIT 1",
                        params![id],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                    )
                    .optional()
                    .map_err(db_fault)?;
                let mut segments = Vec::new();
                if let Some((doc_id, _, _)) = &doc {
                    let mut seg_stmt = conn
                        .prepare(
                            "SELECT id,ordinal,track,start_ms,end_ms,raw,
                                    coalesce(manual_text,amount_text,glossary_text,raw),
                                    (duplicate=1 AND restored=0 AND needs_review=0 AND manual_text IS NULL AND speaker_override=0)
                             FROM segments WHERE doc_id=?1 ORDER BY ordinal,id",
                        )
                        .map_err(db_fault)?;
                    segments = seg_stmt
                        .query_map(params![doc_id], |r| {
                            Ok(serde_json::json!([
                                r.get::<_, String>(0)?,
                                r.get::<_, i64>(1)?,
                                r.get::<_, String>(2)?,
                                r.get::<_, i64>(3)?,
                                r.get::<_, i64>(4)?,
                                r.get::<_, String>(5)?,
                                r.get::<_, String>(6)?,
                                r.get::<_, i64>(7)?,
                            ]))
                        })
                        .map_err(db_fault)?
                        .collect::<Result<Vec<_>, _>>()
                        .map_err(db_fault)?;
                }
                let doc_json = doc.map(|(id, model, input_hash)| {
                    serde_json::json!({"id": id, "model": model, "inputHash": input_hash})
                });
                meetings.push(serde_json::json!({
                    "meetingId": id,
                    "doc": doc_json,
                    "segments": segments,
                }));
            }
            serde_json::json!({
                "kind": "minutes_multi",
                "v": 1,
                "question": question,
                "meetings": meetings,
            })
        }
        _ => return Ok(None),
    };
    Ok(Some(sha256_bytes(payload.to_string().as_bytes())))
}

const SELECT_SPEAKERS_SNAPSHOT_SQL: &str =
    "SELECT id,name,confirmed FROM speakers WHERE doc_id=?1 ORDER BY id";

fn next_enqueue_seq(tx: &rusqlite::Transaction) -> Result<i64, Fault> {
    tx.query_row(
        "SELECT coalesce(max(enqueue_seq),0)+1 FROM jobs",
        [],
        |r| r.get::<_, i64>(0),
    )
    .map_err(db_fault)
}

fn is_write_kind(kind: &str) -> bool {
    matches!(kind, "post_meeting" | "proof" | "dedupe" | "reidentify" | "minutes")
}

/// Canonical dedupe key from jobs.md §1.3. Legacy rows and imports without a
/// source hash get a deterministic fallback so active single-flight still works.
pub fn dedupe_key_for(kind: &str, meeting_id: &str, model: Model, params: &serde_json::Value) -> String {
    let text = |key: &str| params.get(key).and_then(|v| v.as_str()).unwrap_or("");
    match kind {
        "post_meeting" | "minutes" => format!("{kind}:{meeting_id}:{}", model.as_str()),
        "title" => format!("title:{meeting_id}"),
        "proof" | "dedupe" | "reidentify" => {
            let version = text("versionId");
            if version.is_empty() {
                format!("{kind}:{meeting_id}:{}", model.as_str())
            } else {
                format!("{kind}:{version}")
            }
        }
        "vision" => {
            let entry = text("entryId");
            if entry.is_empty() {
                format!("vision:{meeting_id}:{}", model.as_str())
            } else {
                format!("vision:{meeting_id}:{entry}")
            }
        }
        "minutes_multi" => "minutes_multi:single".to_string(),
        "import" => {
            let hash = text("sourceSha256");
            let hash = if hash.is_empty() { text("sourceHash") } else { hash };
            if hash.is_empty() {
                format!("import:legacy:{meeting_id}")
            } else {
                format!("import:{hash}")
            }
        }
        _ => format!("{kind}:{meeting_id}:{}", model.as_str()),
    }
}

/// Look up an active job by its spec dedupe key. Legacy v5-migrated duplicates
/// keep a `:<jobId>` suffix, so match that shape too and keep FIFO order.
fn live_job_by_key(
    conn: &rusqlite::Connection,
    dedupe_key: &str,
) -> Result<Option<(Job, serde_json::Value)>, Fault> {
    let mut stmt = conn
        .prepare(
            "SELECT id,params_json FROM jobs WHERE (dedupe_key=?1 OR dedupe_key LIKE ?1 || ':%') AND stage NOT IN ('failed','cancelled','complete') ORDER BY enqueue_seq ASC, created_at ASC, id ASC LIMIT 1",
        )
        .map_err(db_fault)?;
    let row: Option<(String, String)> = stmt
        .query_row(params![dedupe_key], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .optional()
        .map_err(db_fault)?;
    match row {
        Some((id, raw)) => {
            let job = load_job(conn, &id)?;
            let params = serde_json::from_str(&raw).unwrap_or(serde_json::Value::Null);
            Ok(job.map(|j| (j, params)))
        }
        None => Ok(None),
    }
}

/// Pre-flight lookup used by ports that must do work before create_job (e.g.
/// meeting.import creates a meeting/file; a duplicate source must not leave an
/// orphan meeting behind). Same merge/BUSY rules as create_job.
pub fn active_job_for_dedupe(
    store: &Store,
    kind: &str,
    dedupe_key: &str,
    params: &serde_json::Value,
) -> Result<Option<Job>, Fault> {
    store.read(|conn| {
        let Some((existing, old_params)) = live_job_by_key(conn, dedupe_key)? else {
            return Ok(None);
        };
        if params_compatible(kind, &existing, &old_params, params) {
            Ok(Some(existing))
        } else {
            Err(Fault::new(
                codes::BUSY,
                "已有相同来源但参数不同的任务在排队或运行，请等待完成或取消。",
            ))
        }
    })
}

fn params_without_consent(params: &serde_json::Value) -> serde_json::Value {
    let mut value = params.clone();
    if let Some(obj) = value.as_object_mut() {
        obj.remove("consentId");
    }
    value
}

fn params_compatible(
    kind: &str,
    existing: &Job,
    old: &serde_json::Value,
    new: &serde_json::Value,
) -> bool {
    if kind == "post_meeting" {
        // Ignore request metadata (consent/requestedMode) when deciding whether
        // two post_meeting enqueues are the same request; mode/refresh upgrades
        // are handled by upgrade_merge so the running worker sees the upgrade.
        let strip = |p: &serde_json::Value| {
            let mut v = params_without_consent(p);
            if let Some(obj) = v.as_object_mut() {
                obj.remove("requestedMode");
                obj.remove("mode");
                obj.remove("refresh");
            }
            v
        };
        let old_mode = old
            .get("mode")
            .and_then(|v| v.as_str())
            .and_then(Mode::parse)
            .unwrap_or(existing.mode);
        let new_mode = new
            .get("mode")
            .and_then(|v| v.as_str())
            .and_then(Mode::parse)
            .unwrap_or(existing.mode);
        let old_refresh = old.get("refresh").and_then(|v| v.as_bool()).unwrap_or(false);
        let new_refresh = new.get("refresh").and_then(|v| v.as_bool()).unwrap_or(false);
        return strip(old) == strip(new) && old_mode == new_mode && old_refresh == new_refresh;
    }
    if kind == "import" {
        // sourceFile is a locator for the worker, not a request difference; the
        // dedupe key already pins the source hash. Mode still matters.
        let strip = |p: &serde_json::Value| {
            let mut v = params_without_consent(p);
            if let Some(obj) = v.as_object_mut() {
                obj.remove("sourceFile");
            }
            v
        };
        return strip(old) == strip(new);
    }
    if is_input_snapshot_kind(kind) {
        // Same request merges while inputs are unchanged. Legacy jobs without a
        // stored snapshot keep the old merge behaviour; once both sides have a
        // snapshot, changed input (e.g. edited transcript) must not merge into
        // the old active job.
        let strip = |p: &serde_json::Value| {
            let mut v = params_without_consent(p);
            if let Some(obj) = v.as_object_mut() {
                obj.remove("inputHash");
            }
            v
        };
        if strip(old) != strip(new) {
            return false;
        }
        return match (
            old.get("inputHash").and_then(|v| v.as_str()),
            new.get("inputHash").and_then(|v| v.as_str()),
        ) {
            (Some(a), Some(b)) => a == b,
            _ => true,
        };
    }
    params_without_consent(old) == params_without_consent(new)
}

fn is_input_snapshot_kind(kind: &str) -> bool {
    matches!(
        kind,
        "proof" | "dedupe" | "reidentify" | "title" | "minutes_multi"
    )
}

/// Applies the merge rules from jobs.md §1.3 for a still-queued post_meeting
/// job: mode transcript->transcriptAndSummary, or qwen refresh false->true.
fn upgrade_merge(
    tx: &rusqlite::Transaction,
    existing: &Job,
    old: &serde_json::Value,
    new: &serde_json::Value,
    new_mode: Mode,
    new_priority: i64,
) -> Result<Option<Job>, Fault> {
    if existing.kind != "post_meeting" || existing.stage != JobStage::Queued {
        return Ok(None);
    }
    let old_mode = old
        .get("mode")
        .and_then(|v| v.as_str())
        .and_then(Mode::parse)
        .unwrap_or(existing.mode);
    let mode_upgrade = old_mode == Mode::Transcript && new_mode == Mode::TranscriptAndSummary;
    let old_refresh = old.get("refresh").and_then(|v| v.as_bool()).unwrap_or(false);
    let new_refresh = new.get("refresh").and_then(|v| v.as_bool()).unwrap_or(false);
    let refresh_upgrade = existing.model == Model::Qwen && !old_refresh && new_refresh;
    if !mode_upgrade && !refresh_upgrade {
        return Ok(None);
    }
    // The other request fields (beyond mode/refresh/consent) must match.
    let mut old_cmp = params_without_consent(old);
    let mut new_cmp = params_without_consent(new);
    for obj in [&mut old_cmp, &mut new_cmp] {
        if let Some(map) = obj.as_object_mut() {
            map.remove("mode");
            map.remove("refresh");
            map.remove("requestedMode");
        }
    }
    if old_cmp != new_cmp {
        return Ok(None);
    }
    let merged_mode = new_mode;
    let merged_priority = existing_priority(tx, &existing.id)?.max(new_priority);
    tx.execute(
        "UPDATE jobs SET mode=?1, params_json=?2, priority=?3, updated_at=?4 WHERE id=?5 AND stage='queued'",
        params![
            merged_mode.as_str(),
            new.to_string(),
            merged_priority,
            domain::now_iso(),
            existing.id
        ],
    )
    .map_err(db_fault)?;
    let updated = load_job(tx, &existing.id)?;
    if let Some(job) = &updated {
        emit_tx(
            tx,
            "job.changed",
            Some(&job.meeting_id),
            Some(&job.id),
            Some(job.attempt),
            None,
            serde_json::to_value(job).unwrap_or(serde_json::Value::Null),
        )?;
    }
    Ok(updated)
}

fn existing_priority(tx: &rusqlite::Transaction, job_id: &str) -> Result<i64, Fault> {
    tx.query_row(
        "SELECT priority FROM jobs WHERE id=?1",
        params![job_id],
        |r| r.get::<_, i64>(0),
    )
    .optional()
    .map_err(db_fault)
    .map(|v| v.unwrap_or(50))
}

/// Shared checks for a retry: NOT_FOUND / complete rejected, active jobs are
/// returned idempotently (no attempt bump), and another active job with the
/// same (meeting, kind, model) key makes the retry BUSY.
fn retry_eligible(conn: &rusqlite::Connection, job_id: &str) -> Result<Job, Fault> {
    let Some(job) = load_job(conn, job_id)? else {
        return Err(Fault::new(codes::NOT_FOUND, "找不到这个后台任务。"));
    };
    if job.stage == JobStage::Complete {
        return Err(Fault::new(codes::INVALID_REQUEST, "这个任务已经完成，不需要重试。"));
    }
    if !job.stage.is_terminal() {
        return Ok(job);
    }
    let params_json: String = conn
        .query_row(
            "SELECT params_json FROM jobs WHERE id=?1",
            params![job_id],
            |r| r.get(0),
        )
        .map_err(db_fault)?;
    let params: serde_json::Value = serde_json::from_str(&params_json).unwrap_or(serde_json::Value::Null);
    let dedupe_key = dedupe_key_for(&job.kind, &job.meeting_id, job.model, &params);
    let dedupe_conflict: Option<String> = conn
        .query_row(
            "SELECT id FROM jobs WHERE (dedupe_key=?1 OR dedupe_key LIKE ?1 || ':%') AND id<>?2 AND stage NOT IN ('failed','cancelled','complete') LIMIT 1",
            params![dedupe_key, job_id],
            |r| r.get(0),
        )
        .optional()
        .map_err(db_fault)?;
    let write_conflict: Option<String> = if is_write_kind(&job.kind) {
        // Same single-writer lock as create_job: no other active write-kind Job
        // for the same (meeting, model) may coexist with a retried one.
        conn.query_row(
            "SELECT id FROM jobs WHERE meeting_id=?1 AND model=?2 AND kind IN ('post_meeting','proof','dedupe','reidentify','minutes') AND id<>?3 AND stage NOT IN ('failed','cancelled','complete') LIMIT 1",
            params![job.meeting_id, job.model.as_str(), job_id],
            |r| r.get(0),
        )
        .optional()
        .map_err(db_fault)?
    } else {
        None
    };
    if dedupe_conflict.is_some() || write_conflict.is_some() {
        return Err(Fault::new(
            codes::BUSY,
            "这场会议已有同名任务在排队或运行，请等待完成或取消后再重试。",
        ));
    }
    Ok(job)
}

/// Read-only retry precheck used by the host before input validation.
pub fn retry_precheck(store: &Store, job_id: &str) -> Result<Job, Fault> {
    store.read(|conn| retry_eligible(conn, job_id))
}

pub fn retry_job(store: &Store, job_id: &str) -> Result<Job, Fault> {
    retry_job_with_params(store, job_id, None)
}

/// Retry with an optional refreshed params snapshot (e.g. a new consentId from
/// an explicit re-consent). Priority is raised to at least 80 (jobs.md §2.1) so
/// a retried automatic job runs ahead of auto post-meeting work; a retry also
/// enters the FIFO sequence again at its new position.
pub fn retry_job_with_params(
    store: &Store,
    job_id: &str,
    new_params: Option<&serde_json::Value>,
) -> Result<Job, Fault> {
    store.tx(|tx| {
        let job = retry_eligible(tx, job_id)?;
        if !job.stage.is_terminal() {
            return Ok(job);
        }
        let effective_params: serde_json::Value = match new_params {
            Some(params) => params.clone(),
            None => {
                let raw: String = tx
                    .query_row(
                        "SELECT params_json FROM jobs WHERE id=?1",
                        params![job_id],
                        |r| r.get(0),
                    )
                    .map_err(db_fault)?;
                serde_json::from_str(&raw).unwrap_or(serde_json::Value::Null)
            }
        };
        let dedupe_key = dedupe_key_for(&job.kind, &job.meeting_id, job.model, &effective_params);
        let seq = next_enqueue_seq(tx)?;
        tx.execute(
            "UPDATE jobs SET stage='queued', attempt=attempt+1, cancel_requested=0, error_json=NULL, error_code=NULL, progress=0, can_cancel=1, priority=CASE WHEN priority < 80 THEN 80 ELSE priority END, enqueue_seq=?1, dedupe_key=?2, yield_requested=0, updated_at=?3 WHERE id=?4",
            params![seq, dedupe_key, domain::now_iso(), job_id],
        )
        .map_err(db_fault)?;
        if let Some(params) = new_params {
            tx.execute(
                "UPDATE jobs SET params_json=?1 WHERE id=?2",
                params![params.to_string(), job_id],
            )
            .map_err(db_fault)?;
        }
        let job = load_job(tx, job_id)?.ok_or_else(|| Fault::new(codes::NOT_FOUND, "找不到这个后台任务。"))?;
        emit_tx(
            tx,
            "job.changed",
            Some(&job.meeting_id),
            Some(&job.id),
            Some(job.attempt),
            None,
            serde_json::to_value(&job).unwrap_or(serde_json::Value::Null),
        )?;
        Ok(job)
    })
}

#[derive(Clone, Debug)]
pub struct Checkpoint {
    pub attempt: u32,
    pub step: String,
    pub part_key: String,
    pub input_hash: String,
    pub output_sha256: String,
    pub verified: bool,
    pub data_path: Option<String>,
    pub data_json: Option<String>,
}

fn checkpoint_from_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Checkpoint> {
    Ok(Checkpoint {
        attempt: r.get::<_, i64>(0)? as u32,
        step: r.get(1)?,
        part_key: r.get(2)?,
        input_hash: r.get(3)?,
        output_sha256: r.get(4)?,
        verified: r.get::<_, i64>(5)? != 0,
        data_path: r.get(6)?,
        data_json: r.get(7)?,
    })
}

/// Persist a verified checkpoint for exactly `(job_id, attempt, step, part_key)`.
/// A stale/old attempt can never write after retry/recovery bumped the job's
/// attempt; tampered outputs are later invalidated on load.
pub fn checkpoint_put(
    store: &Store,
    job_id: &str,
    attempt: u32,
    step: &str,
    part_key: &str,
    input_hash: &str,
    output: &[u8],
    data_path: Option<&str>,
    data_json: Option<&str>,
) -> Result<String, Fault> {
    let job: Option<(i64, String)> = store.read(|conn| {
        conn.query_row(
            "SELECT attempt,stage FROM jobs WHERE id=?1",
            params![job_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .map_err(db_fault)
    })?;
    match job {
        Some((current, stage))
            if current as u32 == attempt
                && !matches!(stage.as_str(), "complete" | "failed" | "cancelled") => {}
        _ => {
            return Err(Fault::new(
                "STALE_ATTEMPT",
                "任务已更新，旧尝试的检查点已丢弃。",
            ))
        }
    }
    let sha = sha256_bytes(output);
    let now = domain::now_iso();
    store.tx(|tx| {
        tx.execute(
            "INSERT INTO job_checkpoints(job_id,attempt,step,part_key,input_hash,output_sha256,verified,data_path,data_json,created_at,updated_at)
             VALUES(?1,?2,?3,?4,?5,?6,1,?7,?8,?9,?9)
             ON CONFLICT(job_id,attempt,step,part_key) DO UPDATE SET
               input_hash=excluded.input_hash,
               output_sha256=excluded.output_sha256,
               verified=1,
               data_path=excluded.data_path,
               data_json=excluded.data_json,
               updated_at=excluded.updated_at",
            params![job_id, attempt, step, part_key, input_hash, sha, data_path, data_json, now],
        )
        .map_err(db_fault)?;
        Ok(())
    })?;
    Ok(sha)
}

pub fn checkpoint_lookup(
    store: &Store,
    job_id: &str,
    step: &str,
    part_key: &str,
    input_hash: &str,
) -> Result<Option<Checkpoint>, Fault> {
    store.read(|conn| {
        conn.query_row(
            "SELECT attempt,step,part_key,input_hash,output_sha256,verified,data_path,data_json
             FROM job_checkpoints
             WHERE job_id=?1 AND step=?2 AND part_key=?3 AND input_hash=?4 AND verified=1
             ORDER BY attempt DESC LIMIT 1",
            params![job_id, step, part_key, input_hash],
            checkpoint_from_row,
        )
        .optional()
        .map_err(db_fault)
    })
}

pub fn checkpoint_any(
    store: &Store,
    job_id: &str,
    step: &str,
    part_key: &str,
    input_hash: &str,
) -> Result<Option<Checkpoint>, Fault> {
    store.read(|conn| {
        conn.query_row(
            "SELECT attempt,step,part_key,input_hash,output_sha256,verified,data_path,data_json
             FROM job_checkpoints
             WHERE job_id=?1 AND step=?2 AND part_key=?3 AND input_hash=?4
             ORDER BY attempt DESC LIMIT 1",
            params![job_id, step, part_key, input_hash],
            checkpoint_from_row,
        )
        .optional()
        .map_err(db_fault)
    })
}

pub fn checkpoint_invalidate(
    store: &Store,
    job_id: &str,
    step: &str,
    part_key: &str,
    input_hash: &str,
) -> Result<(), Fault> {
    store.tx(|tx| {
        tx.execute(
            "UPDATE job_checkpoints SET verified=0, updated_at=?1
             WHERE job_id=?2 AND step=?3 AND part_key=?4 AND input_hash=?5",
            params![domain::now_iso(), job_id, step, part_key, input_hash],
        )
        .map_err(db_fault)?;
        Ok(())
    })
}

/// Reuse only verified checkpoints whose stored SHA-256 still matches the
/// actual payload. A mismatch invalidates every row for that checkpoint so the
/// stage is recomputed instead of trusting tampered/partial output.
pub fn checkpoint_load_bytes(
    store: &Store,
    job_id: &str,
    step: &str,
    part_key: &str,
    input_hash: &str,
) -> Result<Option<Vec<u8>>, Fault> {
    let Some(ck) = checkpoint_lookup(store, job_id, step, part_key, input_hash)? else {
        return Ok(None);
    };
    let bytes = if let Some(json) = ck.data_json.as_ref() {
        json.as_bytes().to_vec()
    } else if let Some(path) = ck.data_path.as_ref() {
        match std::fs::read(path) {
            Ok(bytes) => bytes,
            Err(_) => {
                checkpoint_invalidate(store, job_id, step, part_key, input_hash)?;
                return Ok(None);
            }
        }
    } else {
        checkpoint_invalidate(store, job_id, step, part_key, input_hash)?;
        return Ok(None);
    };
    if sha256_bytes(&bytes) != ck.output_sha256 {
        checkpoint_invalidate(store, job_id, step, part_key, input_hash)?;
        return Ok(None);
    }
    Ok(Some(bytes))
}

pub fn checkpoint_load_text(
    store: &Store,
    job_id: &str,
    step: &str,
    part_key: &str,
    input_hash: &str,
) -> Result<Option<String>, Fault> {
    let Some(bytes) = checkpoint_load_bytes(store, job_id, step, part_key, input_hash)? else {
        return Ok(None);
    };
    match String::from_utf8(bytes) {
        Ok(text) => Ok(Some(text)),
        Err(_) => {
            checkpoint_invalidate(store, job_id, step, part_key, input_hash)?;
            Ok(None)
        }
    }
}

pub fn cancel_job(store: &Store, job_id: &str, attempt: u32) -> Result<Job, Fault> {
    store.tx(|tx| {
        let Some(mut job) = load_job(tx, job_id)? else {
            return Err(Fault::new(codes::NOT_FOUND, "找不到这个后台任务。"));
        };
        if job.attempt != attempt {
            return Err(Fault::new(codes::STALE_REVISION, "任务已经更新，请刷新后重试。"));
        }
        if matches!(job.stage, JobStage::Committing) {
            return Err(Fault::new(codes::COMMITTING, "逐字稿已进入保存阶段，请稍候。"));
        }
        if job.stage.is_terminal() {
            return Ok(job);
        }
        if !job.can_cancel {
            return Ok(job);
        }
        tx.execute(
            "UPDATE jobs SET cancel_requested=1, stage='cancelling', can_cancel=0, updated_at=?1 WHERE id=?2",
            params![domain::now_iso(), job_id],
        )
        .map_err(db_fault)?;
        job = load_job(tx, job_id)?.unwrap();
        emit_tx(
            tx,
            "job.changed",
            Some(&job.meeting_id),
            Some(&job.id),
            Some(job.attempt),
            None,
            serde_json::to_value(&job).unwrap_or(serde_json::Value::Null),
        )?;
        Ok(job)
    })
}

pub fn update_stage_tx(
    tx: &rusqlite::Transaction,
    job_id: &str,
    attempt: u32,
    stage: JobStage,
    progress: Option<f32>,
    error: Option<&Fault>,
    can_cancel: bool,
) -> Result<bool, Fault> {
    let changed = tx
        .execute(
            "UPDATE jobs SET stage=?1, progress=?2, error_json=?3, error_code=?4, can_cancel=?5, updated_at=?6 WHERE id=?7 AND attempt=?8 AND stage NOT IN ('complete','failed','cancelled')",
            params![
                stage.as_str(),
                progress,
                error.map(|e| serde_json::to_string(e).unwrap_or_default()),
                error.map(|e| e.code.clone()),
                can_cancel as i64,
                domain::now_iso(),
                job_id,
                attempt
            ],
        )
        .map_err(db_fault)?;
    if changed == 0 {
        return Ok(false);
    }
    if let Some(job) = load_job(tx, job_id)? {
        emit_tx(
            tx,
            "job.changed",
            Some(&job.meeting_id),
            Some(&job.id),
            Some(job.attempt),
            None,
            serde_json::to_value(&job).unwrap_or(serde_json::Value::Null),
        )?;
    }
    Ok(true)
}

pub fn cancel_requested(conn: &rusqlite::Connection, job_id: &str) -> bool {
    conn.query_row(
        "SELECT cancel_requested FROM jobs WHERE id=?1",
        params![job_id],
        |r| r.get::<_, i64>(0),
    )
    .map(|v| v != 0)
    .unwrap_or(true)
}

pub fn fail_job(store: &Store, job_id: &str, attempt: u32, fault: &Fault) -> Result<(), Fault> {
    store.tx(|tx| {
        let stage: Option<String> = tx
            .query_row(
                "SELECT stage FROM jobs WHERE id=?1",
                params![job_id],
                |r| r.get(0),
            )
            .optional()
            .map_err(db_fault)?;
        let stage = stage.unwrap_or_default();
        let final_stage = if stage == "cancelling" || cancel_requested(tx, job_id) {
            JobStage::Cancelled
        } else {
            JobStage::Failed
        };
        update_stage_tx(
            tx,
            job_id,
            attempt,
            final_stage,
            None,
            if final_stage == JobStage::Failed { Some(fault) } else { None },
            false,
        )?;
        Ok(())
    })
}

pub fn recover_stale_jobs(store: &Store) -> Result<(), Fault> {
    // A host restart must not leave a stale yield flag behind; the job state
    // transition below (failed/cancelled) is what makes an old worker exit.
    store.write(|conn| {
        conn.execute(
            "UPDATE jobs SET yield_requested=0 WHERE stage NOT IN ('complete','failed','cancelled')",
            [],
        )
        .map_err(db_fault)?;
        Ok(())
    })?;
    let ids: Vec<(String, u32, bool, String, String)> = store.read(|conn| {
        let mut stmt = conn
            .prepare("SELECT id,attempt,cancel_requested,stage,meeting_id FROM jobs WHERE stage NOT IN ('complete','failed','cancelled')")
            .map_err(db_fault)?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)? as u32,
                    r.get::<_, i64>(2)? != 0,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                ))
            })
            .map_err(db_fault)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_fault)?;
        Ok(rows)
    })?;
    for (id, attempt, cancel, stage, meeting_id) in ids {
        let fault = Fault::new(
            codes::WORKER_DIED,
            "上次后台任务在完成前中断，已完成的部分已保留，可以重试。",
        )
        .retryable(true);
        if stage == "cancelling" || cancel {
            let _ = store.tx(|tx| {
                tx.execute(
                    "UPDATE jobs SET stage='cancelled', error_json=NULL, error_code=NULL, cancel_requested=1, can_cancel=0, updated_at=?1 WHERE id=?2 AND attempt=?3",
                    params![domain::now_iso(), id, attempt],
                )
                .map_err(db_fault)?;
                let job = load_job(tx, &id)?;
                if let Some(job) = job {
                    emit_tx(tx, "job.changed", Some(&job.meeting_id), Some(&job.id), Some(job.attempt), None, serde_json::to_value(&job).unwrap())?;
                }
                Ok(())
            });
            continue;
        }
        // Host crash after an external submit: accepted intents (or a receipt)
        // resume by querying the same task; ambiguous intents become
        // NEEDS_CONFIRMATION and never auto-resubmit. Committing stays in the
        // ordinary interrupted path (no auto continuation of a commit gate).
        let recovery = crate::cloud::scan_submit_intents(store, &meeting_id, &id, attempt);
        match recovery {
            crate::cloud::SubmitRecovery::Accepted { .. } if stage != "committing" => {
                if stage == "queued" {
                    continue;
                }
                let _ = store.tx(|tx| {
                    let seq = next_enqueue_seq(tx)?;
                    let changed = tx
                        .execute(
                            "UPDATE jobs SET stage='queued', attempt=attempt+1, cancel_requested=0, error_json=NULL, error_code=NULL, progress=0, can_cancel=1, enqueue_seq=?1, yield_requested=0, updated_at=?2 WHERE id=?3 AND attempt=?4",
                            params![seq, domain::now_iso(), id, attempt],
                        )
                        .map_err(db_fault)?;
                    if changed > 0 {
                        if let Some(job) = load_job(tx, &id)? {
                            emit_tx(
                                tx,
                                "job.changed",
                                Some(&job.meeting_id),
                                Some(&job.id),
                                Some(job.attempt),
                                None,
                                serde_json::to_value(&job).unwrap_or(serde_json::Value::Null),
                            )?;
                        }
                    }
                    Ok(())
                });
            }
            crate::cloud::SubmitRecovery::Unknown => {
                let unknown = Fault::new(
                    codes::NEEDS_CONFIRMATION,
                    "宿主中断前百炼提交结果不明（可能已受理并计费），未自动重提；请确认后带新的外发同意重试。",
                )
                .retryable(true)
                .retained(&["request"])
                .action("consent");
                let _ = fail_job(store, &id, attempt, &unknown);
            }
            crate::cloud::SubmitRecovery::Accepted { .. } => {
                // stage == committing: never auto-continue a commit gate.
                let _ = fail_job(store, &id, attempt, &fault);
            }
            crate::cloud::SubmitRecovery::Rejected | crate::cloud::SubmitRecovery::None => {
                if stage == "queued" {
                    continue;
                }
                let _ = fail_job(store, &id, attempt, &fault);
            }
        }
    }
    // Verified checkpoints are retained for retry; invalidated/tampered rows of
    // terminal Jobs are safe to prune.
    let _ = store.write(|conn| {
        conn.execute(
            "DELETE FROM job_checkpoints WHERE verified=0 AND job_id IN (SELECT id FROM jobs WHERE stage IN ('complete','failed','cancelled'))",
            [],
        )
        .map_err(db_fault)?;
        Ok(())
    });
    Ok(())
}

/// Finish cancellation for jobs that were cancelled while still queued. They
/// have no worker to stop, so the scheduler (which runs one worker at a time)
/// moves them to `cancelled` between workers. Without this, a queued cancel
/// stays in `cancelling` until the app restarts and retry is blocked.
pub fn settle_cancelling_jobs(store: &Store) -> Result<usize, Fault> {
    let ids: Vec<String> = store.read(|conn| {
        let mut stmt = conn
            .prepare("SELECT id FROM jobs WHERE stage='cancelling' AND cancel_requested=1")
            .map_err(db_fault)?;
        let rows = stmt
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(db_fault)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_fault)?;
        Ok(rows)
    })?;
    let mut settled = 0usize;
    for id in ids {
        let changed = store.tx(|tx| {
            let n = tx
                .execute(
                    "UPDATE jobs SET stage='cancelled', error_json=NULL, error_code=NULL, cancel_requested=1, can_cancel=0, updated_at=?1 WHERE id=?2 AND stage='cancelling' AND cancel_requested=1",
                    params![domain::now_iso(), id],
                )
                .map_err(db_fault)?;
            if n > 0 {
                if let Some(job) = load_job(tx, &id)? {
                    emit_tx(
                        tx,
                        "job.changed",
                        Some(&job.meeting_id),
                        Some(&job.id),
                        Some(job.attempt),
                        None,
                        serde_json::to_value(&job).unwrap_or(serde_json::Value::Null),
                    )?;
                }
            }
            Ok(n)
        })?;
        settled += changed as usize;
    }
    Ok(settled)
}

pub fn start_scheduler(engine: Arc<Engine>) {
    let _ = std::thread::Builder::new()
        .name("sj-job-scheduler".into())
        .spawn(move || scheduler_loop(engine));
}

fn scheduler_loop(engine: Arc<Engine>) {
    let _ = recover_stale_jobs(&engine.store);
    loop {
        std::thread::sleep(Duration::from_millis(350));
        // The loop is serial, so any job still in `cancelling` here either
        // never had a worker (queued cancel) or its worker already exited.
        let _ = settle_cancelling_jobs(&engine.store);
        let Some(job) = dequeue_next(&engine) else {
            continue;
        };
        run_worker_serial(&engine, &job);
    }
}

/// Returns the next heavy-work candidate without starting a worker. The host
/// loop calls this only while no recording/import/input-check/enrollment is in
/// progress; see [`dequeue_next`] for the gated scheduler entry point.
pub fn dequeue_next(engine: &Engine) -> Option<Job> {
    if engine.scheduler_block_reason().is_some() {
        return None;
    }
    next_queued(&engine.store)
}

/// Queue order: priority DESC, enqueue_seq ASC, id ASC (jobs.md §2.1).
pub fn next_queued(store: &Store) -> Option<Job> {
    store
        .read(|conn| {
            let mut stmt = conn
                .prepare("SELECT id,meeting_id,kind,stage,attempt,model,mode,progress,error_json,can_cancel FROM jobs WHERE stage='queued' ORDER BY priority DESC, enqueue_seq ASC, id ASC LIMIT 1")
                .map_err(db_fault)?;
            let mut rows = stmt.query_map([], crate::util::map_job_row_public).map_err(db_fault)?;
            match rows.next() {
                Some(Ok(j)) => Ok(Some(j)),
                Some(Err(e)) => Err(db_fault(e)),
                None => Ok(None),
            }
        })
        .ok()
        .flatten()
}

fn run_worker_serial(engine: &Arc<Engine>, job: &Job) {
    let exe = &engine.cfg.exe_path;
    let jobs_dir = engine.store.jobs_dir();
    let _ = std::fs::create_dir_all(&jobs_dir);
    let log_path = jobs_dir.join(format!("{}.log", job.id));
    let log = std::fs::File::create(&log_path).ok();
    let mut cmd = Command::new(exe);
    cmd.arg("--worker-job").arg(&job.id);
    if engine.cfg.qa {
        let default_root = std::env::var("LOCALAPPDATA")
            .map(|p| std::path::PathBuf::from(p).join("Shengji"))
            .unwrap_or_else(|_| std::path::PathBuf::from("Shengji"));
        let normalize = |p: &std::path::Path| {
            std::fs::canonicalize(p)
                .unwrap_or_else(|_| p.to_path_buf())
                .to_string_lossy()
                .replace('/', "\\")
                .trim_end_matches('\\')
                .to_lowercase()
        };
        if normalize(engine.root()) != normalize(&default_root) {
            cmd.arg("--test-library").arg(engine.root());
        }
    }
    cmd.arg("--resources").arg(engine.resources.root());
    cmd.stdin(Stdio::null());
    if let Some(log) = log {
        if let Ok(err) = log.try_clone() {
            cmd.stdout(Stdio::from(log));
            cmd.stderr(Stdio::from(err));
        } else {
            cmd.stdout(Stdio::null());
            cmd.stderr(Stdio::null());
        }
    } else {
        cmd.stdout(Stdio::null());
        cmd.stderr(Stdio::null());
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let mut child = match cmd.spawn() {
        Ok(child) => child,
        Err(e) => {
            let fault = Fault::new(codes::WORKER_DIED, format!("无法启动后台任务进程：{e}"));
            let _ = fail_job(&engine.store, &job.id, job.attempt, &fault);
            return;
        }
    };
    let pid = child.id();
    let mut cancel_seen: Option<Instant> = None;
    let mut published_yield = false;
    loop {
        if let Ok(Some(_status)) = child.try_wait() {
            break;
        }
        // Publish host-side recording/import/input/enrollment state for the
        // worker process; in-process workers see it directly in JobCtx too.
        let blocked = engine.scheduler_block_reason().is_some();
        if blocked != published_yield {
            set_yield_flag(engine, &job.id, job.attempt, blocked);
            published_yield = blocked;
        }
        let cancel = engine
            .store
            .read(|conn| Ok(cancel_requested(conn, &job.id)))
            .unwrap_or(false);
        if cancel {
            let first = *cancel_seen.get_or_insert_with(Instant::now);
            if first.elapsed() >= Duration::from_secs(2) {
                let _ = Command::new("taskkill")
                    .args(["/PID", &pid.to_string(), "/T", "/F"])
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status();
                let _ = child.wait();
                break;
            }
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    set_yield_flag(engine, &job.id, job.attempt, false);
    // Reconcile job state after worker exit.
    let current = engine
        .store
        .read(|conn| load_job(conn, &job.id))
        .ok()
        .flatten();
    let Some(current) = current else { return };
    let cancel = engine
        .store
        .read(|conn| Ok(cancel_requested(conn, &job.id)))
        .unwrap_or(false);
    if current.stage.is_terminal() {
        // Notify on terminal transitions; no further state change.
        notify_terminal(engine, &current);
        return;
    }
    if cancel || current.stage == JobStage::Cancelling {
        let _ = engine.store.tx(|tx| {
            tx.execute(
                "UPDATE jobs SET stage='cancelled', error_json=NULL, error_code=NULL, cancel_requested=1, can_cancel=0, updated_at=?1 WHERE id=?2 AND attempt=?3 AND stage NOT IN ('complete','failed','cancelled')",
                params![domain::now_iso(), job.id, current.attempt],
            )
            .map_err(db_fault)?;
            let updated = load_job(tx, &job.id)?;
            if let Some(j) = updated {
                emit_tx(tx, "job.changed", Some(&j.meeting_id), Some(&j.id), Some(j.attempt), None, serde_json::to_value(&j).unwrap())?;
            }
            Ok(())
        });
        let _ = engine.emit_event("job.cancelled", Some(&current.meeting_id), Some(&current.id), Some(current.attempt), None, serde_json::json!({}));
        if let Ok(Some(updated)) = engine.store.read(|conn| load_job(conn, &job.id)) {
            notify_terminal(engine, &updated);
        }
        return;
    }
    let fault = Fault::new(
        codes::WORKER_DIED,
        "后台任务进程意外结束，已完成的部分已保留，可以重试。",
    )
    .retryable(true);
    let _ = fail_job(&engine.store, &job.id, current.attempt, &fault);
    if let Ok(Some(updated)) = engine.store.read(|conn| load_job(conn, &job.id)) {
        notify_terminal(engine, &updated);
    }
}

fn set_yield_flag(engine: &Engine, job_id: &str, attempt: u32, yield_requested: bool) {
    let _ = engine.store.write(|conn| {
        conn.execute(
            "UPDATE jobs SET yield_requested=?1 WHERE id=?2 AND attempt=?3",
            params![yield_requested as i64, job_id, attempt],
        )
        .map_err(db_fault)?;
        Ok(())
    });
}

fn notify_terminal(engine: &Engine, job: &Job) {
    if let Some(hooks) = engine.hooks() {
        let (title, body) = match job.stage {
            JobStage::Complete => ("会后整理完成", "逐字稿和纪要已生成。"),
            JobStage::Failed => ("会后整理失败", "可在会议里点「继续」。"),
            JobStage::Cancelled => ("已取消转写", "录音和笔记已保留。"),
            _ => return,
        };
        let _ = hooks.notify(&job.meeting_id, title, body);
    }
}

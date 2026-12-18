use crate::util::*;
use rusqlite::{params, Connection, OptionalExtension};
use shengji_domain as domain;
use shengji_domain::types::*;
use shengji_domain::{codes, Fault};
use shengji_store::emit_tx;

fn parse_json<T: serde::de::DeserializeOwned + Default>(s: Option<String>) -> T {
    s.and_then(|v| serde_json::from_str(&v).ok()).unwrap_or_default()
}

fn citation_for(
    conn: &Connection,
    doc_id: &str,
    kind: &str,
    ordinal: i64,
    ref_: &str,
    target_id: &str,
    time_ms: i64,
    track: Option<&str>,
    quote: &str,
    stored_status: &str,
) -> Citation {
    let stored_track = track.and_then(Track::parse);
    if stored_status == "stale" {
        return Citation {
            meeting_id: String::new(),
            version_id: doc_id.to_string(),
            target_id: target_id.to_string(),
            kind: kind.to_string(),
            ordinal,
            time_ms,
            track: stored_track,
            quote: quote.to_string(),
            status: "stale".into(),
        };
    }
    // Recompute the citation from its source instead of trusting the frozen
    // evidence row: the source segment/entry is authoritative for the real
    // time, track and kind, and a target that no longer matches the source is
    // reported as stale so the UI never jumps to an unrelated row.
    let (status, time_ms, track): (String, i64, Option<Track>) = if kind == "T" {
        let active: Option<i64> = conn
            .query_row("SELECT active FROM docs WHERE id=?1", params![doc_id], |r| r.get(0))
            .optional()
            .unwrap_or(None);
        if active != Some(1) {
            ("stale".into(), time_ms, stored_track)
        } else {
            let found: Option<(String, String, i64, i64, i64, String)> = conn
                .query_row(
                    "SELECT raw, coalesce(manual_text, amount_text, glossary_text, raw), start_ms, end_ms, ordinal, track
                     FROM segments WHERE doc_id=?1 AND id=?2",
                    params![doc_id, target_id],
                    |r| {
                        Ok((
                            r.get(0)?,
                            r.get(1)?,
                            r.get(2)?,
                            r.get(3)?,
                            r.get(4)?,
                            r.get(5)?,
                        ))
                    },
                )
                .optional()
                .unwrap_or(None);
            match found {
                Some((raw, display, start_ms, _end_ms, seg_ordinal, seg_track)) => {
                    let status = if seg_ordinal != ordinal || !quote_present(&raw, &display, quote) {
                        "stale"
                    } else {
                        "valid"
                    };
                    (
                        status.into(),
                        start_ms,
                        Track::parse(&seg_track).or(stored_track),
                    )
                }
                None => ("stale".into(), time_ms, stored_track),
            }
        }
    } else {
        let expected_kind = match kind {
            "I" => "screenshot",
            "N" => "note",
            "H" => "highlight",
            _ => "",
        };
        let found: Option<(String, i64, i64)> = conn
            .query_row(
                "SELECT e.kind, e.time_ms, e.removed_at IS NOT NULL
                 FROM entries e JOIN docs d ON d.meeting_id=e.meeting_id
                 WHERE d.id=?1 AND e.id=?2",
                params![doc_id, target_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()
            .unwrap_or(None);
        match found {
            Some((entry_kind, entry_time, removed)) => {
                let status = if removed != 0 || (!expected_kind.is_empty() && entry_kind != expected_kind) {
                    "stale"
                } else {
                    "valid"
                };
                (status.into(), entry_time, stored_track)
            }
            None => ("stale".into(), time_ms, stored_track),
        }
    };
    Citation {
        meeting_id: String::new(),
        version_id: doc_id.to_string(),
        target_id: target_id.to_string(),
        kind: kind.to_string(),
        ordinal,
        time_ms,
        track,
        quote: quote.to_string(),
        status,
    }
}

fn normalized_quote_text(s: &str) -> String {
    s.chars().filter(|c| !c.is_whitespace()).collect()
}

/// The stored quote is written from `display` at generation time; older
/// records or glossary/amount corrections may only match `raw` or the current
/// `display`. Treat punctuation/structure changes as a stale citation.
fn quote_present(raw: &str, display: &str, quote: &str) -> bool {
    let needle = normalized_quote_text(quote);
    if needle.is_empty() {
        return true;
    }
    normalized_quote_text(raw).contains(&needle) || normalized_quote_text(display).contains(&needle)
}

pub fn read_minutes(
    conn: &Connection,
    meeting_id: &str,
    summary_id: Option<&str>,
) -> Result<Option<Minutes>, Fault> {
    let row = if let Some(id) = summary_id {
        conn.query_row(
            "SELECT id,meeting_id,doc_id,revision,generated_at,provider,skill_snapshot,input_hash,body,manual_text,findings_json,active,summary_text,template_name,skill_id,snapshot_hash
             FROM minutes WHERE id=?1 AND meeting_id=?2",
            params![id, meeting_id],
            read_minutes_row,
        )
        .optional()
        .map_err(db_fault)?
    } else {
        conn.query_row(
            "SELECT m.id,m.meeting_id,m.doc_id,m.revision,m.generated_at,m.provider,m.skill_snapshot,m.input_hash,m.body,m.manual_text,m.findings_json,m.active,m.summary_text,m.template_name,m.skill_id,m.snapshot_hash
             FROM minutes m
             LEFT JOIN docs d ON d.id=m.doc_id
             WHERE m.meeting_id=?1 AND m.active=1
             ORDER BY (d.active=1) DESC, m.generated_at DESC LIMIT 1",
            params![meeting_id],
            read_minutes_row,
        )
        .optional()
        .map_err(db_fault)?
    };
    let Some(row) = row else {
        return Ok(None);
    };
    build_minutes(conn, row, meeting_id).map(Some)
}

struct MinutesRow {
    id: String,
    meeting_id: String,
    doc_id: String,
    revision: i64,
    generated_at: String,
    provider: String,
    skill_snapshot: String,
    input_hash: String,
    body: String,
    manual_text: Option<String>,
    findings_json: String,
    active: i64,
    summary_text: Option<String>,
    template_name: Option<String>,
    skill_id: Option<String>,
    snapshot_hash: Option<String>,
}

fn read_minutes_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<MinutesRow> {
    Ok(MinutesRow {
        id: r.get(0)?,
        meeting_id: r.get(1)?,
        doc_id: r.get(2)?,
        revision: r.get(3)?,
        generated_at: r.get(4)?,
        provider: r.get(5)?,
        skill_snapshot: r.get(6)?,
        input_hash: r.get(7)?,
        body: r.get(8)?,
        manual_text: r.get(9)?,
        findings_json: r.get(10)?,
        active: r.get(11)?,
        summary_text: r.get(12)?,
        template_name: r.get(13)?,
        skill_id: r.get(14)?,
        snapshot_hash: r.get(15)?,
    })
}

fn preferences_json(conn: &Connection) -> Option<serde_json::Value> {
    let raw: Option<String> = conn
        .query_row(
            "SELECT value_json FROM settings WHERE key='preferences'",
            [],
            |r| r.get(0),
        )
        .optional()
        .ok()
        .flatten();
    raw.and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
}

fn active_skill_id_conn(conn: &Connection) -> String {
    let stored = preferences_json(conn)
        .and_then(|p| {
            p.get("activeSkillId")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string())
        })
        .unwrap_or_else(|| domain::SKILL_GENERAL_ID.to_string());
    let exists: Option<i64> = conn
        .query_row(
            "SELECT 1 FROM skills WHERE id=?1",
            params![stored],
            |r| r.get(0),
        )
        .optional()
        .ok()
        .flatten();
    if exists.is_some() {
        stored
    } else {
        domain::SKILL_GENERAL_ID.to_string()
    }
}

fn current_provider_label(conn: &Connection) -> Option<String> {
    let prefs = preferences_json(conn)?;
    let summary = prefs.get("summary")?;
    let preset = summary
        .get("preset")
        .and_then(|v| v.as_str())
        .unwrap_or("local");
    if preset.is_empty() || preset == "local" {
        return Some("本机 Qwen3-VL".into());
    }
    let model = summary
        .get("model")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    Some(format!("{preset} · {model}"))
}

/// Freshness snapshot used for the DTO `stale` flag and stored in
/// `minutes.snapshot_hash` at generation (migration 006). Compared with the
/// retry snapshot in ops_ai it intentionally excludes display-only data:
/// meeting title, speaker display names, manualText, owner choices, checked
/// flags and archive state must not make content stale (jobs.md §5.1).
pub fn input_snapshot_hash(
    conn: &Connection,
    version_id: &str,
    template_id: &str,
) -> Result<String, Fault> {
    let doc: Option<(String, String)> = conn
        .query_row(
            "SELECT meeting_id,input_hash FROM docs WHERE id=?1",
            params![version_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .map_err(db_fault)?;
    let Some((meeting_id, doc_input_hash)) = doc else {
        return Err(Fault::new(
            codes::STALE_REVISION,
            "目标逐字稿版本已不可用，请重新生成纪要。",
        ));
    };
    let template: Option<String> = conn
        .query_row(
            "SELECT body FROM skills WHERE id=?1",
            params![template_id],
            |r| r.get(0),
        )
        .optional()
        .map_err(db_fault)?;
    let Some(template) = template else {
        return Err(Fault::new(
            codes::STALE_REVISION,
            "纪要模板已不可用，请重新选择模板。",
        ));
    };
    let mut seg_stmt = conn
        .prepare(
            "SELECT id,ordinal,track,start_ms,end_ms,raw,
                    coalesce(manual_text,amount_text,glossary_text,raw),
                    speaker_id,duplicate,restored,possible_echo,needs_review,
                    manual_text IS NOT NULL,speaker_override
             FROM segments WHERE doc_id=?1 ORDER BY ordinal",
        )
        .map_err(db_fault)?;
    let segments: Vec<serde_json::Value> = seg_stmt
        .query_map(params![version_id], |r| {
            Ok(serde_json::json!([
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, i64>(3)?,
                r.get::<_, i64>(4)?,
                r.get::<_, String>(5)?,
                r.get::<_, String>(6)?,
                r.get::<_, Option<String>>(7)?,
                r.get::<_, i64>(8)?,
                r.get::<_, i64>(9)?,
                r.get::<_, i64>(10)?,
                r.get::<_, i64>(11)?,
                r.get::<_, i64>(12)?,
                r.get::<_, i64>(13)?,
            ]))
        })
        .map_err(db_fault)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(db_fault)?;
    let mut entry_stmt = conn
        .prepare(
            "SELECT id,time_ms,kind,coalesce(body,''),coalesce(attachment_id,''),coalesce(removed_at,'')
             FROM entries WHERE meeting_id=?1 ORDER BY time_ms, id",
        )
        .map_err(db_fault)?;
    let entries: Vec<serde_json::Value> = entry_stmt
        .query_map(params![meeting_id], |r| {
            Ok(serde_json::json!([
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, String>(5)?,
            ]))
        })
        .map_err(db_fault)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(db_fault)?;
    let mut speaker_stmt = conn
        .prepare("SELECT id FROM speakers WHERE doc_id=?1 ORDER BY id")
        .map_err(db_fault)?;
    let speakers: Vec<String> = speaker_stmt
        .query_map(params![version_id], |r| r.get::<_, String>(0))
        .map_err(db_fault)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(db_fault)?;
    let payload = serde_json::json!({
        "versionId": version_id,
        "docInputHash": doc_input_hash,
        "templateId": template_id,
        "template": template,
        "segments": segments,
        "entries": entries,
        "speakers": speakers,
    });
    Ok(crate::util::sha256_bytes(payload.to_string().as_bytes()))
}

fn minutes_is_stale(conn: &Connection, row: &MinutesRow) -> bool {
    if row.active == 0 || row.provider == "mac-import" {
        return false;
    }
    // The active transcript version for this minutes' model must still be the
    // same document version that the minutes were generated from.
    let doc_model: Option<String> = conn
        .query_row(
            "SELECT model FROM docs WHERE id=?1",
            params![row.doc_id],
            |r| r.get(0),
        )
        .optional()
        .ok()
        .flatten();
    let Some(doc_model) = doc_model else {
        return true;
    };
    let active_doc: Option<String> = conn
        .query_row(
            "SELECT id FROM docs WHERE meeting_id=?1 AND model=?2 AND active=1 LIMIT 1",
            params![row.meeting_id, doc_model],
            |r| r.get(0),
        )
        .optional()
        .ok()
        .flatten();
    if active_doc.as_deref() != Some(row.doc_id.as_str()) {
        return true;
    }
    if let Some(current) = current_provider_label(conn) {
        if current != row.provider {
            return true;
        }
    }
    let Some(skill_id) = row.skill_id.as_deref().filter(|s| !s.is_empty()) else {
        return false;
    };
    if active_skill_id_conn(conn) != skill_id {
        return true;
    }
    if let Some(stored) = row.snapshot_hash.as_deref().filter(|s| !s.is_empty()) {
        return match input_snapshot_hash(conn, &row.doc_id, skill_id) {
            Ok(current) => current != stored,
            Err(_) => true,
        };
    }
    // Legacy rows (before migration 006): compare the stored template body.
    let body: Option<String> = conn
        .query_row(
            "SELECT body FROM skills WHERE id=?1",
            params![skill_id],
            |r| r.get(0),
        )
        .optional()
        .ok()
        .flatten();
    body.as_deref() != Some(row.skill_snapshot.as_str())
}

fn build_minutes(conn: &Connection, row: MinutesRow, meeting_id: &str) -> Result<Minutes, Fault> {
    let active = row.active != 0;
    let stale = if active {
        minutes_is_stale(conn, &row)
    } else {
        false
    };
    let mut stmt = conn
        .prepare(
            "SELECT id,kind,body,owners_json,owner_state,due_text,due_date,checked,manual_json FROM results WHERE summary_id=?1 ORDER BY rowid",
        )
        .map_err(db_fault)?;
    let rows = stmt
        .query_map(params![row.id], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, Option<String>>(4)?,
                r.get::<_, Option<String>>(5)?,
                r.get::<_, Option<String>>(6)?,
                r.get::<_, i64>(7)?,
                r.get::<_, Option<String>>(8)?,
            ))
        })
        .map_err(db_fault)?;
    let mut task_rows = Vec::new();
    for item in rows {
        let item = item.map_err(db_fault)?;
        if item.1 == "task" {
            task_rows.push(item);
        }
    }
    // References (deduplicated by evidence ref string).
    let mut ref_stmt = conn
        .prepare(
            "SELECT ref,meeting_id,doc_id,target_id,time_ms,track,quote,status,kind,ordinal FROM evidence WHERE summary_id=?1 ORDER BY time_ms,ref",
        )
        .map_err(db_fault)?;
    let refs_rows = ref_stmt
        .query_map(params![row.id], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, i64>(4)?,
                r.get::<_, Option<String>>(5)?,
                r.get::<_, String>(6)?,
                r.get::<_, String>(7)?,
                r.get::<_, String>(8)?,
                r.get::<_, i64>(9)?,
            ))
        })
        .map_err(db_fault)?;
    let mut all_refs: Vec<(String, Citation)> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for rr in refs_rows {
        let (ref_, _m, doc_id, target_id, time_ms, track, quote, status, kind, ordinal) =
            rr.map_err(db_fault)?;
        if !seen.insert(ref_.clone()) {
            continue;
        }
        let mut citation = citation_for(
            conn,
            &doc_id,
            &kind,
            ordinal,
            &ref_,
            &target_id,
            time_ms,
            track.as_deref(),
            &quote,
            &status,
        );
        citation.meeting_id = meeting_id.to_string();
        all_refs.push((ref_, citation));
    }
    let mut tasks = Vec::new();
    for (id, _kind, body, owners_json, owner_state, due_text, due_date, checked, _manual_json) in task_rows {
        let mut ev_stmt = conn
            .prepare(
                "SELECT ref,meeting_id,doc_id,target_id,time_ms,track,quote,status,kind,ordinal FROM evidence WHERE summary_id=?1 AND item_id=?2 ORDER BY time_ms,ref",
            )
            .map_err(db_fault)?;
        let ev_rows = ev_stmt
            .query_map(params![row.id, id], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, i64>(4)?,
                    r.get::<_, Option<String>>(5)?,
                    r.get::<_, String>(6)?,
                    r.get::<_, String>(7)?,
                    r.get::<_, String>(8)?,
                    r.get::<_, i64>(9)?,
                ))
            })
            .map_err(db_fault)?;
        let mut evidence = Vec::new();
        for ev in ev_rows {
            let (ref_, doc_id, target_id, time_ms, track, quote, status, kind, ordinal) =
                ev.map_err(db_fault)?;
            let mut c = citation_for(
                conn,
                &doc_id,
                &kind,
                ordinal,
                &ref_,
                &target_id,
                time_ms,
                track.as_deref(),
                &quote,
                &status,
            );
            c.meeting_id = meeting_id.to_string();
            evidence.push(c);
        }
        tasks.push(Task {
            id,
            text: body,
            owner_state: owner_state.unwrap_or_else(|| "unknown".into()),
            owners: parse_json(Some(owners_json)),
            due_text,
            due_date,
            evidence,
            checked: checked != 0,
        });
    }
    let mut markdown = row.body.clone();
    if let Some(manual) = &row.manual_text {
        if !manual.trim().is_empty() {
            markdown.push_str("\n\n## 人工补充\n\n");
            markdown.push_str(manual);
            markdown.push('\n');
        }
    }
    // Imported Mac minutes keep a metadata object in `findings_json`; generated
    // Windows minutes store a Finding array. Unknown shapes are ignored.
    let findings: Vec<Finding> = serde_json::from_str::<serde_json::Value>(&row.findings_json)
        .ok()
        .and_then(|v| {
            if v.is_array() {
                serde_json::from_value::<Vec<Finding>>(v).ok()
            } else {
                None
            }
        })
        .unwrap_or_default();
    let _ = (row.provider, row.skill_snapshot, row.input_hash, row.summary_text, row.template_name);
    Ok(Minutes {
        id: row.id,
        version_id: row.doc_id,
        meeting_id: row.meeting_id,
        markdown,
        tasks,
        references: all_refs.into_iter().map(|(_, c)| c).collect(),
        findings,
        current: active,
        active,
        stale,
        revision: row.revision.max(0) as u64,
        manual_text: row.manual_text,
    })
}

pub fn history(conn: &Connection, meeting_id: &str) -> Result<Vec<Minutes>, Fault> {
    let mut stmt = conn
        .prepare(
            "SELECT id FROM minutes WHERE meeting_id=?1 ORDER BY generated_at DESC, revision DESC",
        )
        .map_err(db_fault)?;
    let ids: Vec<String> = stmt
        .query_map(params![meeting_id], |r| r.get(0))
        .map_err(db_fault)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(db_fault)?;
    let mut out = Vec::new();
    for id in ids {
        if let Some(m) = read_minutes(conn, meeting_id, Some(&id))? {
            out.push(m);
        }
    }
    Ok(out)
}

pub fn audit_findings(conn: &Connection, summary_id: &str) -> Result<Vec<Finding>, Fault> {
    let meeting_id: String = conn
        .query_row(
            "SELECT meeting_id FROM minutes WHERE id=?1",
            params![summary_id],
            |r| r.get(0),
        )
        .map_err(|_| Fault::new(codes::NOT_FOUND, "找不到这场会议的纪要。"))?;
    let minutes = read_minutes(conn, &meeting_id, Some(summary_id))?
        .ok_or_else(|| Fault::new(codes::NOT_FOUND, "找不到这场会议的纪要。"))?;
    let mut findings = minutes.findings.clone();
    let mut seen: std::collections::HashSet<String> =
        findings.iter().map(|f| f.id.clone()).collect();
    for (i, task) in minutes.tasks.iter().enumerate() {
        let id = format!("audit-task-{}", i + 1);
        if task.evidence.iter().any(|e| e.status != "valid") {
            if seen.insert(format!("{id}-stale")) {
                findings.push(Finding {
                    id: format!("{id}-stale"),
                    reason: "行动项引用的原话或记录已变化，需要重新核对。".into(),
                    resolved: false,
                    evidence: task.evidence.clone(),
                });
            }
        }
        if task.owner_state == "unknown" && task.owners.is_empty() {
            let reason = "行动项缺少可核实的执行人，请复核。";
            if !findings.iter().any(|f| f.reason == reason) {
                findings.push(Finding {
                    id: format!("{id}-owner"),
                    reason: reason.into(),
                    resolved: false,
                    evidence: task.evidence.clone(),
                });
            }
        }
        if task.due_text.is_none() {
            let reason = "行动项未写明截止时间，截止保持待确认。";
            if !findings.iter().any(|f| f.reason == reason) {
                findings.push(Finding {
                    id: format!("{id}-due"),
                    reason: reason.into(),
                    resolved: false,
                    evidence: task.evidence.clone(),
                });
            }
        }
    }
    Ok(findings)
}

/// Explicitly adopt a non-active Minutes version (jobs.md §5.1/§5.3). The
/// target keeps its own manualText/tasks; the previously active row keeps its
/// content and manual layer as readable history. Any active minutes/post-meeting
/// Job for the meeting makes adoption BUSY.
pub fn adopt(
    tx: &rusqlite::Transaction,
    summary_id: &str,
) -> Result<(String, String), Fault> {
    let row: Option<(String, String, i64, i64)> = tx
        .query_row(
            "SELECT meeting_id,doc_id,active,revision FROM minutes WHERE id=?1",
            params![summary_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()
        .map_err(db_fault)?;
    let Some((meeting_id, doc_id, active, revision)) = row else {
        return Err(Fault::new(codes::NOT_FOUND, "找不到这场会议的纪要。"));
    };
    if active != 0 {
        return Err(Fault::new(
            codes::INVALID_REQUEST,
            "这个纪要版本已经是当前版本，无需采用。",
        ));
    }
    let busy: Option<String> = tx
        .query_row(
            "SELECT id FROM jobs WHERE meeting_id=?1 AND kind IN ('minutes','post_meeting') AND stage NOT IN ('complete','failed','cancelled') LIMIT 1",
            params![meeting_id],
            |r| r.get(0),
        )
        .optional()
        .map_err(db_fault)?;
    if busy.is_some() {
        return Err(Fault::new(
            codes::BUSY,
            "这场会议正在生成或整理纪要，请等待完成或取消后再采用。",
        ));
    }
    tx.execute(
        "UPDATE minutes SET active=0 WHERE meeting_id=?1 AND active=1",
        params![meeting_id],
    )
    .map_err(db_fault)?;
    let changed = tx
        .execute(
            "UPDATE minutes SET active=1 WHERE id=?1 AND meeting_id=?2 AND active=0",
            params![summary_id, meeting_id],
        )
        .map_err(db_fault)?;
    if changed == 0 {
        return Err(Fault::new(
            codes::INVALID_REQUEST,
            "这个纪要版本无法采用，请刷新后重试。",
        ));
    }
    emit_tx(
        tx,
        "minutes.changed",
        Some(&meeting_id),
        None,
        None,
        Some(revision.max(0) as u64),
        serde_json::json!({"summaryId": summary_id, "adopted": true}),
    )?;
    Ok((meeting_id, doc_id))
}

/// Append a new active revision copied from the current active row. The source
/// row stays readable (inactive) with its old manual text/owners/citations, so
/// edit/owner never mutate pre-edit history in place.
fn copy_minutes_version(
    tx: &rusqlite::Transaction,
    source_id: &str,
    new_manual: Option<String>,
) -> Result<(String, String, String, i64), Fault> {
    let row: Option<(String, String, i64)> = tx
        .query_row(
            "SELECT meeting_id,doc_id,active FROM minutes WHERE id=?1",
            params![source_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()
        .map_err(db_fault)?;
    let Some((meeting_id, doc_id, active)) = row else {
        return Err(Fault::new(codes::NOT_FOUND, "找不到这场会议的纪要。"));
    };
    if active == 0 {
        return Err(Fault::new(
            codes::STALE_REVISION,
            "只能修改当前纪要，请先切换到该版本。",
        ));
    }
    let next_rev: i64 = tx
        .query_row(
            "SELECT coalesce(max(revision),0)+1 FROM minutes WHERE meeting_id=?1",
            params![meeting_id],
            |r| r.get(0),
        )
        .map_err(db_fault)?;
    tx.execute(
        "UPDATE minutes SET active=0 WHERE meeting_id=?1 AND active=1",
        params![meeting_id],
    )
    .map_err(db_fault)?;
    let new_id = domain::new_id();
    let now = domain::now_iso();
    tx.execute(
        "INSERT INTO minutes(id,meeting_id,doc_id,revision,generated_at,provider,skill_snapshot,input_hash,body,manual_text,findings_json,active,source_hash,skill_id,owner_review_json,summary_text,template_name,snapshot_hash)
         SELECT ?1,meeting_id,doc_id,?2,?3,provider,skill_snapshot,input_hash,body,?4,findings_json,1,source_hash,skill_id,owner_review_json,summary_text,template_name,snapshot_hash FROM minutes WHERE id=?5",
        params![new_id, next_rev, now, new_manual, source_id],
    )
    .map_err(db_fault)?;
    tx.execute(
        "INSERT INTO results(summary_id,id,kind,body,owners_json,owner_state,due_text,due_date,checked,manual_json)
         SELECT ?1,id,kind,body,owners_json,owner_state,due_text,due_date,checked,manual_json FROM results WHERE summary_id=?2",
        params![new_id, source_id],
    )
    .map_err(db_fault)?;
    tx.execute(
        "INSERT INTO evidence(summary_id,item_id,ref,meeting_id,doc_id,target_id,time_ms,track,quote,status,kind,ordinal)
         SELECT ?1,item_id,ref,meeting_id,doc_id,target_id,time_ms,track,quote,status,kind,ordinal FROM evidence WHERE summary_id=?2",
        params![new_id, source_id],
    )
    .map_err(db_fault)?;
    Ok((new_id, meeting_id, doc_id, next_rev))
}

pub fn set_owner(
    tx: &rusqlite::Transaction,
    summary_id: &str,
    changes: &[Assignment],
) -> Result<String, Fault> {
    let (meeting_id, doc_id, old_manual): (String, String, Option<String>) = tx
        .query_row(
            "SELECT meeting_id,doc_id,manual_text FROM minutes WHERE id=?1",
            params![summary_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .map_err(|_| Fault::new(codes::NOT_FOUND, "找不到这场会议的纪要。"))?;
    let (new_id, _meeting, _doc, next_rev) =
        copy_minutes_version(tx, summary_id, old_manual)?;
    let mut speakers: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    {
        let mut stmt = tx
            .prepare("SELECT id,name FROM speakers WHERE doc_id=?1")
            .map_err(db_fault)?;
        let rows = stmt
            .query_map(params![doc_id], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })
            .map_err(db_fault)?;
        for row in rows {
            let (id, name) = row.map_err(db_fault)?;
            speakers.insert(id, name);
        }
    }
    for change in changes {
        let row: Option<(String, Option<String>, Option<String>)> = tx
            .query_row(
                "SELECT owners_json,owner_state,manual_json FROM results WHERE summary_id=?1 AND id=?2 AND kind='task'",
                params![new_id, change.task_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()
            .map_err(db_fault)?;
        let Some((owners_json, owner_state, manual_json)) = row else {
            return Err(Fault::new(codes::NOT_FOUND, "找不到要修改的待办。"));
        };
        match change.operation.as_str() {
            "set" => {
                let mut names = Vec::new();
                for id in &change.speaker_ids {
                    let name = speakers
                        .get(id)
                        .cloned()
                        .ok_or_else(|| Fault::new(codes::NOT_FOUND, "找不到所选说话人。"))?;
                    names.push(name);
                }
                if names.is_empty() {
                    return Err(Fault::new(codes::INVALID_REQUEST, "请选择负责人。"));
                }
                let manual = if manual_json.is_some() {
                    manual_json.unwrap()
                } else {
                    serde_json::json!({
                        "autoOwners": serde_json::from_str::<serde_json::Value>(&owners_json).unwrap_or(serde_json::json!([])),
                        "autoOwnerState": owner_state.unwrap_or_else(|| "unknown".into())
                    })
                    .to_string()
                };
                tx.execute(
                    "UPDATE results SET owners_json=?1, owner_state='manual', manual_json=?2 WHERE summary_id=?3 AND id=?4",
                    params![
                        serde_json::to_string(&names).unwrap(),
                        manual,
                        new_id,
                        change.task_id
                    ],
                )
                .map_err(db_fault)?;
            }
            "restoreAuto" => {
                if let Some(manual) = manual_json {
                    let v: serde_json::Value =
                        serde_json::from_str(&manual).unwrap_or(serde_json::Value::Null);
                    let owners = v
                        .get("autoOwners")
                        .cloned()
                        .unwrap_or(serde_json::json!([]))
                        .to_string();
                    let state = v
                        .get("autoOwnerState")
                        .and_then(|s| s.as_str())
                        .unwrap_or("unknown")
                        .to_string();
                    tx.execute(
                        "UPDATE results SET owners_json=?1, owner_state=?2, manual_json=NULL WHERE summary_id=?3 AND id=?4",
                        params![owners, state, new_id, change.task_id],
                    )
                    .map_err(db_fault)?;
                }
            }
            _ => return Err(Fault::new(codes::INVALID_REQUEST, "未知的负责人修改方式。")),
        }
    }
    let body = render_minutes_body(tx, &new_id)?;
    tx.execute(
        "UPDATE minutes SET body=?1 WHERE id=?2",
        params![body, new_id],
    )
    .map_err(db_fault)?;
    emit_tx(
        tx,
        "minutes.changed",
        Some(&meeting_id),
        None,
        None,
        Some(next_rev.max(0) as u64),
        serde_json::json!({"summaryId": new_id, "previousSummaryId": summary_id}),
    )?;
    Ok(new_id)
}

pub fn edit_manual(
    tx: &rusqlite::Transaction,
    summary_id: &str,
    manual_text: &str,
) -> Result<String, Fault> {
    let new_manual = if manual_text.trim().is_empty() {
        None
    } else {
        Some(manual_text.to_string())
    };
    let (new_id, meeting_id, _doc_id, next_rev) =
        copy_minutes_version(tx, summary_id, new_manual)?;
    emit_tx(
        tx,
        "minutes.changed",
        Some(&meeting_id),
        None,
        None,
        Some(next_rev as u64),
        serde_json::json!({"summaryId": new_id, "previousSummaryId": summary_id}),
    )?;
    Ok(new_id)
}

/// cloud.md §5.2: evidence/citation clocks are `%02d:%02d` with minutes allowed
/// to exceed 59 (e.g. `[75:00 T899]`), floored to whole seconds. UI-only clocks
/// (transcript clipboard, archive timestamps) keep their existing HH:MM:SS form.
pub fn evidence_clock_text(ms: i64) -> String {
    let secs = ms.max(0) / 1000;
    format!("{:02}:{:02}", secs / 60, secs % 60)
}

pub fn render_minutes_body(conn: &Connection, summary_id: &str) -> Result<String, Fault> {
    let row: (String, String, String, String, Option<String>, Option<String>, String, i64) = conn
        .query_row(
            "SELECT meeting_id,doc_id,generated_at,provider,summary_text,template_name,findings_json,active FROM minutes WHERE id=?1",
            params![summary_id],
            |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                    r.get(6)?,
                    r.get(7)?,
                ))
            },
        )
        .map_err(|_| Fault::new(codes::NOT_FOUND, "找不到这场会议的纪要。"))?;
    let meeting = load_meeting(conn, &row.0)?
        .ok_or_else(|| Fault::new(codes::NOT_FOUND, "找不到会议。"))?;
    let summary_text = row.4.unwrap_or_default();
    let template_name = row.5.unwrap_or_else(|| "通用".into());
    let mut out = String::new();
    out.push_str(&format!(
        "**会议时间**　{} · {}\n**纪要模板**　{}\n*生成时间：{}（{}）*\n\n",
        human_time(&meeting.started_at),
        evidence_clock_text(meeting.duration_ms),
        template_name,
        row.2,
        row.3
    ));
    let mut stmt = conn
        .prepare("SELECT id,kind,body,owners_json,owner_state,due_text,due_date FROM results WHERE summary_id=?1 ORDER BY rowid")
        .map_err(db_fault)?;
    let rows = stmt
        .query_map(params![summary_id], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, Option<String>>(4)?,
                r.get::<_, Option<String>>(5)?,
                r.get::<_, Option<String>>(6)?,
            ))
        })
        .map_err(db_fault)?;
    let mut decisions = Vec::new();
    let mut tasks = Vec::new();
    let mut points = Vec::new();
    let mut pending = Vec::new();
    for item in rows {
        let item = item.map_err(db_fault)?;
        match item.1.as_str() {
            "task" => tasks.push(item),
            "decision" => decisions.push(item),
            "pending" => pending.push(item),
            _ => points.push(item),
        }
    }
    fn cite(conn: &Connection, summary_id: &str, item_id: &str) -> String {
        let mut out = String::new();
        if let Ok(mut stmt) = conn.prepare(
            "SELECT kind,ordinal,time_ms FROM evidence WHERE summary_id=?1 AND item_id=?2 ORDER BY time_ms,ref",
        ) {
            if let Ok(rows) = stmt.query_map(params![summary_id, item_id], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?, r.get::<_, i64>(2)?))
            }) {
                for row in rows.flatten() {
                    // Keep the established compact citation shape (`[00:12T5]`,
                    // with >59 minutes now `[75:00T899]`). cloud.md §5.2 shows
                    // `[00:12 T5]`; changing spacing here would alter stored
                    // markdown, UI citations, archive output and existing tests.
                    out.push_str(&format!(" [{}{}]", evidence_clock_text(row.2), format!("{}{}", row.0, row.1)));
                }
            }
        }
        out
    }
    out.push_str("## 会议目标\n\n");
    if summary_text.trim().is_empty() {
        out.push_str("- 无\n");
    } else {
        out.push_str(&format!("- {}\n", summary_text.trim()));
    }
    out.push_str("\n## 已确认结论\n\n");
    if decisions.is_empty() {
        out.push_str("- 无\n");
    }
    for (id, _, body, ..) in &decisions {
        out.push_str(&format!("- {}{}\n", body, cite(conn, summary_id, id)));
    }
    out.push_str("\n## 行动项\n\n");
    if tasks.is_empty() {
        out.push_str("- 无\n");
    }
    for (id, _, body, owners, _, due, _) in &tasks {
        let owners: Vec<String> = serde_json::from_str(owners).unwrap_or_default();
        let owner = if owners.is_empty() { "待确认".to_string() } else { owners.join("、") };
        let due = due.clone().unwrap_or_else(|| "待确认".to_string());
        out.push_str(&format!(
            "- {}，负责人：{}，截止：{}{}\n",
            body,
            owner,
            due,
            cite(conn, summary_id, id)
        ));
    }
    out.push_str("\n## 会议摘要\n\n");
    if points.is_empty() {
        out.push_str("- 无\n");
    }
    for (id, _, body, ..) in &points {
        out.push_str(&format!("- {}{}\n", body, cite(conn, summary_id, id)));
    }
    out.push_str("\n## 待确认\n\n");
    if pending.is_empty() {
        out.push_str("- 无\n");
    }
    for (id, _, body, ..) in &pending {
        out.push_str(&format!("- {}{}\n", body, cite(conn, summary_id, id)));
    }
    out.push_str("\n## 纪要复核\n\n");
    let findings: Vec<Finding> = parse_json(Some(row.6));
    if findings.is_empty() {
        out.push_str("- 未发现需要单独复核的内容。\n");
    } else {
        for f in &findings {
            out.push_str(&format!("- {}\n", f.reason));
        }
    }
    Ok(out)
}

pub fn human_time(iso: &str) -> String {
    chrono::DateTime::parse_from_rfc3339(iso)
        .map(|dt| dt.with_timezone(&chrono::Local).format("%Y年%-m月%-d日 %H:%M").to_string())
        .unwrap_or_else(|_| iso.to_string())
}

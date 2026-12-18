use rusqlite::Connection;
use shengji_domain as domain;
use shengji_domain::{codes, Fault};
use sha2::{Digest, Sha256};

pub fn db_fault(e: rusqlite::Error) -> Fault {
    Fault::new(codes::INTERNAL, format!("本地数据库错误：{e}"))
}

pub fn io_fault(e: std::io::Error) -> Fault {
    Fault::new(codes::INTERNAL, format!("文件操作失败：{e}"))
}

/// Resolve a stored attachment path. Native Windows captures store
/// `Timeline/<entry>/screenshot.png` relative to the meeting folder, while
/// imported Mac records store `Meetings/<meeting>/Timeline/...` relative to
/// the library root. Accept both, then fall back to the canonical entry path.
pub fn resolve_attachment_path(
    store: &shengji_store::Store,
    meeting_id: &str,
    entry_id: &str,
    stored: &str,
) -> std::path::PathBuf {
    let raw = std::path::Path::new(stored);
    let mut candidates: Vec<std::path::PathBuf> = Vec::new();
    if raw.is_absolute() {
        candidates.push(raw.to_path_buf());
    } else {
        candidates.push(store.root().join(raw));
        candidates.push(store.meeting_dir(meeting_id).join(raw));
    }
    candidates.push(store.entry_png_path(meeting_id, entry_id));
    candidates
        .iter()
        .find(|p| p.exists())
        .cloned()
        .unwrap_or_else(|| candidates.into_iter().next().unwrap())
}

pub fn sha256_bytes(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

pub fn sha256_file(path: &std::path::Path) -> Result<String, Fault> {
    crate::resources::sha256_file(path)
}

pub fn ms_to_sec(ms: i64) -> f64 {
    ms as f64 / 1000.0
}

pub fn sec_to_ms(sec: f64) -> i64 {
    (sec * 1000.0).round() as i64
}

pub fn ensure_non_negative_ms(value: i64, name: &str) -> Result<i64, Fault> {
    if value < 0 {
        return Err(Fault::new(
            codes::INVALID_REQUEST,
            format!("{name} 不能为负数。"),
        ));
    }
    Ok(value)
}

pub fn clean_title(input: &str) -> String {
    input.trim().to_string()
}

/// Format milliseconds as HH:MM:SS / MM:SS for generated content.
pub fn clock_text(ms: i64) -> String {
    let total = (ms.max(0) + 500) / 1000;
    let h = total / 3600;
    let m = (total % 3600) / 60;
    let s = total % 60;
    if h > 0 {
        format!("{h:02}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

pub fn active_doc(conn: &Connection, meeting_id: &str, model: &str) -> Result<Option<String>, Fault> {
    let mut stmt = conn
        .prepare("SELECT id FROM docs WHERE meeting_id=?1 AND model=?2 AND active=1")
        .map_err(db_fault)?;
    let mut rows = stmt
        .query_map(rusqlite::params![meeting_id, model], |r| r.get::<_, String>(0))
        .map_err(db_fault)?;
    match rows.next() {
        Some(row) => Ok(Some(row.map_err(db_fault)?)),
        None => Ok(None),
    }
}

pub fn any_active_doc(conn: &Connection, meeting_id: &str) -> Result<Option<(String, String)>, Fault> {
    let mut stmt = conn
        .prepare("SELECT id, model FROM docs WHERE meeting_id=?1 AND active=1 ORDER BY created_at DESC LIMIT 1")
        .map_err(db_fault)?;
    let mut rows = stmt
        .query_map(rusqlite::params![meeting_id], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })
        .map_err(db_fault)?;
    match rows.next() {
        Some(row) => Ok(Some(row.map_err(db_fault)?)),
        None => Ok(None),
    }
}

pub fn load_doc(conn: &Connection, doc_id: &str) -> Result<Option<domain::Doc>, Fault> {
    let mut stmt = conn
        .prepare("SELECT id,meeting_id,model,revision,created_at FROM docs WHERE id=?1")
        .map_err(db_fault)?;
    let mut rows = stmt
        .query_map(rusqlite::params![doc_id], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, i64>(3)?,
                r.get::<_, String>(4)?,
            ))
        })
        .map_err(db_fault)?;
    let Some(row) = rows.next() else {
        return Ok(None);
    };
    let (id, meeting_id, model, revision, created_at) = row.map_err(db_fault)?;
    let model = domain::Model::parse(&model).unwrap_or(domain::Model::SenseVoice);
    let speakers = load_speakers(conn, &id)?;
    let mut count: i64 = conn
        .query_row(
            "SELECT count(*) FROM segments WHERE doc_id=?1",
            rusqlite::params![id],
            |r| r.get(0),
        )
        .map_err(db_fault)?;
    if count < 0 {
        count = 0;
    }
    Ok(Some(domain::Doc {
        id,
        meeting_id,
        model,
        revision: revision.max(0) as u64,
        segment_count: count as usize,
        speakers,
        created_at,
        edit_id: None,
    }))
}

pub fn load_speakers(conn: &Connection, doc_id: &str) -> Result<Vec<domain::Speaker>, Fault> {
    let mut stmt = conn
        .prepare("SELECT id,name,confirmed,match_state,profile_id FROM speakers WHERE doc_id=?1 ORDER BY id")
        .map_err(db_fault)?;
    let rows = stmt
        .query_map(rusqlite::params![doc_id], |r| {
            Ok(domain::Speaker {
                id: r.get(0)?,
                name: r.get(1)?,
                confirmed: r.get::<_, i64>(2)? != 0,
                r#match: r.get(3)?,
                profile_id: r.get(4)?,
            })
        })
        .map_err(db_fault)?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row.map_err(db_fault)?);
    }
    Ok(out)
}

pub fn load_segments(conn: &Connection, doc_id: &str) -> Result<Vec<domain::Segment>, Fault> {
    // Hidden echo is the display decision: a duplicate stays hidden only while
    // the user has not restored it and there is no manual override.
    let mut stmt = conn
        .prepare(
            "SELECT id,ordinal,track,start_ms,end_ms,raw,
                    coalesce(manual_text, amount_text, glossary_text, raw) AS display_text,
                    speaker_id,manual_text,speaker_override,needs_review,possible_echo,
                    (duplicate=1 AND restored=0 AND needs_review=0 AND manual_text IS NULL AND speaker_override=0) AS hidden,
                    restored,echo_reviewed,paired_segment_id,shared_edge,
                    echo_excerpt_original_id,echo_excerpt_start,echo_excerpt_end,echo_excerpt_source_ms
             FROM segments WHERE doc_id=?1 ORDER BY ordinal",
        )
        .map_err(db_fault)?;
    let rows = stmt
        .query_map(rusqlite::params![doc_id], |r| {
            let track_s: String = r.get(2)?;
            let seg = domain::Segment {
                id: r.get(0)?,
                ordinal: r.get(1)?,
                track: domain::Track::parse(&track_s).unwrap_or(domain::Track::Microphone),
                start_ms: r.get(3)?,
                end_ms: r.get(4)?,
                raw: r.get(5)?,
                display: r.get(6)?,
                speaker_id: r.get(7)?,
                manual_text: r.get(8)?,
                speaker_override: r.get::<_, i64>(9)? != 0,
                needs_review: r.get::<_, i64>(10)? != 0,
                possible_echo: r.get::<_, i64>(11)? != 0,
                hidden_echo: r.get::<_, i64>(12)? != 0,
                restored: r.get::<_, i64>(13)? != 0,
                reviews: None,
                echo_excerpt: None,
                paired_index: None,
                shared_edge: r.get::<_, Option<i64>>(16)?.map(|v| v != 0),
                echo_reviewed: r.get::<_, Option<i64>>(14)?.map(|v| v != 0),
            };
            Ok((
                seg,
                r.get::<_, Option<String>>(15)?,
                r.get::<_, Option<String>>(17)?,
                r.get::<_, Option<i64>>(18)?,
                r.get::<_, Option<i64>>(19)?,
                r.get::<_, Option<i64>>(20)?,
            ))
        })
        .map_err(db_fault)?;
    let mut pending = Vec::new();
    for row in rows {
        pending.push(row.map_err(db_fault)?);
    }
    let id_to_index: std::collections::HashMap<String, usize> = pending
        .iter()
        .enumerate()
        .map(|(i, (seg, ..))| (seg.id.clone(), i))
        .collect();
    let mut out = Vec::with_capacity(pending.len());
    for (i, (mut seg, paired_id, original_id, start, end, source_ms)) in
        pending.into_iter().enumerate()
    {
        if let Some(pid) = paired_id {
            seg.paired_index = id_to_index.get(&pid).copied().filter(|&other| other != i);
        }
        if let (Some(oid), Some(start), Some(end), Some(source_ms)) =
            (original_id, start, end, source_ms)
        {
            if let Some(&original) = id_to_index.get(&oid) {
                if original != i && start >= 0 && end >= start {
                    seg.echo_excerpt = Some(domain::EchoExcerpt {
                        original,
                        start: start as usize,
                        end: end as usize,
                        source_time_ms: source_ms,
                    });
                }
            }
        }
        out.push(seg);
    }
    let mut review_map: std::collections::HashMap<String, Vec<domain::ReviewRef>> =
        std::collections::HashMap::new();
    {
        let mut stmt = conn
            .prepare(
                "SELECT id,segment_id,kind,original,candidate,payload_json FROM text_reviews WHERE doc_id=?1 AND choice='pending' ORDER BY created_at, id",
            )
            .map_err(db_fault)?;
        let rows = stmt
            .query_map(rusqlite::params![doc_id], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, String>(5)?,
                ))
            })
            .map_err(db_fault)?;
        for row in rows {
            let (id, segment_id, kind, original, candidate, payload_json) = row.map_err(db_fault)?;
            let candidates = serde_json::from_str::<Vec<String>>(&payload_json)
                .ok()
                .unwrap_or_else(|| vec![candidate.clone()]);
            review_map.entry(segment_id).or_default().push(domain::ReviewRef {
                id,
                kind,
                original,
                candidates,
            });
        }
    }
    for seg in out.iter_mut() {
        if let Some(list) = review_map.remove(&seg.id) {
            seg.reviews = Some(list);
        }
    }
    // Mac 74 `validateEchoExcerpts`: an excerpt is derived state and must be
    // dropped if its source row is gone/hidden/protected/reused or its literal
    // range no longer matches the immutable source. Fixed-speaker and
    // automatic-turn checks are added with SpeechReview (S6).
    for i in 0..out.len() {
        let Some(part) = out[i].echo_excerpt.clone() else { continue };
        let valid = out[i].compact_echo().is_some()
            && out.get(part.original).is_some_and(|source| {
                source.track != out[i].track
                    && !source.hidden_echo
                    && source.echo_excerpt.is_none()
                    && !source.protects_review()
                    && source.display == source.raw
                    && source.start_ms == part.source_time_ms
                    && {
                        let units: Vec<u16> = out[i].raw.encode_utf16().collect();
                        units.get(part.start..part.end).is_some_and(|slice| {
                            String::from_utf16(slice)
                                .map(|literal| !literal.is_empty() && source.raw.contains(&literal))
                                .unwrap_or(false)
                        })
                    }
            });
        if !valid {
            out[i].echo_excerpt = None;
        }
    }
    Ok(out)
}

pub fn load_meeting(conn: &Connection, meeting_id: &str) -> Result<Option<domain::Meeting>, Fault> {
    let mut stmt = conn
        .prepare("SELECT id,title,manual_title,source,started_at,duration_ms,status,revision FROM meetings WHERE id=?1")
        .map_err(db_fault)?;
    let mut rows = stmt
        .query_map(rusqlite::params![meeting_id], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i64>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, i64>(5)?,
                r.get::<_, String>(6)?,
                r.get::<_, i64>(7)?,
            ))
        })
        .map_err(db_fault)?;
    let Some(row) = rows.next() else {
        return Ok(None);
    };
    let (id, title, manual_title, source, started_at, duration_ms, status, revision) = row.map_err(db_fault)?;
    let mut tstmt = conn
        .prepare("SELECT track FROM tracks WHERE meeting_id=?1 ORDER BY track")
        .map_err(db_fault)?;
    let mut tracks: Vec<domain::Track> = tstmt
        .query_map(rusqlite::params![meeting_id], |r| r.get::<_, String>(0))
        .map_err(db_fault)?
        .filter_map(|r| r.ok())
        .filter_map(|s| domain::Track::parse(&s))
        .collect();
    if tracks.is_empty() {
        // While recording, the microphone track exists on disk before the
        // track row is finalized.
        tracks.push(domain::Track::Microphone);
    }
    Ok(Some(domain::Meeting {
        id,
        title,
        manual_title: manual_title != 0,
        source,
        started_at,
        duration_ms,
        status,
        tracks,
        revision: revision.max(0) as u64,
    }))
}

pub fn load_entries(conn: &Connection, meeting_id: &str, include_removed: bool) -> Result<Vec<domain::Entry>, Fault> {
    let sql = if include_removed {
        "SELECT id,meeting_id,time_ms,kind,body,attachment_id,revision FROM entries WHERE meeting_id=?1 ORDER BY time_ms,ord,id"
    } else {
        "SELECT id,meeting_id,time_ms,kind,body,attachment_id,revision FROM entries WHERE meeting_id=?1 AND removed_at IS NULL ORDER BY time_ms,ord,id"
    };
    let mut stmt = conn.prepare(sql).map_err(db_fault)?;
    let rows = stmt
        .query_map(rusqlite::params![meeting_id], |r| {
            Ok(domain::Entry {
                id: r.get(0)?,
                meeting_id: r.get(1)?,
                time_ms: r.get(2)?,
                kind: r.get(3)?,
                text: r.get(4)?,
                attachment_id: r.get(5)?,
                revision: r.get::<_, i64>(6)?.max(0) as u64,
            })
        })
        .map_err(db_fault)?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row.map_err(db_fault)?);
    }
    Ok(out)
}

pub fn load_incidents(conn: &Connection, meeting_id: &str) -> Result<Vec<domain::Incident>, Fault> {
    let mut stmt = conn
        .prepare("SELECT id,meeting_id,track,start_ms,end_ms,reason FROM incidents WHERE meeting_id=?1 ORDER BY start_ms,id")
        .map_err(db_fault)?;
    let rows = stmt
        .query_map(rusqlite::params![meeting_id], |r| {
            let track_s: String = r.get(2)?;
            Ok(domain::Incident {
                id: r.get(0)?,
                track: domain::Track::parse(&track_s).unwrap_or(domain::Track::Microphone),
                start_ms: r.get(3)?,
                end_ms: r.get(4)?,
                reason: r.get(5)?,
            })
        })
        .map_err(db_fault)?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row.map_err(db_fault)?);
    }
    Ok(out)
}

pub fn load_job(conn: &Connection, job_id: &str) -> Result<Option<domain::Job>, Fault> {
    let mut stmt = conn
        .prepare("SELECT id,meeting_id,kind,stage,attempt,model,mode,progress,error_json,can_cancel FROM jobs WHERE id=?1")
        .map_err(db_fault)?;
    let mut rows = stmt
        .query_map(rusqlite::params![job_id], map_job_row)
        .map_err(db_fault)?;
    match rows.next() {
        Some(row) => Ok(Some(row.map_err(db_fault)?)),
        None => Ok(None),
    }
}

pub fn jobs_for(conn: &Connection, meeting_id: Option<&str>) -> Result<Vec<domain::Job>, Fault> {
    let sql = if meeting_id.is_some() {
        "SELECT id,meeting_id,kind,stage,attempt,model,mode,progress,error_json,can_cancel FROM jobs WHERE meeting_id=?1 ORDER BY created_at DESC"
    } else {
        "SELECT id,meeting_id,kind,stage,attempt,model,mode,progress,error_json,can_cancel FROM jobs ORDER BY created_at DESC"
    };
    let mut stmt = conn.prepare(sql).map_err(db_fault)?;
    let rows = if let Some(id) = meeting_id {
        stmt.query_map(rusqlite::params![id], map_job_row)
            .map_err(db_fault)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_fault)?
    } else {
        stmt.query_map([], map_job_row)
            .map_err(db_fault)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_fault)?
    };
    Ok(rows)
}

fn map_job_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<domain::Job> {
    let model: String = r.get(5)?;
    let mode: String = r.get(6)?;
    let stage: String = r.get(3)?;
    let error_json: Option<String> = r.get(8)?;
    let can_cancel: i64 = r.get(9)?;
    Ok(domain::Job {
        id: r.get(0)?,
        meeting_id: r.get(1)?,
        kind: r.get(2)?,
        stage: domain::JobStage::parse(&stage).unwrap_or(domain::JobStage::Queued),
        attempt: r.get::<_, i64>(4)?.max(1) as u32,
        model: domain::Model::parse(&model).unwrap_or(domain::Model::SenseVoice),
        mode: domain::Mode::parse(&mode).unwrap_or(domain::Mode::Manual),
        progress: r.get(7)?,
        error: error_json.and_then(|s| serde_json::from_str::<domain::Fault>(&s).ok()),
        can_cancel: can_cancel != 0,
    })
}

pub fn map_job_row_public(r: &rusqlite::Row<'_>) -> rusqlite::Result<domain::Job> {
    map_job_row(r)
}

pub fn primary_display() -> Option<shengji_platform::system::DisplayInfo> {
    shengji_platform::system::displays()
        .into_iter()
        .find(|d| d.primary)
}

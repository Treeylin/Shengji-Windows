use crate::service::Engine;
use rusqlite::{params, OptionalExtension};
use serde_json::{json, Value};
use shengji_domain as domain;
use shengji_domain::types::*;
use shengji_domain::{codes, Fault};
use std::sync::Arc;

fn bad(message: &str) -> Fault {
    Fault::new(codes::INVALID_REQUEST, message)
}

fn as_obj<'a>(payload: &'a Value) -> Result<&'a serde_json::Map<String, Value>, Fault> {
    payload
        .as_object()
        .ok_or_else(|| bad("请求参数必须是对象。"))
}

fn get_str(p: &Value, key: &str) -> Result<String, Fault> {
    as_obj(p)?
        .get(key)
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
        .ok_or_else(|| bad(&format!("缺少参数 {key}。")))
}

fn opt_str(p: &Value, key: &str) -> Result<Option<String>, Fault> {
    match as_obj(p)?.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.clone())),
        _ => Err(bad(&format!("参数 {key} 必须是字符串。"))),
    }
}

fn get_i64(p: &Value, key: &str) -> Result<i64, Fault> {
    as_obj(p)?
        .get(key)
        .and_then(|v| v.as_i64())
        .ok_or_else(|| bad(&format!("参数 {key} 必须是整数。")))
}

fn opt_i64(p: &Value, key: &str) -> Result<Option<i64>, Fault> {
    match as_obj(p)?.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) if v.as_i64().is_some() => Ok(v.as_i64()),
        _ => Err(bad(&format!("参数 {key} 必须是整数。"))),
    }
}

fn get_usize(p: &Value, key: &str) -> Result<usize, Fault> {
    let n = get_i64(p, key)?;
    if n < 0 {
        return Err(bad(&format!("参数 {key} 不能为负数。")));
    }
    Ok(n as usize)
}

fn get_bool(p: &Value, key: &str) -> Result<bool, Fault> {
    as_obj(p)?
        .get(key)
        .and_then(|v| v.as_bool())
        .ok_or_else(|| bad(&format!("参数 {key} 必须是布尔值。")))
}

fn opt_bool(p: &Value, key: &str) -> Result<Option<bool>, Fault> {
    match as_obj(p)?.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v
            .as_bool()
            .map(Some)
            .ok_or_else(|| bad(&format!("参数 {key} 必须是布尔值。"))),
    }
}

fn string_list(p: &Value, key: &str) -> Result<Vec<String>, Fault> {
    as_obj(p)?
        .get(key)
        .and_then(|v| v.as_array())
        .ok_or_else(|| bad(&format!("参数 {key} 必须是数组。")))?;
    let arr = as_obj(p)?.get(key).unwrap().as_array().unwrap();
    arr.iter()
        .map(|v| v.as_str().map(|s| s.to_string()).ok_or_else(|| bad(&format!("参数 {key} 必须只包含字符串。"))))
        .collect()
}

fn parse_model(p: &Value, key: &str) -> Result<Model, Fault> {
    let s = get_str(p, key)?;
    Model::parse(&s).ok_or_else(|| bad(&format!("不支持的模型：{s}")))
}

fn parse_track(p: &Value, key: &str) -> Result<Track, Fault> {
    let s = get_str(p, key)?;
    Track::parse(&s).ok_or_else(|| bad(&format!("不支持的音轨：{s}")))
}

fn parse_mode(p: &Value, key: &str) -> Result<Mode, Fault> {
    let s = get_str(p, key)?;
    Mode::parse(&s).ok_or_else(|| bad(&format!("不支持的处理方式：{s}")))
}

fn parse_hot_action(p: &Value, key: &str) -> Result<HotAction, Fault> {
    let s = get_str(p, key)?;
    HotAction::parse(&s).ok_or_else(|| bad(&format!("不支持的快捷键动作：{s}")))
}

fn parse_route(p: &Value) -> Result<Route, Fault> {
    serde_json::from_value(p.clone()).map_err(|_| bad("页面目标格式不正确。"))
}

fn parse_anchor(p: &Value, key: &str) -> Result<Anchor, Fault> {
    let v = as_obj(p)?
        .get(key)
        .cloned()
        .ok_or_else(|| bad("缺少位置信息。"))?;
    serde_json::from_value(v).map_err(|_| bad("位置信息格式不正确。"))
}

pub fn is_write(command: &str) -> bool {
    !matches!(
        command,
        "app.bootstrap"
            | "app.sync"
            | "meeting.list"
            | "meeting.open"
            | "meeting.searchText"
            | "jobs.get"
            | "transcript.select"
            | "transcript.history"
            | "text.range"
            | "play.status"
            | "record.preflight"
            | "record.status"
            | "record.recover"
            | "minutes.read"
            | "minutes.history"
            | "minutes.audit"
            | "minutes.multiRead"
            | "skill.list"
            | "voice.list"
            | "glossary.list"
            | "assets.scan"
            | "settings.read"
            | "mcp.config"
            | "timeline.list"
    )
}

fn canonical_fingerprint(command: &str, payload: &Value, expected: Option<u64>) -> String {
    let canonical = serde_json::to_string(&json!({
        "command": command,
        "payload": payload,
        "expectedRevision": expected,
    }))
    .unwrap_or_default();
    crate::util::sha256_bytes(canonical.as_bytes())
}

pub fn dispatch(engine: &Arc<Engine>, raw: &Value) -> Value {
    dispatch_for_window(engine, raw, None)
}

/// `caller` is the Tauri window label (or None for tests/tools). The HUD and
/// shutter windows only get the narrow allowlist required by their UI; they
/// must never delete meetings, export the library or read credentials.
pub fn dispatch_for_window(engine: &Arc<Engine>, raw: &Value, caller: Option<&str>) -> Value {
    match dispatch_inner(engine, raw, caller) {
        Ok(value) => value,
        Err(fault) => json!({"ok": false, "error": fault}),
    }
}

fn hud_allows(command: &str) -> bool {
    matches!(
        command,
        "app.bootstrap"
            | "app.sync"
            | "app.activate"
            | "meeting.list"
            | "meeting.open"
            | "jobs.get"
            | "record.status"
            | "record.start"
            | "record.stop"
            | "record.anchor"
            | "record.watch"
            | "record.reconnect"
            | "timeline.list"
            | "timeline.image"
            | "timeline.capture"
            | "timeline.mark"
            | "timeline.note"
            | "timeline.undo"
            | "play.status"
            | "hud.expand"
            | "hud.close"
            | "hud.move"
            | "guide.dismiss"
    )
}

fn envelope<T: serde::Serialize>(result: Result<T, Fault>) -> Value {
    match result {
        Ok(data) => json!({"ok": true, "data": data}),
        Err(error) => json!({"ok": false, "error": error}),
    }
}

fn dispatch_inner(engine: &Arc<Engine>, raw: &Value, caller: Option<&str>) -> Result<Value, Fault> {
    let api_version = raw.get("apiVersion").and_then(|v| v.as_i64()).unwrap_or(0);
    if api_version != 1 {
        return Ok(json!({"ok": false, "error": bad("不支持的接口版本。")}));
    }
    let command = raw
        .get("command")
        .and_then(|v| v.as_str())
        .ok_or_else(|| bad("缺少 command。"))?
        .to_string();
    let request_id = raw
        .get("requestId")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    if request_id.is_empty() || request_id.len() > 200 {
        return Ok(json!({"ok": false, "error": bad("缺少 requestId。")}));
    }
    let expected_rev = raw
        .get("expectedRevision")
        .and_then(|v| v.as_u64());
    let payload = raw.get("payload").cloned().unwrap_or_else(|| json!({}));
    if !payload.is_object() {
        return Ok(json!({"ok": false, "error": bad("payload 必须是对象。")}));
    }
    if let Some(label) = caller {
        if label == "hud" && !hud_allows(&command) {
            return Ok(json!({"ok": false, "error": Fault::new(
                codes::PERMISSION_DENIED,
                "录音悬浮条不能执行这项操作。",
            )}));
        }
        if label == "shutter" {
            return Ok(json!({"ok": false, "error": Fault::new(
                codes::PERMISSION_DENIED,
                "截图柔光窗口不能执行这项操作。",
            )}));
        }
    }
    let write = is_write(&command);
    let fingerprint = canonical_fingerprint(&command, &payload, expected_rev);
    if write {
        // Reject duplicate request ids before doing any work. The pending row
        // also prevents two concurrent deliveries from executing twice.
        let existing: Option<(String, String, Option<String>)> = engine
            .store
            .read(|conn| {
                conn.query_row(
                    "SELECT fingerprint,state,result_json FROM requests WHERE id=?1",
                    params![request_id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .optional()
                .map_err(crate::util::db_fault)
            })
            .map_err(|f| f)?;
        if let Some((saved_fp, state, result)) = existing {
            if saved_fp != fingerprint {
                return Ok(json!({"ok": false, "error": Fault::new(
                    codes::WRONG_SCOPE,
                    "这个请求编号已用于不同的操作，请重新发起。",
                )}));
            }
            if state == "done" {
                if let Some(text) = result {
                    if let Ok(v) = serde_json::from_str::<Value>(&text) {
                        return Ok(v);
                    }
                }
            }
            return Ok(json!({"ok": false, "error": Fault::new(
                codes::BUSY,
                "这个操作正在处理中，请稍候。",
            ).retryable(true)}));
        }
        engine.store.write(|conn| {
            conn.execute(
                "INSERT INTO requests(id,fingerprint,state,created_at,updated_at) VALUES(?1,?2,'pending',?3,?3)",
                params![request_id, fingerprint, domain::now_iso()],
            )
            .map_err(crate::util::db_fault)?;
            Ok(())
        })?;
    }
    let outcome: Result<Value, Fault> = match run_command(engine, &command, &payload, expected_rev, caller) {
        Ok(Some(data)) => Ok(json!({"ok": true, "data": data})),
        Ok(None) => Ok(json!({"ok": true, "data": null})),
        Err(fault) => Ok(json!({"ok": false, "error": fault})),
    };
    let final_value = match outcome {
        Ok(v) => v,
        Err(fault) => json!({"ok": false, "error": fault}),
    };
    if write {
        let text = final_value.to_string();
        let _ = engine.store.write(|conn| {
            conn.execute(
                "UPDATE requests SET state='done', result_json=?1, updated_at=?2 WHERE id=?3",
                params![text, domain::now_iso(), request_id],
            )
            .map_err(crate::util::db_fault)?;
            Ok(())
        });
    }
    Ok(final_value)
}

/// Each command returns `Option<Value>`; `None` means JSON null.
fn run_command(
    engine: &Arc<Engine>,
    command: &str,
    p: &Value,
    expected: Option<u64>,
    caller: Option<&str>,
) -> Result<Option<Value>, Fault> {
    let v = match command {
        "app.bootstrap" | "app.sync" => json!(engine.app_bootstrap_with(
            !matches!(caller, Some("hud") | Some("shutter"))
        )?),
        "app.activate" => {
            let route = parse_route(as_obj(p)?.get("target").ok_or_else(|| bad("缺少页面目标。"))?)?;
            json!(engine.app_activate(route)?)
        }
        "app.exit" => json!(engine.app_exit(&get_str(p, "intent")?)?),
        "guide.dismiss" => {
            if get_bool(p, "shown")? {
                engine.mark_guide_seen()?;
            }
            json!(Ack { accepted: true })
        }
        "clipboard.copyText" => {
            shengji_platform::system::copy_text(&get_str(p, "text")?)?;
            json!(Ack { accepted: true })
        }
        "meeting.list" => json!(engine.meeting_list(
            &opt_str(p, "query")?.unwrap_or_default(),
            get_usize(p, "offset")?,
            get_usize(p, "limit")?
        )?),
        "meeting.open" => {
            let model = match opt_str(p, "model")? {
                Some(m) => Some(Model::parse(&m).ok_or_else(|| bad("不支持的模型。"))?),
                None => None,
            };
            json!(engine.meeting_open(&get_str(p, "meetingId")?, model)?)
        }
        "meeting.import" => {
            let mode = parse_mode(p, "mode")?;
            json!(engine.meeting_import(&get_str(p, "fileGrant")?, mode)?)
        }
        "meeting.rename" => json!(engine.meeting_rename(
            &get_str(p, "meetingId")?,
            &get_str(p, "title")?,
            expected
        )?),
        "meeting.title" => json!(engine.meeting_title(
            &get_str(p, "meetingId")?,
            get_bool(p, "allowOverwrite")?
        )?),
        "meeting.trash" => json!(engine.meeting_trash(
            &get_str(p, "meetingId")?,
            get_bool(p, "confirm")?
        )?),
        "clipboard.copy" => {
            let target = opt_str(p, "targetId")?;
            json!(engine.clipboard_copy(
                &get_str(p, "kind")?,
                &get_str(p, "meetingId")?,
                target.as_deref()
            )?)
        }
        "shell.reveal" => {
            let meeting = opt_str(p, "meetingId")?;
            let entry = opt_str(p, "entryId")?;
            json!(engine.shell_reveal(
                &get_str(p, "kind")?,
                meeting.as_deref(),
                entry.as_deref()
            )?)
        }
        "record.preflight" => json!(engine.record_preflight()?),
        "record.test" => json!(engine.record_test()?),
        "record.start" => {
            let title = opt_str(p, "title")?;
            json!(engine.record_start(title.as_deref())?)
        }
        "record.watch" => json!(engine.record_watch(&get_str(p, "sessionId")?)?),
        "record.reconnect" => json!(engine.record_reconnect(
            &get_str(p, "sessionId")?,
            parse_track(p, "track")?
        )?),
        "record.status" => json!(engine.record_status()?),
        "record.stop" => json!(engine.record_stop(&get_str(p, "sessionId")?)?),
        "record.recover" => json!(engine.record_recover()?),
        "hud.show" => {
            let session_id = get_str(p, "sessionId")?;
            engine.record_watch(&session_id)?;
            engine.run_hook(|h| h.hud_show(true))?;
            json!(Ack { accepted: true })
        }
"hud.move" => {
            let display = get_str(p, "displayId")?;
            let x = as_obj(p)?.get("xDip").and_then(|v| v.as_f64()).unwrap_or(0.0);
            let y = as_obj(p)?.get("yDip").and_then(|v| v.as_f64()).unwrap_or(0.0);
    engine.run_hook(|h| h.hud_move(&display, x, y))?;
    json!(Ack { accepted: true })
}
"hud.close" => {
    engine.run_hook(|h| h.hud_show(false))?;
    json!(Ack { accepted: true })
}
        "hud.expand" => {
            engine.run_hook(|h| h.hud_expand(
                get_bool(p, "expanded")?,
                get_bool(p, "focusNote")?,
            ))?;
            json!(Ack { accepted: true })
        }
        "timeline.capture" => {
            let anchor = parse_anchor(p, "anchor")?;
            json!(engine.timeline_capture(
                &get_str(p, "sessionId")?,
                &anchor,
                &opt_str(p, "displayId")?.unwrap_or_default()
            )?)
        }
        "timeline.note" => {
            let anchor = parse_anchor(p, "anchor")?;
            json!(engine.timeline_note(
                &get_str(p, "meetingId")?,
                &anchor,
                &get_str(p, "text")?
            )?)
        }
        "timeline.mark" => {
            let anchor = parse_anchor(p, "anchor")?;
            json!(engine.timeline_mark(&get_str(p, "sessionId")?, &anchor)?)
        }
        "timeline.edit" => json!(engine.timeline_edit(
            &get_str(p, "meetingId")?,
            &get_str(p, "entryId")?,
            &get_str(p, "text")?,
            expected
        )?),
        "timeline.remove" => json!(engine.timeline_remove(
            &get_str(p, "meetingId")?,
            &get_str(p, "entryId")?,
            expected
        )?),
        "timeline.undo" => json!(engine.timeline_undo(
            &get_str(p, "meetingId")?,
            &get_str(p, "token")?
        )?),
        "timeline.list" => json!(engine.timeline_list(&get_str(p, "meetingId")?)?),
        "timeline.image" => json!(engine.timeline_image(
            &get_str(p, "meetingId")?,
            &get_str(p, "entryId")?,
            &opt_str(p, "size")?.unwrap_or_else(|| "full".into())
        )?),
        "jobs.get" => {
            let meeting = opt_str(p, "meetingId")?;
            json!(engine.jobs_get(meeting.as_deref())?)
        }
        "jobs.enqueue" => json!(engine.jobs_enqueue(
            &get_str(p, "meetingId")?,
            parse_model(p, "model")?,
            parse_mode(p, "mode")?,
            get_bool(p, "refresh")?,
            opt_str(p, "consentId")?.as_deref()
        )?),
        "jobs.retry" => {
            let consent = opt_str(p, "consentId")?;
            json!(engine.jobs_retry(&get_str(p, "jobId")?, consent.as_deref())?)
        }
        "jobs.cancel" => {
            let attempt = get_i64(p, "attempt")? as u32;
            json!(engine.jobs_cancel(&get_str(p, "jobId")?, attempt)?)
        }
        "transcript.select" => {
            let model = parse_model(p, "model")?;
            let version = opt_str(p, "versionId")?;
            json!(engine.transcript_select(
                &get_str(p, "meetingId")?,
                model,
                version.as_deref()
            )?)
        }
        "transcript.restore" => json!(engine.transcript_restore(
            &get_str(p, "meetingId")?,
            &get_str(p, "versionId")?,
            get_bool(p, "confirm")?,
            expected
        )?),
        "transcript.dedupe" => json!(engine.transcript_dedupe(
            &get_str(p, "meetingId")?,
            &get_str(p, "versionId")?
        )?),
        "transcript.echo" => json!(engine.transcript_echo(
            &get_str(p, "meetingId")?,
            &get_str(p, "versionId")?,
            &get_str(p, "segmentId")?,
            get_bool(p, "restore")?,
            expected
        )?),
        "transcript.echoPairs" => json!(engine.transcript_echo_pairs(
            &get_str(p, "meetingId")?,
            &get_str(p, "versionId")?
        )?),
        "transcript.echoResolve" => json!(engine.transcript_echo_resolve(
            &get_str(p, "meetingId")?,
            &get_str(p, "versionId")?,
            get_usize(p, "id")?,
            get_usize(p, "remote")?,
            get_bool(p, "fold")?,
            get_bool(p, "keepMic")?,
            expected
        )?),
        "transcript.history" => {
            let model = parse_model(p, "model")?;
            json!(engine.transcript_history(&get_str(p, "meetingId")?, model)?)
        }
        "text.range" => json!(engine.text_range(
            &get_str(p, "versionId")?,
            get_usize(p, "offset")?,
            get_usize(p, "limit")?
        )?),
        "text.preview" => json!(engine.text_preview(
            &get_str(p, "versionId")?,
            &get_str(p, "search")?,
            &get_str(p, "replacement")?,
            get_bool(p, "caseSensitive")?,
            get_bool(p, "wholeWords")?,
            opt_str(p, "segmentId")?.as_deref()
        )?),
        "text.apply" => json!(engine.text_apply(
            &get_str(p, "versionId")?,
            &get_str(p, "token")?,
            get_bool(p, "confirm")?
        )?),
        "text.undo" => json!(engine.text_undo(
            &get_str(p, "versionId")?,
            &get_str(p, "editId")?
        )?),
        "text.proof" => json!(engine.text_proof(&get_str(p, "versionId")?)?),
        "text.review" => {
            let text = opt_str(p, "text")?;
            json!(engine.text_review(
                &get_str(p, "versionId")?,
                &get_str(p, "segmentId")?,
                &get_str(p, "reviewId")?,
                &get_str(p, "choice")?,
                text.as_deref()
            )?)
        }
        "play.start" => json!(engine.play_start(
            &get_str(p, "meetingId")?,
            parse_track(p, "track")?,
            get_i64(p, "positionMs")?,
            opt_i64(p, "stopMs")?
        )?),
        "play.toggle" => json!(engine.play_toggle(
            &get_str(p, "playerId")?,
            get_bool(p, "playing")?
        )?),
        "play.track" => json!(engine.play_track(
            &get_str(p, "playerId")?,
            parse_track(p, "track")?
        )?),
        "play.seek" => json!(engine.play_seek(
            &get_str(p, "playerId")?,
            get_i64(p, "positionMs")?
        )?),
        "play.tour" => json!(engine.play_tour(
            &get_str(p, "meetingId")?,
            &string_list(p, "entryIds")?,
            &get_str(p, "action")?
        )?),
        "play.status" => json!(engine.play_status()?),
        "speaker.save" => json!(engine.speaker_save(
            &get_str(p, "versionId")?,
            opt_str(p, "speakerId")?.as_deref(),
            &get_str(p, "name")?,
            expected
        )?),
        "speaker.assign" => {
            let speaker = opt_str(p, "speakerId")?;
            json!(engine.speaker_assign(
                &get_str(p, "versionId")?,
                &string_list(p, "segmentIds")?,
                speaker.as_deref()
            )?)
        }
        "speaker.merge" => json!(engine.speaker_merge(
            &get_str(p, "versionId")?,
            &get_str(p, "from")?,
            &get_str(p, "to")?,
            get_bool(p, "confirm")?
        )?),
        "speaker.remove" => json!(engine.speaker_remove(
            &get_str(p, "versionId")?,
            &get_str(p, "speakerId")?
        )?),
        "speaker.reidentify" => json!(engine.speaker_reidentify(
            &get_str(p, "meetingId")?,
            &get_str(p, "versionId")?
        )?),
        "meeting.searchText" => json!(engine.meeting_search_text(
            &get_str(p, "query")?,
            get_usize(p, "offset")?,
            get_usize(p, "limit")?
        )?),
        "minutes.read" => {
            let summary = opt_str(p, "summaryId")?;
            json!(engine.minutes_read(&get_str(p, "meetingId")?, summary.as_deref())?)
        }
        "minutes.adopt" => json!(engine.minutes_adopt(&get_str(p, "summaryId")?)?),
        "minutes.history" => json!(engine.minutes_history(&get_str(p, "meetingId")?)?),
        "minutes.edit" => json!(engine.minutes_edit(
            &get_str(p, "summaryId")?,
            &get_str(p, "manualText")?,
            expected
        )?),
        "minutes.audit" => json!(engine.minutes_audit(&get_str(p, "summaryId")?)?),
        "minutes.owner" => {
            let changes: Vec<Assignment> = serde_json::from_value(
                as_obj(p)?.get("changes").cloned().unwrap_or(json!([])),
            )
            .map_err(|_| bad("负责人修改格式不正确。"))?;
            json!(engine.minutes_owner(&get_str(p, "summaryId")?, &changes, expected)?)
        }
        "minutes.generate" => json!(engine.minutes_generate(
            &get_str(p, "meetingId")?,
            &get_str(p, "versionId")?,
            &get_str(p, "templateId")?,
            opt_str(p, "consentId")?.as_deref()
        )?),
        "minutes.cancel" => json!(engine.minutes_cancel(
            &get_str(p, "jobId")?,
            get_i64(p, "attempt")? as u32
        )?),
        "minutes.multi" => json!(engine.minutes_multi(
            &string_list(p, "meetingIds")?,
            &get_str(p, "question")?,
            opt_str(p, "consentId")?.as_deref()
        )?),
        "minutes.multiRead" => json!(engine.minutes_multi_read(&get_str(p, "jobId")?)?),
        "vision.analyze" => json!(engine.vision_analyze(
            &get_str(p, "meetingId")?,
            &get_str(p, "entryId")?,
            get_bool(p, "sendOriginal")?,
            opt_str(p, "consentId")?.as_deref()
        )?),
        "skill.list" => json!(engine.skill_list()?),
        "skill.save" => json!(engine.skill_save(
            opt_str(p, "templateId")?.as_deref(),
            &get_str(p, "name")?,
            &get_str(p, "body")?,
            expected
        )?),
        "skill.import" => json!(engine.skill_import(&get_str(p, "fileGrant")?)?),
        "skill.activate" => json!(engine.skill_activate(&get_str(p, "templateId")?)?),
        "skill.remove" => json!(engine.skill_remove(
            &get_str(p, "templateId")?,
            get_bool(p, "confirm")?
        )?),
        "archive.folder" => {
            let sync = opt_str(p, "syncMeetingId")?;
            json!(engine.archive_folder(&get_str(p, "folderGrant")?, sync.as_deref())?)
        }
        "archive.sync" => json!(engine.archive_sync(
            &get_str(p, "meetingId")?,
            Some(&get_str(p, "versionId")?)
        )?),
        "settings.update" => json!(engine.settings_update(parse_mode(p, "mode")?)?),
        "settings.hotkey" => json!(engine.settings_hotkey(
            parse_hot_action(p, "action")?,
            &get_str(p, "combo")?
        )?),
        "settings.models" => json!(engine.settings_models(
            parse_model(p, "model")?,
            opt_str(p, "consentId")?.as_deref()
        )?),
        "settings.permissions" => json!(engine.settings_permissions(
            &get_str(p, "capability")?,
            &get_str(p, "action")?
        )?),
        "provider.save" => {
            let config: Provider = serde_json::from_value(
                as_obj(p)?.get("config").cloned().unwrap_or(Value::Null),
            )
            .map_err(|_| bad("模型配置格式不正确。"))?;
            let key_action = get_str(p, "keyAction")?;
            let secret = opt_str(p, "secret")?;
            let consent = opt_str(p, "consentId")?;
            let purpose = opt_str(p, "purpose")?;
            json!(engine.provider_save(
                config,
                &key_action,
                secret.as_deref(),
                consent.as_deref(),
                purpose.as_deref()
            )?)
        }
        "assets.install" => json!(engine.assets_install(
            &get_str(p, "assetId")?,
            &get_str(p, "action")?
        )?),
        "assets.scan" => json!(engine.scan_assets()?),
        "mcp.config" => json!(engine.mcp_config(&get_str(p, "mode")?)?),
        "migration.run" => {
            let options = crate::import::ImportOptions {
                include_glossary: opt_bool(p, "includeGlossary")?.unwrap_or(true),
                include_inbox: opt_bool(p, "includeInbox")?.unwrap_or(false),
                include_voiceprints: opt_bool(p, "includeVoiceprints")?.unwrap_or(false),
                voice_consent: opt_bool(p, "voiceConsent")?.unwrap_or(false),
                voice_model_version: None,
                voice_dimension: None,
            };
            json!(engine.migration_run_with_options(
                &get_str(p, "folderGrant")?,
                get_bool(p, "preview")?,
                opt_str(p, "token")?.as_deref(),
                options
            )?)
        }
        "diagnostics.export" => json!(engine.diagnostics_export(&get_str(p, "folderGrant")?)?),
        "voice.list" => json!(engine.voice_list()?),
        "voice.bind" => json!(engine.voice_bind(
            &get_str(p, "versionId")?,
            &string_list(p, "segmentIds")?,
            &get_str(p, "profileId")?,
            &get_str(p, "consentId")?
        )?),
        "voice.review" => json!(engine.voice_review(
            &get_str(p, "versionId")?,
            &get_str(p, "speakerId")?,
            &get_str(p, "profileId")?,
            get_bool(p, "accept")?
        )?),
        "voice.learn" => json!(engine.voice_learn(
            &get_str(p, "versionId")?,
            &get_str(p, "speakerId")?,
            &get_str(p, "consentId")?
        )?),
        "voice.enroll" => {
            let name = opt_str(p, "name")?;
            let consent = opt_str(p, "consentId")?;
            json!(engine.voice_enroll(
                &get_str(p, "action")?,
                name.as_deref(),
                consent.as_deref()
            )?)
        }
        "voice.forget" => json!(engine.voice_forget(
            &get_str(p, "profileId")?,
            get_bool(p, "confirm")?
        )?),
        "glossary.category" => json!(engine.glossary_category(
            &get_str(p, "action")?,
            &get_str(p, "name")?,
            opt_bool(p, "confirm")?
        )?),
        "glossary.save" => {
            let item: Term = serde_json::from_value(
                as_obj(p)?.get("item").cloned().unwrap_or(Value::Null),
            )
            .map_err(|_| bad("术语格式不正确。"))?;
            json!(engine.glossary_save(
                &get_str(p, "action")?,
                item,
                opt_bool(p, "confirm")?
            )?)
        }
        "glossary.stage" => json!(engine.glossary_stage(&get_str(p, "fileGrant")?)?),
        "glossary.review" => json!(engine.glossary_review(
            &get_str(p, "batchId")?,
            get_bool(p, "apply")?
        )?),
        "glossary.learn" => json!(engine.glossary_learn(
            &get_str(p, "termId")?,
            &get_str(p, "alias")?,
            get_bool(p, "confirmed")?
        )?),
        "glossary.list" => json!(engine.glossary_list()?),
        "dialog.pick" => json!(engine.dialog_pick(&get_str(p, "purpose")?)?),
        "consent.issue" => json!(engine.consent_issue(
            &get_str(p, "purpose")?,
            &get_str(p, "target")?,
            &get_str(p, "scope")?
        )?),
        "record.anchor" => json!(engine.record_anchor(&get_str(p, "sessionId")?)?),
        "settings.read" => json!(engine.settings_read()?),
        other => return Err(Fault::new(codes::UNKNOWN_COMMAND, format!("未知的命令：{other}"))),
    };
    Ok(Some(v))
}

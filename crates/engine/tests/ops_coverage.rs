//! Coverage for the "implemented but not exercised" engine/dispatch items in
//! `progress/features.csv`: playback commands, the post-meeting job state
//! machine, transcript versions, minutes audit / cross-meeting summary, vision
//! analysis, meeting trash / clipboard / shell reveal, and Skill import.
//!
//! Tests use the real engine, real dispatch and real workers. Things that need
//! a physical device or the local vision model are marked `#[ignore]`; run them
//! with:
//!   scripts\cargo.cmd test -p shengji-engine --test ops_coverage -- --ignored --test-threads=1

use rusqlite::params;
use serde_json::{json, Value};
use shengji_domain::Fault;
use shengji_engine::dispatch::dispatch;
use shengji_engine::service::{Engine, EngineConfig};
use shengji_engine::worker;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

// ---------------------------------------------------------------------------
// Shared helpers
// ---------------------------------------------------------------------------

fn workspace() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn resources() -> PathBuf {
    workspace().join("resources")
}

fn fixtures() -> PathBuf {
    workspace().join("fixtures")
}

fn make_engine(name: &str) -> (Arc<Engine>, PathBuf) {
    let lab = workspace().join("_qa_labs").join(name);
    let _ = std::fs::remove_dir_all(&lab);
    std::fs::create_dir_all(&lab).unwrap();
    let engine = Engine::new(EngineConfig {
        data_root: lab.clone(),
        resources_dir: Some(resources()),
        exe_path: std::env::current_exe().unwrap(),
        qa: true,
        main_instance: true,
        enable_scheduler: false,
    })
    .expect("engine");
    (engine, lab)
}

fn call(engine: &Arc<Engine>, command: &str, payload: Value) -> Value {
    dispatch(
        engine,
        &json!({
            "apiVersion": 1,
            "command": command,
            "requestId": uuid::Uuid::new_v4().to_string(),
            "payload": payload,
        }),
    )
}

fn call_rev(engine: &Arc<Engine>, command: &str, payload: Value, expected: u64) -> Value {
    dispatch(
        engine,
        &json!({
            "apiVersion": 1,
            "command": command,
            "requestId": uuid::Uuid::new_v4().to_string(),
            "expectedRevision": expected,
            "payload": payload,
        }),
    )
}

#[test]
#[ignore = "captures the live desktop"]
fn record_preflight_probes_real_screenshot() {
    let (engine, _lab) = make_engine("ops-preflight-real");
    let response = call(&engine, "record.preflight", json!({}));
    let checks = ok(&response);
    let shot = checks
        .as_array()
        .expect("check array")
        .iter()
        .find(|c| c["kind"] == "screenshot")
        .expect("screenshot check");
    assert_eq!(shot["state"], "ready", "{shot}");
    let msg = shot["message"].as_str().unwrap_or("");
    assert!(msg.contains("可以截取当前屏幕") && msg.contains('×'), "{msg}");
    let mic = checks
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["kind"] == "microphone")
        .expect("microphone check");
    assert_eq!(mic["state"], "ready", "microphone should be available in this lab");
}

fn ok(v: &Value) -> &Value {
    if v.get("ok").and_then(|x| x.as_bool()) != Some(true) {
        panic!("dispatch failed: {v}");
    }
    v.get("data").unwrap()
}

fn err_code(v: &Value) -> String {
    v.pointer("/error/code")
        .and_then(|x| x.as_str())
        .unwrap_or_else(|| panic!("expected a fault, got: {v}"))
        .to_string()
}

fn err_message(v: &Value) -> String {
    v.pointer("/error/message")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string()
}

fn run_job_now(engine: &Arc<Engine>, job_id: &str) {
    worker::run_job(engine, job_id).expect("worker");
}

fn job_by_id(engine: &Arc<Engine>, meeting_id: &str, job_id: &str) -> Value {
    let jobs = ok(&call(engine, "jobs.get", json!({"meetingId": meeting_id}))).clone();
    jobs.as_array()
        .unwrap()
        .iter()
        .find(|j| j["id"].as_str() == Some(job_id))
        .unwrap_or_else(|| panic!("job {job_id} not found: {jobs}"))
        .clone()
}

fn import_mac(engine: &Arc<Engine>) -> String {
    let source = fixtures().join("Mac-Example");
    let grant = engine.register_grant(&source, "migration");
    let preview = ok(&call(
        engine,
        "migration.run",
        json!({"folderGrant": grant, "preview": true}),
    ))
    .clone();
    let _ = ok(&call(
        engine,
        "migration.run",
        json!({"folderGrant": grant, "preview": false, "token": preview["token"]}),
    ))
    .clone();
    let list = ok(&call(engine, "meeting.list", json!({"offset": 0, "limit": 25}))).clone();
    list["items"][0]["id"]
        .as_str()
        .unwrap_or_else(|| panic!("no imported meeting: {list}"))
        .to_string()
}

/// Imports a single audio file in manual mode (real decode, no ASR). The
/// resulting meeting has one microphone track and no transcript.
fn import_manual_audio(engine: &Arc<Engine>, path: &Path) -> String {
    let grant = engine.register_grant(path, "audio");
    let job = ok(&call(
        engine,
        "meeting.import",
        json!({"fileGrant": grant, "mode": "manual"}),
    ))
    .clone();
    let meeting_id = job["meetingId"].as_str().unwrap().to_string();
    run_job_now(engine, job["id"].as_str().unwrap());
    let done = job_by_id(engine, &meeting_id, job["id"].as_str().unwrap());
    assert_eq!(done["stage"], "complete", "manual import did not finish: {done}");
    meeting_id
}

fn open_meeting(engine: &Arc<Engine>, meeting_id: &str) -> Value {
    ok(&call(engine, "meeting.open", json!({"meetingId": meeting_id}))).clone()
}

fn active_doc(engine: &Arc<Engine>, meeting_id: &str) -> Value {
    let detail = open_meeting(engine, meeting_id);
    detail["activeDoc"].clone()
}

fn segments(engine: &Arc<Engine>, version_id: &str) -> Vec<Value> {
    let page = ok(&call(
        engine,
        "text.range",
        json!({"versionId": version_id, "offset": 0, "limit": 500}),
    ))
    .clone();
    page["items"].as_array().cloned().unwrap_or_default()
}

fn active_docs(engine: &Arc<Engine>, meeting_id: &str) -> Vec<(String, String)> {
    engine
        .store
        .read(|conn| {
            let mut stmt = conn
                .prepare("SELECT id,model FROM docs WHERE meeting_id=?1 AND active=1 ORDER BY model")
                .map_err(|e| Fault::new("DB", e.to_string()))?;
            let rows = stmt
                .query_map(params![meeting_id], |r| Ok((r.get(0)?, r.get(1)?)))
                .map_err(|e| Fault::new("DB", e.to_string()))?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row.map_err(|e| Fault::new("DB", e.to_string()))?);
            }
            Ok(out)
        })
        .unwrap()
}

fn clone_doc(
    engine: &Arc<Engine>,
    meeting_id: &str,
    source_doc_id: &str,
    model: &str,
    revision: i64,
    active: bool,
) -> String {
    let new_id = uuid::Uuid::new_v4().to_string();
    let now = shengji_domain::now_iso();
    engine
        .store
        .tx(|tx| {
            if active {
                tx.execute(
                    "UPDATE docs SET active=0 WHERE meeting_id=?1 AND model=?2 AND active=1",
                    params![meeting_id, model],
                )
                .map_err(|e| Fault::new("DB", e.to_string()))?;
            }
            tx.execute(
                "INSERT INTO docs(id,meeting_id,model,revision,created_at,parent_id,active,input_hash)
                 SELECT ?1,?7,?2,?3,?4,NULL,?5,input_hash FROM docs WHERE id=?6",
                params![new_id, model, revision, now, active as i64, source_doc_id, meeting_id],
            )
            .map_err(|e| Fault::new("DB", e.to_string()))?;
            tx.execute(
                "INSERT INTO speakers(doc_id,id,name,confirmed,match_state,profile_id)
                 SELECT ?1,id,name,confirmed,match_state,profile_id FROM speakers WHERE doc_id=?2",
                params![new_id, source_doc_id],
            )
            .map_err(|e| Fault::new("DB", e.to_string()))?;
            tx.execute(
                "INSERT INTO segments(doc_id,id,ordinal,track,start_ms,end_ms,raw,speaker_id,glossary_text,amount_text,manual_text,speaker_override,needs_review,possible_echo,duplicate,restored,details_json)
                 SELECT ?1,id,ordinal,track,start_ms,end_ms,raw,speaker_id,glossary_text,amount_text,manual_text,speaker_override,needs_review,possible_echo,duplicate,restored,details_json FROM segments WHERE doc_id=?2",
                params![new_id, source_doc_id],
            )
            .map_err(|e| Fault::new("DB", e.to_string()))?;
            Ok(())
        })
        .expect("clone doc");
    new_id
}

fn install_local_models(engine: &Arc<Engine>) {
    let cache = PathBuf::from(
        std::env::var("SHENGJI_MODEL_CACHE").unwrap_or_else(|_| r"D:\tools\_dl\models".into()),
    );
    let models = engine.models_root();
    for (id, file) in [
        ("text", "Qwen3VL-2B-Instruct-Q4_K_M.gguf"),
        ("vision", "mmproj-Qwen3VL-2B-Instruct-Q8_0.gguf"),
    ] {
        let def = shengji_engine::resources::asset_def(id).unwrap();
        let dir = shengji_engine::resources::asset_dir(&models, def);
        std::fs::create_dir_all(&dir).unwrap();
        let target = dir.join(file);
        if !target.exists() {
            let source = cache.join(file);
            if std::fs::hard_link(&source, &target).is_err() {
                std::fs::copy(&source, &target).unwrap();
            }
        }
        assert!(target.exists(), "missing model {}", target.display());
    }
}

// ---------------------------------------------------------------------------
// Local OpenAI-compatible mock (loopback only, debug builds)
// ---------------------------------------------------------------------------

struct MockServer {
    port: u16,
    captured: Arc<Mutex<Vec<String>>>,
    count: Arc<AtomicUsize>,
}

impl MockServer {
    fn start(script: Vec<(u16, String)>) -> Self {
        assert!(!script.is_empty());
        let listener = TcpListener::bind(("127.0.0.1", 0)).expect("bind mock");
        let port = listener.local_addr().unwrap().port();
        let captured = Arc::new(Mutex::new(Vec::new()));
        let count = Arc::new(AtomicUsize::new(0));
        let cap = captured.clone();
        let cnt = count.clone();
        std::thread::Builder::new()
            .name(format!("ops-mock-{port}"))
            .spawn(move || {
                for stream in listener.incoming() {
                    let Ok(mut stream) = stream else { continue };
                    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
                    let mut raw = Vec::new();
                    let mut buf = [0u8; 8192];
                    let body_start = loop {
                        match stream.read(&mut buf) {
                            Ok(0) => break None,
                            Ok(n) => {
                                raw.extend_from_slice(&buf[..n]);
                                if let Some(pos) =
                                    raw.windows(4).position(|w| w == b"\r\n\r\n")
                                {
                                    break Some(pos + 4);
                                }
                            }
                            Err(_) => break None,
                        }
                    };
                    let Some(body_start) = body_start else { continue };
                    let header = String::from_utf8_lossy(&raw[..body_start]).to_string();
                    let content_length = header
                        .lines()
                        .find_map(|l| {
                            l.to_ascii_lowercase()
                                .strip_prefix("content-length:")
                                .and_then(|v| v.trim().parse::<usize>().ok())
                        })
                        .unwrap_or(0);
                    while raw.len() < body_start + content_length {
                        match stream.read(&mut buf) {
                            Ok(0) => break,
                            Ok(n) => raw.extend_from_slice(&buf[..n]),
                            Err(_) => break,
                        }
                    }
                    let body = String::from_utf8_lossy(&raw[body_start..]).to_string();
                    // Audit windows are answered with a valid all-"无" reply
                    // without consuming the scripted extraction response or
                    // advancing requests() (legacy request counts).
                    let (status, content): (u16, String) =
                        if body.contains("仅挑选明确有依据的少量关键句") {
                            (
                                200,
                                "行动项|无\n决议|无\n待确认|无".to_string(),
                            )
                        } else {
                            let index = cnt.fetch_add(1, Ordering::SeqCst);
                            cap.lock().unwrap().push(body);
                            script[index.min(script.len() - 1)].clone()
                        };
                    let payload = if status == 200 {
                        json!({
                            "id": "chatcmpl-mock",
                            "object": "chat.completion",
                            "choices": [{
                                "index": 0,
                                "message": {"role": "assistant", "content": content},
                                "finish_reason": "stop"
                            }],
                            "usage": {"prompt_tokens": 10, "completion_tokens": 20, "total_tokens": 30}
                        })
                    } else {
                        json!({"error": {"message": content}})
                    }
                    .to_string();
                    let reason = if status == 200 { "OK" } else { "Internal Server Error" };
                    let reply = format!(
                        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        payload.len(),
                        payload
                    );
                    let _ = stream.write_all(reply.as_bytes());
                    let _ = stream.flush();
                }
            })
            .expect("spawn mock");
        Self {
            port,
            captured,
            count,
        }
    }

    fn base_url(&self) -> String {
        format!("http://127.0.0.1:{}/v1", self.port)
    }

    fn requests(&self) -> usize {
        self.count.load(Ordering::SeqCst)
    }

    fn bodies(&self) -> Vec<Value> {
        self.captured
            .lock()
            .unwrap()
            .iter()
            .map(|raw| serde_json::from_str::<Value>(raw).unwrap_or(Value::Null))
            .collect()
    }
}

fn configure_remote_summary(
    engine: &Arc<Engine>,
    server: &MockServer,
    model: &str,
    sends_images: bool,
) -> Value {
    let saved = ok(&call(
        engine,
        "provider.save",
        json!({
            "config": {
                "preset": "other",
                "baseUrl": server.base_url(),
                "model": model,
                "sendsImages": sends_images,
            },
            "keyAction": "replace",
            "secret": "sk-test-mock-key",
        }),
    ))
    .clone();
    assert_eq!(saved["summary"]["preset"], "other", "provider not saved: {saved}");
    saved
}

fn active_template_id(engine: &Arc<Engine>) -> String {
    let skills = ok(&call(engine, "skill.list", json!({}))).clone();
    let arr = skills.as_array().unwrap();
    arr.iter()
        .find(|s| s["active"] == true)
        .or_else(|| arr.first())
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string()
}

fn generate_minutes(
    engine: &Arc<Engine>,
    meeting_id: &str,
    version_id: &str,
) -> (String, Value) {
    let template_id = active_template_id(engine);
    let job = ok(&call(
        engine,
        "minutes.generate",
        json!({"meetingId": meeting_id, "versionId": version_id, "templateId": template_id}),
    ))
    .clone();
    let job_id = job["id"].as_str().unwrap().to_string();
    run_job_now(engine, &job_id);
    let done = job_by_id(engine, meeting_id, &job_id);
    assert_eq!(done["stage"], "complete", "minutes job did not complete: {done}");
    let read = ok(&call(engine, "minutes.read", json!({"meetingId": meeting_id}))).clone();
    (job_id, read)
}

// ---------------------------------------------------------------------------
// Fast tests (no real audio device, model, or system clipboard/recycle bin)
// ---------------------------------------------------------------------------

/// JOB-07: switching the viewed model only reads existing drafts; a model
/// without a draft reports "none" (never fabricates), and the global default
/// and active pointers do not move.
#[test]
fn transcript_select_never_fabricates_and_keeps_global_default() {
    let (engine, _lab) = make_engine("ops-transcript-select");
    let meeting_id = import_mac(&engine);
    let doc = active_doc(&engine, &meeting_id);
    let doc_id = doc["id"].as_str().unwrap().to_string();
    assert_eq!(doc["model"], "senseVoice", "fixture active doc: {doc}");

    let prefs_before = ok(&call(&engine, "settings.read", json!({}))).clone();
    assert_eq!(prefs_before["model"], "senseVoice");

    // No FireRed draft: select returns null and creates nothing.
    let none = ok(&call(
        &engine,
        "transcript.select",
        json!({"meetingId": meeting_id, "model": "fireRed"}),
    ))
    .clone();
    assert!(none.is_null(), "fireRed has no draft yet: {none}");
    assert!(
        segments(&engine, &doc_id).len() == 8,
        "select must not alter the existing draft"
    );

    let selected = ok(&call(
        &engine,
        "transcript.select",
        json!({"meetingId": meeting_id, "model": "senseVoice"}),
    ))
    .clone();
    assert_eq!(selected["id"], doc_id);
    let by_version = ok(&call(
        &engine,
        "transcript.select",
        json!({"meetingId": meeting_id, "model": "senseVoice", "versionId": doc_id}),
    ))
    .clone();
    assert_eq!(by_version["id"], doc_id);

    // Explicit unknown version is an error, not a fabricated empty draft.
    let missing = call(
        &engine,
        "transcript.select",
        json!({"meetingId": meeting_id, "model": "senseVoice", "versionId": uuid::Uuid::new_v4().to_string()}),
    );
    assert_eq!(err_code(&missing), "NOT_FOUND", "missing version: {missing}");

    // Version of another meeting is rejected by scope.
    let other_meeting = import_manual_audio(&engine, &fixtures().join("review.wav"));
    let wrong = call(
        &engine,
        "transcript.select",
        json!({"meetingId": other_meeting, "model": "senseVoice", "versionId": doc_id}),
    );
    assert_eq!(err_code(&wrong), "WRONG_SCOPE", "cross meeting version: {wrong}");

    // A second model's draft (constructed by cloning the imported draft)
    // is returned when selected; pointers and the global default stay put.
    let fire_id = clone_doc(&engine, &meeting_id, &doc_id, "fireRed", 1, true);
    let active_before = active_docs(&engine, &meeting_id);
    let fire = ok(&call(
        &engine,
        "transcript.select",
        json!({"meetingId": meeting_id, "model": "fireRed"}),
    ))
    .clone();
    assert_eq!(fire["id"], fire_id);
    assert_eq!(fire["model"], "fireRed");
    let sense_again = ok(&call(
        &engine,
        "transcript.select",
        json!({"meetingId": meeting_id, "model": "senseVoice"}),
    ))
    .clone();
    assert_eq!(sense_again["id"], doc_id);
    assert_eq!(
        active_docs(&engine, &meeting_id),
        active_before,
        "transcript.select must not move active pointers"
    );
    let prefs_after = ok(&call(&engine, "settings.read", json!({}))).clone();
    assert_eq!(
        prefs_after["model"], prefs_before["model"],
        "transcript.select must not change the global default model"
    );
    let hist_fire = ok(&call(
        &engine,
        "transcript.history",
        json!({"meetingId": meeting_id, "model": "fireRed"}),
    ))
    .clone();
    assert_eq!(hist_fire.as_array().unwrap().len(), 1);
    eprintln!(
        "JOB-07 evidence: senseVoice doc {doc_id}; fireRed doc {fire_id}; prefs model unchanged={}",
        prefs_after["model"]
    );
}

/// PLAY-06: post-meeting note saves at the (clamped) anchor time and never
/// leaks into another meeting when the anchor belongs elsewhere.
#[test]
fn timeline_note_after_meeting_saves_and_guards_scope() {
    let (engine, _lab) = make_engine("ops-timeline-note");
    let meeting_id = import_mac(&engine);
    let detail = open_meeting(&engine, &meeting_id);
    assert_eq!(detail["meeting"]["durationMs"], 28_000);
    let before = detail["timeline"].as_array().unwrap().len();

    let anchor = json!({"meetingId": meeting_id, "positionMs": 12_500});
    let saved = ok(&call(
        &engine,
        "timeline.note",
        json!({"meetingId": meeting_id, "anchor": anchor, "text": "会后补记：确认周五寄出。"}),
    ))
    .clone();
    assert_eq!(saved["kind"], "note");
    assert_eq!(saved["timeMs"], 12_500);
    assert_eq!(saved["text"], "会后补记：确认周五寄出。");
    let entry_id = saved["id"].as_str().unwrap().to_string();
    let entry_json = engine
        .store
        .entry_dir(&meeting_id, &entry_id)
        .join("entry.json");
    assert!(entry_json.exists(), "entry.json missing for note at {}", entry_json.display());

    // Position beyond the recording is clamped to its duration; negative
    // positions clamp to zero instead of creating an out-of-range note.
    let late = ok(&call(
        &engine,
        "timeline.note",
        json!({"meetingId": meeting_id, "anchor": {"meetingId": meeting_id, "positionMs": 999_999}, "text": "结束位置补记"}),
    ))
    .clone();
    assert_eq!(late["timeMs"], 28_000, "late note: {late}");
    let early = ok(&call(
        &engine,
        "timeline.note",
        json!({"meetingId": meeting_id, "anchor": {"meetingId": meeting_id, "positionMs": -50}, "text": "开头补记"}),
    ))
    .clone();
    assert_eq!(early["timeMs"], 0, "early note: {early}");

    // Wrong scope: anchor belongs to another meeting or to a session that no
    // longer exists; nothing may be saved.
    let list_before = ok(&call(&engine, "timeline.list", json!({"meetingId": meeting_id}))).clone();
    let count_before = list_before.as_array().unwrap().len();
    let wrong_anchor = call(
        &engine,
        "timeline.note",
        json!({"meetingId": meeting_id, "anchor": {"meetingId": "another-meeting", "positionMs": 1000}, "text": "错误会议草稿"}),
    );
    assert_eq!(err_code(&wrong_anchor), "WRONG_SCOPE", "wrong meeting anchor: {wrong_anchor}");
    let ended_session = call(
        &engine,
        "timeline.note",
        json!({"meetingId": meeting_id, "anchor": {"meetingId": meeting_id, "sessionId": "old-session", "positionMs": 1000}, "text": "已结束录音的草稿"}),
    );
    assert_eq!(err_code(&ended_session), "WRONG_SCOPE", "ended session anchor: {ended_session}");
    let blank = call(
        &engine,
        "timeline.note",
        json!({"meetingId": meeting_id, "anchor": anchor, "text": "   "}),
    );
    assert_eq!(err_code(&blank), "INVALID_REQUEST", "blank note: {blank}");
    let list_after = ok(&call(&engine, "timeline.list", json!({"meetingId": meeting_id}))).clone();
    assert_eq!(list_after.as_array().unwrap().len(), count_before);
    assert!(!list_after
        .as_array()
        .unwrap()
        .iter()
        .any(|e| e["text"].as_str().unwrap_or("").contains("错误会议草稿")));

    let timeline = ok(&call(&engine, "timeline.list", json!({"meetingId": meeting_id}))).clone();
    assert_eq!(timeline.as_array().unwrap().len(), before + 3);
    assert!(timeline
        .as_array()
        .unwrap()
        .iter()
        .any(|e| e["id"] == saved["id"]));
    eprintln!("PLAY-06 evidence: note {entry_id} saved at 12500ms; clamped 999999->28000, -50->0");
}

/// SKILL-03: import parses the `name:` line or falls back to the file name,
/// returns a preview draft only, never overwrites an existing Skill and never
/// executes embedded commands.
#[test]
fn skill_import_parses_preview_and_never_overwrites() {
    let (engine, lab) = make_engine("ops-skill-import");
    let skills_before = ok(&call(&engine, "skill.list", json!({}))).clone();
    let count_before = skills_before.as_array().unwrap().len();

    // `name:` first line; body excludes that line.
    let named = lab.join("周会.md");
    std::fs::write(&named, "name: 周会模板\n## 摘要\n- 要点\n").unwrap();
    let grant = engine.register_grant(&named, "skill");
    let draft = ok(&call(&engine, "skill.import", json!({"fileGrant": grant}))).clone();
    assert_eq!(draft["name"], "周会模板", "draft: {draft}");
    assert_eq!(draft["body"], "## 摘要\n- 要点", "draft: {draft}");
    let after_preview = ok(&call(&engine, "skill.list", json!({}))).clone();
    assert_eq!(
        after_preview.as_array().unwrap().len(),
        count_before,
        "import is a preview only; nothing is saved"
    );

    // No `name:` line: the file stem is the name and the heading stays in body.
    let by_file = lab.join("客户访谈.md");
    std::fs::write(&by_file, "# 标题\n正文\n").unwrap();
    let grant2 = engine.register_grant(&by_file, "skill");
    let draft2 = ok(&call(&engine, "skill.import", json!({"fileGrant": grant2}))).clone();
    assert_eq!(draft2["name"], "客户访谈", "draft: {draft2}");
    assert_eq!(draft2["body"], "# 标题\n正文", "draft: {draft2}");

    // BOM and CRLF are tolerated; full-width colon works too.
    let bom = lab.join("bom.md");
    std::fs::write(&bom, "\u{feff}name：带BOM模板\r\n## 内容\r\n- 一\r\n").unwrap();
    let grant3 = engine.register_grant(&bom, "skill");
    let draft3 = ok(&call(&engine, "skill.import", json!({"fileGrant": grant3}))).clone();
    assert_eq!(draft3["name"], "带BOM模板", "draft: {draft3}");
    assert_eq!(draft3["body"], "## 内容\n- 一", "draft: {draft3}");

    // Embedded commands are inert text; nothing is executed or written.
    let marker = lab.join("must-not-exist.txt");
    let dangerous = lab.join("danger.md");
    std::fs::write(
        &dangerous,
        format!(
            "name: 不执行内嵌命令\n```powershell\nSet-Content -Path '{}' -Value pwned\n```\n- !del /q *\n",
            marker.display()
        ),
    )
    .unwrap();
    let grant4 = engine.register_grant(&dangerous, "skill");
    let draft4 = ok(&call(&engine, "skill.import", json!({"fileGrant": grant4}))).clone();
    assert!(
        draft4["body"].as_str().unwrap_or("").contains("Set-Content"),
        "embedded command must stay as text: {draft4}"
    );
    assert!(!marker.exists(), "skill.import executed an embedded command");

    // Existing same-name Skill is untouched by the import preview; the UI
    // asks for a unique name before saving, and that save adds a second Skill.
    let existing = ok(&call(
        &engine,
        "skill.save",
        json!({"name": "周会模板", "body": "已有模板正文"}),
    ))
    .clone();
    let existing_id = existing["id"].as_str().unwrap().to_string();
    let grant5 = engine.register_grant(&named, "skill");
    let duplicate_draft = ok(&call(&engine, "skill.import", json!({"fileGrant": grant5}))).clone();
    assert_eq!(duplicate_draft["name"], "周会模板");
    let listed = ok(&call(&engine, "skill.list", json!({}))).clone();
    let existing_row = listed
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["id"] == existing_id)
        .unwrap()
        .clone();
    assert_eq!(existing_row["body"], "已有模板正文", "existing Skill was overwritten");
    assert_eq!(
        listed.as_array().unwrap().len(),
        count_before + 1,
        "import must not add rows before saving"
    );
    let saved_new = ok(&call(
        &engine,
        "skill.save",
        json!({"name": "周会模板 (2)", "body": duplicate_draft["body"]}),
    ))
    .clone();
    assert_eq!(saved_new["name"], "周会模板 (2)");
    let listed2 = ok(&call(&engine, "skill.list", json!({}))).clone();
    assert_eq!(listed2.as_array().unwrap().len(), count_before + 2);
    let existing_after = listed2
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["id"] == existing_id)
        .unwrap();
    assert_eq!(existing_after["body"], "已有模板正文");

    // Errors: wrong grant purpose, empty, non-UTF-8, too large, name only.
    let audio_grant = engine.register_grant(&named, "audio");
    let wrong_purpose = call(&engine, "skill.import", json!({"fileGrant": audio_grant}));
    assert_eq!(err_code(&wrong_purpose), "WRONG_SCOPE", "{wrong_purpose}");
    let expired = call(&engine, "skill.import", json!({"fileGrant": uuid::Uuid::new_v4().to_string()}));
    assert_eq!(err_code(&expired), "WRONG_SCOPE", "{expired}");

    let empty = lab.join("empty.md");
    std::fs::write(&empty, "   \n").unwrap();
    let g = engine.register_grant(&empty, "skill");
    let r = call(&engine, "skill.import", json!({"fileGrant": g}));
    assert_eq!(err_code(&r), "INVALID_REQUEST", "empty: {r}");
    assert!(err_message(&r).contains("非空 UTF-8"), "empty message: {r}");

    let binary = lab.join("binary.md");
    std::fs::write(&binary, [0xffu8, 0xfe, 0x00, 0x80]).unwrap();
    let g = engine.register_grant(&binary, "skill");
    let r = call(&engine, "skill.import", json!({"fileGrant": g}));
    assert_eq!(err_code(&r), "INVALID_REQUEST", "binary: {r}");

    let huge = lab.join("huge.md");
    std::fs::write(&huge, format!("name: 超大\n{}", "x".repeat(18_001))).unwrap();
    let g = engine.register_grant(&huge, "skill");
    let r = call(&engine, "skill.import", json!({"fileGrant": g}));
    assert_eq!(err_code(&r), "INVALID_REQUEST", "huge: {r}");
    assert!(err_message(&r).contains("18 KB"), "huge message: {r}");

    let name_only = lab.join("name-only.md");
    std::fs::write(&name_only, "name: 只有名字\n").unwrap();
    let g = engine.register_grant(&name_only, "skill");
    let r = call(&engine, "skill.import", json!({"fileGrant": g}));
    assert_eq!(err_code(&r), "INVALID_REQUEST", "name only: {r}");
    eprintln!(
        "SKILL-03 evidence: parsed name:, filename fallback, BOM/CRLF, embedded command inert, preview-only, same-name preserved"
    );
}

/// LIB-12: missing paths fail before any Explorer window is opened; existing
/// paths are intentionally not exercised here to avoid launching Explorer.
#[test]
fn shell_reveal_missing_paths_do_not_open_explorer() {
    let (engine, _lab) = make_engine("ops-shell-reveal");
    let meeting_id = import_mac(&engine);

    let unknown_kind = call(&engine, "shell.reveal", json!({"kind": "nope", "meetingId": meeting_id}));
    assert_eq!(err_code(&unknown_kind), "INVALID_REQUEST", "{unknown_kind}");

    let missing_meeting = call(
        &engine,
        "shell.reveal",
        json!({"kind": "meeting", "meetingId": uuid::Uuid::new_v4().to_string()}),
    );
    assert_eq!(err_code(&missing_meeting), "NOT_FOUND", "{missing_meeting}");

    let no_meeting = call(&engine, "shell.reveal", json!({"kind": "meeting"}));
    assert_eq!(err_code(&no_meeting), "INVALID_REQUEST", "{no_meeting}");

    let missing_entry = call(
        &engine,
        "shell.reveal",
        json!({"kind": "entry", "meetingId": meeting_id, "entryId": uuid::Uuid::new_v4().to_string()}),
    );
    assert_eq!(err_code(&missing_entry), "NOT_FOUND", "{missing_entry}");

    let missing_image = call(
        &engine,
        "shell.reveal",
        json!({"kind": "image", "meetingId": meeting_id, "entryId": uuid::Uuid::new_v4().to_string()}),
    );
    assert_eq!(err_code(&missing_image), "NOT_FOUND", "{missing_image}");

    // No archive configured yet: fails before opening anything.
    let no_archive = call(&engine, "shell.reveal", json!({"kind": "archive", "meetingId": meeting_id}));
    assert_eq!(err_code(&no_archive), "NOT_FOUND", "{no_archive}");
    assert!(err_message(&no_archive).contains("归档"), "archive message: {no_archive}");
    eprintln!("LIB-12 evidence: invalid/unknown/missing entry and archive paths fail closed; existing paths not opened by test");
}

/// LIB-13 (guards): consent required; a live background job blocks deletion;
/// the meeting stays readable and listed after rejected deletes.
#[test]
fn meeting_trash_requires_consent_and_rejects_busy_meeting() {
    let (engine, _lab) = make_engine("ops-trash-guards");
    let meeting_id = import_mac(&engine);

    let no_confirm = call(
        &engine,
        "meeting.trash",
        json!({"meetingId": meeting_id, "confirm": false}),
    );
    assert_eq!(err_code(&no_confirm), "NO_CONSENT", "{no_confirm}");
    assert!(open_meeting(&engine, &meeting_id)["meeting"]["status"] == "complete");

    // A queued title job counts as a live background job.
    let title_job = ok(&call(
        &engine,
        "meeting.title",
        json!({"meetingId": meeting_id, "allowOverwrite": true}),
    ))
    .clone();
    let job_id = title_job["id"].as_str().unwrap().to_string();
    assert_eq!(title_job["stage"], "queued", "title job: {title_job}");
    let busy = call(
        &engine,
        "meeting.trash",
        json!({"meetingId": meeting_id, "confirm": true}),
    );
    assert_eq!(err_code(&busy), "BUSY", "trash with live job: {busy}");
    assert!(
        err_message(&busy).contains("后台任务"),
        "busy message should mention background jobs: {busy}"
    );
    assert!(open_meeting(&engine, &meeting_id)["meeting"]["id"] == meeting_id);

    // Clean up the queued job: cancel, then let the worker transition it.
    let cancelled = ok(&call(
        &engine,
        "jobs.cancel",
        json!({"jobId": job_id, "attempt": 1}),
    ))
    .clone();
    assert_eq!(cancelled["stage"], "cancelling", "cancel queued: {cancelled}");
    run_job_now(&engine, &job_id);
    let done = job_by_id(&engine, &meeting_id, &job_id);
    assert_eq!(done["stage"], "cancelled", "cancelled job: {done}");
    let list = ok(&call(&engine, "meeting.list", json!({"offset": 0, "limit": 10}))).clone();
    assert_eq!(list["items"].as_array().unwrap().len(), 1);
    eprintln!("LIB-13 guards evidence: no-consent NO_CONSENT; live job BUSY; meeting retained");
}

/// LIB-11 (validation): unknown kind and missing content fail before the
/// clipboard is touched. Real clipboard writes are covered by the ignored test.
#[test]
fn clipboard_copy_validation_without_touching_clipboard() {
    let (engine, _lab) = make_engine("ops-clipboard-guards");
    let meeting_id = import_mac(&engine);
    let doc = active_doc(&engine, &meeting_id);
    let doc_id = doc["id"].as_str().unwrap().to_string();

    let unknown = call(
        &engine,
        "clipboard.copy",
        json!({"kind": "nope", "meetingId": meeting_id}),
    );
    assert_eq!(err_code(&unknown), "INVALID_REQUEST", "{unknown}");

    let missing_note = call(
        &engine,
        "clipboard.copy",
        json!({"kind": "note", "meetingId": meeting_id}),
    );
    assert_eq!(err_code(&missing_note), "INVALID_REQUEST", "{missing_note}");
    let unknown_note = call(
        &engine,
        "clipboard.copy",
        json!({"kind": "note", "meetingId": meeting_id, "targetId": uuid::Uuid::new_v4().to_string()}),
    );
    assert_eq!(err_code(&unknown_note), "NOT_FOUND", "{unknown_note}");

    // Unknown single-sentence target does not fall back to the whole transcript.
    let missing_sentence = call(
        &engine,
        "clipboard.copy",
        json!({"kind": "corrected", "meetingId": meeting_id, "targetId": uuid::Uuid::new_v4().to_string()}),
    );
    assert_eq!(err_code(&missing_sentence), "NOT_FOUND", "{missing_sentence}");

    // A meeting with no transcript: draft kinds are unavailable (no clipboard write).
    let no_doc_meeting = import_manual_audio(&engine, &fixtures().join("review.wav"));
    for kind in ["raw", "corrected", "minutes"] {
        let res = call(
            &engine,
            "clipboard.copy",
            json!({"kind": kind, "meetingId": no_doc_meeting}),
        );
        assert_eq!(err_code(&res), "NOT_FOUND", "{kind} without draft: {res}");
    }
    // Trashed/unknown meetings are rejected too.
    let unknown_meeting = call(
        &engine,
        "clipboard.copy",
        json!({"kind": "raw", "meetingId": uuid::Uuid::new_v4().to_string()}),
    );
    assert_eq!(err_code(&unknown_meeting), "NOT_FOUND", "{unknown_meeting}");
    let _ = doc_id;
    eprintln!("LIB-11 validation evidence: invalid/missing kinds and no-draft meetings fail before clipboard write");
}

// ---------------------------------------------------------------------------
// Minutes / job-state helpers
// ---------------------------------------------------------------------------

/// Extraction returned by the local OpenAI-compatible mock. It deliberately
/// contains one task whose only reference is unknown (`T99`) so the worker's
/// evidence validation and the audit owner/due findings can be observed.
fn extraction_with_edge_cases() -> String {
    json!({
        "tasks": [
            {"action": "安排样机寄送", "executor": "许宁", "dueText": "周五", "refs": ["T5"]},
            {"action": "补充寄送地址", "executor": "待确认", "refs": ["T6"]},
            {"action": "整理会议材料", "executor": "林晨", "refs": ["T99"]}
        ],
        "decisions": [
            {"text": "外壳定为暖白色", "refs": ["T7"]},
            {"text": "夜间亮度降低一半", "refs": ["T8"]}
        ],
        "pending": [{"text": "确认寄送地址", "refs": ["T6"]}],
        "points": [
            {"text": "讨论了三款配色", "refs": ["T1"]},
            {"text": "截图展示了三款配色", "refs": ["I1"]},
            {"text": "手记记录亮度降低 50%", "refs": ["N2"]},
            {"text": "重点标记寄送安排", "refs": ["H3"]}
        ],
        "summary": "会议讨论了随行音箱配色与夜间模式。"
    })
    .to_string()
}

fn citation<'a>(minutes: &'a Value, kind: &str, ordinal: i64) -> &'a Value {
    minutes["references"]
        .as_array()
        .unwrap_or_else(|| panic!("no references: {minutes}"))
        .iter()
        .find(|r| r["kind"] == kind && r["ordinal"] == ordinal)
        .unwrap_or_else(|| panic!("no citation {kind}{ordinal}: {}", minutes["references"]))
}

fn task_by_text<'a>(minutes: &'a Value, text: &str) -> &'a Value {
    minutes["tasks"]
        .as_array()
        .unwrap_or_else(|| panic!("no tasks: {minutes}"))
        .iter()
        .find(|t| t["text"] == text)
        .unwrap_or_else(|| panic!("no task {text}: {}", minutes["tasks"]))
}

fn task_evidence<'a>(task: &'a Value, kind: &str, ordinal: i64) -> &'a Value {
    task["evidence"]
        .as_array()
        .unwrap_or_else(|| panic!("no evidence: {task}"))
        .iter()
        .find(|e| e["kind"] == kind && e["ordinal"] == ordinal)
        .unwrap_or_else(|| panic!("no evidence {kind}{ordinal}: {}", task["evidence"]))
}

fn finding_reasons(findings: &Value) -> Vec<String> {
    findings
        .as_array()
        .unwrap_or_else(|| panic!("findings must be an array: {findings}"))
        .iter()
        .map(|f| f["reason"].as_str().unwrap_or("").to_string())
        .collect()
}

fn update_evidence(
    engine: &Arc<Engine>,
    summary_id: &str,
    item_id: &str,
    ref_: &str,
    target_id: Option<&str>,
    time_ms: Option<i64>,
    quote: Option<&str>,
) {
    engine
        .store
        .write(|conn| {
            if let Some(target) = target_id {
                conn.execute(
                    "UPDATE evidence SET target_id=?1 WHERE summary_id=?2 AND item_id=?3 AND ref=?4",
                    params![target, summary_id, item_id, ref_],
                )
                .map_err(|e| Fault::new("DB", e.to_string()))?;
            }
            if let Some(time) = time_ms {
                conn.execute(
                    "UPDATE evidence SET time_ms=?1 WHERE summary_id=?2 AND item_id=?3 AND ref=?4",
                    params![time, summary_id, item_id, ref_],
                )
                .map_err(|e| Fault::new("DB", e.to_string()))?;
            }
            if let Some(q) = quote {
                conn.execute(
                    "UPDATE evidence SET quote=?1 WHERE summary_id=?2 AND item_id=?3 AND ref=?4",
                    params![q, summary_id, item_id, ref_],
                )
                .map_err(|e| Fault::new("DB", e.to_string()))?;
            }
            Ok(())
        })
        .expect("update evidence");
}

fn archive_status(engine: &Arc<Engine>, meeting_id: &str) -> Option<String> {
    engine
        .store
        .read(|conn| {
            use rusqlite::OptionalExtension;
            conn.query_row(
                "SELECT status FROM archives WHERE meeting_id=?1",
                params![meeting_id],
                |r| r.get::<_, String>(0),
            )
            .optional()
            .map_err(|e| Fault::new("DB", e.to_string()))
        })
        .unwrap()
}

fn read_attachment(engine: &Arc<Engine>, meeting_id: &str) -> (Option<String>, Option<String>, Option<String>) {
    engine
        .store
        .read(|conn| {
            conn.query_row(
                "SELECT ocr,description,engine FROM attachments WHERE meeting_id=?1",
                params![meeting_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .map_err(|e| Fault::new("DB", e.to_string()))
        })
        .unwrap()
}

// ---------------------------------------------------------------------------
// JOB-06: retry after a real worker failure, and reject retry of a complete job
// ---------------------------------------------------------------------------

#[test]
fn jobs_retry_after_failure_increments_attempt_and_retry_complete_is_rejected() {
    let (engine, _lab) = make_engine("ops-jobs-retry");
    let meeting_id = import_mac(&engine);
    let title_before = open_meeting(&engine, &meeting_id)["meeting"]["title"]
        .as_str()
        .unwrap()
        .to_string();
    let server = MockServer::start(vec![
        (400, "mock upstream failure".into()),
        (200, "音箱配色评审会议".into()),
    ]);
    configure_remote_summary(&engine, &server, "mock-model", false);

    let job = ok(&call(
        &engine,
        "meeting.title",
        json!({"meetingId": meeting_id, "allowOverwrite": true}),
    ))
    .clone();
    let job_id = job["id"].as_str().unwrap().to_string();
    assert_eq!(job["stage"], "queued", "title job: {job}");
    assert_eq!(job["attempt"], 1);
    run_job_now(&engine, &job_id);

    let failed = job_by_id(&engine, &meeting_id, &job_id);
    assert_eq!(failed["stage"], "failed", "failed job: {failed}");
    assert_eq!(failed["attempt"], 1);
    assert_eq!(failed["error"]["code"], "NETWORK", "error code: {failed}");
    assert_eq!(failed["error"]["retryable"], true, "error retryable: {failed}");
    assert_eq!(
        open_meeting(&engine, &meeting_id)["meeting"]["title"], title_before,
        "a failed title job must not replace the current title"
    );
    assert_eq!(server.requests(), 1);

    let retried = ok(&call(&engine, "jobs.retry", json!({"jobId": job_id}))).clone();
    assert_eq!(retried["stage"], "queued", "retried job: {retried}");
    assert_eq!(retried["attempt"], 2, "retry must bump attempt: {retried}");
    assert!(retried["error"].is_null(), "retry must clear the error: {retried}");
    assert_eq!(
        open_meeting(&engine, &meeting_id)["meeting"]["title"], title_before,
        "queued retry must not change the title before the worker runs"
    );
    run_job_now(&engine, &job_id);
    let done = job_by_id(&engine, &meeting_id, &job_id);
    assert_eq!(done["stage"], "complete", "retried job: {done}");
    assert_eq!(done["attempt"], 2);
    assert!(done["error"].is_null());
    assert_eq!(
        open_meeting(&engine, &meeting_id)["meeting"]["title"], "音箱配色评审会议",
        "retried title job should apply the generated title"
    );
    assert_eq!(server.requests(), 2, "retry should issue exactly one more model request");

    let retry_complete = call(&engine, "jobs.retry", json!({"jobId": job_id}));
    assert_eq!(
        err_code(&retry_complete),
        "INVALID_REQUEST",
        "complete job must not be retryable: {retry_complete}"
    );
    let retry_unknown = call(
        &engine,
        "jobs.retry",
        json!({"jobId": uuid::Uuid::new_v4().to_string()}),
    );
    assert_eq!(err_code(&retry_unknown), "NOT_FOUND", "{retry_unknown}");
    eprintln!("JOB-06 evidence: failed(NETWORK)->retry attempt 2->complete; title updated only after success; retry complete rejected");
}

// ---------------------------------------------------------------------------
// JOB-10: restore previous version, CAS/busy guards, minutes re-check, archive
// ---------------------------------------------------------------------------

#[test]
fn transcript_restore_rolls_back_pointer_and_rechecks_minutes_and_archive() {
    let (engine, lab) = make_engine("ops-transcript-restore");
    let meeting_id = import_mac(&engine);
    let doc1 = active_doc(&engine, &meeting_id);
    let doc1_id = doc1["id"].as_str().unwrap().to_string();
    assert_eq!(doc1["revision"], 1, "imported doc: {doc1}");

    let server = MockServer::start(vec![(200, extraction_with_edge_cases())]);
    configure_remote_summary(&engine, &server, "mock-model", false);
    let (_minutes_job, minutes) = generate_minutes(&engine, &meeting_id, &doc1_id);
    let summary_id = minutes["id"].as_str().unwrap().to_string();
    assert_eq!(citation(&minutes, "T", 5)["status"], "valid");
    assert_eq!(citation(&minutes, "T", 5)["targetId"], "seg-5");
    let task1 = task_by_text(&minutes, "安排样机寄送");
    assert_eq!(task_evidence(task1, "T", 5)["status"], "valid");

    // Real archive sync before the rollback; the rollback must flag it pending.
    let archive_dir = lab.join("archive-out");
    std::fs::create_dir_all(&archive_dir).unwrap();
    let archive_grant = engine.register_grant(&archive_dir, "archive");
    let archived = ok(&call(
        &engine,
        "archive.folder",
        json!({"folderGrant": archive_grant, "syncMeetingId": meeting_id}),
    ))
    .clone();
    assert_eq!(archived["status"], "synced", "archive: {archived}");
    assert!(PathBuf::from(archived["path"].as_str().unwrap()).exists());
    assert_eq!(archive_status(&engine, &meeting_id).as_deref(), Some("synced"));

    // A newer version becomes active (constructed by cloning the imported
    // draft). The existing minutes cite the now-inactive version and must be
    // re-checked as stale.
    let doc2_id = clone_doc(&engine, &meeting_id, &doc1_id, "senseVoice", 2, true);
    let doc2 = active_doc(&engine, &meeting_id);
    assert_eq!(doc2["id"], doc2_id);
    assert_eq!(doc2["revision"], 2);
    let stale_minutes = ok(&call(&engine, "minutes.read", json!({"meetingId": meeting_id}))).clone();
    assert_eq!(
        citation(&stale_minutes, "T", 5)["status"],
        "stale",
        "citations from the inactive version must be marked stale: {}",
        citation(&stale_minutes, "T", 5)
    );
    assert_eq!(
        citation(&stale_minutes, "I", 1)["status"],
        "valid",
        "timeline entries are version independent"
    );
    let stale_audit = ok(&call(&engine, "minutes.audit", json!({"summaryId": summary_id}))).clone();
    assert!(
        stale_audit
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["id"].as_str().unwrap_or("").ends_with("-stale")),
        "audit must report stale evidence after a version switch: {stale_audit}"
    );

    // Guards.
    let no_confirm = call(
        &engine,
        "transcript.restore",
        json!({"meetingId": meeting_id, "versionId": doc1_id, "confirm": false}),
    );
    assert_eq!(err_code(&no_confirm), "NO_CONSENT", "{no_confirm}");
    let no_snapshot = call(
        &engine,
        "transcript.restore",
        json!({"meetingId": meeting_id, "versionId": uuid::Uuid::new_v4().to_string(), "confirm": true}),
    );
    assert_eq!(err_code(&no_snapshot), "NOT_FOUND", "restore of a missing snapshot: {no_snapshot}");
    let wrong_scope = call(
        &engine,
        "transcript.restore",
        json!({"meetingId": uuid::Uuid::new_v4().to_string(), "versionId": doc1_id, "confirm": true}),
    );
    assert_eq!(err_code(&wrong_scope), "WRONG_SCOPE", "{wrong_scope}");
    let stale_rev = call_rev(
        &engine,
        "transcript.restore",
        json!({"meetingId": meeting_id, "versionId": doc1_id, "confirm": true}),
        1,
    );
    assert_eq!(
        err_code(&stale_rev),
        "STALE_REVISION",
        "restore with the old active revision must be rejected: {stale_rev}"
    );

    // A live post_meeting job blocks the rollback.
    let enqueued = ok(&call(
        &engine,
        "jobs.enqueue",
        json!({"meetingId": meeting_id, "model": "senseVoice", "mode": "transcript", "refresh": true}),
    ))
    .clone();
    assert_eq!(enqueued["kind"], "post_meeting", "job: {enqueued}");
    let busy = call_rev(
        &engine,
        "transcript.restore",
        json!({"meetingId": meeting_id, "versionId": doc1_id, "confirm": true}),
        2,
    );
    assert_eq!(err_code(&busy), "BUSY", "restore with live post job: {busy}");
    let job_id = enqueued["id"].as_str().unwrap().to_string();
    let cancelled = ok(&call(
        &engine,
        "jobs.cancel",
        json!({"jobId": job_id, "attempt": 1}),
    ))
    .clone();
    assert_eq!(cancelled["stage"], "cancelling", "cancel: {cancelled}");
    run_job_now(&engine, &job_id);
    assert_eq!(job_by_id(&engine, &meeting_id, &job_id)["stage"], "cancelled");

    // Restore succeeds against the active revision 2.
    let restored = ok(&call_rev(
        &engine,
        "transcript.restore",
        json!({"meetingId": meeting_id, "versionId": doc1_id, "confirm": true}),
        2,
    ))
    .clone();
    assert_eq!(restored["id"], doc1_id);
    assert_eq!(restored["revision"], 1);
    let active_after = active_doc(&engine, &meeting_id);
    assert_eq!(active_after["id"], doc1_id, "active pointer must roll back");
    let history = ok(&call(
        &engine,
        "transcript.history",
        json!({"meetingId": meeting_id, "model": "senseVoice"}),
    ))
    .clone();
    assert_eq!(history.as_array().unwrap().len(), 2, "old version must be retained: {history}");
    assert!(history
        .as_array()
        .unwrap()
        .iter()
        .any(|d| d["id"] == doc2_id));

    // Minutes are re-validated against the restored active version; the
    // archive is flagged pending for the next sync.
    let rechecked = ok(&call(&engine, "minutes.read", json!({"meetingId": meeting_id}))).clone();
    assert_eq!(
        citation(&rechecked, "T", 5)["status"],
        "valid",
        "citations should validate again after restoring the source version"
    );
    assert_eq!(
        citation(&rechecked, "T", 5)["targetId"], "seg-5",
        "restored citations must still point at the original segment"
    );
    assert_eq!(
        archive_status(&engine, &meeting_id).as_deref(),
        Some("pending"),
        "restore must flag the archive for re-sync"
    );
    let resynced = ok(&call(
        &engine,
        "archive.sync",
        json!({"meetingId": meeting_id, "versionId": doc1_id}),
    ))
    .clone();
    assert_eq!(resynced["status"], "synced", "archive resync after restore: {resynced}");
    assert_eq!(archive_status(&engine, &meeting_id).as_deref(), Some("synced"));
    eprintln!("JOB-10 evidence: rev2 active -> minutes stale -> CAS/busy guards -> restore rev1 -> minutes valid again, archive pending then resynced");
}

// ---------------------------------------------------------------------------
// AI-06 / AI-07: audit coverage findings and citation recomputation
// ---------------------------------------------------------------------------

#[test]
fn minutes_audit_recomputes_citations_and_reports_anomalies() {
    let (engine, _lab) = make_engine("ops-minutes-audit");
    let meeting_id = import_mac(&engine);
    let doc_id = active_doc(&engine, &meeting_id)["id"]
        .as_str()
        .unwrap()
        .to_string();
    let server = MockServer::start(vec![(200, extraction_with_edge_cases())]);
    configure_remote_summary(&engine, &server, "mock-model", false);
    let (_job_id, minutes) = generate_minutes(&engine, &meeting_id, &doc_id);
    let summary_id = minutes["id"].as_str().unwrap().to_string();

    // AI-06: every task either has a record or a review reason; the task with
    // only an unknown reference is moved to pending without inventing an owner,
    // while a task with valid evidence and missing owner/due is kept intact.
    let tasks = minutes["tasks"].as_array().unwrap();
    assert_eq!(tasks.len(), 2, "tasks: {tasks:?}");
    assert!(tasks.iter().all(|t| t["text"] != "整理会议材料"));
    let rows: Vec<(String, String, String, Option<String>)> = engine
        .store
        .read(|conn| {
            let mut stmt = conn
                .prepare("SELECT kind,body,owners_json,due_text FROM results WHERE summary_id=?1 ORDER BY rowid")
                .map_err(|e| Fault::new("DB", e.to_string()))?;
            let rows = stmt
                .query_map(params![summary_id], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
                })
                .map_err(|e| Fault::new("DB", e.to_string()))?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row.map_err(|e| Fault::new("DB", e.to_string()))?);
            }
            Ok(out)
        })
        .unwrap();
    let pending_rows: Vec<&(String, String, String, Option<String>)> =
        rows.iter().filter(|r| r.0 == "pending").collect();
    assert!(
        pending_rows.iter().any(|r| r.1 == "整理会议材料" && r.2 == "[]"),
        "unsupported task must move to pending without an owner: {rows:?}"
    );
    assert!(
        pending_rows.iter().any(|r| r.1 == "确认寄送地址"),
        "pending: {rows:?}"
    );
    let unknown_task = task_by_text(&minutes, "补充寄送地址");
    assert_eq!(unknown_task["ownerState"], "unknown", "owner: {unknown_task}");
    assert_eq!(unknown_task["owners"].as_array().unwrap().len(), 0);
    assert!(unknown_task["dueText"].is_null(), "due: {unknown_task}");
    assert_eq!(task_evidence(unknown_task, "T", 6)["status"], "valid");
    let generation_findings = findings(&minutes);
    assert!(
        generation_findings.iter().any(|r| r.contains("无法核实的编号")),
        "missing invalid-ref finding: {generation_findings:?}"
    );
    assert!(
        generation_findings.iter().any(|r| r.contains("缺少发言依据")),
        "missing evidence finding: {generation_findings:?}"
    );
    assert!(
        !generation_findings.iter().any(|r| r.contains("林晨")),
        "the worker must not fabricate an owner for an unsupported task: {generation_findings:?}"
    );

    let audit = ok(&call(&engine, "minutes.audit", json!({"summaryId": summary_id}))).clone();
    let reasons = finding_reasons(&audit);
    assert!(
        reasons.iter().any(|r| r.contains("缺少可核实的执行人")),
        "audit owner finding missing: {reasons:?}"
    );
    assert!(
        reasons.iter().any(|r| r.contains("未写明截止时间")),
        "audit due finding missing: {reasons:?}"
    );
    let owner_finding = audit
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["reason"].as_str().unwrap_or("").contains("缺少可核实的执行人"))
        .unwrap()
        .clone();
    assert_eq!(
        owner_finding["evidence"][0]["targetId"], "seg-6",
        "review finding must point at the supporting segment: {owner_finding}"
    );
    assert_eq!(owner_finding["evidence"][0]["status"], "valid");
    assert!(
        !audit
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["id"].as_str().unwrap_or("").ends_with("-stale")),
        "no stale finding expected before mutation: {audit}"
    );

    // AI-07: initial references are valid and carry the source time/track.
    assert_eq!(citation(&minutes, "T", 5)["targetId"], "seg-5");
    assert_eq!(citation(&minutes, "T", 5)["timeMs"], 12_000);
    assert_eq!(citation(&minutes, "T", 5)["track"], "meeting");
    assert_eq!(citation(&minutes, "T", 5)["status"], "valid");
    assert_eq!(citation(&minutes, "I", 1)["timeMs"], 5_000, "screenshot time");
    assert_eq!(citation(&minutes, "N", 2)["timeMs"], 8_000, "note time");
    assert_eq!(citation(&minutes, "H", 3)["timeMs"], 12_000, "highlight time");
    assert_eq!(citation(&minutes, "I", 1)["status"], "valid");
    assert_eq!(citation(&minutes, "N", 2)["status"], "valid");
    assert_eq!(citation(&minutes, "H", 3)["status"], "valid");

    let task1 = task_by_text(&minutes, "安排样机寄送");
    let task1_id = task1["id"].as_str().unwrap().to_string();

    // Recompute the true time from the source segment even if the frozen
    // evidence row carries a wrong timestamp.
    update_evidence(&engine, &summary_id, &task1_id, "T5", None, Some(99_999), None);
    let recomputed = ok(&call(&engine, "minutes.read", json!({"meetingId": meeting_id}))).clone();
    assert_eq!(
        task_evidence(task_by_text(&recomputed, "安排样机寄送"), "T", 5)["timeMs"],
        12_000,
        "time must be recomputed from the source segment"
    );
    assert_eq!(
        task_evidence(task_by_text(&recomputed, "安排样机寄送"), "T", 5)["status"],
        "valid"
    );
    update_evidence(&engine, &summary_id, &task1_id, "T5", None, Some(12_000), None);

    // A misquoted reference becomes stale and is surfaced by the audit.
    update_evidence(&engine, &summary_id, &task1_id, "T5", None, None, Some("完全不相干的句子"));
    let misquoted = ok(&call(&engine, "minutes.read", json!({"meetingId": meeting_id}))).clone();
    assert_eq!(
        task_evidence(task_by_text(&misquoted, "安排样机寄送"), "T", 5)["status"],
        "stale",
        "misquote must not remain valid"
    );
    let misquote_audit = ok(&call(&engine, "minutes.audit", json!({"summaryId": summary_id}))).clone();
    assert!(
        misquote_audit
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["id"].as_str().unwrap_or("").ends_with("-stale")),
        "audit must report the stale task evidence: {misquote_audit}"
    );
    update_evidence(&engine, &summary_id, &task1_id, "T5", None, None, Some("这批样机，许宁负责，周五寄出。"));

    // A wrong target id (mis-citation: T5 pointing at seg-6) is stale and its
    // time follows the real target segment (seg-6 starts at 15.4 s).
    let segs = segments(&engine, &doc_id);
    let seg6_id = segs
        .iter()
        .find(|s| s["ordinal"] == 6)
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    update_evidence(&engine, &summary_id, &task1_id, "T5", Some(&seg6_id), None, None);
    let miscited = ok(&call(&engine, "minutes.read", json!({"meetingId": meeting_id}))).clone();
    let miscited_ev = task_evidence(task_by_text(&miscited, "安排样机寄送"), "T", 5);
    assert_eq!(miscited_ev["status"], "stale", "mis-citation: {miscited_ev}");
    assert_eq!(miscited_ev["timeMs"], 15_400, "time follows the real target: {miscited_ev}");
    update_evidence(&engine, &summary_id, &task1_id, "T5", Some("seg-5"), None, None);

    // A missing number is stale and keeps the stored time instead of guessing.
    update_evidence(&engine, &summary_id, &task1_id, "T5", Some("seg-missing"), Some(12_000), None);
    let missing = ok(&call(&engine, "minutes.read", json!({"meetingId": meeting_id}))).clone();
    let missing_ev = task_evidence(task_by_text(&missing, "安排样机寄送"), "T", 5);
    assert_eq!(missing_ev["status"], "stale", "missing target: {missing_ev}");
    assert_eq!(missing_ev["timeMs"], 12_000, "missing target: {missing_ev}");
    update_evidence(&engine, &summary_id, &task1_id, "T5", Some("seg-5"), Some(12_000), None);

    // A version switch expires the source draft; restoring the source
    // validates the same citations again without changing their target ids.
    let doc2_id = clone_doc(&engine, &meeting_id, &doc_id, "senseVoice", 2, true);
    let expired = ok(&call(&engine, "minutes.read", json!({"meetingId": meeting_id}))).clone();
    assert_eq!(
        task_evidence(task_by_text(&expired, "安排样机寄送"), "T", 5)["status"],
        "stale",
        "citations must expire when their source draft is no longer active"
    );
    let expired_audit = ok(&call(&engine, "minutes.audit", json!({"summaryId": summary_id}))).clone();
    assert!(expired_audit
        .as_array()
        .unwrap()
        .iter()
        .any(|f| f["id"].as_str().unwrap_or("").ends_with("-stale")));
    let restored = ok(&call_rev(
        &engine,
        "transcript.restore",
        json!({"meetingId": meeting_id, "versionId": doc_id, "confirm": true}),
        2,
    ))
    .clone();
    assert_eq!(restored["id"], doc_id);
    assert_eq!(active_doc(&engine, &meeting_id)["id"], doc_id);
    let revived = ok(&call(&engine, "minutes.read", json!({"meetingId": meeting_id}))).clone();
    let revived_ev = task_evidence(task_by_text(&revived, "安排样机寄送"), "T", 5);
    assert_eq!(revived_ev["status"], "valid", "citation revalidated: {revived_ev}");
    assert_eq!(revived_ev["targetId"], "seg-5", "target id preserved: {revived_ev}");
    let _ = doc2_id;
    eprintln!("AI-06/AI-07 evidence: owner/due findings, invalid-ref moved to pending, time recomputed, misquote/mis-citation/missing/expired -> stale, restore -> valid");
}

fn findings(minutes: &Value) -> Vec<String> {
    findings_value(minutes.get("findings").unwrap_or(&Value::Null))
}

fn findings_value(findings: &Value) -> Vec<String> {
    findings
        .as_array()
        .map(|arr| {
            arr.iter()
                .map(|f| f["reason"].as_str().unwrap_or("").to_string())
                .collect()
        })
        .unwrap_or_default()
}

// ---------------------------------------------------------------------------
// AI-12: cross-meeting summary uses per-meeting sources and marks missing
// transcripts instead of mixing meetings with the same title
// ---------------------------------------------------------------------------

fn insert_bare_meeting(engine: &Arc<Engine>, meeting_id: &str, title: &str) {
    let now = shengji_domain::now_iso();
    engine
        .store
        .write(|conn| {
            conn.execute(
                "INSERT INTO meetings(id,title,manual_title,source,started_at,duration_ms,status,revision,extra_json)
                 VALUES(?1,?2,0,'imported',?3,28000,'complete',1,'{}')",
                params![meeting_id, title, now],
            )
            .map_err(|e| Fault::new("DB", e.to_string()))?;
            Ok(())
        })
        .expect("insert bare meeting");
}

fn meeting_minutes_count(engine: &Arc<Engine>, meeting_id: &str) -> i64 {
    engine
        .store
        .read(|conn| {
            conn.query_row(
                "SELECT count(*) FROM minutes WHERE meeting_id=?1",
                params![meeting_id],
                |r| r.get(0),
            )
            .map_err(|e| Fault::new("DB", e.to_string()))
        })
        .unwrap()
}

#[test]
fn minutes_multi_keeps_per_meeting_sources_and_flags_missing_transcript() {
    let (engine, _lab) = make_engine("ops-minutes-multi");
    let meeting_a = import_mac(&engine);
    let doc_a = active_doc(&engine, &meeting_a)["id"].as_str().unwrap().to_string();
    let meeting_b = import_manual_audio(&engine, &fixtures().join("review.wav"));
    // Meeting B gets a real active draft (cloned from A) so two meetings have
    // material; B itself was created by a real manual audio import.
    let _doc_b = clone_doc(&engine, &meeting_b, &doc_a, "senseVoice", 1, true);
    let meeting_c = uuid::Uuid::new_v4().to_string();
    insert_bare_meeting(&engine, &meeting_c, "无稿会议");

    // Same title on purpose: sources must still be separated by meeting id.
    for id in [&meeting_a, &meeting_b] {
        let renamed = ok(&call(
            &engine,
            "meeting.rename",
            json!({"meetingId": id, "title": "同名会议"}),
        ))
        .clone();
        assert_eq!(renamed["title"], "同名会议");
    }
    let active_a = active_docs(&engine, &meeting_a);
    let active_b = active_docs(&engine, &meeting_b);
    let minutes_a = meeting_minutes_count(&engine, &meeting_a);
    let minutes_b = meeting_minutes_count(&engine, &meeting_b);
    let minutes_c = meeting_minutes_count(&engine, &meeting_c);
    let multi_jobs_before = ok(&call(&engine, "jobs.get", json!({})))
        .as_array()
        .unwrap()
        .iter()
        .filter(|j| j["kind"] == "minutes_multi")
        .count();

    let answer = "## 各会议要点\n- 同名会议（A）：周五寄出样机\n- 同名会议（B）：外壳定为暖白色\n- 无稿会议：本场没有逐字稿，未纳入结论\n";
    let server = MockServer::start(vec![(200, answer.to_string())]);
    configure_remote_summary(&engine, &server, "mock-model", false);

    // Input validation happens before any model call or job creation.
    let cases: Vec<(Vec<String>, &str, &str)> = vec![
        (vec![meeting_a.clone()], "只有一个会议", "INVALID_REQUEST"),
        (vec![meeting_a.clone(), meeting_a.clone()], "重复会议", "INVALID_REQUEST"),
        (vec![meeting_a.clone(), meeting_b.clone()], "   ", "INVALID_REQUEST"),
        (
            vec![meeting_a.clone(), uuid::Uuid::new_v4().to_string()],
            "不存在的会议",
            "NOT_FOUND",
        ),
        (
            vec![meeting_a.clone(), meeting_c.clone()],
            "只有一场有稿",
            "NO_SPEECH",
        ),
    ];
    for (ids, question, expected) in &cases {
        let res = call(
            &engine,
            "minutes.multi",
            json!({"meetingIds": ids, "question": question}),
        );
        assert_eq!(err_code(&res), *expected, "multi validation {ids:?}: {res}");
    }
    let single_meeting = call(
        &engine,
        "minutes.multi",
        json!({"meetingIds": [meeting_a], "question": "单场"}),
    );
    assert!(err_message(&single_meeting).contains("2 至 30"), "{single_meeting}");
    let only_one_with_draft = call(
        &engine,
        "minutes.multi",
        json!({"meetingIds": [meeting_a, meeting_c], "question": "只有一场有稿"}),
    );
    assert!(
        err_message(&only_one_with_draft).contains("至少要有两场会议"),
        "missing single-meeting prompt: {only_one_with_draft}"
    );
    assert_eq!(server.requests(), 0, "validation must not call the model");

    let job = ok(&call(
        &engine,
        "minutes.multi",
        json!({
            "meetingIds": [meeting_a, meeting_b, meeting_c],
            "question": "各场共识与待办？"
        }),
    ))
    .clone();
    assert_eq!(job["kind"], "minutes_multi", "job: {job}");
    assert_eq!(job["meetingId"], meeting_a, "job is anchored to the first meeting");
    let job_id = job["id"].as_str().unwrap().to_string();
    run_job_now(&engine, &job_id);
    let done = job_by_id(&engine, &meeting_a, &job_id);
    assert_eq!(done["stage"], "complete", "multi job: {done}");

    // Stored result: distinct sources, C marked missing, no per-meeting data
    // was overwritten or created.
    let stored: String = engine
        .store
        .read(|conn| {
            conn.query_row(
                "SELECT result_json FROM job_results WHERE job_id=?1",
                params![job_id],
                |r| r.get(0),
            )
            .map_err(|e| Fault::new("DB", e.to_string()))
        })
        .unwrap();
    let result: Value = serde_json::from_str(&stored).unwrap();
    assert_eq!(result["markdown"], answer);
    let sources = result["sources"].as_array().unwrap();
    assert_eq!(sources.len(), 3, "sources: {sources:?}");
    let source_a = sources.iter().find(|s| s["meetingId"] == meeting_a).unwrap();
    let source_b = sources.iter().find(|s| s["meetingId"] == meeting_b).unwrap();
    let source_c = sources.iter().find(|s| s["meetingId"] == meeting_c).unwrap();
    assert_eq!(source_a["title"], "同名会议");
    assert_eq!(source_b["title"], "同名会议");
    assert_eq!(source_a["hasTranscript"], true);
    assert_eq!(source_b["hasTranscript"], true);
    assert_eq!(source_c["hasTranscript"], false);
    assert_eq!(source_c["title"], "无稿会议");
    assert_eq!(result["missingMeetingIds"], json!([meeting_c]));
    assert_eq!(result["partialMeetingIds"], json!([meeting_c]));
    assert_eq!(result["truncatedMeetingIds"], json!([]));
    assert_eq!(result["meetingIds"].as_array().unwrap().len(), 3);

    // The model prompt contains each meeting id and title once and clearly
    // marks the meeting without a transcript.
    assert_eq!(server.requests(), 1);
    let bodies = server.bodies();
    let user = bodies[0]["messages"][1]["content"].as_str().unwrap().to_string();
    assert!(user.contains("问题：各场共识与待办？"), "prompt: {user}");
    assert_eq!(user.matches("## 同名会议").count(), 2, "two same-title meetings must both appear: {user}");
    for id in [&meeting_a, &meeting_b, &meeting_c] {
        assert_eq!(user.matches(id.as_str()).count(), 1, "meeting {id} should appear once: {user}");
    }
    assert_eq!(
        user.matches("（本场无逐字稿或纪要，未提供内容）").count(),
        1,
        "only the missing meeting should be flagged: {user}"
    );
    let c_pos = user.find(&meeting_c).unwrap();
    let missing_pos = user.find("（本场无逐字稿或纪要，未提供内容）").unwrap();
    assert!(c_pos < missing_pos, "missing note must follow C's header: {user}");
    assert!(
        user[..c_pos].contains(&meeting_a) && user[..c_pos].contains(&meeting_b),
        "A/B sources must come before C: {user}"
    );

    // No single-meeting active pointer or minutes changed; the multi job is
    // the only new record.
    assert_eq!(active_docs(&engine, &meeting_a), active_a);
    assert_eq!(active_docs(&engine, &meeting_b), active_b);
    assert!(active_docs(&engine, &meeting_c).is_empty());
    assert_eq!(meeting_minutes_count(&engine, &meeting_a), minutes_a);
    assert_eq!(meeting_minutes_count(&engine, &meeting_b), minutes_b);
    assert_eq!(meeting_minutes_count(&engine, &meeting_c), minutes_c);
    let multi_jobs_after = ok(&call(&engine, "jobs.get", json!({})))
        .as_array()
        .unwrap()
        .iter()
        .filter(|j| j["kind"] == "minutes_multi")
        .count();
    assert_eq!(multi_jobs_after, multi_jobs_before + 1);
    eprintln!("AI-12 evidence: 3 meetings (2 content, 1 missing), per-meeting sources/ids, missing prompt, validation errors, no single-meeting mutation");
}

// ---------------------------------------------------------------------------
// AI-10: vision.analyze command (remote OCR-only / image-enabled paths)
// ---------------------------------------------------------------------------

#[test]
#[ignore = "uses the real Windows OCR language pack"]
fn vision_analyze_remote_paths_preserve_ocr_and_gate_original_image() {
    shengji_platform::system::init_com_mta();
    let (engine, _lab) = make_engine("ops-vision-remote");
    let meeting_id = import_mac(&engine);
    let detail = open_meeting(&engine, &meeting_id);
    let timeline = detail["timeline"].as_array().unwrap().clone();
    let screenshot = timeline.iter().find(|e| e["kind"] == "screenshot").unwrap().clone();
    let entry_id = screenshot["id"].as_str().unwrap().to_string();
    let note_entry = timeline.iter().find(|e| e["kind"] == "note").unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let server = MockServer::start(vec![(
        200,
        "画面显示三款随行音箱配色：浅砂、暖白、雾灰，中间暖白款被选中高亮。".into(),
    )]);
    configure_remote_summary(&engine, &server, "mock-model", false);

    // Only screenshots can be analyzed; unknown entries are NOT_FOUND.
    let not_shot = call(
        &engine,
        "vision.analyze",
        json!({"meetingId": meeting_id, "entryId": note_entry, "sendOriginal": true}),
    );
    assert_eq!(err_code(&not_shot), "INVALID_REQUEST", "{not_shot}");
    let missing = call(
        &engine,
        "vision.analyze",
        json!({"meetingId": meeting_id, "entryId": uuid::Uuid::new_v4().to_string(), "sendOriginal": true}),
    );
    assert_eq!(err_code(&missing), "NOT_FOUND", "{missing}");

    // The model cannot accept images: asking for the original is rejected
    // before a job or a network call exists.
    let unsupported = call(
        &engine,
        "vision.analyze",
        json!({"meetingId": meeting_id, "entryId": entry_id, "sendOriginal": true}),
    );
    assert_eq!(err_code(&unsupported), "UNSUPPORTED", "{unsupported}");
    assert_eq!(server.requests(), 0);

    // OCR-only: no model call, OCR stored, no description fabricated.
    let ocr_job = ok(&call(
        &engine,
        "vision.analyze",
        json!({"meetingId": meeting_id, "entryId": entry_id, "sendOriginal": false}),
    ))
    .clone();
    assert_eq!(ocr_job["kind"], "vision", "job: {ocr_job}");
    let ocr_job_id = ocr_job["id"].as_str().unwrap().to_string();
    run_job_now(&engine, &ocr_job_id);
    assert_eq!(
        job_by_id(&engine, &meeting_id, &ocr_job_id)["stage"],
        "complete",
        "OCR-only vision job should complete"
    );
    let (ocr, description, vision_engine) = read_attachment(&engine, &meeting_id);
    let ocr = ocr.expect("Windows OCR must be saved");
    assert!(
        ocr.contains("随行音箱") || ocr.contains("配色提案"),
        "OCR text missing expected words: {ocr}"
    );
    assert!(
        description.is_none(),
        "OCR-only path must not fabricate a visual description: {description:?}"
    );
    assert_eq!(vision_engine.as_deref(), Some("windows-ocr"));
    assert_eq!(server.requests(), 0, "OCR-only path must not call the model");

    // Image-capable model: OCR is still kept, the original image is sent with
    // the OCR text, and the visual description is stored separately.
    configure_remote_summary(&engine, &server, "mock-model", true);
    let image_job = ok(&call(
        &engine,
        "vision.analyze",
        json!({"meetingId": meeting_id, "entryId": entry_id, "sendOriginal": true}),
    ))
    .clone();
    let image_job_id = image_job["id"].as_str().unwrap().to_string();
    run_job_now(&engine, &image_job_id);
    assert_eq!(
        job_by_id(&engine, &meeting_id, &image_job_id)["stage"],
        "complete"
    );
    let (ocr_after, description_after, engine_after) = read_attachment(&engine, &meeting_id);
    assert!(ocr_after.unwrap_or_default().contains("随行音箱"));
    assert_eq!(
        description_after.unwrap_or_default(),
        "画面显示三款随行音箱配色：浅砂、暖白、雾灰，中间暖白款被选中高亮。"
    );
    assert_eq!(engine_after.as_deref(), Some("mock-model"));
    assert_eq!(server.requests(), 1);
    let bodies = server.bodies();
    let user_content = serde_json::to_string(&bodies[0]["messages"][1]["content"]).unwrap();
    assert!(
        user_content.contains("data:image/png;base64,"),
        "original image data URL was not sent when allowed"
    );
    assert!(user_content.contains("image_url"), "image part missing");
    assert!(
        user_content.contains("随行音箱") || user_content.contains("OCR"),
        "OCR context should accompany the image: {}",
        user_content.chars().take(500).collect::<String>()
    );
    // Vision only updates attachment analysis; timeline and image stay intact.
    let after = open_meeting(&engine, &meeting_id);
    assert_eq!(after["timeline"].as_array().unwrap().len(), timeline.len());
    eprintln!("AI-10 evidence: vision.analyze OCR-only (no model call, description null, engine=windows-ocr); image path sends data URL + OCR and stores description; entry text/timeline unchanged");
}

// ---------------------------------------------------------------------------
// JOB-12: restore a hidden echo segment; reruns keep the choice and citations
// keep pointing at the original segment id
// ---------------------------------------------------------------------------

const M_8_TEXT: &str = "等等，收件地址由我来核对。";
const ECHO_TEXT: &str = "这批样机，许宁负责，周五寄出。";

fn read_wav_pcm(name: &str) -> Vec<u8> {
    let path = fixtures().join(name);
    let bytes = std::fs::read(&path).unwrap_or_else(|e| panic!("cannot read {}: {e}", path.display()));
    assert!(bytes.len() >= 44 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WAVE");
    let mut pos = 12usize;
    while pos + 8 <= bytes.len() {
        let id = &bytes[pos..pos + 4];
        let size = u32::from_le_bytes(bytes[pos + 4..pos + 8].try_into().unwrap()) as usize;
        let body = pos + 8;
        assert!(body + size <= bytes.len(), "truncated chunk in {}", path.display());
        if id == b"data" {
            return bytes[body..body + size].to_vec();
        }
        pos = body + size + (size & 1);
    }
    panic!("no data chunk in {}", path.display());
}

fn insert_echo_meeting(engine: &Arc<Engine>) -> String {
    let meeting_id = uuid::Uuid::new_v4().to_string();
    let doc_id = uuid::Uuid::new_v4().to_string();
    let mic = read_wav_pcm("echo-mic.wav");
    let remote = read_wav_pcm("echo-remote.wav");
    assert_eq!(mic.len(), 2_688_000);
    assert_eq!(remote.len(), 2_688_000);
    let dir = engine.store.meeting_dir(&meeting_id);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        engine
            .store
            .pcm_path(&meeting_id, shengji_domain::Track::Microphone),
        &mic,
    )
    .unwrap();
    std::fs::write(
        engine
            .store
            .pcm_path(&meeting_id, shengji_domain::Track::Meeting),
        &remote,
    )
    .unwrap();

    let expected: Value = serde_json::from_str(
        &std::fs::read_to_string(fixtures().join("expected.json")).unwrap(),
    )
    .unwrap();
    let mut rows: Vec<(i64, i64, String, String, String)> = Vec::new();
    for seg in expected["segments"].as_array().unwrap() {
        rows.push((
            (seg["start"].as_f64().unwrap() * 1000.0).round() as i64,
            (seg["end"].as_f64().unwrap() * 1000.0).round() as i64,
            seg["text"].as_str().unwrap().to_string(),
            seg["speakerID"].as_str().unwrap().to_string(),
            seg["track"].as_str().unwrap().to_string(),
        ));
    }
    rows.push((8000, 10100, M_8_TEXT.into(), "b".into(), "microphone".into()));
    rows.push((12240, 15140, ECHO_TEXT.into(), "b".into(), "microphone".into()));
    rows.sort_by_key(|r| r.0);
    let now = shengji_domain::now_iso();
    let frames = (mic.len() / 2) as i64;
    engine
        .store
        .tx(|tx| {
            tx.execute(
                "INSERT INTO meetings(id,title,manual_title,source,started_at,duration_ms,status,revision,extra_json)
                 VALUES(?1,'回声恢复测试',0,'room',?2,28000,'complete',1,'{}')",
                params![meeting_id, now],
            )
            .map_err(|e| Fault::new("DB", e.to_string()))?;
            for track in ["microphone", "meeting"] {
                tx.execute(
                    "INSERT INTO tracks(meeting_id,track,path,sample_rate,channels,frames,sha256,origin_offset)
                     VALUES(?1,?2,?3,48000,1,?4,NULL,0)",
                    params![
                        meeting_id,
                        track,
                        format!("Meetings/{meeting_id}/{track}.pcm"),
                        frames
                    ],
                )
                .map_err(|e| Fault::new("DB", e.to_string()))?;
            }
            tx.execute(
                "INSERT INTO docs(id,meeting_id,model,revision,created_at,parent_id,active,input_hash)
                 VALUES(?1,?2,'senseVoice',1,?3,NULL,1,'echo-fixture')",
                params![doc_id, meeting_id, now],
            )
            .map_err(|e| Fault::new("DB", e.to_string()))?;
            for (id, name) in [("a", "说话人 1"), ("b", "说话人 2")] {
                tx.execute(
                    "INSERT INTO speakers(doc_id,id,name,confirmed) VALUES(?1,?2,?3,0)",
                    params![doc_id, id, name],
                )
                .map_err(|e| Fault::new("DB", e.to_string()))?;
            }
            for (i, (start, end, text, speaker, track)) in rows.iter().enumerate() {
                tx.execute(
                    "INSERT INTO segments(doc_id,id,ordinal,track,start_ms,end_ms,raw,speaker_id,details_json)
                     VALUES(?1,?2,?3,?4,?5,?6,?7,?8,'{}')",
                    params![
                        doc_id,
                        format!("seg-{}", i + 1),
                        (i + 1) as i64,
                        track,
                        start,
                        end,
                        text,
                        speaker
                    ],
                )
                .map_err(|e| Fault::new("DB", e.to_string()))?;
            }
            Ok(())
        })
        .expect("insert echo meeting");
    meeting_id
}

fn echo_extraction() -> String {
    json!({
        "tasks": [{"action": "寄出样机", "executor": "许宁", "dueText": "周五", "refs": ["T7"]}],
        "decisions": [{"text": "夜间亮度降低一半", "refs": ["T4"]}],
        "pending": [],
        "points": [{"text": "回声恢复后引用仍指向原段", "refs": ["T7"]}],
        "summary": "回声恢复测试。"
    })
    .to_string()
}

fn segment<'a>(segments: &'a [Value], ordinal: i64) -> &'a Value {
    segments
        .iter()
        .find(|s| s["ordinal"] == ordinal)
        .unwrap_or_else(|| panic!("no segment with ordinal {ordinal}: {segments:?}"))
}

fn active_doc_revision(engine: &Arc<Engine>, meeting_id: &str) -> u64 {
    active_doc(engine, meeting_id)["revision"].as_u64().unwrap()
}

#[test]
fn echo_restore_keeps_segment_id_through_rerun_and_citations() {
    let (engine, _lab) = make_engine("ops-echo-restore");
    let meeting_id = insert_echo_meeting(&engine);
    let doc_id = active_doc(&engine, &meeting_id)["id"].as_str().unwrap().to_string();

    // Real echo dedupe hides only the delayed microphone copy at 12.24 s.
    let dedupe = ok(&call(
        &engine,
        "transcript.dedupe",
        json!({"meetingId": meeting_id, "versionId": doc_id}),
    ))
    .clone();
    let dedupe_id = dedupe["id"].as_str().unwrap().to_string();
    run_job_now(&engine, &dedupe_id);
    assert_eq!(job_by_id(&engine, &meeting_id, &dedupe_id)["stage"], "complete");
    let segs = segments(&engine, &doc_id);
    let echo = segment(&segs, 7);
    assert_eq!(echo["id"], "seg-7");
    assert_eq!(echo["raw"], ECHO_TEXT);
    assert_eq!(echo["startMs"], 12_240);
    assert_eq!(echo["hiddenEcho"], true, "delayed mic copy must be hidden: {echo}");
    assert_eq!(echo["possibleEcho"], true, "echo: {echo}");
    assert_eq!(segment(&segs, 6)["hiddenEcho"], false, "remote copy stays visible");
    assert_eq!(segment(&segs, 5)["hiddenEcho"], false, "independent mic speech stays visible");
    // Audio tracks are untouched by dedupe.
    for track in ["microphone", "meeting"] {
        let path = engine
            .store
            .pcm_path(&meeting_id, shengji_domain::Track::parse(track).unwrap());
        assert_eq!(std::fs::metadata(&path).unwrap().len(), 2_688_000, "PCM {track} changed");
    }

    // Revision CAS on restore.
    let rev = active_doc_revision(&engine, &meeting_id);
    let stale = call_rev(
        &engine,
        "transcript.echo",
        json!({"meetingId": meeting_id, "versionId": doc_id, "segmentId": "seg-7", "restore": true}),
        rev - 1,
    );
    assert_eq!(err_code(&stale), "STALE_REVISION", "stale echo revision: {stale}");

    let restored = ok(&call_rev(
        &engine,
        "transcript.echo",
        json!({"meetingId": meeting_id, "versionId": doc_id, "segmentId": "seg-7", "restore": true}),
        rev,
    ))
    .clone();
    assert_eq!(restored["id"], doc_id);
    let rev = active_doc_revision(&engine, &meeting_id);
    let segs = segments(&engine, &doc_id);
    let echo = segment(&segs, 7);
    assert_eq!(echo["id"], "seg-7", "restore must keep the original segment id");
    assert_eq!(echo["startMs"], 12_240);
    assert_eq!(echo["hiddenEcho"], false, "restored row must be visible: {echo}");
    assert_eq!(echo["restored"], true, "echo: {echo}");
    assert_eq!(echo["possibleEcho"], true, "echo: {echo}");

    // Real minutes citing the restored row; the citation targets seg-7.
    let server = MockServer::start(vec![(200, echo_extraction())]);
    configure_remote_summary(&engine, &server, "mock-model", false);
    let (_minutes_job, minutes) = generate_minutes(&engine, &meeting_id, &doc_id);
    let citation_before = citation(&minutes, "T", 7).clone();
    assert_eq!(citation_before["targetId"], "seg-7", "citation: {citation_before}");
    assert_eq!(citation_before["timeMs"], 12_240, "citation: {citation_before}");
    assert_eq!(citation_before["status"], "valid", "citation: {citation_before}");
    assert_eq!(task_evidence(task_by_text(&minutes, "寄出样机"), "T", 7)["status"], "valid");

    // A rerun dedupe job blocks echo edits, then must keep the manual restore.
    let rerun = ok(&call(
        &engine,
        "transcript.dedupe",
        json!({"meetingId": meeting_id, "versionId": doc_id}),
    ))
    .clone();
    let busy = call_rev(
        &engine,
        "transcript.echo",
        json!({"meetingId": meeting_id, "versionId": doc_id, "segmentId": "seg-7", "restore": true}),
        rev,
    );
    assert_eq!(err_code(&busy), "BUSY", "echo during dedupe job: {busy}");
    let rerun_id = rerun["id"].as_str().unwrap().to_string();
    run_job_now(&engine, &rerun_id);
    assert_eq!(job_by_id(&engine, &meeting_id, &rerun_id)["stage"], "complete");
    let segs_after = segments(&engine, &doc_id);
    let echo_after = segment(&segs_after, 7);
    assert_eq!(echo_after["id"], "seg-7", "rerun must not renumber or replace the row");
    assert_eq!(echo_after["hiddenEcho"], false, "rerun must remember the restore: {echo_after}");
    assert_eq!(echo_after["restored"], true, "echo after rerun: {echo_after}");
    assert_eq!(echo_after["startMs"], 12_240);
    let minutes_after = ok(&call(&engine, "minutes.read", json!({"meetingId": meeting_id}))).clone();
    let citation_after = citation(&minutes_after, "T", 7);
    assert_eq!(
        citation_after["targetId"], "seg-7",
        "citation after rerun must still point at the original segment: {citation_after}"
    );
    assert_eq!(citation_after["status"], "valid", "citation: {citation_after}");
    assert_eq!(citation_after["timeMs"], 12_240, "citation: {citation_after}");
    assert_eq!(task_evidence(task_by_text(&minutes_after, "寄出样机"), "T", 7)["status"], "valid");

    // Hide/restore direction is symmetric for echo candidates; normal rows are
    // rejected so the port cannot hide arbitrary transcript rows.
    let rev = active_doc_revision(&engine, &meeting_id);
    let hidden = ok(&call_rev(
        &engine,
        "transcript.echo",
        json!({"meetingId": meeting_id, "versionId": doc_id, "segmentId": "seg-7", "restore": false}),
        rev,
    ))
    .clone();
    assert_eq!(hidden["id"], doc_id);
    let segs_hidden = segments(&engine, &doc_id);
    let echo_hidden = segment(&segs_hidden, 7);
    assert_eq!(echo_hidden["hiddenEcho"], true, "restore:false should hide echo: {echo_hidden}");
    assert_eq!(echo_hidden["restored"], false);
    let rev = active_doc_revision(&engine, &meeting_id);
    let rejected = call_rev(
        &engine,
        "transcript.echo",
        json!({"meetingId": meeting_id, "versionId": doc_id, "segmentId": "seg-1", "restore": true}),
        rev,
    );
    assert_eq!(err_code(&rejected), "INVALID_REQUEST", "non-echo restore: {rejected}");
    let rev = active_doc_revision(&engine, &meeting_id);
    let _ = ok(&call_rev(
        &engine,
        "transcript.echo",
        json!({"meetingId": meeting_id, "versionId": doc_id, "segmentId": "seg-7", "restore": true}),
        rev,
    ))
    .clone();
    assert_eq!(segment(&segments(&engine, &doc_id), 7)["hiddenEcho"], false);
    eprintln!("JOB-12 evidence: dedupe hides seg-7, echo restore keeps id/time, rerun preserves restore, minutes citation T7 still targets seg-7, hide/restore symmetric, non-echo rejected");
}

// ---------------------------------------------------------------------------
// JOB-05 (state machine): queued cancel, wrong attempt, committing guard,
// boot recovery does not auto-run cancelled jobs, failed/cancelled retry only
// ---------------------------------------------------------------------------

#[test]
fn jobs_cancel_state_machine_and_boot_recovery_do_not_auto_run() {
    let (engine, _lab) = make_engine("ops-jobs-cancel-guards");
    let meeting_id = import_mac(&engine);
    let doc_before = active_doc(&engine, &meeting_id);
    let timeline_before = ok(&call(&engine, "timeline.list", json!({"meetingId": meeting_id}))).clone();
    let minutes_before = ok(&call(&engine, "minutes.read", json!({"meetingId": meeting_id}))).clone();
    let title_before = open_meeting(&engine, &meeting_id)["meeting"]["title"].clone();

    let job = ok(&call(
        &engine,
        "meeting.title",
        json!({"meetingId": meeting_id, "allowOverwrite": true}),
    ))
    .clone();
    let job_id = job["id"].as_str().unwrap().to_string();

    // Attempt mismatch is rejected without changing the job.
    let wrong_attempt = call(
        &engine,
        "jobs.cancel",
        json!({"jobId": job_id, "attempt": 9}),
    );
    assert_eq!(err_code(&wrong_attempt), "STALE_REVISION", "{wrong_attempt}");
    assert_eq!(job_by_id(&engine, &meeting_id, &job_id)["stage"], "queued");

    // A job inside the commit gate cannot be cancelled.
    engine
        .store
        .write(|conn| {
            conn.execute(
                "UPDATE jobs SET stage='committing' WHERE id=?1",
                params![job_id],
            )
            .map_err(|e| Fault::new("DB", e.to_string()))?;
            Ok(())
        })
        .unwrap();
    let committing = call(
        &engine,
        "jobs.cancel",
        json!({"jobId": job_id, "attempt": 1}),
    );
    assert_eq!(err_code(&committing), "COMMITTING", "{committing}");
    assert_eq!(job_by_id(&engine, &meeting_id, &job_id)["stage"], "committing");
    engine
        .store
        .write(|conn| {
            conn.execute(
                "UPDATE jobs SET stage='queued' WHERE id=?1",
                params![job_id],
            )
            .map_err(|e| Fault::new("DB", e.to_string()))?;
            Ok(())
        })
        .unwrap();

    // Queued cancel enters `cancelling` (the UI shows "正在取消"), is
    // idempotent while cancelling, and a second cancel does not error.
    let cancelling = ok(&call(
        &engine,
        "jobs.cancel",
        json!({"jobId": job_id, "attempt": 1}),
    ))
    .clone();
    assert_eq!(cancelling["stage"], "cancelling", "{cancelling}");
    assert_eq!(cancelling["canCancel"], false);
    let again = ok(&call(
        &engine,
        "jobs.cancel",
        json!({"jobId": job_id, "attempt": 1}),
    ))
    .clone();
    assert_eq!(again["stage"], "cancelling", "cancel must be idempotent: {again}");

    // Boot recovery finishes the transition to cancelled; it must never put
    // the cancelled job back into the queue.
    shengji_engine::jobs::recover_stale_jobs(&engine.store).expect("recover stale jobs");
    let cancelled = job_by_id(&engine, &meeting_id, &job_id);
    assert_eq!(cancelled["stage"], "cancelled", "recovered job: {cancelled}");
    assert!(cancelled["error"].is_null(), "cancelled job error: {cancelled}");
    let queued = ok(&call(&engine, "jobs.get", json!({"meetingId": meeting_id})))
        .as_array()
        .unwrap()
        .iter()
        .filter(|j| j["stage"] == "queued")
        .count();
    assert_eq!(queued, 0, "cancelled job must not be auto-queued on boot");
    shengji_engine::jobs::recover_stale_jobs(&engine.store).expect("second recovery");
    assert_eq!(job_by_id(&engine, &meeting_id, &job_id)["stage"], "cancelled");
    let terminal_cancel = ok(&call(
        &engine,
        "jobs.cancel",
        json!({"jobId": job_id, "attempt": 1}),
    ))
    .clone();
    assert_eq!(terminal_cancel["stage"], "cancelled", "terminal cancel: {terminal_cancel}");

    // A cancelled job may be retried by the user; attempt increments and no
    // transcript, notes, minutes or title were touched by cancel/recovery.
    // JOB-06 retry validation requires a usable summary provider; this state
    // machine test has no local llama model installed, so point at the mock.
    let server = MockServer::start(vec![(200, "音箱配色评审会议".into())]);
    configure_remote_summary(&engine, &server, "mock-model", false);
    let retried = ok(&call(&engine, "jobs.retry", json!({"jobId": job_id}))).clone();
    assert_eq!(retried["stage"], "queued", "retried cancelled job: {retried}");
    assert_eq!(retried["attempt"], 2);
    assert!(retried["error"].is_null());
    assert_eq!(active_doc(&engine, &meeting_id), doc_before);
    assert_eq!(
        ok(&call(&engine, "timeline.list", json!({"meetingId": meeting_id}))),
        &timeline_before
    );
    assert_eq!(
        ok(&call(&engine, "minutes.read", json!({"meetingId": meeting_id}))),
        &minutes_before
    );
    assert_eq!(open_meeting(&engine, &meeting_id)["meeting"]["title"], title_before);
    eprintln!("JOB-05 state evidence: wrong attempt STALE_REVISION; committing COMMITTING; cancel->cancelling->recover->cancelled (not auto-queued); retry cancelled -> queued attempt 2; docs/notes/minutes/title untouched");
}

/// JOB-06 (draft reuse): a cancelled post job retried with `refresh=false`
/// reuses the existing active draft instead of re-transcribing, and does not
/// create a new version or touch notes/minutes.
#[test]
fn jobs_retry_cancelled_post_job_reuses_existing_draft() {
    let (engine, _lab) = make_engine("ops-jobs-retry-reuse");
    let meeting_id = import_mac(&engine);
    let doc_before = active_doc(&engine, &meeting_id);
    let doc_id = doc_before["id"].as_str().unwrap().to_string();
    let timeline_before = ok(&call(&engine, "timeline.list", json!({"meetingId": meeting_id}))).clone();
    let minutes_before = ok(&call(&engine, "minutes.read", json!({"meetingId": meeting_id}))).clone();

    let job = ok(&call(
        &engine,
        "jobs.enqueue",
        json!({"meetingId": meeting_id, "model": "senseVoice", "mode": "transcript", "refresh": false}),
    ))
    .clone();
    let job_id = job["id"].as_str().unwrap().to_string();
    assert_eq!(job["kind"], "post_meeting", "job: {job}");
    assert_eq!(job["model"], "senseVoice");

    let cancelling = ok(&call(
        &engine,
        "jobs.cancel",
        json!({"jobId": job_id, "attempt": 1}),
    ))
    .clone();
    assert_eq!(cancelling["stage"], "cancelling");
    shengji_engine::jobs::recover_stale_jobs(&engine.store).expect("recover");
    assert_eq!(job_by_id(&engine, &meeting_id, &job_id)["stage"], "cancelled");
    let retried = ok(&call(&engine, "jobs.retry", json!({"jobId": job_id}))).clone();
    assert_eq!(retried["stage"], "queued");
    assert_eq!(retried["attempt"], 2);
    run_job_now(&engine, &job_id);
    let done = job_by_id(&engine, &meeting_id, &job_id);
    assert_eq!(done["stage"], "complete", "retried post job: {done}");
    assert_eq!(done["attempt"], 2);
    assert!(done["error"].is_null());

    let doc_after = active_doc(&engine, &meeting_id);
    assert_eq!(doc_after["id"], doc_id, "refresh=false retry should reuse the existing draft");
    assert_eq!(doc_after["revision"], doc_before["revision"]);
    let doc_count: i64 = engine
        .store
        .read(|conn| {
            conn.query_row(
                "SELECT count(*) FROM docs WHERE meeting_id=?1 AND model='senseVoice'",
                params![meeting_id],
                |r| r.get(0),
            )
            .map_err(|e| Fault::new("DB", e.to_string()))
        })
        .unwrap();
    assert_eq!(doc_count, 1, "retry must not create a new draft version");
    assert_eq!(
        ok(&call(&engine, "timeline.list", json!({"meetingId": meeting_id}))),
        &timeline_before
    );
    assert_eq!(
        ok(&call(&engine, "minutes.read", json!({"meetingId": meeting_id}))),
        &minutes_before
    );
    eprintln!("JOB-06 reuse evidence: cancelled post job -> retry attempt 2 -> complete without new ASR/draft; existing draft/notes/minutes unchanged");
}

// ---------------------------------------------------------------------------
// Ignored: real audio device, real clipboard, recycle bin, real ASR/vision
// ---------------------------------------------------------------------------

fn insert_highlight(engine: &Arc<Engine>, meeting_id: &str, time_ms: i64, text: &str) -> String {
    let id = uuid::Uuid::new_v4().to_string();
    engine
        .store
        .write(|conn| {
            let ord: i64 = conn
                .query_row(
                    "SELECT coalesce(max(ord),0)+1 FROM entries WHERE meeting_id=?1",
                    params![meeting_id],
                    |r| r.get(0),
                )
                .map_err(|e| Fault::new("DB", e.to_string()))?;
            conn.execute(
                "INSERT INTO entries(id,meeting_id,time_ms,kind,body,revision,ord) VALUES(?1,?2,?3,'highlight',?4,1,?5)",
                params![id, meeting_id, time_ms, text, ord],
            )
            .map_err(|e| Fault::new("DB", e.to_string()))?;
            Ok(())
        })
        .unwrap();
    id
}

fn wait_until(mut check: impl FnMut() -> bool, timeout: Duration, what: &str) {
    let deadline = Instant::now() + timeout;
    loop {
        if check() {
            return;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// PLAY-02/03/05/07 with the real WASAPI output device and the two-track Mac
/// fixture. Covers track switching (paused/playing), seek clamping and last
/// write wins, 8 s/12 s tour ranges with clipping, manual-jump exit, single
/// highlight stop boundary and mutual exclusion with tour.
#[test]
#[ignore = "uses the real Windows WASAPI output device and plays the fixture audio"]
fn playback_commands_with_real_output_device() {
    let (engine, _lab) = make_engine("ops-playback");
    let meeting_id = import_mac(&engine);
    let detail = open_meeting(&engine, &meeting_id);
    let highlight = detail["timeline"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["kind"] == "highlight")
        .unwrap()
        .clone();
    let highlight_id = highlight["id"].as_str().unwrap().to_string();
    assert_eq!(highlight["timeMs"], 12_000, "fixture highlight: {highlight}");
    let early_hl = insert_highlight(&engine, &meeting_id, 3_000, "早重点");
    let late_hl = insert_highlight(&engine, &meeting_id, 26_000, "晚重点");
    let all_ids = vec![early_hl.clone(), highlight_id.clone(), late_hl.clone()];

    // PLAY-02 / PLAY-03 baseline: start, advance, pause.
    let player = ok(&call(
        &engine,
        "play.start",
        json!({"meetingId": meeting_id, "track": "microphone", "positionMs": 1000}),
    ))
    .clone();
    assert_eq!(player["id"], "player-main", "player: {player}");
    assert_eq!(player["track"], "microphone");
    assert_eq!(player["playing"], true);
    assert_eq!(player["durationMs"], 28_000);
    let p0 = player["positionMs"].as_i64().unwrap();
    assert!((900..=1300).contains(&p0), "start position: {player}");
    wait_until(
        || {
            let st = ok(&call(&engine, "play.status", json!({}))).clone();
            st["positionMs"].as_i64().unwrap_or(0) > p0 + 150
        },
        Duration::from_secs(4),
        "playback to advance",
    );
    let status = ok(&call(&engine, "play.status", json!({}))).clone();
    assert_eq!(status["playing"], true, "status after start: {status}");
    let paused = ok(&call(
        &engine,
        "play.toggle",
        json!({"playerId": "player-main", "playing": false}),
    ))
    .clone();
    assert_eq!(paused["playing"], false, "paused: {paused}");
    let frozen = paused["positionMs"].as_i64().unwrap();
    std::thread::sleep(Duration::from_millis(250));
    let still = ok(&call(&engine, "play.status", json!({}))).clone();
    assert_eq!(still["playing"], false);
    assert!(
        (still["positionMs"].as_i64().unwrap() - frozen).abs() <= 60,
        "paused position drifted: frozen={frozen}, still={still}"
    );

    // PLAY-03: seek while paused keeps paused; last drag wins; 0/end clamp;
    // negative and stale player ids are rejected.
    let seek_a = ok(&call(
        &engine,
        "play.seek",
        json!({"playerId": "player-main", "positionMs": 5000}),
    ))
    .clone();
    assert_eq!(seek_a["positionMs"], 5000);
    assert_eq!(seek_a["playing"], false);
    let seek_b = ok(&call(
        &engine,
        "play.seek",
        json!({"playerId": "player-main", "positionMs": 9000}),
    ))
    .clone();
    assert_eq!(seek_b["positionMs"], 9000, "last seek must win: {seek_b}");
    let seek_end = ok(&call(
        &engine,
        "play.seek",
        json!({"playerId": "player-main", "positionMs": 999_999}),
    ))
    .clone();
    assert_eq!(seek_end["positionMs"], 28_000, "seek must clamp to end: {seek_end}");
    let seek_zero = ok(&call(
        &engine,
        "play.seek",
        json!({"playerId": "player-main", "positionMs": 0}),
    ))
    .clone();
    assert_eq!(seek_zero["positionMs"], 0);
    let negative = call(
        &engine,
        "play.seek",
        json!({"playerId": "player-main", "positionMs": -1}),
    );
    assert_eq!(err_code(&negative), "INVALID_REQUEST", "{negative}");
    let ghost = call(
        &engine,
        "play.seek",
        json!({"playerId": "ghost-player", "positionMs": 100}),
    );
    assert_eq!(err_code(&ghost), "STALE_REVISION", "{ghost}");

    // Seek while playing keeps playing.
    ok(&call(
        &engine,
        "play.toggle",
        json!({"playerId": "player-main", "playing": true}),
    ));
    let seek_playing = ok(&call(
        &engine,
        "play.seek",
        json!({"playerId": "player-main", "positionMs": 4000}),
    ))
    .clone();
    assert_eq!(seek_playing["playing"], true, "seek must keep playing: {seek_playing}");

    // PLAY-02: switch track while playing keeps playing and stays near the
    // same time; switch while paused keeps paused.
    let before_switch = ok(&call(&engine, "play.status", json!({})))["positionMs"]
        .as_i64()
        .unwrap();
    let switched = ok(&call(
        &engine,
        "play.track",
        json!({"playerId": "player-main", "track": "meeting"}),
    ))
    .clone();
    assert_eq!(switched["track"], "meeting", "switched: {switched}");
    assert_eq!(switched["playing"], true, "track switch must keep playing: {switched}");
    assert_eq!(switched["durationMs"], 28_000);
    assert!(
        (switched["positionMs"].as_i64().unwrap() - before_switch).abs() <= 700,
        "track switch should stay near the same time: before={before_switch}, after={switched}"
    );
    ok(&call(
        &engine,
        "play.toggle",
        json!({"playerId": "player-main", "playing": false}),
    ));
    let seek3 = ok(&call(
        &engine,
        "play.seek",
        json!({"playerId": "player-main", "positionMs": 3000}),
    ))
    .clone();
    assert_eq!(seek3["positionMs"], 3000);
    let paused_switch = ok(&call(
        &engine,
        "play.track",
        json!({"playerId": "player-main", "track": "microphone"}),
    ))
    .clone();
    assert_eq!(paused_switch["track"], "microphone");
    assert_eq!(paused_switch["playing"], false, "track switch must keep paused: {paused_switch}");
    assert!((paused_switch["positionMs"].as_i64().unwrap() - 3000).abs() <= 60);

    // PLAY-07: a single highlight plays from its review range. The fixture
    // highlight at 12 s has range [4000, 24000]; start there, then prove the
    // stopMs boundary with a short tail window so the test does not wait 20 s.
    let single = ok(&call(
        &engine,
        "play.start",
        json!({"meetingId": meeting_id, "track": "meeting", "positionMs": 4000, "stopMs": 24000}),
    ))
    .clone();
    assert_eq!(single["playing"], true, "single highlight: {single}");
    assert_eq!(single["track"], "meeting");
    assert!(single["tourIndex"].is_null(), "single replay is not a tour: {single}");
    ok(&call(
        &engine,
        "play.toggle",
        json!({"playerId": "player-main", "playing": false}),
    ));
    let stop_start = ok(&call(
        &engine,
        "play.start",
        json!({"meetingId": meeting_id, "track": "meeting", "positionMs": 23600, "stopMs": 24000}),
    ))
    .clone();
    assert_eq!(stop_start["playing"], true);
    wait_until(
        || {
            let st = ok(&call(&engine, "play.status", json!({}))).clone();
            st["playing"].as_bool() == Some(false)
        },
        Duration::from_secs(6),
        "single highlight playback to stop at stopMs",
    );
    let stopped = ok(&call(&engine, "play.status", json!({}))).clone();
    assert!(
        (stopped["positionMs"].as_i64().unwrap() - 24_000).abs() <= 80,
        "playback must stop at stopMs: {stopped}"
    );

    // PLAY-05: empty entryIds selects all highlights, sorted by time; ranges
    // are clipped to [0, 15000], [4000, 24000], [18000, 28000].
    let tour = ok(&call(
        &engine,
        "play.tour",
        json!({"meetingId": meeting_id, "entryIds": [], "action": "start"}),
    ))
    .clone();
    assert_eq!(tour["playing"], true, "tour: {tour}");
    assert_eq!(tour["tourIndex"], 0, "tour starts at the first highlight: {tour}");
    assert_eq!(tour["positionMs"], 0, "3 s highlight starts at 0: {tour}");
    let next1 = ok(&call(
        &engine,
        "play.tour",
        json!({"meetingId": meeting_id, "entryIds": all_ids, "action": "next"}),
    ))
    .clone();
    assert_eq!(next1["tourIndex"], 1, "next: {next1}");
    assert_eq!(next1["positionMs"], 4000, "12 s highlight starts at 4 s: {next1}");
    let next2 = ok(&call(
        &engine,
        "play.tour",
        json!({"meetingId": meeting_id, "entryIds": all_ids, "action": "next"}),
    ))
    .clone();
    assert_eq!(next2["tourIndex"], 2, "next: {next2}");
    assert_eq!(next2["positionMs"], 18_000, "26 s highlight starts at 18 s: {next2}");
    let next3 = ok(&call(
        &engine,
        "play.tour",
        json!({"meetingId": meeting_id, "entryIds": all_ids, "action": "next"}),
    ))
    .clone();
    assert_eq!(next3["tourIndex"], 2, "next must clamp at the last highlight: {next3}");
    let prev = ok(&call(
        &engine,
        "play.tour",
        json!({"meetingId": meeting_id, "entryIds": all_ids, "action": "previous"}),
    ))
    .clone();
    assert_eq!(prev["tourIndex"], 1, "previous: {prev}");
    assert_eq!(prev["positionMs"], 4000);

    // End clipping: the 26 s highlight starts at 18 s and its range ends at
    // the 28 s recording boundary, so playing it must stop at 28000 ms.
    let late_tour = ok(&call(
        &engine,
        "play.tour",
        json!({"meetingId": meeting_id, "entryIds": [late_hl], "action": "start"}),
    ))
    .clone();
    assert_eq!(late_tour["tourIndex"], 0);
    assert_eq!(late_tour["positionMs"], 18_000, "late highlight starts at 18 s: {late_tour}");
    wait_until(
        || {
            let st = ok(&call(&engine, "play.status", json!({}))).clone();
            st["playing"].as_bool() == Some(false)
        },
        Duration::from_secs(16),
        "tour playback to stop at the recording end",
    );
    let tour_end = ok(&call(&engine, "play.status", json!({}))).clone();
    assert!(
        (tour_end["positionMs"].as_i64().unwrap() - 28_000).abs() <= 80,
        "tour range must be clipped to the recording end: {tour_end}"
    );

    // User seeking manually ends the tour (and keeps playing state).
    let manual = ok(&call(
        &engine,
        "play.seek",
        json!({"playerId": "player-main", "positionMs": 7000}),
    ))
    .clone();
    assert!(manual["tourIndex"].is_null(), "manual seek must end the tour: {manual}");
    assert_eq!(manual["positionMs"], 7000);

    // Starting a tour then a single-highlight replay: the two are mutually
    // exclusive, and an explicit stop ends playback.
    let tour2 = ok(&call(
        &engine,
        "play.tour",
        json!({"meetingId": meeting_id, "entryIds": all_ids, "action": "start"}),
    ))
    .clone();
    assert_eq!(tour2["tourIndex"], 0);
    let single_over_tour = ok(&call(
        &engine,
        "play.start",
        json!({"meetingId": meeting_id, "track": "meeting", "positionMs": 4000, "stopMs": 24000}),
    ))
    .clone();
    assert!(
        single_over_tour["tourIndex"].is_null(),
        "single highlight replay must end the tour: {single_over_tour}"
    );
    let stop_tour = ok(&call(
        &engine,
        "play.tour",
        json!({"meetingId": meeting_id, "entryIds": all_ids, "action": "stop"}),
    ))
    .clone();
    assert_eq!(stop_tour["playing"], false, "tour stop: {stop_tour}");
    assert!(stop_tour["tourIndex"].is_null());

    // No highlights left -> the tour cannot start.
    let timeline = ok(&call(&engine, "timeline.list", json!({"meetingId": meeting_id}))).clone();
    for entry in timeline.as_array().unwrap().iter().filter(|e| e["kind"] == "highlight") {
        let removed = ok(&call(
            &engine,
            "timeline.remove",
            json!({"meetingId": meeting_id, "entryId": entry["id"]}),
        ))
        .clone();
        assert!(removed["token"].is_string(), "remove highlight: {removed}");
    }
    let empty_tour = call(
        &engine,
        "play.tour",
        json!({"meetingId": meeting_id, "entryIds": [], "action": "start"}),
    );
    assert_eq!(err_code(&empty_tour), "NOT_FOUND", "tour without highlights: {empty_tour}");
    assert!(err_message(&empty_tour).contains("重点"), "{empty_tour}");

    // PLAY-02 single-track meeting: meeting.tracks exposes only the available
    // track and switching to a missing track is rejected.
    let single_meeting = import_manual_audio(&engine, &fixtures().join("review.wav"));
    let single_detail = open_meeting(&engine, &single_meeting);
    assert_eq!(
        single_detail["meeting"]["tracks"],
        json!(["microphone"]),
        "single-track meeting: {}",
        single_detail["meeting"]
    );
    let single_player = ok(&call(
        &engine,
        "play.start",
        json!({"meetingId": single_meeting, "track": "microphone", "positionMs": 0}),
    ))
    .clone();
    assert_eq!(single_player["meetingId"], single_meeting);
    let missing_track = call(
        &engine,
        "play.track",
        json!({"playerId": "player-main", "track": "meeting"}),
    );
    assert_eq!(err_code(&missing_track), "ASSET_MISSING", "{missing_track}");
    let no_player = {
        let second = make_engine("ops-playback-no-player");
        let res = call(
            &second.0,
            "play.seek",
            json!({"playerId": "player-main", "positionMs": 100}),
        );
        (err_code(&res), err_message(&res))
    };
    assert_eq!(no_player.0, "NOT_FOUND", "seek without player: {}", no_player.1);

    // Stop playback cleanly before dropping the engine.
    ok(&call(
        &engine,
        "play.toggle",
        json!({"playerId": "player-main", "playing": false}),
    ));
    assert_eq!(
        ok(&call(&engine, "play.status", json!({})))["playing"],
        false,
        "playback must be stopped at the end of the test"
    );
    eprintln!("PLAY-02/03/05/07 evidence: real output device advanced/paused, seek clamp+last-wins, track switch preserves state, single highlight stopMs boundary + tour mutual exclusion, tour 8s/12s ranges clipped, no-highlight NOT_FOUND, single-track missing track ASSET_MISSING");
}

fn read_clipboard() -> String {
    let script = "[Console]::OutputEncoding=[System.Text.Encoding]::UTF8; [Console]::Out.Write((Get-Clipboard -Raw))";
    let out = std::process::Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", script])
        .output()
        .expect("run powershell to read clipboard");
    assert!(
        out.status.success(),
        "clipboard read failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).expect("clipboard is not UTF-8")
}

fn clipboard_format_report() -> String {
    let script = r#"
Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class SjjClipCheck {
  [DllImport("user32.dll")] public static extern bool IsClipboardFormatAvailable(uint f);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern uint RegisterClipboardFormat(string s);
  public static string Check() {
    uint html = RegisterClipboardFormat("HTML Format");
    uint rtf = RegisterClipboardFormat("Rich Text Format");
    return String.Format("unicode={0};html={1};rtf={2};bitmap={3};dib={4}",
      IsClipboardFormatAvailable(13), IsClipboardFormatAvailable(html), IsClipboardFormatAvailable(rtf),
      IsClipboardFormatAvailable(2), IsClipboardFormatAvailable(8));
  }
}
'@
[Console]::Out.Write([SjjClipCheck]::Check())
"#;
    let out = std::process::Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", script])
        .output()
        .expect("run powershell clipboard format check");
    assert!(
        out.status.success(),
        "format check failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// LIB-11: real system clipboard writes for title/transcript (corrected and
/// raw)/single sentence/note/minutes; clipboard contains only plain Unicode
/// text (no HTML/RTF/image formats) and raw never contains corrected text.
#[test]
#[ignore = "writes the real Windows system clipboard"]
fn clipboard_copy_writes_plain_text_formats() {
    let (engine, _lab) = make_engine("ops-clipboard-real");
    let meeting_id = import_mac(&engine);
    let title = open_meeting(&engine, &meeting_id)["meeting"]["title"]
        .as_str()
        .unwrap()
        .to_string();
    let doc = active_doc(&engine, &meeting_id);
    let doc_id = doc["id"].as_str().unwrap().to_string();
    let segments_before = segments(&engine, &doc_id);

    // Replace one word so raw and corrected differ.
    let preview = ok(&call(
        &engine,
        "text.preview",
        json!({"versionId": doc_id, "search": "音箱", "replacement": "音响", "caseSensitive": true, "wholeWords": false}),
    ))
    .clone();
    assert!(preview["count"].as_u64().unwrap() >= 1, "preview: {preview}");
    let applied = ok(&call(
        &engine,
        "text.apply",
        json!({"versionId": doc_id, "token": preview["token"], "confirm": true}),
    ))
    .clone();
    assert_eq!(applied["id"], doc_id);
    let segments_after = segments(&engine, &doc_id);
    let raw_joined = segments_before
        .iter()
        .map(|s| s["raw"].as_str().unwrap().to_string())
        .collect::<Vec<_>>()
        .join("\n");
    let names: std::collections::HashMap<String, String> = doc["speakers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| {
            (
                s["id"].as_str().unwrap().to_string(),
                s["name"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    let corrected_expected = segments_after
        .iter()
        .map(|s| {
            let name = s["speakerId"]
                .as_str()
                .and_then(|id| names.get(id))
                .cloned()
                .unwrap_or_else(|| "待确认".into());
            format!(
                "[{}] {} · {}  {}",
                shengji_engine::util::clock_text(s["startMs"].as_i64().unwrap()),
                name,
                if s["track"] == "meeting" { "会议声音" } else { "内置麦克风" },
                s["display"].as_str().unwrap()
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    assert_ne!(corrected_expected, raw_joined, "raw and corrected should differ after replacement");
    assert!(corrected_expected.contains("音响"));
    assert!(!raw_joined.contains("音响"));

    // Title.
    let _ = ok(&call(
        &engine,
        "clipboard.copy",
        json!({"kind": "title", "meetingId": meeting_id}),
    ))
    .clone();
    assert_eq!(read_clipboard(), title, "title clipboard");

    // Corrected transcript (visible segments with time/speaker/track).
    let _ = ok(&call(
        &engine,
        "clipboard.copy",
        json!({"kind": "corrected", "meetingId": meeting_id}),
    ))
    .clone();
    assert_eq!(read_clipboard(), corrected_expected, "corrected clipboard");
    let formats = clipboard_format_report();
    assert_eq!(
        formats, "unicode=True;html=False;rtf=False;bitmap=False;dib=False",
        "clipboard must be plain Unicode text only: {formats}"
    );

    // Raw transcript must remain the un-corrected source text.
    let _ = ok(&call(
        &engine,
        "clipboard.copy",
        json!({"kind": "raw", "meetingId": meeting_id}),
    ))
    .clone();
    let raw_clip = read_clipboard();
    assert_eq!(raw_clip, raw_joined, "raw clipboard must not be the corrected draft");
    assert!(!raw_clip.contains("音响"), "raw clipboard leaked the correction");

    // Single sentence (sentence context menu uses corrected + targetId).
    let first_id = segments_after[0]["id"].as_str().unwrap().to_string();
    let _ = ok(&call(
        &engine,
        "clipboard.copy",
        json!({"kind": "corrected", "meetingId": meeting_id, "targetId": first_id}),
    ))
    .clone();
    assert_eq!(
        read_clipboard(),
        segments_after[0]["display"].as_str().unwrap(),
        "single sentence clipboard"
    );

    // Note keeps line breaks.
    let timeline = ok(&call(&engine, "timeline.list", json!({"meetingId": meeting_id}))).clone();
    let note = timeline
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["kind"] == "note")
        .unwrap()
        .clone();
    let note_id = note["id"].as_str().unwrap().to_string();
    let edited = ok(&call(
        &engine,
        "timeline.edit",
        json!({"meetingId": meeting_id, "entryId": note_id, "text": "第一行\n第二行"}),
    ))
    .clone();
    assert_eq!(edited["text"], "第一行\n第二行");
    let _ = ok(&call(
        &engine,
        "clipboard.copy",
        json!({"kind": "note", "meetingId": meeting_id, "targetId": note_id}),
    ))
    .clone();
    assert_eq!(read_clipboard(), "第一行\n第二行", "note clipboard must keep line breaks");

    // Minutes Markdown (imported Mac minutes exist for this fixture).
    let minutes = ok(&call(&engine, "minutes.read", json!({"meetingId": meeting_id}))).clone();
    let markdown = minutes["markdown"].as_str().unwrap().to_string();
    let _ = ok(&call(
        &engine,
        "clipboard.copy",
        json!({"kind": "minutes", "meetingId": meeting_id}),
    ))
    .clone();
    assert_eq!(read_clipboard(), markdown, "minutes clipboard");
    // Explicit summary id selects the same (only) version.
    let summary_id = minutes["id"].as_str().unwrap().to_string();
    let _ = ok(&call(
        &engine,
        "clipboard.copy",
        json!({"kind": "minutes", "meetingId": meeting_id, "targetId": summary_id}),
    ))
    .clone();
    assert_eq!(read_clipboard(), markdown, "minutes with summaryId");
    eprintln!("LIB-11 evidence: title/corrected/raw/sentence/note/minutes written to real clipboard; formats={formats}; raw never substitutes corrected text");
}

/// LIB-13 (real): confirmed trash moves the meeting folder to the recycle bin,
/// removes it from lists, deletes the archive row, but never deletes the
/// external archive Markdown.
#[test]
#[ignore = "moves the fixture meeting folder into the real Windows recycle bin"]
fn meeting_trash_moves_to_recycle_bin_and_keeps_archive() {
    let (engine, lab) = make_engine("ops-trash-real");
    let meeting_id = import_mac(&engine);
    let archive_dir = lab.join("archive-out");
    std::fs::create_dir_all(&archive_dir).unwrap();
    let grant = engine.register_grant(&archive_dir, "archive");
    let archived = ok(&call(
        &engine,
        "archive.folder",
        json!({"folderGrant": grant, "syncMeetingId": meeting_id}),
    ))
    .clone();
    assert_eq!(archived["status"], "synced", "archive: {archived}");
    let archive_file = PathBuf::from(archived["path"].as_str().unwrap());
    assert!(archive_file.exists());
    let archive_bytes = std::fs::read(&archive_file).unwrap();
    assert_eq!(
        archive_status(&engine, &meeting_id).as_deref(),
        Some("synced"),
        "archive row before trash"
    );
    let meeting_dir = engine.store.meeting_dir(&meeting_id);
    assert!(meeting_dir.exists());

    let trashed = ok(&call(
        &engine,
        "meeting.trash",
        json!({"meetingId": meeting_id, "confirm": true}),
    ))
    .clone();
    assert_eq!(trashed["accepted"], true, "trash: {trashed}");
    let list = ok(&call(&engine, "meeting.list", json!({"offset": 0, "limit": 25}))).clone();
    assert_eq!(list["items"].as_array().unwrap().len(), 0, "trashed meeting still listed: {list}");
    let opened = call(&engine, "meeting.open", json!({"meetingId": meeting_id}));
    assert_eq!(err_code(&opened), "NOT_FOUND", "trashed meeting opened: {opened}");
    assert_eq!(
        archive_status(&engine, &meeting_id),
        None,
        "trash must delete the archive mapping row"
    );
    assert!(
        !meeting_dir.exists(),
        "meeting folder should have been moved to the recycle bin: {}",
        meeting_dir.display()
    );
    assert!(archive_file.exists(), "external archive Markdown must not be deleted");
    assert_eq!(
        std::fs::read(&archive_file).unwrap(),
        archive_bytes,
        "external archive Markdown must not be rewritten on trash"
    );
    let reveal = call(
        &engine,
        "shell.reveal",
        json!({"kind": "meeting", "meetingId": meeting_id}),
    );
    assert_eq!(err_code(&reveal), "NOT_FOUND", "reveal trashed meeting: {reveal}");
    let twice = call(
        &engine,
        "meeting.trash",
        json!({"meetingId": meeting_id, "confirm": true}),
    );
    assert_eq!(err_code(&twice), "NOT_FOUND", "second trash: {twice}");
    eprintln!("LIB-13 evidence: confirmed trash -> folder moved to recycle bin, list/open/archive row removed, archive file preserved byte-for-byte ({} bytes)", archive_bytes.len());
}

/// JOB-05 (running): cancel a real SenseVoice post job while it is
/// transcribing; the old draft, notes and minutes must be preserved and no new
/// version may be committed.
#[test]
#[ignore = "runs the real SenseVoice worker and cancels it mid-transcription"]
fn jobs_cancel_running_worker_preserves_old_documents() {
    let (engine, _lab) = make_engine("ops-jobs-cancel-running");
    let meeting_id = import_mac(&engine);
    let doc_before = active_doc(&engine, &meeting_id);
    let doc_id_before = doc_before["id"].as_str().unwrap().to_string();
    let timeline_before = ok(&call(&engine, "timeline.list", json!({"meetingId": meeting_id}))).clone();
    let minutes_before = ok(&call(&engine, "minutes.read", json!({"meetingId": meeting_id}))).clone();
    let doc_count_before: i64 = engine
        .store
        .read(|conn| {
            conn.query_row(
                "SELECT count(*) FROM docs WHERE meeting_id=?1 AND model='senseVoice'",
                params![meeting_id],
                |r| r.get(0),
            )
            .map_err(|e| Fault::new("DB", e.to_string()))
        })
        .unwrap();

    let job = ok(&call(
        &engine,
        "jobs.enqueue",
        json!({"meetingId": meeting_id, "model": "senseVoice", "mode": "transcript", "refresh": true}),
    ))
    .clone();
    let job_id = job["id"].as_str().unwrap().to_string();
    let worker_engine = engine.clone();
    let worker_job = job_id.clone();
    let handle = std::thread::spawn(move || {
        worker::run_job(&worker_engine, &worker_job).expect("worker");
    });
    wait_until(
        || {
            let j = job_by_id(&engine, &meeting_id, &job_id);
            matches!(
                j["stage"].as_str().unwrap_or(""),
                "transcribing" | "localSpeakers" | "normalizing"
            )
        },
        Duration::from_secs(30),
        "post job to reach transcription",
    );
    let running = job_by_id(&engine, &meeting_id, &job_id);
    let attempt = running["attempt"].as_u64().unwrap();
    let cancelling = ok(&call(
        &engine,
        "jobs.cancel",
        json!({"jobId": job_id, "attempt": attempt}),
    ))
    .clone();
    assert!(
        matches!(cancelling["stage"].as_str(), Some("cancelling") | Some("cancelled")),
        "running cancel: {cancelling}"
    );
    handle.join().expect("worker thread");
    let final_job = job_by_id(&engine, &meeting_id, &job_id);
    assert_eq!(final_job["stage"], "cancelled", "cancelled job: {final_job}");
    assert!(final_job["error"].is_null(), "cancelled job error: {final_job}");

    // Old transcript, notes and minutes are untouched and no new version was
    // committed by the cancelled worker.
    let doc_after = active_doc(&engine, &meeting_id);
    assert_eq!(doc_after["id"], doc_id_before, "active draft changed after cancel");
    assert_eq!(doc_after["revision"], doc_before["revision"]);
    let doc_count_after: i64 = engine
        .store
        .read(|conn| {
            conn.query_row(
                "SELECT count(*) FROM docs WHERE meeting_id=?1 AND model='senseVoice'",
                params![meeting_id],
                |r| r.get(0),
            )
            .map_err(|e| Fault::new("DB", e.to_string()))
        })
        .unwrap();
    assert_eq!(doc_count_after, doc_count_before, "cancelled job committed a new draft");
    assert_eq!(
        ok(&call(&engine, "timeline.list", json!({"meetingId": meeting_id}))),
        &timeline_before,
        "notes/timeline changed after cancel"
    );
    assert_eq!(
        ok(&call(&engine, "minutes.read", json!({"meetingId": meeting_id}))),
        &minutes_before,
        "minutes changed after cancel"
    );
    assert_eq!(segments(&engine, &doc_id_before).len(), 8);
    eprintln!("JOB-05 running evidence: cancelled during transcription; final stage=cancelled; old draft/notes/minutes unchanged; no new doc version");
}

/// AI-10 (local): vision.analyze drives real Windows OCR and the bundled local
/// Qwen3-VL model, stores OCR and description separately, and completes the job.
// Kept alphabetically last among the ignored tests: running the local
// llama-server teardown immediately before the remote-OCR ignored test in the
// same test process triggers a Windows OCR access violation; each test passes
// when run on its own, and production runs each job in its own worker process.
#[test]
#[ignore = "runs real Windows OCR plus the local Qwen3-VL vision model"]
fn vision_local_ocr_and_qwen_vision() {
    let (engine, _lab) = make_engine("ops-vision-local");
    shengji_platform::system::init_com_mta();
    install_local_models(&engine);
    let meeting_id = import_mac(&engine);
    let detail = open_meeting(&engine, &meeting_id);
    let timeline = detail["timeline"].as_array().unwrap().clone();
    let screenshot = timeline.iter().find(|e| e["kind"] == "screenshot").unwrap().clone();
    let entry_id = screenshot["id"].as_str().unwrap().to_string();
    let before = open_meeting(&engine, &meeting_id);

    let job = ok(&call(
        &engine,
        "vision.analyze",
        json!({"meetingId": meeting_id, "entryId": entry_id, "sendOriginal": true}),
    ))
    .clone();
    assert_eq!(job["kind"], "vision", "job: {job}");
    let job_id = job["id"].as_str().unwrap().to_string();
    run_job_now(&engine, &job_id);
    let done = job_by_id(&engine, &meeting_id, &job_id);
    assert_eq!(done["stage"], "complete", "local vision job: {done}");

    let (ocr, description, vision_engine) = read_attachment(&engine, &meeting_id);
    let ocr = ocr.expect("Windows OCR must be stored");
    assert!(
        ocr.contains("随行音箱") || ocr.contains("配色提案"),
        "OCR missing fixture words: {ocr}"
    );
    let description = description.expect("local Qwen3-VL description must be stored");
    assert!(
        description.chars().count() >= 4,
        "local vision description too short: {description:?}"
    );
    assert_eq!(
        vision_engine.as_deref(),
        Some("qwen3-vl-local"),
        "vision engine label"
    );
    let after = open_meeting(&engine, &meeting_id);
    assert_eq!(after["timeline"], before["timeline"], "vision analysis must not change entries");
    eprintln!("AI-10 local evidence: vision job complete; OCR={} chars; description={} chars; engine=qwen3-vl-local", ocr.chars().count(), description.chars().count());
    eprintln!("AI-10 local description: {description}");
}

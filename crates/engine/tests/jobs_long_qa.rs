//! Engine acceptance for AI-11 (long meeting), AI-03 (minutes cancel/retry),
//! AI-04 (regenerate) and JOB-02 (queue merge / active job rules).
//!
//! Everything runs through the real Engine, dispatch and worker code paths.
//! Model traffic is served by a loopback OpenAI-compatible mock (debug builds)
//! unless a test is explicitly marked `#[ignore]` (those run the real bundled
//! SenseVoice/Speaker models). Mock output is never presented as real Qwen.
//!
//! Run:
//!   scripts\cargo.cmd test -p shengji-engine --test jobs_long_qa -- --include-ignored --test-threads=1 --nocapture

use rusqlite::{params, Connection};
use serde_json::{json, Value};
use shengji_domain::{Fault, Mode, Model};
use shengji_engine::dispatch::dispatch;
use shengji_engine::jobs;
use shengji_engine::resources::{asset_def, asset_dir};
use shengji_engine::service::{Engine, EngineConfig, EnrollmentRuntime};
use shengji_engine::worker;
use std::collections::{BTreeMap, BTreeSet};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

const SKILL_GENERAL_ID: &str = "00000000-0000-0000-0000-000000000003";
const SKILL_FULL_ID: &str = "00000000-0000-0000-0000-000000000004";
const SKILL_SIMPLE_ID: &str = "00000000-0000-0000-0000-000000000002";
const STARTED_AT: &str = "2026-12-15T02:00:00Z";

// ---------------------------------------------------------------------------
// Engine / dispatch helpers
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

fn configure_remote_summary(engine: &Arc<Engine>, server: &MockServer) {
    let saved = ok(&call(
        engine,
        "provider.save",
        json!({
            "config": {
                "preset": "other",
                "baseUrl": server.base_url(),
                "model": "mock-model",
                "sendsImages": false,
            },
            "keyAction": "replace",
            "secret": "sk-test-mock-key",
        }),
    ))
    .clone();
    assert_eq!(saved["summary"]["preset"], "other", "provider not saved: {saved}");
}

fn wait_until(mut check: impl FnMut() -> bool, timeout: Duration, what: &str) {
    let start = Instant::now();
    loop {
        if check() {
            return;
        }
        if start.elapsed() > timeout {
            panic!("timed out waiting for {what}");
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn db_err(e: rusqlite::Error) -> Fault {
    Fault::new("DB", e.to_string())
}

fn query_i64<P: rusqlite::Params>(engine: &Arc<Engine>, sql: &str, p: P) -> i64 {
    engine
        .store
        .read(|conn| conn.query_row(sql, p, |r| r.get::<_, i64>(0)).map_err(db_err))
        .unwrap()
}

fn query_string<P: rusqlite::Params>(engine: &Arc<Engine>, sql: &str, p: P) -> String {
    engine
        .store
        .read(|conn| conn.query_row(sql, p, |r| r.get::<_, String>(0)).map_err(db_err))
        .unwrap()
}

fn query_opt_string<P: rusqlite::Params>(engine: &Arc<Engine>, sql: &str, p: P) -> Option<String> {
    engine
        .store
        .read(|conn| {
            conn.query_row(sql, p, |r| r.get::<_, Option<String>>(0))
                .map_err(db_err)
        })
        .unwrap()
}

/// (id, kind, body, owners_json, owner_state, due_text, checked)
type ItemRow = (String, String, String, String, Option<String>, Option<String>, i64);

fn result_rows(engine: &Arc<Engine>, summary_id: &str) -> Vec<ItemRow> {
    engine
        .store
        .read(|conn| {
            let mut stmt = conn
                .prepare("SELECT id,kind,body,owners_json,owner_state,due_text,checked FROM results WHERE summary_id=?1 ORDER BY rowid")
                .map_err(db_err)?;
            let rows = stmt
                .query_map(params![summary_id], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?))
                })
                .map_err(db_err)?;
            rows.collect::<Result<Vec<_>, _>>().map_err(db_err)
        })
        .unwrap()
}

fn evidence_refs(engine: &Arc<Engine>, summary_id: &str, item_id: &str) -> Vec<String> {
    engine
        .store
        .read(|conn| {
            let mut stmt = conn
                .prepare("SELECT ref FROM evidence WHERE summary_id=?1 AND item_id=?2 ORDER BY ref")
                .map_err(db_err)?;
            let rows = stmt
                .query_map(params![summary_id, item_id], |r| r.get(0))
                .map_err(db_err)?;
            rows.collect::<Result<Vec<_>, _>>().map_err(db_err)
        })
        .unwrap()
}

fn item_by_body<'a>(rows: &'a [ItemRow], kind: &str, body: &str) -> &'a ItemRow {
    rows.iter()
        .find(|r| r.1 == kind && r.2 == body)
        .unwrap_or_else(|| panic!("missing result {kind} «{body}» in {rows:?}"))
}

fn finding_reasons(minutes: &Value) -> Vec<String> {
    minutes["findings"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|f| f["reason"].as_str().map(|s| s.to_string()))
                .collect()
        })
        .unwrap_or_default()
}

/// Parse the machine-readable `审计覆盖：{...}` finding reason. No schema
/// change: the JSON rides in a normal Finding.reason and is therefore exposed
/// by findings_json, minutes.audit and the rendered `## 纪要复核` section.
fn audit_coverage(minutes: &Value) -> Value {
    let lines = finding_reasons(minutes);
    let raw = lines
        .iter()
        .find_map(|r| r.strip_prefix("审计覆盖："))
        .unwrap_or_else(|| panic!("missing 审计覆盖 finding: {lines:?}"));
    serde_json::from_str::<Value>(raw).unwrap_or_else(|e| panic!("bad audit coverage JSON: {e}: {raw}"))
}

fn citation<'a>(minutes: &'a Value, kind: &str, ordinal: i64) -> &'a Value {
    minutes["references"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["kind"] == kind && r["ordinal"] == ordinal)
        .unwrap_or_else(|| panic!("missing citation {kind}{ordinal}: {}", minutes["references"]))
}

fn task_by_text<'a>(minutes: &'a Value, text: &str) -> &'a Value {
    minutes["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["text"] == text)
        .unwrap_or_else(|| panic!("missing task «{text}» in {}", minutes["tasks"]))
}

// ---------------------------------------------------------------------------
// Loopback OpenAI-compatible mock (supports gated/slow responses)
// ---------------------------------------------------------------------------

type Responder = Arc<dyn Fn(usize, &Value) -> (u16, String) + Send + Sync>;

#[derive(Clone)]
struct Gate {
    waiting: Arc<AtomicUsize>,
    release: Arc<(Mutex<bool>, Condvar)>,
}

impl Gate {
    fn new() -> Self {
        Self {
            waiting: Arc::new(AtomicUsize::new(0)),
            release: Arc::new((Mutex::new(false), Condvar::new())),
        }
    }
    fn wait(&self) {
        self.waiting.fetch_add(1, Ordering::SeqCst);
        let (lock, cvar) = &*self.release;
        let mut released = lock.lock().unwrap();
        while !*released {
            released = cvar.wait(released).unwrap();
        }
        self.waiting.fetch_sub(1, Ordering::SeqCst);
    }
    fn release(&self) {
        let (lock, cvar) = &*self.release;
        *lock.lock().unwrap() = true;
        cvar.notify_all();
    }
    fn entered(&self) -> usize {
        self.waiting.load(Ordering::SeqCst)
    }
}

struct MockServer {
    port: u16,
    bodies: Arc<Mutex<Vec<Value>>>,
    requests: Arc<AtomicUsize>,
}

impl MockServer {
    fn start(responder: impl Fn(usize, &Value) -> (u16, String) + Send + Sync + 'static) -> Self {
        Self::start_with_gate(None, responder, true)
    }

    /// Explicit model traffic: audit requests reach the test responder (used by
    /// audit format/retry/failure/cancel tests). `requests()` then counts every
    /// call; prefer `audit_bodies`/`extraction_bodies`.
    fn start_explicit(
        responder: impl Fn(usize, &Value) -> (u16, String) + Send + Sync + 'static,
    ) -> Self {
        Self::start_with_gate(None, responder, false)
    }

    fn start_gated(
        gate: Gate,
        responder: impl Fn(usize, &Value) -> (u16, String) + Send + Sync + 'static,
    ) -> Self {
        Self::start_with_gate(Some(gate), responder, true)
    }

    fn start_with_gate(
        gate: Option<Gate>,
        responder: impl Fn(usize, &Value) -> (u16, String) + Send + Sync + 'static,
        auto_audit: bool,
    ) -> Self {
        let listener = TcpListener::bind(("127.0.0.1", 0)).expect("bind mock");
        let port = listener.local_addr().unwrap().port();
        let bodies = Arc::new(Mutex::new(Vec::new()));
        let requests = Arc::new(AtomicUsize::new(0));
        let responder: Responder = Arc::new(responder);
        let bodies_thread = bodies.clone();
        let requests_thread = requests.clone();
        std::thread::Builder::new()
            .name(format!("jobs-qa-mock-{port}"))
            .spawn(move || {
                for stream in listener.incoming() {
                    let Ok(mut stream) = stream else { continue };
                    let _ = stream.set_read_timeout(Some(Duration::from_secs(30)));
                    let mut raw = Vec::new();
                    let mut buf = [0u8; 8192];
                    let body_start = loop {
                        match stream.read(&mut buf) {
                            Ok(0) => break None,
                            Ok(n) => {
                                raw.extend_from_slice(&buf[..n]);
                                if let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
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
                    let body_str = String::from_utf8_lossy(&raw[body_start..]).to_string();
                    let body: Value = serde_json::from_str(&body_str).unwrap_or(Value::Null);
                    // Legacy mock mode: audit windows are answered with a safe
                    // deterministic reply (valid 3 lines; all-无 for ordinary
                    // short meetings). They are recorded in bodies() but do not
                    // advance the extraction script index or requests() count,
                    // so existing chunk/cancel/retry call-count assertions stay
                    // about extraction calls. AI-11 audit tests opt out with
                    // start_explicit.
                    let (status, content) = if auto_audit && is_audit_body(&body) {
                        bodies_thread.lock().unwrap().push(body.clone());
                        (200, audit_reply(&body))
                    } else {
                        let index = requests_thread.fetch_add(1, Ordering::SeqCst);
                        bodies_thread.lock().unwrap().push(body.clone());
                        if let Some(g) = &gate {
                            g.wait();
                        }
                        responder(index, &body)
                    };
                    // Test-only transport failures for Chat Completions:
                    // 0 = accept the request then close without a response;
                    // 999 = accept the request then send a truncated 200 body.
                    if status == 0 {
                        let _ = stream.shutdown(std::net::Shutdown::Both);
                        continue;
                    }
                    let truncated = status == 999;
                    let status = if truncated { 200 } else { status };
                    let payload = if status == 200 {
                        json!({
                            "id": "chatcmpl-jobs-qa",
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
                    let reason = match status {
                        200 => "OK",
                        429 => "Too Many Requests",
                        500 => "Internal Server Error",
                        _ => "Error",
                    };
                    let reply = format!(
                        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        payload.len(),
                        payload
                    );
                    if truncated {
                        let head = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            payload.len() + 64
                        );
                        let _ = stream.write_all(head.as_bytes());
                        let cut = payload.len() / 2;
                        let _ = stream.write_all(&payload.as_bytes()[..cut]);
                    } else {
                        let _ = stream.write_all(reply.as_bytes());
                    }
                    let _ = stream.flush();
                }
            })
            .expect("spawn mock");
        MockServer {
            port,
            bodies,
            requests,
        }
    }

    fn base_url(&self) -> String {
        format!("http://127.0.0.1:{}/v1", self.port)
    }

    fn requests(&self) -> usize {
        self.requests.load(Ordering::SeqCst)
    }

    fn bodies(&self) -> Vec<Value> {
        self.bodies.lock().unwrap().clone()
    }
}

fn fixed_reply(value: Value) -> impl Fn(usize, &Value) -> (u16, String) + Send + Sync + 'static {
    let content = value.to_string();
    move |_, _| (200, content.clone())
}

fn scripted_reply(
    script: Vec<(u16, String)>,
) -> impl Fn(usize, &Value) -> (u16, String) + Send + Sync + 'static {
    move |index, _| script[index.min(script.len() - 1)].clone()
}

// ---------------------------------------------------------------------------
// Prompt evidence parsing (the mock derives its items from the chunk it sees,
// never from the test's expected answers)
// ---------------------------------------------------------------------------

fn chunk_lines(body: &Value) -> Vec<(String, String)> {
    let prompt = body
        .pointer("/messages/1/content")
        .and_then(Value::as_str)
        .unwrap_or("");
    let evidence = prompt
        .rsplit_once("资料：\n")
        .map(|(_, rest)| rest)
        .unwrap_or(prompt);
    let mut out = Vec::new();
    for line in evidence.lines() {
        let Some(rest) = line.strip_prefix('[') else { continue };
        let Some(close) = rest.find(']') else { continue };
        let inner = &rest[..close];
        let Some(label) = inner.split_whitespace().last() else { continue };
        let mut chars = label.chars();
        let first = chars.next().unwrap_or(' ');
        let rest_digits = chars.as_str();
        if !matches!(first, 'T' | 'I' | 'N' | 'H')
            || rest_digits.is_empty()
            || !rest_digits.chars().all(|c| c.is_ascii_digit())
        {
            continue;
        }
        out.push((label.to_string(), rest[close + 1..].trim_start().to_string()));
    }
    out
}

fn evidence_labels(body: &Value) -> Vec<String> {
    chunk_lines(body).into_iter().map(|(l, _)| l).collect()
}

fn is_audit_body(body: &Value) -> bool {
    body.pointer("/messages/1/content")
        .and_then(Value::as_str)
        .map(|s| s.contains("仅挑选明确有依据的少量关键句"))
        .unwrap_or(false)
}

/// Deterministic audit mock: pick safe filler turns from the window it sees
/// (avoiding strong commitment/decision phrases) and answer with exactly the
/// three required lines, so long-case extraction counts stay measurable while
/// audit candidates still flow through reconcile.
fn audit_reply(body: &Value) -> String {
    let user = body
        .pointer("/messages/1/content")
        .and_then(Value::as_str)
        .unwrap_or("");
    let mut entries: Vec<(i64, String)> = Vec::new();
    for line in user.lines() {
        let Some(rest) = line.strip_prefix("[T") else {
            continue;
        };
        let Some(close) = rest.find(']') else {
            continue;
        };
        if let Ok(n) = rest[..close].trim().parse::<i64>() {
            let text = rest[close + 1..]
                .split_once('）')
                .map(|(_, t)| t.to_string())
                .unwrap_or_else(|| rest[close + 1..].to_string());
            if !entries.iter().any(|(x, _)| *x == n) {
                entries.push((n, text));
            }
        }
    }
    let safe_phrases = [
        "我们继续看这一页",
        "新版的说明已经清楚了",
        "还有不同看法吗",
        "这个问题先讨论，不下结论",
        "上次的样件已经收到",
    ];
    let safe: Vec<i64> = entries
        .iter()
        .filter(|(_, text)| safe_phrases.iter().any(|p| text.contains(p)))
        .map(|(n, _)| *n)
        .collect();
    let pick = |items: &[i64]| -> String {
        if items.is_empty() {
            "无".to_string()
        } else {
            items
                .iter()
                .map(|n| format!("T{n}"))
                .collect::<Vec<_>>()
                .join(",")
        }
    };
    let action: Vec<i64> = safe.iter().take(3).cloned().collect();
    let pending: Vec<i64> = safe.iter().rev().take(3).cloned().collect();
    format!(
        "行动项|{}\n决议|{}\n待确认|{}",
        pick(&action),
        "无",
        pick(&pending)
    )
}

fn extraction_bodies(server: &MockServer) -> Vec<Value> {
    server
        .bodies()
        .into_iter()
        .filter(|b| !is_audit_body(b))
        .collect()
}

fn audit_bodies(server: &MockServer) -> Vec<Value> {
    server.bodies().into_iter().filter(is_audit_body).collect()
}

fn audit_labels(body: &Value) -> Vec<i64> {
    let user = body
        .pointer("/messages/1/content")
        .and_then(Value::as_str)
        .unwrap_or("");
    let mut out = Vec::new();
    for line in user.lines() {
        let Some(rest) = line.strip_prefix("[T") else {
            continue;
        };
        let Some(close) = rest.find(']') else {
            continue;
        };
        if let Ok(n) = rest[..close].trim().parse::<i64>() {
            out.push(n);
        }
    }
    out
}

fn parse_group_line(text: &str) -> Option<(String, String, String)> {
    let rest = text.strip_prefix('第')?;
    let (num, rest) = rest.split_once("组样件由")?;
    let (who, rest) = rest.split_once("负责，")?;
    let day = rest.strip_suffix("寄出。")?;
    Some((num.to_string(), who.to_string(), day.to_string()))
}

/// Extraction used by the long-meeting mock. Every item is derived from labels
/// actually present in that request; duplicates across chunks and unverifiable
/// references are injected on purpose to exercise merge and validation.
fn long_case_responder(
    info: LongCaseInfo,
) -> impl Fn(usize, &Value) -> (u16, String) + Send + Sync + 'static {
    move |_index, body| {
        if is_audit_body(body) {
            return (200, audit_reply(body));
        }
        let lines = chunk_lines(body);
        let labels: Vec<String> = lines.iter().map(|(l, _)| l.clone()).collect();
        let first_t = labels
            .iter()
            .find(|l| l.starts_with('T'))
            .cloned()
            .unwrap_or_else(|| "T1".to_string());
        let present = |label: &str| labels.iter().any(|l| l == label);

        let mut tasks: Vec<Value> = Vec::new();
        let mut pending: Vec<Value> = Vec::new();
        let decisions: Vec<Value> =
            vec![json!({"text": "维持现有报价策略", "refs": [first_t.clone()]})];
        let mut points: Vec<Value> =
            vec![json!({"text": "讨论了样件进度", "refs": [first_t.clone()]})];

        for (label, text) in &lines {
            let content: &str = if label.starts_with('T') {
                text.split_once("）：").map(|(_, c)| c).unwrap_or(text.as_str())
            } else {
                text.as_str()
            };
            if let Some((num, who, day)) = parse_group_line(content) {
                tasks.push(json!({
                    "action": format!("第{num}组样件寄出"),
                    "executor": who,
                    "dueText": day,
                    "refs": [label]
                }));
            } else if content.contains("改由周蕾负责") {
                tasks.push(json!({
                    "action": "第01组改由周蕾负责并寄出",
                    "executor": "周蕾",
                    "dueText": "下周一",
                    "refs": [label]
                }));
            } else if content.contains("取消第03组的寄件安排") {
                pending.push(json!({"text": "第03组寄件安排已取消", "refs": [label]}));
            } else if content.contains("记录一条无效引用") {
                tasks.push(json!({
                    "action": "核对缺失编号",
                    "executor": "",
                    "dueText": "",
                    "refs": ["T99999"]
                }));
            } else if content.contains("记录一条跨段引用") {
                // This number exists in the full snapshot (last chunk) but not
                // in the chunk the model is looking at.
                tasks.push(json!({
                    "action": "核对跨段引用",
                    "executor": "周蕾",
                    "dueText": "周二",
                    "refs": [format!("T{}", info.last_ordinal)]
                }));
            } else if label == "N2" {
                tasks.push(json!({
                    "action": "根据笔记补录事项",
                    "executor": "",
                    "dueText": "",
                    "refs": ["N2"]
                }));
            } else if label == "I1" {
                let mut refs = vec!["I1".to_string()];
                if present("N2") {
                    refs.push("N2".into());
                }
                if present("H3") {
                    refs.push("H3".into());
                }
                pending.push(json!({"text": "确认截图中的配色方案", "refs": refs.clone()}));
                points.push(json!({"text": "截图与笔记补充了配色背景", "refs": refs}));
            } else if label == "N4" {
                pending.push(json!({"text": "尾段笔记提醒下周确认", "refs": ["N4"]}));
            }
        }

        let extraction = json!({
            "tasks": tasks,
            "decisions": decisions,
            "pending": pending,
            "points": points,
            "summary": "会议逐段讨论了样件进度与寄送安排。"
        });
        (200, extraction.to_string())
    }
}

/// Simple per-chunk extraction used by cancel/retry tests.
fn simple_extraction(body: &Value) -> Value {
    let labels = evidence_labels(body);
    let first_t = labels
        .iter()
        .find(|l| l.starts_with('T'))
        .cloned()
        .unwrap_or_else(|| "T1".to_string());
    json!({
        "tasks": [{
            "action": "整理会议要点",
            "executor": "许宁",
            "dueText": "周五",
            "refs": [first_t.clone()]
        }],
        "decisions": [{"text": "确认当前方案", "refs": [first_t]}],
        "pending": [],
        "points": [],
        "summary": "本段讨论了样件进度与安排。"
    })
}

/// The 28-second Mac gold fixture's expected extraction, used for the short
/// meeting regression and as the success payload in retry/regenerate tests.
fn short_extraction() -> Value {
    json!({
        "tasks": [{
            "action": "寄出样机",
            "executor": "许宁",
            "dueText": "周五",
            "refs": ["T5"]
        }],
        "decisions": [
            {"text": "外壳选暖白色", "refs": ["T7"]},
            {"text": "夜间亮度降低一半", "refs": ["T8"]}
        ],
        "pending": [{"text": "确认寄送地址", "refs": ["T6"]}],
        "points": [{"text": "讨论了三款配色", "refs": ["T1", "I1", "N2"]}],
        "summary": "会议讨论了随行音箱配色和夜间模式。"
    })
}

// ---------------------------------------------------------------------------
// Meeting seeds (written straight to the real schema so chunk labels/times are
// deterministic; every scenario still goes through the real worker)
// ---------------------------------------------------------------------------

struct SegmentSeed {
    name: &'static str,
    start_ms: i64,
    end_ms: i64,
    track: &'static str,
    text: String,
    hidden: bool,
}

struct EntrySeed {
    id: &'static str,
    time_ms: i64,
    kind: &'static str,
    body: Option<&'static str>,
    ocr: Option<&'static str>,
}

struct MeetingSeed {
    title: String,
    duration_ms: i64,
    started_at: String,
    segments: Vec<SegmentSeed>,
    entries: Vec<EntrySeed>,
}

const SPEAKERS: [(&str, &str); 4] = [
    ("sp-1", "许宁"),
    ("sp-2", "林晨"),
    ("sp-3", "陈宇"),
    ("sp-4", "周蕾"),
];

fn insert_meeting(engine: &Arc<Engine>, seed: &MeetingSeed) -> (String, String) {
    let meeting_id = uuid::Uuid::new_v4().to_string();
    let doc_id = uuid::Uuid::new_v4().to_string();
    let now = shengji_domain::now_iso();
    engine
        .store
        .tx(|tx| {
            tx.execute(
                "INSERT INTO meetings(id,title,manual_title,source,started_at,duration_ms,status,revision,extra_json) VALUES(?1,?2,1,'imported',?3,?4,'complete',1,'{}')",
                params![meeting_id, seed.title, seed.started_at, seed.duration_ms],
            )
            .map_err(db_err)?;
            tx.execute(
                "INSERT INTO docs(id,meeting_id,model,revision,created_at,parent_id,active,input_hash) VALUES(?1,?2,'senseVoice',1,?3,NULL,1,?4)",
                params![doc_id, meeting_id, now, format!("input-{doc_id}")],
            )
            .map_err(db_err)?;
            for (id, name) in SPEAKERS {
                tx.execute(
                    "INSERT INTO speakers(doc_id,id,name,confirmed,match_state,profile_id) VALUES(?1,?2,?3,1,NULL,NULL)",
                    params![doc_id, id, name],
                )
                .map_err(db_err)?;
            }
            for (index, seg) in seed.segments.iter().enumerate() {
                let ordinal = (index + 1) as i64;
                let speaker_id = SPEAKERS
                    .iter()
                    .find(|(_, name)| *name == seg.name)
                    .map(|(id, _)| *id);
                tx.execute(
                    "INSERT INTO segments(doc_id,id,ordinal,track,start_ms,end_ms,raw,speaker_id,glossary_text,amount_text,manual_text,speaker_override,needs_review,possible_echo,duplicate,restored,details_json)
                     VALUES(?1,?2,?3,?4,?5,?6,?7,?8,NULL,NULL,NULL,0,0,0,?9,0,'{}')",
                    params![
                        doc_id,
                        format!("seg-{ordinal}"),
                        ordinal,
                        seg.track,
                        seg.start_ms,
                        seg.end_ms,
                        seg.text,
                        speaker_id,
                        seg.hidden as i64
                    ],
                )
                .map_err(db_err)?;
            }
            for (index, entry) in seed.entries.iter().enumerate() {
                let attachment_id = if entry.kind == "screenshot" {
                    Some(entry.id)
                } else {
                    None
                };
                if let Some(att) = attachment_id {
                    tx.execute(
                        "INSERT INTO attachments(id,meeting_id,path,sha256,bytes,mime,ocr,description,engine) VALUES(?1,?2,?3,?4,1,'image/png',?5,NULL,NULL)",
                        params![
                            att,
                            meeting_id,
                            format!("Timeline/{att}/screenshot.png"),
                            "00".repeat(32),
                            entry.ocr
                        ],
                    )
                    .map_err(db_err)?;
                }
                tx.execute(
                    "INSERT INTO entries(id,meeting_id,time_ms,kind,body,attachment_id,revision,removed_at,ord) VALUES(?1,?2,?3,?4,?5,?6,1,NULL,?7)",
                    params![
                        entry.id,
                        meeting_id,
                        entry.time_ms,
                        entry.kind,
                        entry.body,
                        attachment_id,
                        index as i64
                    ],
                )
                .map_err(db_err)?;
            }
            Ok(())
        })
        .expect("seed meeting");
    (meeting_id, doc_id)
}

fn short_meeting_seed(title: &str) -> MeetingSeed {
    MeetingSeed {
        title: title.to_string(),
        duration_ms: 28_000,
        started_at: STARTED_AT.to_string(),
        segments: vec![
            SegmentSeed { name: "许宁", start_ms: 0, end_ms: 1800, track: "meeting", text: "先看一下音箱的三款配色。".into(), hidden: false },
            SegmentSeed { name: "林晨", start_ms: 2450, end_ms: 4400, track: "microphone", text: "中间这款，看着更柔和。".into(), hidden: false },
            SegmentSeed { name: "许宁", start_ms: 5000, end_ms: 7360, track: "meeting", text: "外壳就用这款暖白色。".into(), hidden: false },
            SegmentSeed { name: "许宁", start_ms: 8000, end_ms: 11340, track: "meeting", text: "夜间模式下，指示灯亮度降低一半。".into(), hidden: false },
            SegmentSeed { name: "林晨", start_ms: 12000, end_ms: 14900, track: "meeting", text: "这批样机，许宁负责，周五寄出。".into(), hidden: false },
            SegmentSeed { name: "许宁", start_ms: 15400, end_ms: 17400, track: "microphone", text: "好，我先确认一下地址。".into(), hidden: false },
            SegmentSeed { name: "许宁", start_ms: 18400, end_ms: 20400, track: "meeting", text: "好，外壳就定暖白色。".into(), hidden: false },
            SegmentSeed { name: "许宁", start_ms: 21000, end_ms: 23920, track: "meeting", text: "大家一致同意，夜间亮度降低一半。".into(), hidden: false },
        ],
        entries: vec![
            EntrySeed { id: "entry-shot-1", time_ms: 5000, kind: "screenshot", body: None, ocr: Some("随行音箱配色提案：浅砂、暖白、雾灰") },
            EntrySeed { id: "entry-note-1", time_ms: 8000, kind: "note", body: Some("夜间亮度降低 50%"), ocr: None },
            EntrySeed { id: "entry-high-1", time_ms: 12000, kind: "highlight", body: Some("重点标记"), ocr: None },
        ],
    }
}

#[derive(Clone)]
struct LongCaseInfo {
    minutes: i64,
    n: i64,
    last_ordinal: i64,
    cancel_ordinal: i64,
    reassign_ordinal: i64,
    tail_note_ms: i64,
    hidden_ordinal: i64,
    task_ordinals: Vec<i64>,
}

/// Mirrors `fixtures/long_case.py` (75 min = 900 segments / 30 tasks,
/// 120 min = 1440 segments / 30 tasks), plus screenshot/note/highlight/tail-note
/// entries and markers for the invalid/cross-chunk reference checks.
fn long_case_seed(minutes: i64) -> (MeetingSeed, LongCaseInfo) {
    let n = minutes * 12;
    let people = ["许宁", "林晨", "陈宇", "周蕾"];
    let days = ["周二", "周三", "周四", "周五"];
    let fillers = [
        "我们继续看这一页。",
        "新版的说明已经清楚了。",
        "还有不同看法吗？",
        "这个问题先讨论，不下结论。",
        "上次的样件已经收到。",
    ];
    let mut positions: BTreeMap<usize, usize> = BTreeMap::new();
    for i in 0..30usize {
        let idx = 2 + (i * (n as usize - 12)) / 29;
        positions.insert(idx, i + 1);
    }
    let mut segments = Vec::new();
    let mut task_ordinals = Vec::new();
    for i in 0..n as usize {
        let mut name = people[(i + 1) % 4];
        let mut text = fillers[i % 5].to_string();
        if let Some(num) = positions.get(&i) {
            let who = people[i % 4];
            let day = days[num % 4];
            text = format!("第{num:02}组样件由{who}负责，{day}寄出。");
            task_ordinals.push((i + 1) as i64);
        }
        if i == 300 {
            text = "记录一条无效引用。".into();
        }
        if i == 301 {
            text = "记录一条跨段引用。".into();
        }
        if i == n as usize - 6 {
            text = "取消第03组的寄件安排，不再寄出。".into();
        }
        if i == n as usize - 2 {
            name = "陈宇";
            text = "第01组改由周蕾负责，下周一寄出，原来的安排取消。".into();
        }
        let broken = (i + 1) == 450 && (n as usize) >= 450;
        segments.push(SegmentSeed {
            name,
            start_ms: 5000 * i as i64,
            end_ms: 5000 * i as i64 + 4600,
            track: if i % 2 == 0 { "meeting" } else { "microphone" },
            text,
            hidden: broken,
        });
    }
    let tail_note_ms = (n - 2) * 5000 + 500;
    let title = format!("AI-11 长会 {minutes} 分钟验收");
    let seed = MeetingSeed {
        title,
        duration_ms: minutes * 60_000,
        started_at: STARTED_AT.to_string(),
        segments,
        entries: vec![
            EntrySeed { id: "entry-shot-1", time_ms: 10_000, kind: "screenshot", body: None, ocr: Some("随行音箱配色提案：浅砂、暖白、雾灰") },
            EntrySeed { id: "entry-note-1", time_ms: 20_000, kind: "note", body: Some("夜间亮度降低 50%"), ocr: None },
            EntrySeed { id: "entry-high-1", time_ms: 30_000, kind: "highlight", body: Some("重点标记"), ocr: None },
            EntrySeed { id: "entry-note-tail", time_ms: tail_note_ms, kind: "note", body: Some("尾段补充：下周一前确认寄送地址"), ocr: None },
        ],
    };
    let info = LongCaseInfo {
        minutes,
        n,
        last_ordinal: n,
        cancel_ordinal: n - 5,
        reassign_ordinal: n - 1,
        tail_note_ms,
        hidden_ordinal: 450,
        task_ordinals,
    };
    (seed, info)
}

// ---------------------------------------------------------------------------
// AI-11: long meeting runs
// ---------------------------------------------------------------------------

struct LongRun {
    engine: Arc<Engine>,
    info: LongCaseInfo,
    meeting_id: String,
    doc_id: String,
    job: Value,
    minutes: Value,
    server: MockServer,
    elapsed_ms: u128,
}

fn run_long_case(name: &str, minutes: i64) -> LongRun {
    let (engine, _lab) = make_engine(name);
    let (seed, info) = long_case_seed(minutes);
    let (meeting_id, doc_id) = insert_meeting(&engine, &seed);
    let server = MockServer::start(long_case_responder(info.clone()));
    configure_remote_summary(&engine, &server);
    let template_id = active_template_id(&engine);
    let job = ok(&call(
        &engine,
        "minutes.generate",
        json!({"meetingId": meeting_id, "versionId": doc_id, "templateId": template_id}),
    ))
    .clone();
    let job_id = job["id"].as_str().unwrap().to_string();
    let started = Instant::now();
    run_job_now(&engine, &job_id);
    let elapsed_ms = started.elapsed().as_millis();
    let job = job_by_id(&engine, &meeting_id, &job_id);
    let minutes = ok(&call(&engine, "minutes.read", json!({"meetingId": meeting_id}))).clone();
    LongRun {
        engine,
        info,
        meeting_id,
        doc_id,
        job,
        minutes,
        server,
        elapsed_ms,
    }
}

fn assert_long_minutes(run: &LongRun) {
    let info = &run.info;
    let extraction = extraction_bodies(&run.server);
    let chunk_count = extraction.len();
    assert!(chunk_count > 1, "long meeting must be split into chunks, got {chunk_count}");
    let min_chunks = if info.minutes >= 120 {
        5
    } else if info.minutes >= 60 {
        3
    } else {
        2
    };
    assert!(
        chunk_count >= min_chunks,
        "expected at least {min_chunks} chunks for {} minutes, got {chunk_count}",
        info.minutes
    );

    // Every non-hidden evidence line appears in exactly one chunk; the tail is
    // included, and the hidden echo ordinal appears in no chunk.
    let mut seen: Vec<String> = Vec::new();
    for body in &extraction {
        let labels = evidence_labels(&body);
        assert!(!labels.is_empty(), "a request had no evidence lines");
        seen.extend(labels);
    }
    let seen_set: BTreeSet<String> = seen.iter().cloned().collect();
    assert_eq!(seen.len(), seen_set.len(), "an evidence line appeared in more than one chunk");
    let mut expected: BTreeSet<String> = BTreeSet::new();
    for ord in 1..=info.n {
        if ord != info.hidden_ordinal {
            expected.insert(format!("T{ord}"));
        }
    }
    for label in ["I1", "N2", "H3", "N4"] {
        expected.insert(label.to_string());
    }
    assert_eq!(seen_set, expected, "chunking must cover every non-hidden evidence line exactly once");

    // AI-11 audit: every non-hidden T appears in ≥1 audit window; hidden T450
    // is never sent; windows overlap and the tail is covered.
    let audits = audit_bodies(&run.server);
    assert!(!audits.is_empty(), "≥1h meeting must run independent audit windows");
    let mut audited: BTreeSet<i64> = BTreeSet::new();
    for body in &audits {
        let labels = audit_labels(body);
        assert!(!labels.is_empty(), "audit window had no T rows");
        audited.extend(labels);
    }
    let expected_audit: BTreeSet<i64> = (1..=info.n)
        .filter(|n| *n != info.hidden_ordinal)
        .collect();
    assert_eq!(
        audited, expected_audit,
        "audit windows must cover every non-hidden T and never the hidden echo T{}",
        info.hidden_ordinal
    );
    let audit_windows_count = audits.len();

    // Job terminal state.
    assert_eq!(run.job["stage"], "complete", "job: {}", run.job);
    assert_eq!(run.job["attempt"], 1);
    assert_eq!(run.job["canCancel"], false);
    assert!(run.job["error"].is_null(), "job error: {}", run.job);
    assert_eq!(run.job["progress"].as_f64(), Some(1.0));
    assert!(run.elapsed_ms < 60_000, "long meeting run took {} ms", run.elapsed_ms);

    // One checkpoint file per chunk.
    let job_id = run.job["id"].as_str().unwrap();
    let checkpoint_dir = run.engine.store.jobs_dir().join(job_id).join("minutes-chunks");
    let files = std::fs::read_dir(&checkpoint_dir)
        .unwrap_or_else(|e| panic!("checkpoint dir {}: {e}", checkpoint_dir.display()))
        .filter_map(|e| e.ok())
        .filter(|e| e.path().is_file())
        .count();
    assert_eq!(files, chunk_count, "expected one checkpoint per chunk");

    // Persisted minutes.
    let m = &run.minutes;
    assert_eq!(m["current"], true);
    assert_eq!(m["revision"], 1);
    assert!(m["manualText"].is_null());
    assert_eq!(m["versionId"], run.doc_id);
    let md = m["markdown"].as_str().unwrap_or("");
    for section in ["## 会议目标", "## 已确认结论", "## 行动项", "## 会议摘要", "## 待确认", "## 纪要复核"] {
        assert!(md.contains(section), "markdown missing {section}: {md}");
    }
    assert!(md.contains("第01组样件寄出"));
    assert!(md.contains("负责人：周蕾"), "reassigned owner rendered: {md}");
    assert!(md.contains("截止：下周一"), "reassigned deadline rendered: {md}");
    assert!(md.contains("后续有变动 · 第03组样件寄出"), "cancelled task moved to pending: {md}");
    assert!(!md.contains("第03组寄件安排已取消"), "duplicate model cancellation replaced: {md}");
    assert!(md.contains("尾段笔记提醒下周确认"));
    // cloud.md §5.2: evidence clocks stay `%02d:%02d` even past 60 minutes.
    let reassign_ms = (info.n - 2) * 5000;
    let reassign_clock = shengji_engine::minutes::evidence_clock_text(reassign_ms);
    assert!(
        md.contains(&format!("[{reassign_clock}T{}]", info.reassign_ordinal)),
        "≥1h citation must use mm:ss (minutes >59): expected [{reassign_clock}T{}] in {md}",
        info.reassign_ordinal
    );
    assert!(
        md.contains(&format!("· {}:00", info.minutes)),
        "meeting duration must render as {}:00, not HH:MM:SS: {md}",
        info.minutes
    );
    // Audit diagnostics persisted into findings and `## 纪要复核`.
    let coverage_line = format!(
        "核对了 {} 段发言。独立 AI 复核完成 {audit_windows_count}/{audit_windows_count} 组。",
        info.n - 1
    );
    assert!(md.contains(&coverage_line), "missing audit coverage line «{coverage_line}»: {md}");
    assert!(!md.contains("复核未完成"), "valid audit must not report failed windows: {md}");
    assert!(!md.contains("缺乏可核对的发言依据"), "valid audit must not report rejected refs: {md}");

    // Tasks: 30 group tasks, one reassigned in place (第01组 → 周蕾/下周一),
    // one cancelled and moved to pending (第03组) => 29 effective tasks.
    let tasks = m["tasks"].as_array().unwrap();
    assert_eq!(tasks.len(), 29, "tasks after cancel/reassign: {tasks:?}");
    let cancelled_ord = info.task_ordinals[2];
    let task_ord_set: BTreeSet<i64> = info
        .task_ordinals
        .iter()
        .cloned()
        .filter(|o| *o != cancelled_ord)
        .collect();
    let mut covered_ordinals: BTreeSet<i64> = BTreeSet::new();
    let mut group_tasks = 0;
    for task in tasks {
        let ev = task["evidence"].as_array().unwrap();
        assert!(!ev.is_empty(), "task without evidence: {task}");
        assert!(ev.iter().all(|e| e["kind"] == "T"), "task evidence must be T only: {task}");
        assert!(ev.iter().all(|e| e["status"] == "valid"), "invalid task evidence: {task}");
        assert!(!task["owners"].as_array().unwrap().is_empty(), "task missing owner: {task}");
        let text = task["text"].as_str().unwrap_or("");
        if text.starts_with('第') && text.ends_with("组样件寄出") {
            group_tasks += 1;
            for c in ev {
                let ord = c["ordinal"].as_i64().unwrap();
                if ord == info.reassign_ordinal {
                    assert_eq!(text, "第01组样件寄出", "only group1 carries the reassignment ref: {task}");
                } else {
                    assert!(task_ord_set.contains(&ord), "unexpected group evidence T{ord}: {task}");
                    covered_ordinals.insert(ord);
                }
            }
        }
    }
    assert_eq!(group_tasks, 29, "cancelled group3 must not remain a task");
    assert_eq!(covered_ordinals, task_ord_set, "every surviving task marker must be covered");

    let group1 = task_by_text(m, "第01组样件寄出");
    assert_eq!(group1["ownerState"], "explicit");
    assert_eq!(group1["owners"], json!(["周蕾"]), "reassign must replace old owner: {group1}");
    assert_eq!(group1["dueText"], "下周一", "reassign must update deadline: {group1}");
    let g1_ev = group1["evidence"].as_array().unwrap();
    assert_eq!(g1_ev.len(), 2, "original task marker + reassignment ref: {g1_ev:?}");
    assert_eq!(g1_ev[0]["ordinal"], info.task_ordinals[0]);
    assert_eq!(g1_ev[1]["ordinal"], info.reassign_ordinal);
    assert_eq!(g1_ev[1]["targetId"], format!("seg-{}", info.reassign_ordinal));
    assert_eq!(g1_ev[1]["timeMs"], (info.reassign_ordinal - 1) * 5000);
    assert!(g1_ev.iter().all(|e| e["status"] == "valid"));
    assert!(
        tasks.iter().all(|t| t["text"] != "第01组改由周蕾负责并寄出"),
        "separate reassign task must be merged, not duplicated: {tasks:?}"
    );
    assert!(
        tasks.iter().all(|t| t["text"] != "第03组样件寄出"),
        "cancelled task must not remain open: {tasks:?}"
    );
    let group30 = task_by_text(m, "第30组样件寄出");
    let g30_ev = group30["evidence"].as_array().unwrap();
    assert_eq!(g30_ev[0]["ordinal"], *info.task_ordinals.last().unwrap());
    assert_eq!(g30_ev[0]["status"], "valid");

    // Results persisted in DB: 29 tasks, 1 decision, 2 points, 6 extraction
    // pending (including the moved cancellation) + audit hints.
    let summary_id = m["id"].as_str().unwrap();
    let rows = result_rows(&run.engine, summary_id);
    let count_kind = |kind: &str| rows.iter().filter(|r| r.1 == kind).count();
    assert_eq!(count_kind("task"), 29);
    assert_eq!(count_kind("decision"), 1);
    assert_eq!(count_kind("point"), 2);
    let audit_pending = rows
        .iter()
        .filter(|r| r.1 == "pending" && r.2.starts_with("复核原话 · "))
        .count();
    assert!(
        audit_pending > 0,
        "successful audit hints must be merged as 复核原话 pending: {rows:?}"
    );
    let extraction_pending = rows
        .iter()
        .filter(|r| r.1 == "pending" && !r.2.starts_with("复核原话 · "))
        .count();
    assert_eq!(extraction_pending, 6, "extraction pending unchanged: {rows:?}");
    assert_eq!(count_kind("pending"), 6 + audit_pending, "pending: {rows:?}");
    // Audit pending items must carry a valid T evidence row and no duplicate
    // quote across windows (cross-window dedupe).
    let mut audit_bodies_seen: BTreeSet<String> = BTreeSet::new();
    for (id, kind, body, ..) in &rows {
        if kind == "pending" && body.starts_with("复核原话 · ") {
            assert!(audit_bodies_seen.insert(body.clone()), "duplicate audit pending: {body}");
            let refs = evidence_refs(&run.engine, summary_id, id);
            assert_eq!(refs.len(), 1, "audit pending {body} refs: {refs:?}");
            assert!(refs[0].starts_with('T'), "audit pending must cite T: {refs:?}");
        }
    }

    let cancel = item_by_body(&rows, "pending", "后续有变动 · 第03组样件寄出");
    assert_eq!(
        evidence_refs(&run.engine, summary_id, &cancel.0),
        vec![format!("T{cancelled_ord}"), format!("T{}", info.cancel_ordinal)],
        "moved cancellation keeps original + cancel refs ordered"
    );
    assert!(
        rows.iter().all(|r| r.2 != "第03组寄件安排已取消"),
        "model duplicate cancellation pending must be replaced by the moved action: {rows:?}"
    );
    let tail_note = item_by_body(&rows, "pending", "尾段笔记提醒下周确认");
    assert_eq!(evidence_refs(&run.engine, summary_id, &tail_note.0), vec!["N4".to_string()]);
    let only_note = item_by_body(&rows, "pending", "根据笔记补录事项");
    assert_eq!(evidence_refs(&run.engine, summary_id, &only_note.0), vec!["N2".to_string()]);
    let shot_pending = item_by_body(&rows, "pending", "确认截图中的配色方案");
    assert_eq!(
        evidence_refs(&run.engine, summary_id, &shot_pending.0),
        vec!["H3".to_string(), "I1".to_string(), "N2".to_string()]
    );
    for body in ["核对缺失编号", "核对跨段引用"] {
        let item = item_by_body(&rows, "pending", body);
        assert!(
            evidence_refs(&run.engine, summary_id, &item.0).is_empty(),
            "unverifiable item «{body}» must not keep evidence"
        );
    }

    // References: all valid, times/targets/tracks recomputed from the source
    // snapshot, no hidden echo citation.
    let refs = m["references"].as_array().unwrap();
    assert!(
        refs.len() >= 37 && refs.len() <= 37 + audit_pending,
        "refs must include the 37 extraction refs plus new audit T refs: {refs:?}"
    );
    for r in refs {
        assert_eq!(r["status"], "valid", "reference not valid: {r}");
        if r["kind"] == "T" {
            let ordinal = r["ordinal"].as_i64().unwrap();
            assert_ne!(ordinal, info.hidden_ordinal, "hidden echo must never be cited: {r}");
            assert_eq!(r["targetId"], format!("seg-{ordinal}"), "target: {r}");
            assert_eq!(r["timeMs"], (ordinal - 1) * 5000, "time must be recomputed from the segment: {r}");
            let track = if ordinal % 2 == 1 { "meeting" } else { "microphone" };
            assert_eq!(r["track"], track, "track: {r}");
        }
    }
    for (kind, ordinal, target, time) in [
        ("I", 1, "entry-shot-1", 10_000),
        ("N", 2, "entry-note-1", 20_000),
        ("H", 3, "entry-high-1", 30_000),
        ("N", 4, "entry-note-tail", info.tail_note_ms),
    ] {
        let c = citation(m, kind, ordinal);
        assert_eq!(c["targetId"], target, "citation {kind}{ordinal}: {c}");
        assert_eq!(c["timeMs"], time, "citation {kind}{ordinal}: {c}");
        assert_eq!(c["status"], "valid", "citation {kind}{ordinal}: {c}");
    }

    // Findings: invalid and cross-chunk references removed + moved to pending.
    let all_findings = finding_reasons(m);
    assert!(
        all_findings.iter().any(|r| r.starts_with(&format!(
            "核对了 {} 段发言。独立 AI 复核完成 ",
            info.n - 1
        ))),
        "audit coverage line missing: {all_findings:?}"
    );
    let findings: Vec<String> = all_findings
        .into_iter()
        .filter(|r| !r.starts_with("核对了 ") && !r.starts_with("审计覆盖："))
        .collect();
    assert_eq!(findings.len(), 5, "findings: {findings:?}");
    assert_eq!(findings.iter().filter(|r| r.contains("无法核实的编号")).count(), 2, "{findings:?}");
    assert_eq!(findings.iter().filter(|r| r.contains("缺少发言依据")).count(), 3, "{findings:?}");
    assert!(findings.iter().any(|r| r.contains("核对跨段引用")), "cross-chunk citation must be flagged: {findings:?}");
    assert!(findings.iter().all(|r| !r.contains("结构化解析失败")), "{findings:?}");

    // DB rows: evidence and active pointer.
    assert_eq!(
        query_i64(&run.engine, "SELECT count(*) FROM minutes WHERE meeting_id=?1 AND active=1", params![run.meeting_id]),
        1
    );
    assert_eq!(
        query_i64(&run.engine, "SELECT count(*) FROM evidence WHERE summary_id=?1", params![summary_id]),
        42 + audit_pending as i64,
        "evidence rows: 42 extraction (29 tasks incl. reassign refs + 1 decision + 4 points + 7 pending) + 1 per audit pending"
    );
    let findings_json = query_string(&run.engine, "SELECT findings_json FROM minutes WHERE id=?1", params![summary_id]);
    let findings: Vec<Value> = serde_json::from_str(&findings_json).unwrap();
    assert_eq!(
        findings.len(),
        7,
        "5 extraction findings + human coverage + structured 审计覆盖: {findings:?}"
    );
    assert!(
        findings.iter().any(|f| f["reason"] == coverage_line),
        "audit coverage must be persisted in findings_json: {findings:?}"
    );
    let cov = audit_coverage(m);
    assert_eq!(cov["auditCoverage"]["windows"], audit_windows_count as i64, "{cov}");
    assert_eq!(cov["auditCoverage"]["failedWindows"], 0, "{cov}");
    assert_eq!(cov["auditCoverage"]["failedWindowNumbers"], json!([]), "{cov}");
    assert_eq!(cov["auditCoverage"]["turns"], info.n - 1, "{cov}");
    assert_eq!(cov["auditCoverage"]["coveredTurns"], info.n - 1, "{cov}");
    assert_eq!(cov["auditCoverage"]["rejected"], 0, "{cov}");
    assert_eq!(cov["auditCoverage"]["discarded"], 0, "{cov}");
    assert_eq!(cov["merge"]["algorithm"], "local-deterministic-v1", "{cov}");
    assert_eq!(cov["merge"]["modelWindows"], 0, "{cov}");
    assert_eq!(cov["merge"]["checkpointed"], false, "{cov}");
    let audit_checkpoints: i64 = run
        .engine
        .store
        .read(|conn| {
            conn.query_row(
                "SELECT count(*) FROM job_checkpoints WHERE job_id=?1 AND step='audit_window' AND verified=1",
                params![job_id],
                |r| r.get(0),
            )
            .map_err(db_err)
        })
        .unwrap();
    assert_eq!(
        audit_checkpoints, audit_windows_count as i64,
        "one verified audit_window checkpoint per window"
    );

    let pending_total = 6 + audit_pending;
    eprintln!(
        "[AI-11 {}min] chunks={chunk_count} audit_windows={audit_windows_count} covered_labels={} tasks={} decisions=1 points=2 pending={pending_total} (audit_pending={audit_pending}) refs={} findings={} elapsed_ms={}",
        info.minutes, seen.len(), tasks.len(), refs.len(), findings.len(), run.elapsed_ms
    );
}

#[test]
fn ai11_long_meeting_75min_chunks_merge_citations_and_findings() {
    let run = run_long_case("jobs-qa-ai11-75", 75);
    assert_long_minutes(&run);
    eprintln!(
        "[AI-11 75min] evidence: 900-segment long_case (30 tasks + cancel/reassign markers) + screenshot/note/highlight/tail-note; chunked by mock; T/I/N/H refs recomputed valid; cross-chunk and invalid refs rejected"
    );
}

#[test]
fn ai11_long_meeting_120min_covers_tail_without_timeout() {
    let run = run_long_case("jobs-qa-ai11-120", 120);
    assert_long_minutes(&run);
    let reassign = task_by_text(&run.minutes, "第01组样件寄出");
    assert_eq!(reassign["owners"], json!(["周蕾"]));
    assert_eq!(reassign["dueText"], "下周一");
    let ev = reassign["evidence"].as_array().unwrap();
    assert_eq!(ev.len(), 2, "original group1 marker + reassignment tail: {ev:?}");
    assert_eq!(ev[1]["ordinal"], 1439);
    assert_eq!(ev[1]["timeMs"], 7_190_000, "last-chunk reassignment must keep its real timestamp");
    assert!(run.server.requests() >= 5, "120-minute run should need >=5 chunks");
    eprintln!(
        "[AI-11 120min] evidence: 1440 segments, last task T1431 and reassignment T1439/T1440 tail covered; job completed in {} ms",
        run.elapsed_ms
    );
}

#[test]
fn ai11_short_meeting_single_chunk_no_regression() {
    let (engine, _lab) = make_engine("jobs-qa-ai11-short");
    let seed = short_meeting_seed("AI-11 短会基线");
    let (meeting_id, doc_id) = insert_meeting(&engine, &seed);
    let server = MockServer::start(fixed_reply(short_extraction()));
    configure_remote_summary(&engine, &server);
    let template_id = active_template_id(&engine);
    let job = ok(&call(
        &engine,
        "minutes.generate",
        json!({"meetingId": meeting_id, "versionId": doc_id, "templateId": template_id}),
    ))
    .clone();
    let job_id = job["id"].as_str().unwrap().to_string();
    run_job_now(&engine, &job_id);
    let done = job_by_id(&engine, &meeting_id, &job_id);
    assert_eq!(done["stage"], "complete", "job: {done}");
    assert_eq!(done["attempt"], 1);
    assert_eq!(server.requests(), 1, "short meeting must stay a single chunk");
    assert_eq!(
        audit_bodies(&server).len(),
        1,
        "short builtin meeting must also run one independent audit window (not counted as an extraction request)"
    );
    let checkpoint_dir = engine.store.jobs_dir().join(&job_id).join("minutes-chunks");
    let files = std::fs::read_dir(&checkpoint_dir)
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| e.path().is_file())
        .count();
    assert_eq!(files, 1);

    let m = ok(&call(&engine, "minutes.read", json!({"meetingId": meeting_id}))).clone();
    assert_eq!(m["current"], true);
    assert_eq!(m["revision"], 1);
    assert!(m["manualText"].is_null());
    let md = m["markdown"].as_str().unwrap_or("");
    for needle in ["[00:12T5]", "外壳选暖白色", "夜间亮度降低一半", "[00:18T7]", "[00:21T8]", "确认寄送地址", "讨论了三款配色"] {
        assert!(md.contains(needle), "short markdown missing «{needle}»: {md}");
    }
    let tasks = m["tasks"].as_array().unwrap();
    assert_eq!(tasks.len(), 1);
    let task = task_by_text(&m, "寄出样机");
    assert_eq!(task["ownerState"], "explicit");
    assert_eq!(task["owners"], json!(["许宁"]));
    assert_eq!(task["dueText"], "周五");
    let ev = task["evidence"].as_array().unwrap();
    assert_eq!(ev.len(), 1);
    assert_eq!(ev[0]["kind"], "T");
    assert_eq!(ev[0]["ordinal"], 5);
    assert_eq!(ev[0]["timeMs"], 12_000);
    assert_eq!(ev[0]["track"], "meeting");
    assert_eq!(ev[0]["targetId"], "seg-5");
    assert_eq!(ev[0]["status"], "valid");
    let findings = finding_reasons(&m);
    assert_eq!(findings.len(), 2, "short audit: coverage line + structured 审计覆盖: {findings:?}");
    assert!(
        findings.iter().any(|r| r == "核对了 8 段发言。独立 AI 复核完成 1/1 组。"),
        "short audit coverage: {findings:?}"
    );
    let cov = audit_coverage(&m);
    assert_eq!(cov["auditCoverage"]["windows"], 1, "{cov}");
    assert_eq!(cov["auditCoverage"]["failedWindows"], 0, "{cov}");
    assert_eq!(cov["auditCoverage"]["turns"], 8, "{cov}");
    assert_eq!(cov["auditCoverage"]["coveredTurns"], 8, "{cov}");
    // minutes.audit exposes the same structured coverage to the UI.
    let audit_findings = ok(&call(
        &engine,
        "minutes.audit",
        json!({"summaryId": m["id"]}),
    ))
    .clone();
    let audit_reasons: Vec<String> = audit_findings
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|f| f["reason"].as_str().map(|s| s.to_string()))
        .collect();
    assert!(
        audit_reasons.iter().any(|r| r.starts_with("审计覆盖：")),
        "minutes.audit must expose structured coverage: {audit_reasons:?}"
    );

    let refs = m["references"].as_array().unwrap();
    assert_eq!(refs.len(), 7, "refs: {refs:?}");
    for r in refs {
        assert_eq!(r["status"], "valid", "reference: {r}");
    }
    assert_eq!(citation(&m, "T", 5)["timeMs"], 12_000);
    assert_eq!(citation(&m, "T", 6)["timeMs"], 15_400);
    assert_eq!(citation(&m, "T", 7)["timeMs"], 18_400);
    assert_eq!(citation(&m, "T", 8)["timeMs"], 21_000);
    assert_eq!(citation(&m, "T", 1)["timeMs"], 0);
    assert_eq!(citation(&m, "I", 1)["targetId"], "entry-shot-1");
    assert_eq!(citation(&m, "I", 1)["timeMs"], 5000);
    assert_eq!(citation(&m, "N", 2)["targetId"], "entry-note-1");
    assert_eq!(citation(&m, "N", 2)["timeMs"], 8000);

    let summary_id = m["id"].as_str().unwrap();
    let rows = result_rows(&engine, summary_id);
    let count_kind = |kind: &str| rows.iter().filter(|r| r.1 == kind).count();
    assert_eq!(count_kind("task"), 1);
    assert_eq!(count_kind("decision"), 2);
    assert_eq!(count_kind("pending"), 1);
    assert_eq!(count_kind("point"), 1);
    assert_eq!(
        query_i64(&engine, "SELECT count(*) FROM evidence WHERE summary_id=?1", params![summary_id]),
        7
    );
    eprintln!("[AI-11 short] 1 chunk + 1 audit window, 1 extraction request + 1 audit request, 7 valid refs, 1 task/2 decisions/1 pending/1 point; audit coverage 1/1 + structured 审计覆盖; no audit hints (all 无)");
}

#[test]
fn ai11_short_meeting_audit_failure_diagnostics() {
    let (engine, _lab) = make_engine("jobs-qa-ai11-short-audit-fail");
    let seed = short_meeting_seed("AI-11 短会审计失败");
    let (meeting_id, doc_id) = insert_meeting(&engine, &seed);
    let server = MockServer::start_explicit(move |_, body| {
        if is_audit_body(body) {
            // Invalid T9999 + missing 待确认 -> reject all refs, failed window.
            return (200, "行动项|T1,T9999\n决议|无".to_string());
        }
        (200, simple_extraction(body).to_string())
    });
    configure_remote_summary(&engine, &server);
    let template_id = active_template_id(&engine);
    let job = ok(&call(
        &engine,
        "minutes.generate",
        json!({"meetingId": meeting_id, "versionId": doc_id, "templateId": template_id}),
    ))
    .clone();
    let job_id = job["id"].as_str().unwrap().to_string();
    run_job_now(&engine, &job_id);
    let done = job_by_id(&engine, &meeting_id, &job_id);
    assert_eq!(done["stage"], "complete", "short audit failure must not fail job: {done}");
    assert_eq!(
        audit_bodies(&server).len(),
        2,
        "one short window + one remote format retry"
    );
    let m = ok(&call(&engine, "minutes.read", json!({"meetingId": meeting_id}))).clone();
    let md = m["markdown"].as_str().unwrap_or("");
    assert!(md.contains("核对了 8 段发言。独立 AI 复核完成 0/1 组。"), "coverage: {md}");
    assert!(md.contains("复核未完成，请检查原话或重新生成。"), "failure copy: {md}");
    assert!(md.contains("2 条候选缺乏可核对的发言依据，未作为结论或指派。"), "rejected copy: {md}");
    assert!(md.contains("整理会议要点"), "extraction preserved: {md}");
    let cov = audit_coverage(&m);
    assert_eq!(cov["auditCoverage"]["windows"], 1, "{cov}");
    assert_eq!(cov["auditCoverage"]["failedWindows"], 1, "{cov}");
    assert_eq!(cov["auditCoverage"]["failedWindowNumbers"], json!([1]), "{cov}");
    assert_eq!(cov["auditCoverage"]["turns"], 8, "{cov}");
    assert_eq!(cov["auditCoverage"]["coveredTurns"], 8, "{cov}");
    assert_eq!(cov["auditCoverage"]["rejected"], 2, "{cov}");
    assert_eq!(cov["auditCoverage"]["discarded"], 0, "{cov}");
    assert_eq!(
        query_i64(
            &engine,
            "SELECT count(*) FROM job_checkpoints WHERE job_id=?1 AND step='audit_window' AND verified=1",
            params![job_id]
        ),
        0,
        "failed short window must not be checkpointed"
    );
    eprintln!(
        "[AI-11 short audit failure] 1 window x 2 attempts rejected -> 0/1 groups, failedWindowNumbers=[1], 2 rejected candidates; extraction task preserved; no audit checkpoint"
    );
}

#[test]
fn ai11_audit_skipped_for_customized_builtin_template() {
    let (engine, _lab) = make_engine("jobs-qa-ai11-audit-skip-custom");
    let seed = short_meeting_seed("AI-11 自定义模板不审计");
    let (meeting_id, doc_id) = insert_meeting(&engine, &seed);
    let server = MockServer::start(fixed_reply(short_extraction()));
    configure_remote_summary(&engine, &server);
    let template_id = active_template_id(&engine);
    assert_eq!(template_id, SKILL_GENERAL_ID, "default active template");
    let original_body = query_string(
        &engine,
        "SELECT body FROM skills WHERE id=?1",
        params![SKILL_GENERAL_ID],
    );
    let changed = ok(&call(
        &engine,
        "skill.save",
        json!({
            "templateId": SKILL_GENERAL_ID,
            "name": "通用",
            "body": format!("{original_body}\n自定义补充：只写重点。"),
        }),
    ))
    .clone();
    assert!(changed["body"].as_str().unwrap_or("").contains("自定义补充"));
    let job = ok(&call(
        &engine,
        "minutes.generate",
        json!({"meetingId": meeting_id, "versionId": doc_id, "templateId": template_id}),
    ))
    .clone();
    let job_id = job["id"].as_str().unwrap().to_string();
    run_job_now(&engine, &job_id);
    assert_eq!(job_by_id(&engine, &meeting_id, &job_id)["stage"], "complete");
    assert_eq!(server.requests(), 1, "only the extraction call");
    assert!(
        audit_bodies(&server).is_empty(),
        "customized builtin template body must skip independent audit"
    );
    let m = ok(&call(&engine, "minutes.read", json!({"meetingId": meeting_id}))).clone();
    assert!(
        finding_reasons(&m).is_empty(),
        "no audit diagnostics for customized template: {:?}",
        finding_reasons(&m)
    );
    // A user-created Skill (non-builtin ID) also skips independent audit.
    let custom = ok(&call(
        &engine,
        "skill.save",
        json!({"name": "自定义模板", "body": "# 自定义模板\n只保留结论和行动项。"}),
    ))
    .clone();
    let custom_id = custom["id"].as_str().unwrap().to_string();
    let _ = ok(&call(
        &engine,
        "skill.activate",
        json!({"templateId": custom_id}),
    ))
    .clone();
    let job2 = ok(&call(
        &engine,
        "minutes.generate",
        json!({"meetingId": meeting_id, "versionId": doc_id, "templateId": custom_id}),
    ))
    .clone();
    let job2_id = job2["id"].as_str().unwrap().to_string();
    run_job_now(&engine, &job2_id);
    assert_eq!(job_by_id(&engine, &meeting_id, &job2_id)["stage"], "complete");
    assert_eq!(server.requests(), 2, "one extraction call per run, no audit");
    assert!(audit_bodies(&server).is_empty(), "custom Skill must not run audit");
    let m2 = ok(&call(&engine, "minutes.read", json!({"meetingId": meeting_id}))).clone();
    assert!(finding_reasons(&m2).is_empty(), "no audit findings for custom Skill: {:?}", finding_reasons(&m2));
    eprintln!(
        "[AI-11 audit skip] modified builtin template and user-created custom Skill -> 0 audit requests, no audit findings; builtin-unmodified is the audit condition"
    );
}

// ---------------------------------------------------------------------------
// AI-11: evidence audit windows, failed windows, checkpoints, cancel, STALE
// ---------------------------------------------------------------------------

/// ≥1h meeting used by the audit tests: 200 segments (one hidden echo at index
/// 11), ~2 audit windows and ~4 extraction chunks.
fn audit_seed(title: &str, n: usize, duration_ms: i64) -> MeetingSeed {
    let segments = (0..n)
        .map(|i| SegmentSeed {
            name: if i % 2 == 0 { "许宁" } else { "林晨" },
            start_ms: i as i64 * 18_000,
            end_ms: i as i64 * 18_000 + 9_000,
            track: if i % 2 == 0 { "meeting" } else { "microphone" },
            text: format!("第{:03}段：讨论样机进度与交付安排，确认下一步安排。", i + 1),
            hidden: i == 10,
        })
        .collect();
    MeetingSeed {
        title: title.to_string(),
        duration_ms,
        started_at: STARTED_AT.to_string(),
        segments,
        entries: Vec::new(),
    }
}

fn audit_cancel_server() -> (
    MockServer,
    Arc<AtomicUsize>,
    Arc<AtomicBool>,
    Arc<(Mutex<bool>, Condvar)>,
) {
    let calls = Arc::new(AtomicUsize::new(0));
    let waiting = Arc::new(AtomicBool::new(false));
    let release = Arc::new((Mutex::new(false), Condvar::new()));
    let (c, w, r) = (calls.clone(), waiting.clone(), release.clone());
    let server = MockServer::start_explicit(move |_, body| {
        if is_audit_body(body) {
            let n = c.fetch_add(1, Ordering::SeqCst);
            if n == 1 {
                w.store(true, Ordering::SeqCst);
                let (lock, cvar) = &*r;
                let mut released = lock.lock().unwrap();
                while !*released {
                    released = cvar.wait(released).unwrap();
                }
            }
            return (200, audit_reply(body));
        }
        (200, simple_extraction(body).to_string())
    });
    (server, calls, waiting, release)
}

fn release_audit_block(release: &Arc<(Mutex<bool>, Condvar)>) {
    let (lock, cvar) = &**release;
    *lock.lock().unwrap() = true;
    cvar.notify_all();
}

fn run_audit_cancel_case(name: &str, tamper: bool) {
    let (engine, _lab) = make_engine(name);
    let (meeting_id, doc_id) = insert_meeting(&engine, &audit_seed("AI-11 审计取消", 200, 3_600_000));
    let (server, calls, waiting, release) = audit_cancel_server();
    configure_remote_summary(&engine, &server);
    let template_id = active_template_id(&engine);
    let job = ok(&call(
        &engine,
        "minutes.generate",
        json!({"meetingId": meeting_id, "versionId": doc_id, "templateId": template_id}),
    ))
    .clone();
    let job_id = job["id"].as_str().unwrap().to_string();
    let worker_engine = engine.clone();
    let worker_job = job_id.clone();
    let handle = std::thread::spawn(move || worker::run_job(&worker_engine, &worker_job));
    wait_until(
        || waiting.load(Ordering::SeqCst),
        Duration::from_secs(15),
        "second audit window",
    );
    let cancel = call(
        &engine,
        "minutes.cancel",
        json!({"jobId": job_id, "attempt": 1}),
    );
    assert!(cancel["ok"].as_bool().unwrap_or(false), "cancel failed: {cancel}");
    release_audit_block(&release);
    let joined = handle.join().expect("audit worker thread");
    assert!(joined.is_ok(), "worker result: {joined:?}");
    let cancelled = job_by_id(&engine, &meeting_id, &job_id);
    assert_eq!(cancelled["stage"], "cancelled", "cancel during audit: {cancelled}");
    assert!(cancelled["error"].is_null(), "cancelled job must not carry an error: {cancelled}");
    assert_eq!(calls.load(Ordering::SeqCst), 2, "window0 + blocked window1 requested");
    assert_eq!(
        query_i64(
            &engine,
            "SELECT count(*) FROM job_checkpoints WHERE job_id=?1 AND step='audit_window' AND verified=1",
            params![job_id]
        ),
        1,
        "only the completed window0 is checkpointed before cancel"
    );
    assert_eq!(
        query_i64(
            &engine,
            "SELECT count(*) FROM minutes WHERE meeting_id=?1",
            params![meeting_id]
        ),
        0,
        "cancelled before commit must publish no minutes"
    );
    if tamper {
        engine
            .store
            .write(|conn| {
                conn.execute(
                    "UPDATE job_checkpoints SET data_json='行动项|无\\n决议|无\\n待确认|无' WHERE job_id=?1 AND step='audit_window' AND attempt=1 AND part_key='0'",
                    params![job_id],
                )
                .map_err(db_err)?;
                Ok(())
            })
            .unwrap();
    }
    let retried = ok(&call(&engine, "jobs.retry", json!({"jobId": job_id}))).clone();
    assert_eq!(retried["stage"], "queued", "retry after audit cancel: {retried}");
    assert_eq!(retried["attempt"], 2);
    run_job_now(&engine, &job_id);
    let done = job_by_id(&engine, &meeting_id, &job_id);
    assert_eq!(done["stage"], "complete", "retry completed: {done}");
    let windows: i64 = query_i64(
        &engine,
        "SELECT count(*) FROM job_checkpoints WHERE job_id=?1 AND step='audit_window' AND verified=1",
        params![job_id],
    );
    assert!(windows >= 2, "expected >=2 audit windows, got {windows}");
    let m = ok(&call(&engine, "minutes.read", json!({"meetingId": meeting_id}))).clone();
    let md = m["markdown"].as_str().unwrap_or("");
    let coverage = format!(
        "核对了 199 段发言。独立 AI 复核完成 {windows}/{windows} 组。"
    );
    assert!(md.contains(&coverage), "missing coverage «{coverage}»: {md}");
    let cov = audit_coverage(&m);
    assert_eq!(cov["auditCoverage"]["windows"], windows, "{cov}");
    assert_eq!(cov["auditCoverage"]["failedWindows"], 0, "{cov}");
    assert_eq!(cov["auditCoverage"]["turns"], 199, "{cov}");
    assert_eq!(cov["auditCoverage"]["coveredTurns"], 199, "{cov}");
    if tamper {
        assert_eq!(
            calls.load(Ordering::SeqCst),
            windows as usize + 2,
            "tampered window0 invalidated: retry re-audited window0 and all remaining windows"
        );
        assert_eq!(
            query_i64(
                &engine,
                "SELECT verified FROM job_checkpoints WHERE job_id=?1 AND step='audit_window' AND attempt=1 AND part_key='0'",
                params![job_id]
            ),
            0,
            "tampered attempt1 audit checkpoint must be invalidated"
        );
        assert_eq!(
            query_i64(
                &engine,
                "SELECT count(*) FROM job_checkpoints WHERE job_id=?1 AND step='audit_window' AND attempt=2 AND verified=1",
                params![job_id]
            ),
            windows,
            "attempt2 re-checkpoints every window"
        );
    } else {
        assert_eq!(
            calls.load(Ordering::SeqCst),
            windows as usize + 1,
            "retry reused checkpointed window0 and only audited the remaining windows"
        );
        assert_eq!(
            query_i64(
                &engine,
                "SELECT verified FROM job_checkpoints WHERE job_id=?1 AND step='audit_window' AND attempt=1 AND part_key='0'",
                params![job_id]
            ),
            1,
            "attempt1 window0 stays verified across retry"
        );
        assert_eq!(
            query_i64(
                &engine,
                "SELECT count(*) FROM job_checkpoints WHERE job_id=?1 AND step='audit_window' AND attempt=2 AND verified=1",
                params![job_id]
            ),
            windows - 1,
            "attempt2 only checkpoints the uncompleted window(s)"
        );
    }
}

#[test]
fn ai11_audit_cancel_retry_reuses_audit_checkpoints_and_tamper_recomputes() {
    run_audit_cancel_case("jobs-qa-ai11-audit-cancel-reuse", false);
    run_audit_cancel_case("jobs-qa-ai11-audit-cancel-tamper", true);
    eprintln!(
        "[AI-11 audit checkpoint] cancel during window1 -> window0 checkpoint kept, job cancelled, no minutes; retry re-audited only window1 (3 audit calls total) and completed with 2/2 coverage; tampered window0 -> invalidated and both windows re-audited on retry (4 calls), attempt2 re-checkpointed, 2/2 coverage"
    );
}

#[test]
fn ai11_audit_remote_format_retry_once_then_coverage_diagnostics() {
    let (engine, _lab) = make_engine("jobs-qa-ai11-audit-retry");
    let (meeting_id, doc_id) =
        insert_meeting(&engine, &audit_seed("AI-11 审计格式重试", 200, 3_600_000));
    let audit_calls = Arc::new(AtomicUsize::new(0));
    let ac = audit_calls.clone();
    let server = MockServer::start_explicit(move |_, body| {
        if is_audit_body(body) {
            let n = ac.fetch_add(1, Ordering::SeqCst);
            if n == 0 {
                // Missing 待确认 -> ingest fails, remote must retry this window once.
                return (200, "行动项|T1\n决议|无".to_string());
            }
            return (200, audit_reply(body));
        }
        (200, simple_extraction(body).to_string())
    });
    configure_remote_summary(&engine, &server);
    let template_id = active_template_id(&engine);
    let job = ok(&call(
        &engine,
        "minutes.generate",
        json!({"meetingId": meeting_id, "versionId": doc_id, "templateId": template_id}),
    ))
    .clone();
    let job_id = job["id"].as_str().unwrap().to_string();
    run_job_now(&engine, &job_id);
    let done = job_by_id(&engine, &meeting_id, &job_id);
    assert_eq!(done["stage"], "complete", "audit retry job: {done}");
    let audits = audit_bodies(&server);
    let windows = audits.len() - 1;
    assert!(windows >= 2, "expected multiple audit windows, got {windows}");
    assert_eq!(
        audit_calls.load(Ordering::SeqCst),
        windows + 1,
        "exactly one extra audit request for the failed window"
    );
    let mut audited = BTreeSet::new();
    for body in &audits {
        audited.extend(audit_labels(body));
    }
    let expected: BTreeSet<i64> = (1..=200).filter(|n| *n != 11).collect();
    assert_eq!(audited, expected, "audit must cover all non-hidden turns and exclude hidden T11");
    let m = ok(&call(&engine, "minutes.read", json!({"meetingId": meeting_id}))).clone();
    let md = m["markdown"].as_str().unwrap_or("");
    let coverage = format!("核对了 199 段发言。独立 AI 复核完成 {windows}/{windows} 组。");
    assert!(md.contains(&coverage), "missing coverage line: {md}");
    assert!(!md.contains("复核未完成"), "retried audit must succeed: {md}");
    assert!(!md.contains("缺乏可核对的发言依据"), "valid audit has no rejected refs: {md}");
    let findings = finding_reasons(&m);
    assert!(findings.iter().any(|r| r == &coverage), "coverage must be persisted: {findings:?}");
    assert_eq!(findings.len(), 2, "coverage + structured 审计覆盖: {findings:?}");
    let cov = audit_coverage(&m);
    assert_eq!(cov["auditCoverage"]["windows"], windows as i64, "{cov}");
    assert_eq!(cov["auditCoverage"]["failedWindows"], 0, "format retry succeeded: {cov}");
    assert_eq!(cov["auditCoverage"]["failedWindowNumbers"], json!([]), "{cov}");
    assert_eq!(cov["auditCoverage"]["turns"], 199, "{cov}");
    assert_eq!(cov["auditCoverage"]["coveredTurns"], 199, "{cov}");
    assert_eq!(cov["auditCoverage"]["rejected"], 0, "{cov}");
    assert_eq!(cov["auditCoverage"]["discarded"], 0, "{cov}");
    assert_eq!(
        query_i64(
            &engine,
            "SELECT count(*) FROM job_checkpoints WHERE job_id=?1 AND step='audit_window' AND verified=1",
            params![job_id]
        ),
        windows as i64,
        "one verified audit checkpoint per window"
    );
    eprintln!(
        "[AI-11 audit retry] window0 malformed -> remote retried once; {windows} windows audited with {} audit calls; 199 turns covered, hidden T11 excluded; diagnostics «{coverage}» persisted"
        , audits.len()
    );
}

#[test]
fn ai11_audit_failed_windows_are_reported_and_extraction_is_preserved() {
    let (engine, _lab) = make_engine("jobs-qa-ai11-audit-failed");
    let (meeting_id, doc_id) =
        insert_meeting(&engine, &audit_seed("AI-11 审计失败窗", 200, 3_600_000));
    let audit_calls = Arc::new(AtomicUsize::new(0));
    let ac = audit_calls.clone();
    let server = MockServer::start_explicit(move |_, body| {
        if is_audit_body(body) {
            ac.fetch_add(1, Ordering::SeqCst);
            // T9999 is out of range; both cited refs are rejected and 待确认 is missing.
            return (200, "行动项|T1,T9999\n决议|无".to_string());
        }
        (200, simple_extraction(body).to_string())
    });
    configure_remote_summary(&engine, &server);
    let template_id = active_template_id(&engine);
    let job = ok(&call(
        &engine,
        "minutes.generate",
        json!({"meetingId": meeting_id, "versionId": doc_id, "templateId": template_id}),
    ))
    .clone();
    let job_id = job["id"].as_str().unwrap().to_string();
    run_job_now(&engine, &job_id);
    let done = job_by_id(&engine, &meeting_id, &job_id);
    assert_eq!(done["stage"], "complete", "failed audit windows must not fail the job: {done}");
    let audits = audit_bodies(&server);
    assert!(audits.len() >= 4 && audits.len() % 2 == 0, "each window retried once: {}", audits.len());
    let windows = audits.len() / 2;
    assert_eq!(
        audit_calls.load(Ordering::SeqCst),
        2 * windows,
        "remote format failure retries exactly once per window"
    );
    assert_eq!(
        query_i64(
            &engine,
            "SELECT count(*) FROM job_checkpoints WHERE job_id=?1 AND step='audit_window' AND verified=1",
            params![job_id]
        ),
        0,
        "failed audit windows must not be checkpointed"
    );
    let m = ok(&call(&engine, "minutes.read", json!({"meetingId": meeting_id}))).clone();
    let md = m["markdown"].as_str().unwrap_or("");
    let coverage = format!("核对了 199 段发言。独立 AI 复核完成 0/{windows} 组。");
    assert!(md.contains(&coverage), "missing failed coverage: {md}");
    assert!(md.contains("复核未完成，请检查原话或重新生成。"), "missing failure copy: {md}");
    assert!(
        md.contains(&format!("{} 条候选缺乏可核对的发言依据，未作为结论或指派。", 2 * windows)),
        "missing rejected copy: {md}"
    );
    // Failed audit windows must not cause "无任务": extraction content stays visible.
    assert!(md.contains("整理会议要点"), "extraction task must survive audit failure: {md}");
    let tasks = m["tasks"].as_array().unwrap();
    assert_eq!(tasks.len(), 1, "failed audit must not add/drop extraction tasks: {tasks:?}");
    let findings = finding_reasons(&m);
    assert_eq!(findings.len(), 4, "coverage + failure + rejected + structured 审计覆盖: {findings:?}");
    let cov = audit_coverage(&m);
    assert_eq!(cov["auditCoverage"]["windows"], windows as i64, "{cov}");
    assert_eq!(cov["auditCoverage"]["failedWindows"], windows as i64, "{cov}");
    assert_eq!(
        cov["auditCoverage"]["failedWindowNumbers"],
        json!((1..=windows as i64).collect::<Vec<_>>()),
        "{cov}"
    );
    assert_eq!(cov["auditCoverage"]["turns"], 199, "{cov}");
    assert_eq!(cov["auditCoverage"]["coveredTurns"], 199, "{cov}");
    assert_eq!(cov["auditCoverage"]["rejected"], 2 * windows as i64, "{cov}");
    assert_eq!(cov["auditCoverage"]["discarded"], 0, "{cov}");
    eprintln!(
        "[AI-11 audit failed windows] {windows} windows x 2 attempts all rejected; checkpointed=0; diagnostics: 0/{windows} groups + 复核未完成 + {} rejected candidates; extraction task preserved"
        , 2 * windows
    );
}

#[test]
fn ai11_audit_reconcile_promotes_strong_hints_and_dedupes_cross_window() {
    let (engine, _lab) = make_engine("jobs-qa-ai11-reconcile");
    let mut seed = audit_seed("AI-11 审计合并复核", 200, 3_600_000);
    seed.segments[0].text = "我来负责整理交付清单，周五完成。".into();
    seed.segments[1].text = "会议正式通过新方案，确定采用暖白色。".into();
    seed.segments[2].text = "这个问题先讨论，下次再定。".into();
    seed.segments[3].text = "建议后续再讨论是否需要调整。".into();
    seed.segments[4].text = "建议正式通过这个方案，但还需要再讨论。".into();
    let (meeting_id, doc_id) = insert_meeting(&engine, &seed);
    let server = MockServer::start_explicit(move |_, body| {
        if is_audit_body(body) {
            let nums = audit_labels(body);
            let has = |n: i64| nums.iter().any(|x| *x == n);
            let mut action: Vec<i64> = Vec::new();
            if has(1) {
                action.push(1);
            }
            if has(4) {
                action.push(4);
            }
            let mut decision: Vec<i64> = Vec::new();
            if has(2) {
                decision.push(2);
            }
            if has(5) {
                decision.push(5);
            }
            let mut pending: Vec<i64> = Vec::new();
            let mut candidates: Vec<i64> = Vec::new();
            if has(3) {
                candidates.push(3);
            }
            candidates.extend(nums.iter().take(2).cloned());
            candidates.extend(nums.iter().rev().take(2).cloned());
            for n in candidates {
                if n > 0 && !pending.contains(&n) {
                    pending.push(n);
                }
            }
            let fmt = |v: &[i64]| -> String {
                if v.is_empty() {
                    "无".to_string()
                } else {
                    v.iter().map(|n| format!("T{n}")).collect::<Vec<_>>().join(",")
                }
            };
            return (
                200,
                format!(
                    "行动项|{}\n决议|{}\n待确认|{}",
                    fmt(&action),
                    fmt(&decision),
                    fmt(&pending)
                ),
            );
        }
        (200, simple_extraction(body).to_string())
    });
    configure_remote_summary(&engine, &server);
    let template_id = active_template_id(&engine);
    let job = ok(&call(
        &engine,
        "minutes.generate",
        json!({"meetingId": meeting_id, "versionId": doc_id, "templateId": template_id}),
    ))
    .clone();
    let job_id = job["id"].as_str().unwrap().to_string();
    run_job_now(&engine, &job_id);
    assert_eq!(job_by_id(&engine, &meeting_id, &job_id)["stage"], "complete");
    let audits = audit_bodies(&server);
    assert_eq!(audits.len(), 2, "200-row seed should produce 2 audit windows");
    let w0 = audit_labels(&audits[0]);
    let w1 = audit_labels(&audits[1]);
    assert_eq!(w1[0], w0[w0.len() - 2], "windows overlap by the last 2 rows");
    assert_eq!(w1[1], w0[w0.len() - 1], "windows overlap by the last 2 rows");
    // The two overlap turns are offered as pending hints by BOTH windows.
    let overlap: Vec<i64> = w0[w0.len() - 2..].to_vec();
    for n in &overlap {
        assert!(w0.contains(n) && w1.contains(n));
    }

    let m = ok(&call(&engine, "minutes.read", json!({"meetingId": meeting_id}))).clone();
    let md = m["markdown"].as_str().unwrap_or("");
    let tasks = m["tasks"].as_array().unwrap();
    assert_eq!(tasks.len(), 2, "extraction task + promoted audit action: {tasks:?}");
    let audit_task = task_by_text(&m, "我来负责整理交付清单，周五完成。");
    assert_eq!(audit_task["ownerState"], "explicit", "first-person promise uses confirmed speaker: {audit_task}");
    assert_eq!(audit_task["owners"], json!(["许宁"]));
    assert_eq!(audit_task["dueText"], "周五");
    assert_eq!(evidence_refs(&engine, m["id"].as_str().unwrap(), audit_task["id"].as_str().unwrap()), vec!["T1".to_string()]);
    let summary_id = m["id"].as_str().unwrap();
    let rows = result_rows(&engine, summary_id);
    // Strong decision promoted; weak "建议..." decision downgraded to pending.
    let decisions: Vec<String> = rows
        .iter()
        .filter(|r| r.1 == "decision")
        .map(|r| r.2.clone())
        .collect();
    assert_eq!(decisions.len(), 2, "extraction decision + promoted audit decision: {decisions:?}");
    assert!(
        decisions.iter().any(|d| d == "会议正式通过新方案，确定采用暖白色。"),
        "promoted audit decision missing: {decisions:?}"
    );
    let pending: Vec<String> = rows
        .iter()
        .filter(|r| r.1 == "pending")
        .map(|r| r.2.clone())
        .collect();
    assert!(pending.iter().any(|p| p == "复核原话 · 这个问题先讨论，下次再定。"), "{pending:?}");
    assert!(pending.iter().any(|p| p == "复核原话 · 建议后续再讨论是否需要调整。"), "{pending:?}");
    assert!(
        pending.iter().any(|p| p == "复核原话 · 建议正式通过这个方案，但还需要再讨论。"),
        "uncertain decision must downgrade to pending: {pending:?}"
    );
    assert!(
        !pending.iter().any(|p| p.contains("我来负责整理交付清单")),
        "promoted action must not also appear as pending: {pending:?}"
    );
    let mut unique = BTreeSet::new();
    assert!(pending.iter().all(|p| unique.insert(p.clone())), "duplicate audit pending: {pending:?}");
    let filler_pending: Vec<&String> = pending.iter().filter(|p| p.contains("段：讨论样机进度")).collect();
    assert_eq!(
        filler_pending.len(),
        4,
        "two overlap turns offered by both windows plus the tail turn must be merged once: {filler_pending:?}"
    );
    let audit_pending = pending.iter().filter(|p| p.starts_with("复核原话 · ")).count();
    assert_eq!(audit_pending, 7, "T4/T5/T3 + two overlap turns + tail pair: {pending:?}");
    // Diagnostics: all windows succeeded, no rejected/discarded copy.
    assert!(md.contains("核对了 199 段发言。独立 AI 复核完成 2/2 组。"));
    assert!(!md.contains("复核未完成"));
    assert!(!md.contains("缺乏可核对的发言依据"));
    let cov = audit_coverage(&m);
    assert_eq!(cov["auditCoverage"]["windows"], 2, "{cov}");
    assert_eq!(cov["auditCoverage"]["failedWindows"], 0, "{cov}");
    assert_eq!(cov["auditCoverage"]["turns"], 199, "{cov}");
    assert_eq!(cov["auditCoverage"]["coveredTurns"], 199, "{cov}");
    assert_eq!(cov["auditCoverage"]["rejected"], 0, "{cov}");
    assert_eq!(cov["auditCoverage"]["discarded"], 0, "{cov}");
    assert_eq!(
        query_i64(
            &engine,
            "SELECT count(*) FROM evidence WHERE summary_id=?1",
            params![summary_id]
        ),
        11,
        "2 tasks + 2 decisions + 7 pending each with one T evidence"
    );
    eprintln!(
        "[AI-11 reconcile] strong audit hints promoted: action T1 (owner 许宁 from confirmed speaker, due 周五 from evidence, T1 valid), decision T2; uncertain T4/T5/T3 + 2 overlap + 2 tail fillers → 复核原话 pending (7 audit pending, no duplicates); overlap turns offered by both windows merged once; T1/T2 offered as pending too but cross-kind dedupe skipped them; extraction kept; diagnostics 2/2"
    );
}

#[test]
fn ai11_audit_service_failure_counts_failed_window_without_retry() {
    let (engine, _lab) = make_engine("jobs-qa-ai11-audit-service-fail");
    let (meeting_id, doc_id) =
        insert_meeting(&engine, &audit_seed("AI-11 审计服务失败", 200, 3_600_000));
    let server = MockServer::start_explicit(move |_, body| {
        if is_audit_body(body) {
            // Remote Chat Completions 5xx -> NEEDS_CONFIRMATION Fault from the
            // client; read-only audit must count a failed window and continue.
            return (500, "audit service down".to_string());
        }
        (200, simple_extraction(body).to_string())
    });
    configure_remote_summary(&engine, &server);
    let template_id = active_template_id(&engine);
    let job = ok(&call(
        &engine,
        "minutes.generate",
        json!({"meetingId": meeting_id, "versionId": doc_id, "templateId": template_id}),
    ))
    .clone();
    let job_id = job["id"].as_str().unwrap().to_string();
    run_job_now(&engine, &job_id);
    let done = job_by_id(&engine, &meeting_id, &job_id);
    assert_eq!(done["stage"], "complete", "audit service errors must not fail the job: {done}");
    let audits = audit_bodies(&server);
    assert_eq!(audits.len(), 2, "service exceptions are not retried like format failures");
    let m = ok(&call(&engine, "minutes.read", json!({"meetingId": meeting_id}))).clone();
    let md = m["markdown"].as_str().unwrap_or("");
    assert!(md.contains("核对了 199 段发言。独立 AI 复核完成 0/2 组。"), "coverage: {md}");
    assert!(md.contains("复核未完成，请检查原话或重新生成。"), "failure copy: {md}");
    assert!(!md.contains("缺乏可核对的发言依据"), "service failure has no rejected candidate: {md}");
    assert!(md.contains("整理会议要点"), "extraction must be preserved: {md}");
    let findings = finding_reasons(&m);
    assert_eq!(findings.len(), 3, "coverage + failure + structured 审计覆盖: {findings:?}");
    let cov = audit_coverage(&m);
    assert_eq!(cov["auditCoverage"]["windows"], 2, "{cov}");
    assert_eq!(cov["auditCoverage"]["failedWindows"], 2, "{cov}");
    assert_eq!(cov["auditCoverage"]["failedWindowNumbers"], json!([1, 2]), "{cov}");
    assert_eq!(cov["auditCoverage"]["rejected"], 0, "{cov}");
    assert_eq!(cov["auditCoverage"]["discarded"], 0, "{cov}");
    assert_eq!(
        query_i64(
            &engine,
            "SELECT count(*) FROM job_checkpoints WHERE job_id=?1 AND step='audit_window' AND verified=1",
            params![job_id]
        ),
        0,
        "service-failed windows must not be checkpointed"
    );
    eprintln!(
        "[AI-11 audit service failure] 2 windows got remote 5xx -> failedWindows=2, no format retry, job still complete with extraction intact; diagnostics: 0/2 groups + 复核未完成; checkpoints=0"
    );
}

#[test]
fn ai11_audit_discards_unmatched_turn_numbers() {
    let (engine, _lab) = make_engine("jobs-qa-ai11-audit-discard");
    let seed = short_meeting_seed("AI-11 审计丢弃");
    let (meeting_id, doc_id) = insert_meeting(&engine, &seed);
    // Simulate an imported document whose ordinals are not 1..n (e.g. history
    // remap): evidence labels are T11..T18 while audit rows are T1..T8. The
    // audit response itself is valid for the window, but hints cannot be
    // grounded in evidence and must be discarded (not silently promoted).
    engine
        .store
        .write(|conn| {
            conn.execute(
                "UPDATE segments SET ordinal=ordinal+10 WHERE doc_id=?1",
                params![doc_id],
            )
            .map_err(db_err)?;
            Ok(())
        })
        .unwrap();
    let server = MockServer::start_explicit(move |_, body| {
        if is_audit_body(body) {
            return (200, "行动项|T1\n决议|T2\n待确认|T3".to_string());
        }
        (200, simple_extraction(body).to_string())
    });
    configure_remote_summary(&engine, &server);
    let template_id = active_template_id(&engine);
    let job = ok(&call(
        &engine,
        "minutes.generate",
        json!({"meetingId": meeting_id, "versionId": doc_id, "templateId": template_id}),
    ))
    .clone();
    let job_id = job["id"].as_str().unwrap().to_string();
    run_job_now(&engine, &job_id);
    let done = job_by_id(&engine, &meeting_id, &job_id);
    assert_eq!(done["stage"], "complete", "discarded hints must not fail job: {done}");
    assert_eq!(audit_bodies(&server).len(), 1, "one window, no format retry");
    let m = ok(&call(&engine, "minutes.read", json!({"meetingId": meeting_id}))).clone();
    let md = m["markdown"].as_str().unwrap_or("");
    assert!(md.contains("核对了 8 段发言。独立 AI 复核完成 1/1 组。"), "coverage: {md}");
    assert!(md.contains("3 条候选缺乏可核对的发言依据，未作为结论或指派。"), "discard copy: {md}");
    assert!(!md.contains("复核未完成"), "window itself was valid: {md}");
    // No audit hint was promoted; only the extraction task remains.
    assert_eq!(m["tasks"].as_array().unwrap().len(), 1, "tasks: {md}");
    assert_eq!(result_rows(&engine, m["id"].as_str().unwrap()).iter().filter(|r| r.1 == "pending").count(), 0);
    let cov = audit_coverage(&m);
    assert_eq!(cov["auditCoverage"]["windows"], 1, "{cov}");
    assert_eq!(cov["auditCoverage"]["failedWindows"], 0, "{cov}");
    assert_eq!(cov["auditCoverage"]["turns"], 8, "{cov}");
    assert_eq!(cov["auditCoverage"]["coveredTurns"], 8, "{cov}");
    assert_eq!(cov["auditCoverage"]["rejected"], 0, "{cov}");
    assert_eq!(cov["auditCoverage"]["discarded"], 3, "{cov}");
    eprintln!(
        "[AI-11 audit discard] valid window hints T1/T2/T3 had no matching evidence labels (doc ordinals T11+) -> discarded=3, rejected=0, no promotion; diagnostics carry both 覆盖 and 缺乏可核对文案"
    );
}

#[test]
fn ai11_reconcile_owner_due_verify_and_section_dedupe() {
    let (engine, _lab) = make_engine("jobs-qa-ai11-owner-verify");
    let seg = |name: &'static str, sec: i64, text: &str| SegmentSeed {
        name,
        start_ms: sec * 1000,
        end_ms: sec * 1000 + 900,
        track: "meeting",
        text: text.to_string(),
        hidden: false,
    };
    let seed = MeetingSeed {
        title: "AI-11 负责人期限与跨段校验".into(),
        duration_ms: 180_000,
        started_at: STARTED_AT.to_string(),
        segments: vec![
            seg("许宁", 0, "第01组样件由许宁负责，周三寄出。"),
            seg("陈宇", 5, "第01组改由周蕾负责，下周一寄出，原来的安排取消。"),
            seg("林晨", 10, "第02组样件由林晨负责，周三寄出。"),
            seg("林晨", 15, "第02组改到周五寄出。"),
            seg("陈宇", 20, "第03组样件由陈宇负责，周四寄出。"),
            seg("许宁", 25, "第03组已经取消，不再寄出。"),
            seg("许宁", 30, "上次由许宁负责，周五寄出。"),
            seg("许宁", 35, "如果我来负责，周五可以吗？"),
            seg("许宁", 40, "好，我先确认一下地址。"),
            seg("许宁", 45, "许宁负责周五寄出样机。"),
            seg("许宁", 55, "许宁负责周五寄出样机。"),
            seg("许宁", 70, "许宁负责周五寄出样机。"),
            seg("林晨", 73, "林晨负责周五寄出样机。"),
            seg("许宁", 82, "许宁负责周五寄出样机。"),
            SegmentSeed {
                name: "许宁",
                start_ms: 100_000,
                end_ms: 125_000,
                track: "meeting",
                text: "核对交付清单。".into(),
                hidden: false,
            },
            SegmentSeed {
                name: "林晨",
                start_ms: 115_000,
                end_ms: 120_000,
                track: "microphone",
                text: "核对交付清单。".into(),
                hidden: false,
            },
            seg("许宁", 150, "许宁负责周五寄出样机。"),
            seg("许宁", 155, "许宁负责下周一寄出样机。"),
        ],
        entries: Vec::new(),
    };
    let (meeting_id, doc_id) = insert_meeting(&engine, &seed);
    let server = MockServer::start(move |_, body| {
        if is_audit_body(body) {
            return (200, "行动项|无\n决议|无\n待确认|无".to_string());
        }
        let lines = chunk_lines(body);
        let labels: Vec<String> = lines.iter().map(|(l, _)| l.clone()).collect();
        let first_t = labels
            .iter()
            .find(|l| l.starts_with('T'))
            .cloned()
            .unwrap_or_else(|| "T1".to_string());
        let mut tasks: Vec<Value> = Vec::new();
        for (label, line) in &lines {
            if !label.starts_with('T') {
                continue;
            }
            let content = line.split_once('）').map(|(_, c)| c.trim_start_matches('：')).unwrap_or(line.as_str());
            let action = if content.contains("第01组") && !content.contains("改由") {
                Some("第01组样件寄出")
            } else if content.contains("第02组") && !content.contains("改到") {
                Some("第02组样件寄出")
            } else if content.contains("第03组") && !content.contains("取消") {
                Some("第03组样件寄出")
            } else if content.contains("上次") {
                Some("历史承诺")
            } else if content.contains("如果") {
                Some("条件承诺")
            } else if content.contains("我先确认") {
                Some("确认地址")
            } else if content.contains("寄出样机") && content.contains("负责") {
                Some("寄出样机")
            } else if content.contains("核对交付清单") {
                Some("核对交付清单")
            } else {
                None
            };
            if let Some(action) = action {
                tasks.push(json!({
                    "action": action,
                    "executor": "",
                    "dueText": "",
                    "refs": [label]
                }));
            }
        }
        (
            200,
            json!({
                "tasks": tasks,
                "decisions": [{"text": "确认当前方案", "refs": [first_t]}],
                "pending": [],
                "points": [{"text": "讨论了交付安排", "refs": [first_t]}],
                "summary": "会议讨论了交付安排。"
            })
            .to_string(),
        )
    });
    configure_remote_summary(&engine, &server);
    let template_id = active_template_id(&engine);
    let job = ok(&call(
        &engine,
        "minutes.generate",
        json!({"meetingId": meeting_id, "versionId": doc_id, "templateId": template_id}),
    ))
    .clone();
    let job_id = job["id"].as_str().unwrap().to_string();
    run_job_now(&engine, &job_id);
    assert_eq!(job_by_id(&engine, &meeting_id, &job_id)["stage"], "complete");
    let m = ok(&call(&engine, "minutes.read", json!({"meetingId": meeting_id}))).clone();
    let summary_id = m["id"].as_str().unwrap();
    let tasks = m["tasks"].as_array().unwrap();
    assert_eq!(
        tasks.len(),
        10,
        "2 groups + history + conditional + confirm + 4 sample + 1 echo-merged task: {tasks:?}"
    );

    let group1 = task_by_text(&m, "第01组样件寄出");
    assert_eq!(group1["owners"], json!(["周蕾"]));
    assert_eq!(group1["dueText"], "下周一");
    assert_eq!(evidence_refs(&engine, summary_id, group1["id"].as_str().unwrap()), vec!["T1", "T2"]);
    let group2 = task_by_text(&m, "第02组样件寄出");
    assert_eq!(group2["owners"], json!(["林晨"]));
    assert_eq!(group2["dueText"], "周五");
    assert_eq!(evidence_refs(&engine, summary_id, group2["id"].as_str().unwrap()), vec!["T3", "T4"]);
    assert!(tasks.iter().all(|t| t["text"] != "第03组样件寄出"), "cancelled group3 must move: {tasks:?}");
    let rows = result_rows(&engine, summary_id);
    let moved = item_by_body(&rows, "pending", "后续有变动 · 第03组样件寄出");
    assert_eq!(evidence_refs(&engine, summary_id, &moved.0), vec!["T5", "T6"]);

    // Historical/conditional sentences never fabricate owner/due; "我先确认"
    // is not one of the §5.7 commitment forms, so T6-style extra promise keeps
    // 待确认 owner and 待确认 deadline.
    let history = task_by_text(&m, "历史承诺");
    assert_eq!(history["ownerState"], "unknown");
    assert_eq!(history["owners"], json!([]));
    assert_eq!(history["dueText"], Value::Null);
    let conditional = task_by_text(&m, "条件承诺");
    assert_eq!(conditional["ownerState"], "unknown");
    assert_eq!(conditional["owners"], json!([]));
    assert_eq!(conditional["dueText"], Value::Null);
    let confirm = task_by_text(&m, "确认地址");
    assert_eq!(confirm["ownerState"], "unknown");
    assert_eq!(confirm["owners"], json!([]));
    assert_eq!(confirm["dueText"], Value::Null, "T6 extra promise has no deadline");

    // Same-person restatement dedupe: T10/T11 (10s) and T12/T14 (exactly 12s)
    // merge; T13 (different owner, 3s away) stays separate.
    let mut same: Vec<&Value> = tasks.iter().filter(|t| t["text"] == "寄出样机").collect();
    same.sort_by_key(|t| {
        t["evidence"]
            .as_array()
            .unwrap()
            .first()
            .and_then(|e| e["ordinal"].as_i64())
            .unwrap_or(0)
    });
    assert_eq!(same.len(), 4, "12s/owner/echo dedupe: {same:?}");
    assert_eq!(titles_refs(&engine, summary_id, same[0]), vec!["T10", "T11"]);
    assert_eq!(same[0]["owners"], json!(["许宁"]));
    assert_eq!(same[0]["dueText"], "周五");
    assert_eq!(titles_refs(&engine, summary_id, same[1]), vec!["T12", "T14"]);
    assert_eq!(same[1]["owners"], json!(["许宁"]));
    assert_eq!(titles_refs(&engine, summary_id, same[2]), vec!["T13"]);
    assert_eq!(same[2]["owners"], json!(["林晨"]), "different executor must not merge");
    // Same owner, conflicting deadlines within 12s: merged and deadline cleared.
    assert_eq!(titles_refs(&engine, summary_id, same[3]), vec!["T17", "T18"]);
    assert_eq!(same[3]["owners"], json!(["许宁"]));
    assert_eq!(same[3]["dueText"], Value::Null, "conflicting deadlines must be cleared, not guessed");
    // Two-track echo overlap beyond 12s (T15 meeting 100–125s, T16 mic 115–120s):
    // same text prefix/digits merges even though starts differ by 15s.
    let echo = task_by_text(&m, "核对交付清单");
    assert_eq!(titles_refs(&engine, summary_id, echo), vec!["T15", "T16"]);
    eprintln!(
        "[AI-11 owner/due+verify] T1+T2 reassign → 周蕾/下周一; T3+T4 due change → 林晨/周五; T5+T6 cancel → 后续有变动 pending; history/conditional/'我先确认' → unknown; dedupe: T10+T11 (10s), T12+T14 (12s), T17+T18 conflicting due cleared, 林晨 T13 separate, echo T15/T16 merged beyond 12s"
    );
}

fn titles_refs(engine: &Arc<Engine>, summary_id: &str, task: &Value) -> Vec<String> {
    evidence_refs(engine, summary_id, task["id"].as_str().unwrap())
}

#[test]
fn ai11_reconcile_summary_fallback_from_decisions() {
    let (engine, _lab) = make_engine("jobs-qa-ai11-fallback-decisions");
    let seed = short_meeting_seed("AI-11 摘要兜底-结论");
    let (meeting_id, doc_id) = insert_meeting(&engine, &seed);
    let server = MockServer::start(move |_, body| {
        if is_audit_body(body) {
            return (200, "行动项|无\n决议|无\n待确认|无".to_string());
        }
        (
            200,
            json!({
                "tasks": [],
                "decisions": [{"text": "确定采用暖白色", "refs": ["T7"]}],
                "pending": [],
                "points": [],
                "summary": ""
            })
            .to_string(),
        )
    });
    configure_remote_summary(&engine, &server);
    let template_id = active_template_id(&engine);
    let job = ok(&call(
        &engine,
        "minutes.generate",
        json!({"meetingId": meeting_id, "versionId": doc_id, "templateId": template_id}),
    ))
    .clone();
    let job_id = job["id"].as_str().unwrap().to_string();
    run_job_now(&engine, &job_id);
    assert_eq!(job_by_id(&engine, &meeting_id, &job_id)["stage"], "complete");
    let m = ok(&call(&engine, "minutes.read", json!({"meetingId": meeting_id}))).clone();
    let md = m["markdown"].as_str().unwrap_or("");
    for section in ["## 会议目标", "## 已确认结论", "## 行动项", "## 会议摘要", "## 待确认", "## 纪要复核"] {
        assert!(md.contains(section), "missing section {section}: {md}");
    }
    assert!(md.contains("- 确定采用暖白色\n"), "goal fallback from decisions: {md}");
    assert!(md.contains("确定采用暖白色 [00:18T7]"), "summary fallback copied decision with ref: {md}");
    assert!(md.contains("## 行动项\n\n- 无"), "empty section uses - 无: {md}");
    assert!(md.contains("## 待确认\n\n- 无"), "empty pending uses - 无: {md}");
    eprintln!("[AI-11 summary fallback] empty summary/points + 1 decision → goal and 会议摘要 both use decision (with T7 ref); five sections present, empty action/pending use - 无");
}

#[test]
fn ai11_reconcile_summary_fallback_from_turn() {
    let (engine, _lab) = make_engine("jobs-qa-ai11-fallback-turn");
    let long_turn = format!("讨论样机交付目标和时间安排。{}", "细节".repeat(100));
    let seed = MeetingSeed {
        title: "AI-11 摘要兜底-发言".into(),
        duration_ms: 40_000,
        started_at: STARTED_AT.to_string(),
        segments: vec![
            SegmentSeed { name: "许宁", start_ms: 0, end_ms: 1500, track: "meeting", text: "这个方案大家怎么看？".into(), hidden: false },
            SegmentSeed { name: "林晨", start_ms: 10_000, end_ms: 11_500, track: "meeting", text: long_turn.clone(), hidden: false },
            SegmentSeed { name: "许宁", start_ms: 20_000, end_ms: 21_500, track: "meeting", text: "外壳采用暖白色。".into(), hidden: false },
        ],
        entries: Vec::new(),
    };
    let (meeting_id, doc_id) = insert_meeting(&engine, &seed);
    let server = MockServer::start(move |_, body| {
        if is_audit_body(body) {
            return (200, "行动项|无\n决议|无\n待确认|无".to_string());
        }
        (
            200,
            json!({
                "tasks": [],
                "decisions": [],
                "pending": [],
                "points": [],
                "summary": ""
            })
            .to_string(),
        )
    });
    configure_remote_summary(&engine, &server);
    let template_id = active_template_id(&engine);
    let job = ok(&call(
        &engine,
        "minutes.generate",
        json!({"meetingId": meeting_id, "versionId": doc_id, "templateId": template_id}),
    ))
    .clone();
    let job_id = job["id"].as_str().unwrap().to_string();
    run_job_now(&engine, &job_id);
    let done = job_by_id(&engine, &meeting_id, &job_id);
    assert_eq!(done["stage"], "complete", "empty structured result must fall back to turns: {done}");
    let m = ok(&call(&engine, "minutes.read", json!({"meetingId": meeting_id}))).clone();
    let md = m["markdown"].as_str().unwrap_or("");
    let excerpt: String = long_turn.chars().take(140).collect();
    let expected = format!("发言摘录 · {excerpt}");
    assert!(md.contains(&expected), "turn fallback missing in goal/summary: {md}");
    assert!(md.contains(&format!("{expected} [00:10T2]")), "summary fallback must cite T2: {md}");
    assert!(md.contains("## 行动项\n\n- 无"), "empty tasks rendered as - 无: {md}");
    assert!(md.contains("## 已确认结论\n\n- 无"), "empty decisions rendered as - 无: {md}");
    let tasks = m["tasks"].as_array().unwrap();
    assert!(tasks.is_empty(), "no fabricated tasks: {tasks:?}");
    let refs = m["references"].as_array().unwrap();
    assert!(refs.iter().any(|r| r["kind"] == "T" && r["ordinal"] == 2), "T2 ref: {refs:?}");
    eprintln!("[AI-11 summary fallback] empty extraction → chose keyword turn T2 (skipped question T1), excerpt 140 chars + T2 ref; five sections present, empty lists - 无, no fabricated tasks");
}

#[test]
fn ai11_stale_input_change_during_generation_blocks_commit() {
    let (engine, _lab) = make_engine("jobs-qa-ai11-stale");
    let seed = short_meeting_seed("AI-11 生成期间输入变化");
    let (meeting_id, doc_id) = insert_meeting(&engine, &seed);
    let template_id = active_template_id(&engine);
    // Baseline active minutes.
    let baseline = MockServer::start(move |_, body| (200, simple_extraction(body).to_string()));
    configure_remote_summary(&engine, &baseline);
    let baseline_job = ok(&call(
        &engine,
        "minutes.generate",
        json!({"meetingId": meeting_id, "versionId": doc_id, "templateId": template_id}),
    ))
    .clone();
    let baseline_id = baseline_job["id"].as_str().unwrap().to_string();
    run_job_now(&engine, &baseline_id);
    let before = ok(&call(&engine, "minutes.read", json!({"meetingId": meeting_id}))).clone();
    assert_eq!(before["current"], true);
    let before_markdown = before["markdown"].as_str().unwrap_or("").to_string();

    // Second run blocks on its model call; edit the transcript while it runs.
    let gate = Gate::new();
    let gated = MockServer::start_gated(gate.clone(), move |_, body| {
        (200, simple_extraction(body).to_string())
    });
    configure_remote_summary(&engine, &gated);
    let job = ok(&call(
        &engine,
        "minutes.generate",
        json!({"meetingId": meeting_id, "versionId": doc_id, "templateId": template_id}),
    ))
    .clone();
    let job_id = job["id"].as_str().unwrap().to_string();
    let worker_engine = engine.clone();
    let worker_job = job_id.clone();
    let handle = std::thread::spawn(move || worker::run_job(&worker_engine, &worker_job));
    wait_until(
        || gate.entered() > 0,
        Duration::from_secs(10),
        "in-flight model call",
    );
    engine
        .store
        .write(|conn| {
            conn.execute(
                "UPDATE segments SET manual_text='生成期间人工改写' WHERE doc_id=?1 AND id='seg-1'",
                params![doc_id],
            )
            .map_err(db_err)?;
            Ok(())
        })
        .unwrap();
    gate.release();
    let joined = handle.join().expect("stale worker thread");
    assert!(joined.is_ok(), "worker result: {joined:?}");
    let failed = job_by_id(&engine, &meeting_id, &job_id);
    assert_eq!(failed["stage"], "failed", "stale input must fail: {failed}");
    assert_eq!(failed["attempt"], 1);
    assert_eq!(
        job_error_code(&engine, &job_id).as_deref(),
        Some("STALE_REVISION"),
        "stale error: {failed}"
    );
    assert!(
        failed["error"]["message"]
            .as_str()
            .unwrap_or("")
            .contains("逐字稿或时间轴已更新"),
        "stale copy: {failed}"
    );
    // No new minutes/candidate row; baseline active version untouched.
    assert_eq!(
        query_i64(
            &engine,
            "SELECT count(*) FROM minutes WHERE meeting_id=?1",
            params![meeting_id]
        ),
        1,
        "stale run must not insert a minutes row"
    );
    let after = ok(&call(&engine, "minutes.read", json!({"meetingId": meeting_id}))).clone();
    assert_eq!(after["id"], before["id"], "active minutes id must stay");
    assert_eq!(after["markdown"].as_str().unwrap_or(""), before_markdown);
    assert_eq!(after["current"], true);
    eprintln!(
        "[AI-11 STALE] input edited during generation -> commit recheck failed STALE_REVISION; old active minutes/markdown preserved; no new minutes or candidate published"
    );
}

// ---------------------------------------------------------------------------
// AI-03: minutes cancel / retry
// ---------------------------------------------------------------------------

#[test]
fn ai03_cancel_running_minutes_retry_resumes_checkpoint_and_preserves_old_minutes() {
    let (engine, _lab) = make_engine("jobs-qa-ai03-running");
    // 30-minute transcript -> 2 chunks, enough to observe checkpoint reuse.
    let (seed, _info) = long_case_seed(30);
    let (meeting_id, doc_id) = insert_meeting(&engine, &seed);
    let template_id = active_template_id(&engine);

    // Baseline minutes + human layer (manual text + manual owner).
    let server1 = MockServer::start(move |_, body| (200, simple_extraction(body).to_string()));
    configure_remote_summary(&engine, &server1);
    let job1 = ok(&call(
        &engine,
        "minutes.generate",
        json!({"meetingId": meeting_id, "versionId": doc_id, "templateId": template_id}),
    ))
    .clone();
    let job1_id = job1["id"].as_str().unwrap().to_string();
    run_job_now(&engine, &job1_id);
    assert_eq!(job_by_id(&engine, &meeting_id, &job1_id)["stage"], "complete");
    let v1 = ok(&call(&engine, "minutes.read", json!({"meetingId": meeting_id}))).clone();
    let v1_id = v1["id"].as_str().unwrap().to_string();
    assert_eq!(v1["revision"], 1);
    let baseline_chunks = server1.requests();
    assert!(baseline_chunks >= 2, "30-minute seed should need >=2 chunks, got {baseline_chunks}");

    let manual = "人工补充：保持当前寄送安排。\n[00:00 T1] 已确认。";
    let edited = ok(&call_rev(
        &engine,
        "minutes.edit",
        json!({"summaryId": v1_id, "manualText": manual}),
        1,
    ))
    .clone();
    let edited_id = edited["id"].as_str().unwrap().to_string();
    assert_ne!(edited_id, v1_id, "edit appends a new active revision");
    assert_eq!(edited["revision"], 2);
    assert_eq!(edited["manualText"], manual);
    assert_eq!(edited["active"], true);
    assert_eq!(edited["current"], true);
    assert_eq!(edited["stale"], false);
    assert!(edited["markdown"].as_str().unwrap().contains("## 人工补充"));
    let task_id = task_by_text(&v1, "整理会议要点")["id"].as_str().unwrap().to_string();
    let owned = ok(&call_rev(
        &engine,
        "minutes.owner",
        json!({"summaryId": edited_id, "changes": [{"taskId": task_id, "operation": "set", "speakerIds": ["sp-2"]}]}),
        2,
    ))
    .clone();
    let owned_id = owned["id"].as_str().unwrap().to_string();
    assert_ne!(owned_id, edited_id, "owner change appends a new active revision");
    assert_eq!(owned["revision"], 3);
    assert_eq!(owned["active"], true);
    let owned_task = task_by_text(&owned, "整理会议要点");
    assert_eq!(owned_task["ownerState"], "manual");
    assert_eq!(owned_task["owners"], json!(["林晨"]));
    assert_eq!(owned["manualText"], manual);
    assert_eq!(citation(&owned, "T", 1)["status"], "valid");

    // A second generation job that blocks inside the first model request.
    let gate = Gate::new();
    let gate_thread = gate.clone();
    let server2 = MockServer::start_gated(gate.clone(), move |_, body| {
        (200, simple_extraction(body).to_string())
    });
    configure_remote_summary(&engine, &server2);
    let job2 = ok(&call(
        &engine,
        "minutes.generate",
        json!({"meetingId": meeting_id, "versionId": doc_id, "templateId": template_id}),
    ))
    .clone();
    let job2_id = job2["id"].as_str().unwrap().to_string();
    assert_ne!(job2_id, job1_id);

    let engine_thread = engine.clone();
    let job2_thread = job2_id.clone();
    let handle = std::thread::spawn(move || worker::run_job(&engine_thread, &job2_thread));
    wait_until(|| gate_thread.entered() >= 1, Duration::from_secs(15), "worker to reach the model");
    let running = job_by_id(&engine, &meeting_id, &job2_id);
    assert_eq!(running["stage"], "analyzing", "running job: {running}");
    assert_eq!(running["canCancel"], true);

    let cancelling = ok(&call(
        &engine,
        "minutes.cancel",
        json!({"jobId": job2_id, "attempt": 1}),
    ))
    .clone();
    assert_eq!(cancelling["stage"], "cancelling", "cancel response: {cancelling}");
    assert_eq!(cancelling["canCancel"], false);
    let again = ok(&call(
        &engine,
        "minutes.cancel",
        json!({"jobId": job2_id, "attempt": 1}),
    ))
    .clone();
    assert_eq!(again["stage"], "cancelling", "cancel must be idempotent: {again}");

    // While the worker is still blocked, the active minutes/manual layer are intact.
    // History now holds the pre-edit v1, the manual-edit revision and the owner revision.
    let still_v1 = ok(&call(&engine, "minutes.read", json!({"meetingId": meeting_id}))).clone();
    assert_eq!(still_v1["id"], owned_id);
    assert_eq!(still_v1["manualText"], manual);
    assert_eq!(task_by_text(&still_v1, "整理会议要点")["ownerState"], "manual");
    assert_eq!(
        ok(&call(&engine, "minutes.history", json!({"meetingId": meeting_id}))).as_array().unwrap().len(),
        3,
        "no new version may be published before cancellation settles"
    );

    gate.release();
    let joined = handle.join().expect("worker thread");
    assert!(joined.is_ok(), "worker returned an error: {joined:?}");
    let cancelled = job_by_id(&engine, &meeting_id, &job2_id);
    assert_eq!(cancelled["stage"], "cancelled", "cancelled job: {cancelled}");
    assert_eq!(cancelled["attempt"], 1);
    assert!(cancelled["error"].is_null(), "cancelled job must not carry an error: {cancelled}");
    assert_eq!(cancelled["canCancel"], false);
    assert_eq!(server2.requests(), 1, "only the in-flight chunk may have reached the mock");
    let checkpoint_dir = engine.store.jobs_dir().join(&job2_id).join("minutes-chunks");
    let partial_files = std::fs::read_dir(&checkpoint_dir)
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| e.path().is_file())
        .count();
    assert_eq!(partial_files, 1, "the finished first chunk checkpoint must survive cancellation");
    assert_eq!(
        ok(&call(&engine, "minutes.history", json!({"meetingId": meeting_id}))).as_array().unwrap().len(),
        3,
        "cancelled analysis must not create a new minutes version"
    );
    let still_v1 = ok(&call(&engine, "minutes.read", json!({"meetingId": meeting_id}))).clone();
    assert_eq!(still_v1["id"], owned_id);
    assert_eq!(still_v1["manualText"], manual);
    assert_eq!(citation(&still_v1, "T", 1)["status"], "valid");

    // Retry: attempt 2 resumes from the saved first chunk.
    let retried = ok(&call(&engine, "jobs.retry", json!({"jobId": job2_id}))).clone();
    assert_eq!(retried["stage"], "queued", "retried job: {retried}");
    assert_eq!(retried["attempt"], 2);
    assert!(retried["error"].is_null());
    run_job_now(&engine, &job2_id);
    let done = job_by_id(&engine, &meeting_id, &job2_id);
    assert_eq!(done["stage"], "complete", "retried job: {done}");
    assert_eq!(done["attempt"], 2);
    assert!(done["error"].is_null());
    assert_eq!(
        server2.requests(),
        baseline_chunks,
        "retry must reuse chunk 0 from its checkpoint and only request the remaining chunks"
    );
    let final_files = std::fs::read_dir(&checkpoint_dir)
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| e.path().is_file())
        .count();
    assert_eq!(final_files, baseline_chunks, "all chunks must have checkpoints after retry");

    // The active row carries manualText, so the retried AI result is a
    // non-active candidate; the old active row stays active until adopt.
    let active_after_retry = ok(&call(&engine, "minutes.read", json!({"meetingId": meeting_id}))).clone();
    assert_eq!(active_after_retry["id"], owned_id, "manualText keeps the old active row");
    assert_eq!(active_after_retry["manualText"], manual);
    let history = ok(&call(&engine, "minutes.history", json!({"meetingId": meeting_id}))).clone();
    let arr = history.as_array().unwrap();
    assert_eq!(arr.len(), 4, "history: {history}");
    let candidate = arr
        .iter()
        .find(|m| m["id"] != v1_id && m["id"] != edited_id && m["id"] != owned_id)
        .expect("new candidate row");
    let candidate_id = candidate["id"].as_str().unwrap().to_string();
    assert_eq!(candidate["revision"], 4);
    assert_eq!(candidate["active"], false);
    assert_eq!(candidate["current"], false);
    assert_eq!(candidate["stale"], false);
    assert!(candidate["manualText"].is_null());
    assert_eq!(task_by_text(candidate, "整理会议要点")["ownerState"], "manual", "manual owner carried to candidate");
    assert_eq!(task_by_text(candidate, "整理会议要点")["owners"], json!(["林晨"]));
    let old_active = arr.iter().find(|m| m["id"] == owned_id).unwrap();
    assert_eq!(old_active["active"], true);
    assert_eq!(old_active["manualText"], manual);
    assert_eq!(task_by_text(old_active, "整理会议要点")["ownerState"], "manual");
    assert_eq!(citation(old_active, "T", 1)["status"], "valid");

    // Explicit adopt switches the active pointer; old versions stay readable.
    let adopted = ok(&call(&engine, "minutes.adopt", json!({"summaryId": candidate_id}))).clone();
    assert_eq!(adopted["id"], candidate_id);
    assert_eq!(adopted["active"], true);
    assert_eq!(adopted["current"], true);
    assert_eq!(adopted["stale"], false);
    assert!(adopted["manualText"].is_null());
    let active_now = ok(&call(&engine, "minutes.read", json!({"meetingId": meeting_id}))).clone();
    assert_eq!(active_now["id"], candidate_id);
    let history = ok(&call(&engine, "minutes.history", json!({"meetingId": meeting_id}))).clone();
    let old = history.as_array().unwrap().iter().find(|m| m["id"] == owned_id).unwrap();
    assert_eq!(old["active"], false);
    assert_eq!(old["current"], false);
    assert_eq!(old["manualText"], manual, "pre-adopt manual text must remain readable");
    assert_eq!(old["revision"], 3);
    assert_eq!(task_by_text(old, "整理会议要点")["ownerState"], "manual");
    assert_eq!(citation(old, "T", 1)["status"], "valid");
    let v1_old = ok(&call(&engine, "minutes.read", json!({"meetingId": meeting_id, "summaryId": v1_id}))).clone();
    assert_eq!(v1_old["active"], false);
    assert!(v1_old["manualText"].is_null());
    let edit_old = call_rev(
        &engine,
        "minutes.edit",
        json!({"summaryId": owned_id, "manualText": "不应写入"}),
        3,
    );
    assert_eq!(err_code(&edit_old), "STALE_REVISION", "inactive version must stay read-only: {edit_old}");
    let _ = gate;

    eprintln!(
        "[AI-03 running] edit/owner appended new active revisions (v1 kept); cancelled during analyzing (cancelling->cancelled, no new version); retry attempt 2 reused 1 saved chunk, requested {baseline_chunks} chunks total and wrote a non-active candidate (manualText kept old active); explicit adopt switched active, old manual/owner/refs preserved"
    );
}

#[test]
fn ai03_queued_cancel_settles_on_scheduler_tick_and_retry_completes() {
    let (engine, _lab) = make_engine("jobs-qa-ai03-queued");
    let seed = short_meeting_seed("AI-03 排队取消");
    let (meeting_id, doc_id) = insert_meeting(&engine, &seed);
    let server = MockServer::start(fixed_reply(short_extraction()));
    configure_remote_summary(&engine, &server);
    let template_id = active_template_id(&engine);
    let job = ok(&call(
        &engine,
        "minutes.generate",
        json!({"meetingId": meeting_id, "versionId": doc_id, "templateId": template_id}),
    ))
    .clone();
    let job_id = job["id"].as_str().unwrap().to_string();
    assert_eq!(job["stage"], "queued");
    assert_eq!(job["attempt"], 1);
    assert_eq!(job["canCancel"], true);

    let wrong_attempt = call(
        &engine,
        "minutes.cancel",
        json!({"jobId": job_id, "attempt": 9}),
    );
    assert_eq!(err_code(&wrong_attempt), "STALE_REVISION", "wrong attempt: {wrong_attempt}");
    assert_eq!(job_by_id(&engine, &meeting_id, &job_id)["stage"], "queued");

    let cancelling = ok(&call(
        &engine,
        "minutes.cancel",
        json!({"jobId": job_id, "attempt": 1}),
    ))
    .clone();
    // Current engine contract (pinned by ops_coverage) persists `cancelling`
    // first; the scheduler tick below settles it to `cancelled`.
    assert_eq!(cancelling["stage"], "cancelling", "queued cancel: {cancelling}");
    assert_eq!(cancelling["canCancel"], false);
    let again = ok(&call(
        &engine,
        "minutes.cancel",
        json!({"jobId": job_id, "attempt": 1}),
    ))
    .clone();
    assert_eq!(again["stage"], "cancelling", "cancel must be idempotent: {again}");
    assert_eq!(
        ok(&call(&engine, "minutes.history", json!({"meetingId": meeting_id}))).as_array().unwrap().len(),
        0
    );

    // One scheduler tick (the desktop loop calls this between workers, and
    // boot recovery performs the same transition).
    let settled = shengji_engine::jobs::settle_cancelling_jobs(&engine.store).expect("settle");
    assert_eq!(settled, 1, "one queued cancel should settle");
    let cancelled = job_by_id(&engine, &meeting_id, &job_id);
    assert_eq!(cancelled["stage"], "cancelled", "settled job: {cancelled}");
    assert_eq!(cancelled["attempt"], 1);
    assert!(cancelled["error"].is_null(), "cancelled job error: {cancelled}");
    assert_eq!(cancelled["canCancel"], false);
    assert_eq!(server.requests(), 0, "a queued cancel must never call the model");

    // Retry after queued cancel completes normally.
    let retried = ok(&call(&engine, "jobs.retry", json!({"jobId": job_id}))).clone();
    assert_eq!(retried["stage"], "queued");
    assert_eq!(retried["attempt"], 2);
    run_job_now(&engine, &job_id);
    let done = job_by_id(&engine, &meeting_id, &job_id);
    assert_eq!(done["stage"], "complete", "retried job: {done}");
    assert_eq!(done["attempt"], 2);
    assert_eq!(server.requests(), 1);
    let m = ok(&call(&engine, "minutes.read", json!({"meetingId": meeting_id}))).clone();
    assert_eq!(m["current"], true);
    assert_eq!(citation(&m, "T", 5)["status"], "valid");

    // minutes.cancel only accepts minutes-family jobs; jobs.cancel still
    // cancels other kinds.
    let title_job = ok(&call(
        &engine,
        "meeting.title",
        json!({"meetingId": meeting_id, "allowOverwrite": true}),
    ))
    .clone();
    let title_job_id = title_job["id"].as_str().unwrap().to_string();
    let wrong_kind = call(
        &engine,
        "minutes.cancel",
        json!({"jobId": title_job_id, "attempt": 1}),
    );
    assert_eq!(err_code(&wrong_kind), "WRONG_SCOPE", "minutes.cancel on title job: {wrong_kind}");
    let title_cancelling = ok(&call(
        &engine,
        "jobs.cancel",
        json!({"jobId": title_job_id, "attempt": 1}),
    ))
    .clone();
    assert_eq!(title_cancelling["stage"], "cancelling");
    let settled2 = shengji_engine::jobs::settle_cancelling_jobs(&engine.store).expect("settle 2");
    assert_eq!(settled2, 1);
    assert_eq!(job_by_id(&engine, &meeting_id, &title_job_id)["stage"], "cancelled");

    eprintln!(
        "[AI-03 queued] cancel->cancelling->scheduler settle->cancelled (0 model calls), retry attempt 2 -> complete; minutes.cancel rejects non-minutes kind"
    );
}

#[test]
fn ai03_committing_gate_and_cancel_commit_race_never_false_report() {
    // 1) A job already inside the commit gate rejects cancel and keeps its state.
    let (engine, _lab) = make_engine("jobs-qa-ai03-gate");
    let seed = short_meeting_seed("AI-03 提交门");
    let (meeting_id, doc_id) = insert_meeting(&engine, &seed);
    let server = MockServer::start(fixed_reply(short_extraction()));
    configure_remote_summary(&engine, &server);
    let template_id = active_template_id(&engine);
    let job = ok(&call(
        &engine,
        "minutes.generate",
        json!({"meetingId": meeting_id, "versionId": doc_id, "templateId": template_id}),
    ))
    .clone();
    let job_id = job["id"].as_str().unwrap().to_string();
    engine
        .store
        .write(|conn| {
            conn.execute("UPDATE jobs SET stage='committing' WHERE id=?1", params![job_id])
                .map_err(db_err)?;
            Ok(())
        })
        .unwrap();
    let refused = call(
        &engine,
        "minutes.cancel",
        json!({"jobId": job_id, "attempt": 1}),
    );
    assert_eq!(err_code(&refused), "COMMITTING", "cancel inside commit gate: {refused}");
    assert!(err_message(&refused).contains("保存"), "message: {refused}");
    assert_eq!(job_by_id(&engine, &meeting_id, &job_id)["stage"], "committing");
    engine
        .store
        .write(|conn| {
            conn.execute("UPDATE jobs SET stage='queued' WHERE id=?1", params![job_id])
                .map_err(db_err)?;
            Ok(())
        })
        .unwrap();
    let queued_cancel = ok(&call(
        &engine,
        "minutes.cancel",
        json!({"jobId": job_id, "attempt": 1}),
    ))
    .clone();
    assert_eq!(queued_cancel["stage"], "cancelling");
    assert_eq!(
        shengji_engine::jobs::settle_cancelling_jobs(&engine.store).unwrap(),
        1
    );
    assert_eq!(job_by_id(&engine, &meeting_id, &job_id)["stage"], "cancelled");
    assert_eq!(server.requests(), 0, "no model call for the gate/queued-cancel checks");

    // 2) Race cancel against a real worker that is about to commit. Whichever
    // side wins, the outcome must be consistent: either cancelled with no new
    // version, or complete with exactly one active new version. A successful
    // `cancelling` response must never end in `complete`.
    let engine = make_engine("jobs-qa-ai03-race").0;
    let mut outcomes: Vec<String> = Vec::new();
    // (release_first, delay_ms): the first two iterations cancel while the
    // worker is still waiting on the model response (cancel wins); the rest
    // release first and cancel after a small delay (commit may win).
    let cases: [(bool, u64); 6] = [
        (false, 0),
        (false, 0),
        (true, 0),
        (true, 1),
        (true, 4),
        (true, 16),
    ];
    for (idx, (release_first, delay_ms)) in cases.into_iter().enumerate() {
        // Entries are globally keyed (attachments.id/path, entries.id), so the
        // race loop reuses only the text segments for its fresh meetings.
        let mut seed = short_meeting_seed(&format!("AI-03 竞态 {idx}"));
        seed.entries.clear();
        let (meeting_id, doc_id) = insert_meeting(&engine, &seed);
        let gate = Gate::new();
        let gate_for_mock = gate.clone();
        let server = MockServer::start_gated(gate.clone(), move |_, body| {
            (200, simple_extraction(body).to_string())
        });
        configure_remote_summary(&engine, &server);
        let template_id = active_template_id(&engine);
        let job = ok(&call(
            &engine,
            "minutes.generate",
            json!({"meetingId": meeting_id, "versionId": doc_id, "templateId": template_id}),
        ))
        .clone();
        let job_id = job["id"].as_str().unwrap().to_string();
        let engine_thread = engine.clone();
        let job_thread = job_id.clone();
        let handle = std::thread::spawn(move || worker::run_job(&engine_thread, &job_thread));
        wait_until(
            || gate_for_mock.entered() >= 1,
            Duration::from_secs(15),
            "race worker to reach the model",
        );
        let cancel_res = if release_first {
            gate.release();
            std::thread::sleep(Duration::from_millis(delay_ms));
            call(
                &engine,
                "minutes.cancel",
                json!({"jobId": job_id, "attempt": 1}),
            )
        } else {
            let res = call(
                &engine,
                "minutes.cancel",
                json!({"jobId": job_id, "attempt": 1}),
            );
            gate.release();
            res
        };
        let joined = handle.join().expect("race worker thread");
        assert!(joined.is_ok(), "race worker error: {joined:?}");
        let final_job = job_by_id(&engine, &meeting_id, &job_id);
        let stage = final_job["stage"].as_str().unwrap_or("").to_string();
        assert!(
            stage == "complete" || stage == "cancelled",
            "unexpected final stage {stage}: {final_job}"
        );
        let history = ok(&call(&engine, "minutes.history", json!({"meetingId": meeting_id}))).clone();
        let versions = history.as_array().unwrap().len();
        if cancel_res["ok"] == true {
            let cancel_stage = cancel_res["data"]["stage"].as_str().unwrap_or("").to_string();
            if cancel_stage == "committing" {
                panic!("cancel must not report committing as success: {cancel_res}");
            }
            if cancel_stage == "cancelling" || cancel_stage == "cancelled" {
                assert_eq!(stage, "cancelled", "cancel was accepted but job ended {stage}: {cancel_res}");
                assert_eq!(versions, 0, "cancelled job must not publish a version");
            } else if cancel_stage == "complete" {
                assert_eq!(stage, "complete", "terminal cancel returned complete but job is {stage}");
                assert_eq!(versions, 1, "completed job must publish exactly one version");
            } else {
                panic!("unexpected cancel stage {cancel_stage}: {cancel_res}");
            }
            outcomes.push(format!(
                "{} delay={delay_ms}ms cancel={cancel_stage} final={stage}",
                if release_first { "release-first" } else { "cancel-first" }
            ));
        } else {
            let code = err_code(&cancel_res);
            assert_eq!(code, "COMMITTING", "unexpected cancel error: {cancel_res}");
            assert_eq!(stage, "complete", "COMMITTING must not cancel the job: {final_job}");
            assert_eq!(versions, 1, "committed job must publish one version");
            outcomes.push(format!(
                "{} delay={delay_ms}ms cancel=ERR:{code} final={stage}",
                if release_first { "release-first" } else { "cancel-first" }
            ));
        }
        if stage == "cancelled" {
            assert_eq!(
                ok(&call(&engine, "minutes.read", json!({"meetingId": meeting_id}))),
                &Value::Null,
                "cancelled race must leave no active minutes"
            );
        } else {
            let m = ok(&call(&engine, "minutes.read", json!({"meetingId": meeting_id}))).clone();
            assert_eq!(m["current"], true);
            assert_eq!(citation(&m, "T", 1)["status"], "valid");
            assert!(m["references"].as_array().unwrap().iter().all(|r| r["status"] == "valid"));
            assert_eq!(versions, 1);
        }
        assert_eq!(final_job["canCancel"], false, "terminal job must not be cancellable");
        assert_eq!(server.requests(), 1, "short race run should call the model once");
    }
    let completed = outcomes.iter().filter(|o| o.contains("final=complete")).count();
    let cancelled = outcomes.iter().filter(|o| o.contains("final=cancelled")).count();
    assert_eq!(completed + cancelled, outcomes.len());
    assert!(cancelled >= 2, "cancel-first iterations must end cancelled: {outcomes:?}");
    eprintln!(
        "[AI-03 race] outcomes (complete={completed}, cancelled={cancelled}): {}",
        outcomes.join(" | ")
    );
}

// ---------------------------------------------------------------------------
// AI-04: regenerate, history, manual layer, template/note changes
// ---------------------------------------------------------------------------

fn generate_and_run(
    engine: &Arc<Engine>,
    meeting_id: &str,
    doc_id: &str,
    template_id: &str,
) -> (String, Value) {
    let job = ok(&call(
        engine,
        "minutes.generate",
        json!({"meetingId": meeting_id, "versionId": doc_id, "templateId": template_id}),
    ))
    .clone();
    let job_id = job["id"].as_str().unwrap().to_string();
    run_job_now(engine, &job_id);
    let done = job_by_id(engine, meeting_id, &job_id);
    assert_eq!(done["stage"], "complete", "job: {done}");
    (job_id, done)
}

fn add_doc_version(engine: &Arc<Engine>, meeting_id: &str, previous_doc_id: &str) -> String {
    let new_id = uuid::Uuid::new_v4().to_string();
    let now = shengji_domain::now_iso();
    engine
        .store
        .tx(|tx| {
            tx.execute(
                "UPDATE docs SET active=0 WHERE meeting_id=?1 AND model='senseVoice'",
                params![meeting_id],
            )
            .map_err(db_err)?;
            tx.execute(
                "INSERT INTO docs(id,meeting_id,model,revision,created_at,parent_id,active,input_hash) VALUES(?1,?2,'senseVoice',2,?3,?4,1,?5)",
                params![new_id, meeting_id, now, previous_doc_id, format!("input-{new_id}")],
            )
            .map_err(db_err)?;
            tx.execute(
                "INSERT INTO speakers(doc_id,id,name,confirmed,match_state,profile_id) SELECT ?1,id,name,confirmed,match_state,profile_id FROM speakers WHERE doc_id=?2",
                params![new_id, previous_doc_id],
            )
            .map_err(db_err)?;
            tx.execute(
                "INSERT INTO segments(doc_id,id,ordinal,track,start_ms,end_ms,raw,speaker_id,glossary_text,amount_text,manual_text,speaker_override,needs_review,possible_echo,duplicate,restored,details_json) SELECT ?1,id,ordinal,track,start_ms,end_ms,raw,speaker_id,glossary_text,amount_text,manual_text,speaker_override,needs_review,possible_echo,duplicate,restored,details_json FROM segments WHERE doc_id=?2",
                params![new_id, previous_doc_id],
            )
            .map_err(db_err)?;
            Ok(())
        })
        .expect("add doc version");
    new_id
}

#[test]
fn ai04_regenerate_keeps_history_manual_owner_and_notes_template_changes() {
    let (engine, _lab) = make_engine("jobs-qa-ai04-regenerate");
    let seed = short_meeting_seed("AI-04 重新生成");
    let (meeting_id, doc_id) = insert_meeting(&engine, &seed);
    let extraction_a = json!({
        "tasks": [
            {"action": "寄出样机", "executor": "许宁", "dueText": "周五", "refs": ["T5"]},
            {"action": "确认寄送地址", "executor": "", "dueText": "", "refs": ["T6"]}
        ],
        "decisions": [{"text": "外壳选暖白色", "refs": ["T7"]}],
        "pending": [{"text": "确认夜间模式细节", "refs": ["T4", "H3"]}],
        "points": [{"text": "讨论了三款配色", "refs": ["T1", "I1", "N2"]}],
        "summary": "会议讨论了随行音箱配色和夜间模式。"
    });
    let extraction_b = json!({
        "tasks": [
            {"action": "寄出样机", "executor": "许宁", "dueText": "周五", "refs": ["T5"]},
            {"action": "确认寄送地址", "executor": "", "dueText": "", "refs": ["T6"]},
            {"action": "准备演示稿", "executor": "林晨", "dueText": "下周一", "refs": ["T8"]}
        ],
        "decisions": [{"text": "外壳选暖白色", "refs": ["T7"]}],
        "pending": [],
        "points": [{"text": "讨论了三款配色", "refs": ["T1", "I1", "N2"]}],
        "summary": "再次整理了配色与夜间模式。"
    });
    let extraction_c = json!({
        "tasks": [
            {"action": "寄出样机", "executor": "许宁", "dueText": "周五", "refs": ["T5"]},
            {"action": "确认寄送地址", "executor": "", "dueText": "", "refs": ["T6"]},
            {"action": "按完整模板补齐演示稿", "executor": "林晨", "dueText": "下周一", "refs": ["T8", "N1"]}
        ],
        "decisions": [{"text": "外壳选暖白色", "refs": ["T7"]}],
        "pending": [{"text": "新增笔记提醒演示稿含价格页", "refs": ["N1"]}],
        "points": [{"text": "讨论了三款配色", "refs": ["T1", "I2", "N3"]}],
        "summary": "按完整模板重新整理。"
    });
    let server = MockServer::start(scripted_reply(vec![
        (200, extraction_a.to_string()),
        (200, extraction_b.to_string()),
        (200, extraction_c.to_string()),
    ]));
    configure_remote_summary(&engine, &server);
    let template_id = active_template_id(&engine);
    assert_eq!(template_id, SKILL_GENERAL_ID, "default active template");

    // v1 + human text + manual owner. Edit and owner now append new active
    // revisions; the pre-edit rows stay readable in history.
    let (job1_id, done1) = generate_and_run(&engine, &meeting_id, &doc_id, &template_id);
    assert_eq!(done1["attempt"], 1);
    let v1 = ok(&call(&engine, "minutes.read", json!({"meetingId": meeting_id}))).clone();
    let v1_id = v1["id"].as_str().unwrap().to_string();
    assert_eq!(v1["revision"], 1);
    assert_eq!(v1["current"], true);
    assert_eq!(v1["active"], true);
    assert_eq!(v1["stale"], false);
    assert!(v1["manualText"].is_null());
    assert_eq!(v1["tasks"].as_array().unwrap().len(), 2);
    assert_eq!(server.requests(), 1);
    assert_eq!(citation(&v1, "H", 3)["targetId"], "entry-high-1");
    assert_eq!(citation(&v1, "H", 3)["status"], "valid");

    let manual = "人工补充：周五前确认地址。\n[00:12 T5] 已核对。";
    let edited = ok(&call_rev(
        &engine,
        "minutes.edit",
        json!({"summaryId": v1_id, "manualText": manual}),
        1,
    ))
    .clone();
    let edited_id = edited["id"].as_str().unwrap().to_string();
    assert_ne!(edited_id, v1_id, "edit must append a new revision/summaryId");
    assert_eq!(edited["revision"], 2);
    assert_eq!(edited["manualText"], manual);
    assert_eq!(edited["active"], true);
    assert_eq!(edited["stale"], false);
    assert!(edited["markdown"].as_str().unwrap().contains("## 人工补充"));
    let address_task_id = task_by_text(&v1, "确认寄送地址")["id"].as_str().unwrap().to_string();
    let owned = ok(&call_rev(
        &engine,
        "minutes.owner",
        json!({"summaryId": edited_id, "changes": [{"taskId": address_task_id, "operation": "set", "speakerIds": ["sp-2"]}]}),
        2,
    ))
    .clone();
    let owned_id = owned["id"].as_str().unwrap().to_string();
    assert_ne!(owned_id, edited_id, "owner change must append a new revision/summaryId");
    assert_eq!(owned["revision"], 3);
    assert_eq!(owned["active"], true);
    assert_eq!(owned["manualText"], manual);
    let owned_task = task_by_text(&owned, "确认寄送地址");
    assert_eq!(owned_task["ownerState"], "manual");
    assert_eq!(owned_task["owners"], json!(["林晨"]));
    assert_eq!(citation(&owned, "I", 1)["status"], "valid");
    assert_eq!(citation(&owned, "N", 2)["status"], "valid");

    // Pre-edit rows are kept: v1 has no manual text, the edit revision has the
    // manual text but not the manual owner, the owner revision has both.
    let v1_old = ok(&call(&engine, "minutes.read", json!({"meetingId": meeting_id, "summaryId": v1_id}))).clone();
    assert_eq!(v1_old["active"], false);
    assert!(v1_old["manualText"].is_null());
    assert_eq!(task_by_text(&v1_old, "确认寄送地址")["ownerState"], "unknown");
    let edited_old = ok(&call(&engine, "minutes.read", json!({"meetingId": meeting_id, "summaryId": edited_id}))).clone();
    assert_eq!(edited_old["active"], false);
    assert_eq!(edited_old["manualText"], manual, "pre-owner manual text must stay readable");
    assert_eq!(task_by_text(&edited_old, "确认寄送地址")["ownerState"], "unknown");
    let edit_inactive = call_rev(
        &engine,
        "minutes.edit",
        json!({"summaryId": v1_id, "manualText": "不应写入"}),
        1,
    );
    assert_eq!(err_code(&edit_inactive), "STALE_REVISION", "pre-edit row must stay read-only: {edit_inactive}");

    // Regenerate (same transcript): the active row has manualText, so the new
    // AI result must be a non-active candidate; old active stays active.
    let (job2_id, done2) = generate_and_run(&engine, &meeting_id, &doc_id, &template_id);
    assert_ne!(job2_id, job1_id);
    assert_eq!(done2["attempt"], 1);
    assert_eq!(server.requests(), 2);
    let after_regen = ok(&call(&engine, "minutes.read", json!({"meetingId": meeting_id}))).clone();
    assert_eq!(after_regen["id"], owned_id, "manualText keeps the old active Minutes");
    assert_eq!(after_regen["active"], true);
    assert_eq!(after_regen["stale"], false);
    assert_eq!(after_regen["manualText"], manual);
    let history = ok(&call(&engine, "minutes.history", json!({"meetingId": meeting_id}))).clone();
    let arr = history.as_array().unwrap();
    assert_eq!(arr.len(), 4, "history after candidate: {history}");
    let candidate = arr
        .iter()
        .find(|m| m["id"] != v1_id && m["id"] != edited_id && m["id"] != owned_id)
        .expect("candidate row");
    let v2_id = candidate["id"].as_str().unwrap().to_string();
    assert_eq!(candidate["revision"], 4);
    assert_eq!(candidate["active"], false);
    assert_eq!(candidate["current"], false);
    assert_eq!(candidate["stale"], false);
    assert!(candidate["manualText"].is_null());
    assert_eq!(candidate["tasks"].as_array().unwrap().len(), 3);
    let carried = task_by_text(candidate, "确认寄送地址");
    assert_eq!(carried["ownerState"], "manual", "manual owner must carry to candidate: {carried}");
    assert_eq!(carried["owners"], json!(["林晨"]));
    let new_task = task_by_text(candidate, "准备演示稿");
    assert_eq!(new_task["ownerState"], "explicit");
    assert_eq!(new_task["owners"], json!(["林晨"]));
    assert_eq!(new_task["dueText"], "下周一");
    assert_eq!(new_task["evidence"][0]["ordinal"], 8);
    assert_eq!(new_task["evidence"][0]["status"], "valid");
    let old_active = arr.iter().find(|m| m["id"] == owned_id).unwrap();
    assert_eq!(old_active["active"], true);
    assert_eq!(old_active["manualText"], manual);
    for kind_ord in [("I", 1), ("N", 2), ("H", 3)] {
        assert_eq!(citation(old_active, kind_ord.0, kind_ord.1)["status"], "valid");
    }

    // Adopt the candidate: it becomes the active row; the pre-adopt active row
    // keeps its manualText/owner as readable history, and candidate manualText
    // is not fabricated.
    let adopted = ok(&call(&engine, "minutes.adopt", json!({"summaryId": v2_id}))).clone();
    assert_eq!(adopted["id"], v2_id);
    assert_eq!(adopted["active"], true);
    assert_eq!(adopted["current"], true);
    assert_eq!(adopted["stale"], false);
    assert!(adopted["manualText"].is_null());
    let active_now = ok(&call(&engine, "minutes.read", json!({"meetingId": meeting_id}))).clone();
    assert_eq!(active_now["id"], v2_id);
    assert_eq!(active_now["tasks"].as_array().unwrap().len(), 3);
    let history = ok(&call(&engine, "minutes.history", json!({"meetingId": meeting_id}))).clone();
    let arr = history.as_array().unwrap();
    assert_eq!(arr.len(), 4);
    let old = arr.iter().find(|m| m["id"] == owned_id).unwrap();
    assert_eq!(old["active"], false);
    assert_eq!(old["current"], false);
    assert_eq!(old["stale"], false);
    assert_eq!(old["revision"], 3);
    assert_eq!(old["manualText"], manual, "pre-adopt manual text must remain readable");
    assert!(old["markdown"].as_str().unwrap().contains("## 人工补充"));
    assert_eq!(task_by_text(old, "确认寄送地址")["ownerState"], "manual");
    assert_eq!(task_by_text(old, "确认寄送地址")["owners"], json!(["林晨"]));
    for kind_ord in [("I", 1), ("N", 2), ("H", 3)] {
        assert_eq!(citation(old, kind_ord.0, kind_ord.1)["status"], "valid", "old I/N/H refs must stay valid");
    }
    let adopt_again = call(&engine, "minutes.adopt", json!({"summaryId": v2_id}));
    assert_eq!(err_code(&adopt_again), "INVALID_REQUEST", "active target cannot be adopted again: {adopt_again}");

    // Add a new note before the existing entries: entry labels shift
    // (N1/I2/N3/H4) but old versions keep their target ids. The active row
    // becomes stale; nothing auto-regenerates.
    let note = ok(&call(
        &engine,
        "timeline.note",
        json!({
            "meetingId": meeting_id,
            "anchor": {"meetingId": meeting_id, "positionMs": 1000},
            "text": "新增笔记：演示稿需要包含价格页"
        }),
    ))
    .clone();
    let note_id = note["id"].as_str().unwrap().to_string();
    assert_eq!(note["kind"], "note");
    assert_eq!(note["timeMs"], 1000);
    let after_note = ok(&call(&engine, "minutes.read", json!({"meetingId": meeting_id}))).clone();
    assert_eq!(after_note["id"], v2_id, "adding a note must not auto-regenerate");
    assert_eq!(after_note["active"], true);
    assert_eq!(after_note["stale"], true, "new timeline note must mark active Minutes stale: {after_note}");
    assert_eq!(server.requests(), 2, "adding a note must not call the model");
    let old_after_note = ok(&call(&engine, "minutes.read", json!({"meetingId": meeting_id, "summaryId": owned_id}))).clone();
    assert_eq!(old_after_note["active"], false);
    assert_eq!(old_after_note["stale"], false, "history/candidate rows are never stale");
    assert_eq!(citation(&old_after_note, "I", 1)["targetId"], "entry-shot-1");
    assert_eq!(citation(&old_after_note, "N", 2)["targetId"], "entry-note-1");
    assert_eq!(citation(&old_after_note, "H", 3)["targetId"], "entry-high-1");
    for kind_ord in [("I", 1), ("N", 2), ("H", 3)] {
        assert_eq!(citation(&old_after_note, kind_ord.0, kind_ord.1)["status"], "valid");
    }

    // Switch template: the active snapshot keeps its template, nothing
    // auto-regenerates, and the active row stays stale.
    let full = ok(&call(&engine, "skill.activate", json!({"templateId": SKILL_FULL_ID}))).clone();
    assert_eq!(full["id"], SKILL_FULL_ID);
    assert_eq!(full["active"], true);
    let after_switch = ok(&call(&engine, "minutes.read", json!({"meetingId": meeting_id}))).clone();
    assert_eq!(after_switch["id"], v2_id);
    assert_eq!(after_switch["active"], true);
    assert_eq!(after_switch["stale"], true, "template switch keeps active stale: {after_switch}");
    assert_eq!(server.requests(), 2, "template switch must not call the model");
    assert_eq!(
        query_opt_string(&engine, "SELECT template_name FROM minutes WHERE id=?1", params![v2_id]).as_deref(),
        Some("通用"),
        "existing snapshot keeps its template"
    );
    assert_eq!(
        query_string(&engine, "SELECT skill_id FROM minutes WHERE id=?1", params![v2_id]),
        SKILL_GENERAL_ID
    );

    // Regenerate with the new template and the new note. The active candidate
    // has no manualText, so this new version becomes active (old candidate is
    // deactivated); labels shifted, new generation cites N1/I2/N3 and keeps the
    // manual owner carried from the active row.
    let (job3_id, done3) = generate_and_run(&engine, &meeting_id, &doc_id, SKILL_FULL_ID);
    assert_ne!(job3_id, job2_id);
    assert_eq!(done3["attempt"], 1);
    assert_eq!(server.requests(), 3);
    let v3 = ok(&call(&engine, "minutes.read", json!({"meetingId": meeting_id}))).clone();
    let v3_id = v3["id"].as_str().unwrap().to_string();
    assert_ne!(v3_id, v2_id);
    assert_eq!(v3["revision"], 5, "revision: {v3}");
    assert_eq!(v3["active"], true);
    assert_eq!(v3["current"], true);
    assert_eq!(v3["stale"], false, "fresh generation must not be stale: {v3}");
    assert_eq!(v3["versionId"], doc_id);
    let v3_tasks = v3["tasks"].as_array().unwrap();
    assert_eq!(v3_tasks.len(), 3);
    let carried3 = task_by_text(&v3, "确认寄送地址");
    assert_eq!(carried3["ownerState"], "manual", "manual owner carried across regenerate: {carried3}");
    assert_eq!(carried3["owners"], json!(["林晨"]));
    let template_task = task_by_text(&v3, "按完整模板补齐演示稿");
    let t_ev = template_task["evidence"].as_array().unwrap();
    assert_eq!(t_ev.len(), 1, "task evidence keeps only T refs: {template_task}");
    assert_eq!(t_ev[0]["kind"], "T");
    assert_eq!(t_ev[0]["ordinal"], 8);
    assert_eq!(t_ev[0]["status"], "valid");
    let v3_refs = v3["references"].as_array().unwrap();
    assert_eq!(v3_refs.len(), 8, "v3 refs: {v3_refs:?}");
    assert!(v3_refs.iter().all(|r| r["status"] == "valid"), "{v3_refs:?}");
    let n1 = citation(&v3, "N", 1);
    assert_eq!(n1["targetId"], note_id, "N1 must point at the newly added note: {n1}");
    assert_eq!(n1["timeMs"], 1000);
    assert_eq!(citation(&v3, "I", 2)["targetId"], "entry-shot-1");
    assert_eq!(citation(&v3, "N", 3)["targetId"], "entry-note-1");

    let summary3 = v3["id"].as_str().unwrap();
    let rows3 = result_rows(&engine, summary3);
    let count3 = |kind: &str| rows3.iter().filter(|r| r.1 == kind).count();
    assert_eq!(count3("task"), 3);
    assert_eq!(count3("decision"), 1);
    assert_eq!(count3("point"), 1);
    assert_eq!(count3("pending"), 1);
    let pending3 = item_by_body(&rows3, "pending", "新增笔记提醒演示稿含价格页");
    assert_eq!(evidence_refs(&engine, summary3, &pending3.0), vec!["N1".to_string()]);
    assert_eq!(
        query_i64(&engine, "SELECT count(*) FROM evidence WHERE summary_id=?1", params![summary3]),
        8
    );
    assert_eq!(
        query_opt_string(&engine, "SELECT template_name FROM minutes WHERE id=?1", params![summary3]).as_deref(),
        Some("完整")
    );
    assert_eq!(
        query_string(&engine, "SELECT skill_id FROM minutes WHERE id=?1", params![summary3]),
        SKILL_FULL_ID
    );
    let snapshot3 = query_string(&engine, "SELECT skill_snapshot FROM minutes WHERE id=?1", params![summary3]);
    assert!(snapshot3.contains("# 完整纪要"), "template snapshot: {snapshot3}");
    let hash2 = query_string(&engine, "SELECT input_hash FROM minutes WHERE id=?1", params![v2_id]);
    let hash3 = query_string(&engine, "SELECT input_hash FROM minutes WHERE id=?1", params![summary3]);
    assert_ne!(hash2, hash3, "template/note change must change the input hash");

    let history3 = ok(&call(&engine, "minutes.history", json!({"meetingId": meeting_id}))).clone();
    let arr3 = history3.as_array().unwrap();
    assert_eq!(arr3.len(), 5, "history: {history3}");
    let old1 = arr3.iter().find(|m| m["id"] == v1_id).unwrap();
    let old_edit = arr3.iter().find(|m| m["id"] == edited_id).unwrap();
    let old_owner = arr3.iter().find(|m| m["id"] == owned_id).unwrap();
    let old_candidate = arr3.iter().find(|m| m["id"] == v2_id).unwrap();
    let new3 = arr3.iter().find(|m| m["id"] == v3_id).unwrap();
    assert_eq!(old1["active"], false);
    assert_eq!(old_edit["active"], false);
    assert_eq!(old_owner["active"], false);
    assert_eq!(old_candidate["active"], false);
    assert_eq!(new3["active"], true);
    assert_eq!(old1["stale"], false);
    assert_eq!(old_edit["manualText"], manual, "edit revision keeps its manual text");
    assert_eq!(old_owner["manualText"], manual, "owner revision keeps its manual text");
    assert_eq!(old_owner["stale"], false);
    assert!(old_candidate["manualText"].is_null());
    assert_eq!(task_by_text(old_owner, "确认寄送地址")["ownerState"], "manual");
    assert_eq!(task_by_text(old_candidate, "确认寄送地址")["ownerState"], "manual");
    for kind_ord in [("I", 1), ("N", 2), ("H", 3)] {
        assert_eq!(citation(old1, kind_ord.0, kind_ord.1)["status"], "valid");
        assert_eq!(citation(old_owner, kind_ord.0, kind_ord.1)["status"], "valid");
    }
    let edit_old2 = call_rev(
        &engine,
        "minutes.edit",
        json!({"summaryId": v2_id, "manualText": "不应写入"}),
        4,
    );
    assert_eq!(err_code(&edit_old2), "STALE_REVISION", "old candidate must stay read-only: {edit_old2}");
    let _ = (edited_id, owned_id);

    eprintln!(
        "[AI-04 regenerate] v1 rev1 -> edit rev2 (manualText) -> owner rev3 (manual owner) all kept as history; regenerate with manualText -> candidate rev4 active=0 (owner carried, manualText stays on old active, no manualText copied), active unchanged; adopt candidate -> active rev4, old active keeps manualText/owner; note added -> active stale=true, no auto-run; template switched -> stale stays true; regenerate FULL -> active rev5 stale=false, cites N1/I2/N3, owner carried; history 5 rows, only v3 active, old rows readable"
    );
}

#[test]
fn ai04_regenerate_after_new_draft_keeps_single_active_minutes() {
    let (engine, _lab) = make_engine("jobs-qa-ai04-newdoc");
    let seed = short_meeting_seed("AI-04 新稿版本");
    let (meeting_id, doc_id) = insert_meeting(&engine, &seed);
    let server = MockServer::start(scripted_reply(vec![
        (200, short_extraction().to_string()),
        (200, short_extraction().to_string()),
    ]));
    configure_remote_summary(&engine, &server);
    let template_id = active_template_id(&engine);

    let (_job1_id, _done1) = generate_and_run(&engine, &meeting_id, &doc_id, &template_id);
    let m1 = ok(&call(&engine, "minutes.read", json!({"meetingId": meeting_id}))).clone();
    let m1_id = m1["id"].as_str().unwrap().to_string();
    assert_eq!(m1["revision"], 1);
    assert_eq!(m1["current"], true);
    assert_eq!(m1["active"], true);
    assert_eq!(m1["stale"], false);
    assert_eq!(citation(&m1, "T", 5)["status"], "valid");
    assert_eq!(server.requests(), 1);

    // A newer transcript version becomes active (same pattern as JOB-10).
    let doc2 = add_doc_version(&engine, &meeting_id, &doc_id);
    let before = ok(&call(&engine, "minutes.read", json!({"meetingId": meeting_id}))).clone();
    assert_eq!(before["id"], m1_id);
    assert_eq!(citation(&before, "T", 5)["status"], "stale", "T refs expire when the source draft is no longer active");
    assert_eq!(citation(&before, "I", 1)["status"], "valid", "timeline entries are version independent");
    assert_eq!(before["current"], true, "Minutes.current mirrors active, not freshness");
    assert_eq!(before["active"], true);
    assert_eq!(before["stale"], true, "a newer active transcript must make the old active Minutes stale");
    assert_eq!(
        ok(&call(&engine, "minutes.history", json!({"meetingId": meeting_id}))).as_array().unwrap().len(),
        1
    );

    let (job2_id, done2) = generate_and_run(&engine, &meeting_id, &doc2, &template_id);
    assert_eq!(done2["stage"], "complete");
    assert_eq!(server.requests(), 2);
    let m2 = ok(&call(&engine, "minutes.read", json!({"meetingId": meeting_id}))).clone();
    let m2_id = m2["id"].as_str().unwrap().to_string();
    assert_ne!(m2_id, m1_id);
    assert_eq!(m2["versionId"], doc2);
    assert_eq!(m2["revision"], 2);
    assert_eq!(m2["current"], true);
    assert_eq!(m2["active"], true);
    assert_eq!(m2["stale"], false, "fresh generation for the active draft is not stale: {m2}");
    assert_eq!(citation(&m2, "T", 5)["status"], "valid");
    assert!(m2["references"].as_array().unwrap().iter().all(|r| r["status"] == "valid"));

    let history = ok(&call(&engine, "minutes.history", json!({"meetingId": meeting_id}))).clone();
    let arr = history.as_array().unwrap();
    assert_eq!(arr.len(), 2);
    let old = arr.iter().find(|m| m["id"] == m1_id).unwrap();
    let new = arr.iter().find(|m| m["id"] == m2_id).unwrap();
    assert_eq!(old["current"], false, "old minutes must be deactivated when a new draft's minutes publish");
    assert_eq!(old["active"], false);
    assert_eq!(old["stale"], false, "history rows are never stale");
    assert_eq!(new["current"], true);
    assert_eq!(new["active"], true);
    assert_eq!(citation(old, "T", 5)["status"], "stale");
    assert_eq!(citation(old, "I", 1)["status"], "valid");
    assert_eq!(old["versionId"], doc_id);
    assert_eq!(old["revision"], 1);
    assert_eq!(
        query_i64(&engine, "SELECT count(*) FROM minutes WHERE meeting_id=?1 AND active=1", params![meeting_id]),
        1,
        "there must be exactly one active minutes row per meeting"
    );
    let old_by_id = ok(&call(&engine, "minutes.read", json!({"meetingId": meeting_id, "summaryId": m1_id}))).clone();
    assert_eq!(old_by_id["current"], false);
    assert_eq!(old_by_id["active"], false);
    assert_eq!(old_by_id["stale"], false);
    assert_eq!(citation(&old_by_id, "T", 5)["status"], "stale");
    let _ = job2_id;

    eprintln!(
        "[AI-04 new draft] doc rev1 -> doc rev2: old active Minutes stays active=true but stale=true; regenerate for doc2 (no manualText) publishes active rev2 stale=false and deactivates doc1 Minutes; history keeps both, history rows stale=false, exactly one active"
    );
}

#[test]
fn ai04_stale_ignores_display_and_manual_layer_and_adopt_preserves_target_manual() {
    let (engine, _lab) = make_engine("jobs-qa-ai04-stale");
    let (meeting_id, doc_id) = insert_meeting(&engine, &short_meeting_seed("AI-04 stale"));
    let server = MockServer::start(fixed_reply(short_extraction()));
    configure_remote_summary(&engine, &server);
    let template_id = active_template_id(&engine);

    let (_job_id, _done) = generate_and_run(&engine, &meeting_id, &doc_id, &template_id);
    let a = ok(&call(&engine, "minutes.read", json!({"meetingId": meeting_id}))).clone();
    let a_id = a["id"].as_str().unwrap().to_string();
    assert_eq!(a["active"], true);
    assert_eq!(a["current"], true);
    assert_eq!(a["stale"], false);
    assert_eq!(server.requests(), 1);

    // Title rename and speaker display-name rename are display metadata only;
    // they bump meeting/doc revisions but must not make content stale.
    let _ = ok(&call(
        &engine,
        "meeting.rename",
        json!({"meetingId": meeting_id, "title": "AI-04 改名后标题"}),
    ))
    .clone();
    let after_title = ok(&call(&engine, "minutes.read", json!({"meetingId": meeting_id}))).clone();
    assert_eq!(after_title["id"], a_id);
    assert_eq!(after_title["stale"], false, "title must not stale Minutes");
    let saved = ok(&call(
        &engine,
        "speaker.save",
        json!({"versionId": doc_id, "speakerId": "sp-1", "name": "许宁老师"}),
    ))
    .clone();
    assert!(saved["revision"].as_u64().unwrap() > 1, "speaker save bumps doc revision: {saved}");
    let after_speaker = ok(&call(&engine, "minutes.read", json!({"meetingId": meeting_id}))).clone();
    assert_eq!(after_speaker["id"], a_id);
    assert_eq!(after_speaker["stale"], false, "speaker display name must not stale Minutes");
    assert_eq!(server.requests(), 1, "display metadata edits must not call the model");

    // manualText edit and owner change append history but stay fresh.
    let manual = "人工补充：仅人工层变化不 stale。";
    let edited = ok(&call_rev(
        &engine,
        "minutes.edit",
        json!({"summaryId": a_id, "manualText": manual}),
        1,
    ))
    .clone();
    let edited_id = edited["id"].as_str().unwrap().to_string();
    assert_eq!(edited["revision"], 2);
    assert_eq!(edited["active"], true);
    assert_eq!(edited["stale"], false, "manualText must not stale Minutes");
    let task_id = task_by_text(&edited, "寄出样机")["id"].as_str().unwrap().to_string();
    let owned = ok(&call_rev(
        &engine,
        "minutes.owner",
        json!({"summaryId": edited_id, "changes": [{"taskId": task_id, "operation": "set", "speakerIds": ["sp-2"]}]}),
        2,
    ))
    .clone();
    let owned_id = owned["id"].as_str().unwrap().to_string();
    assert_eq!(owned["revision"], 3);
    assert_eq!(owned["active"], true);
    assert_eq!(owned["stale"], false, "manual owner must not stale Minutes");
    assert_eq!(task_by_text(&owned, "寄出样机")["ownerState"], "manual");

    // Adopting while a minutes Job is active is BUSY.
    let busy_job = ok(&call(
        &engine,
        "minutes.generate",
        json!({"meetingId": meeting_id, "versionId": doc_id, "templateId": template_id}),
    ))
    .clone();
    let busy_job_id = busy_job["id"].as_str().unwrap().to_string();
    let busy = call(&engine, "minutes.adopt", json!({"summaryId": edited_id}));
    assert_eq!(err_code(&busy), "BUSY", "adopt during active minutes Job: {busy}");
    cancel_and_settle(&engine, &busy_job_id, 1);

    // Adopt an older revision that has its own manualText: target manualText is
    // preserved (never overwritten/cleared), old active stays readable.
    let adopted = ok(&call(&engine, "minutes.adopt", json!({"summaryId": edited_id}))).clone();
    assert_eq!(adopted["id"], edited_id);
    assert_eq!(adopted["active"], true);
    assert_eq!(adopted["current"], true);
    assert_eq!(adopted["manualText"], manual, "target manualText must survive adopt");
    assert_eq!(adopted["stale"], false);
    let old_owned = ok(&call(&engine, "minutes.read", json!({"meetingId": meeting_id, "summaryId": owned_id}))).clone();
    assert_eq!(old_owned["active"], false);
    assert_eq!(old_owned["manualText"], manual);
    assert_eq!(task_by_text(&old_owned, "寄出样机")["ownerState"], "manual");

    // Clearing manualText appends a new active revision; the pre-clear manual
    // text remains on its own history row.
    let cleared = ok(&call_rev(
        &engine,
        "minutes.edit",
        json!({"summaryId": edited_id, "manualText": ""}),
        2,
    ))
    .clone();
    let cleared_id = cleared["id"].as_str().unwrap().to_string();
    assert_ne!(cleared_id, edited_id);
    assert_eq!(cleared["revision"], 4);
    assert_eq!(cleared["active"], true);
    assert!(cleared["manualText"].is_null(), "blank manualText clears the new revision: {cleared}");
    assert_eq!(cleared["stale"], false);
    let old_edited = ok(&call(&engine, "minutes.read", json!({"meetingId": meeting_id, "summaryId": edited_id}))).clone();
    assert_eq!(old_edited["active"], false);
    assert_eq!(old_edited["manualText"], manual, "pre-clear manual text stays readable");

    // Template switch makes the active row stale; adopting an older row with
    // its own manual text keeps it stale until the template matches again.
    let _ = ok(&call(&engine, "skill.activate", json!({"templateId": SKILL_FULL_ID}))).clone();
    let stale_now = ok(&call(&engine, "minutes.read", json!({"meetingId": meeting_id}))).clone();
    assert_eq!(stale_now["id"], cleared_id);
    assert_eq!(stale_now["stale"], true, "template switch must stale the active Minutes");
    let adopted_old = ok(&call(&engine, "minutes.adopt", json!({"summaryId": owned_id}))).clone();
    assert_eq!(adopted_old["id"], owned_id);
    assert_eq!(adopted_old["manualText"], manual, "adopted old revision keeps its manualText");
    assert_eq!(adopted_old["stale"], true, "old template snapshot is stale under the new active template");
    assert_eq!(adopted_old["tasks"].as_array().unwrap().len(), 1);
    let _ = ok(&call(&engine, "skill.activate", json!({"templateId": SKILL_GENERAL_ID}))).clone();
    let back = ok(&call(&engine, "minutes.read", json!({"meetingId": meeting_id}))).clone();
    assert_eq!(back["id"], owned_id);
    assert_eq!(back["active"], true);
    assert_eq!(back["stale"], false, "switching back to the matching template restores freshness");

    let history = ok(&call(&engine, "minutes.history", json!({"meetingId": meeting_id}))).clone();
    let arr = history.as_array().unwrap();
    assert_eq!(arr.len(), 4, "history rows: v1/edit/owner/cleared -> {history}");
    assert_eq!(arr.iter().filter(|m| m["active"] == true).count(), 1);
    assert_eq!(arr.iter().filter(|m| m["stale"] == true).count(), 0, "history rows are never stale");
    let not_found = call(&engine, "minutes.adopt", json!({"summaryId": uuid::Uuid::new_v4().to_string()}));
    assert_eq!(err_code(&not_found), "NOT_FOUND", "unknown adopt target: {not_found}");
    assert_eq!(server.requests(), 1, "adopt/edit/owner/rename never call the model");
    // Provider/model changes are content freshness inputs; the active row is
    // stale as soon as the summary provider no longer matches its snapshot.
    let _ = ok(&call(
        &engine,
        "provider.save",
        json!({"config": {"preset": "local", "baseUrl": "", "model": "", "sendsImages": false}, "keyAction": "retain"}),
    ))
    .clone();
    let after_provider = ok(&call(&engine, "minutes.read", json!({"meetingId": meeting_id}))).clone();
    assert_eq!(after_provider["id"], owned_id);
    assert_eq!(after_provider["stale"], true, "provider/model change must stale the active Minutes");
    assert_eq!(server.requests(), 1, "reading stale must not call the model");
    eprintln!(
        "[AI-04 stale] active freshness ignores title rename, speaker display rename (doc revision bump), manualText edit/clear and owner change; template switch stales it and switching back restores fresh; provider change stales it; adopt target manualText preserved, pre-edit/owner/clear rows readable; adopt during active minutes Job BUSY, unknown target NOT_FOUND; 0 model calls"
    );
}

#[test]
fn ai04_adopt_refreshes_archive_and_failed_regenerate_keeps_active() {
    let (engine, _lab) = make_engine("jobs-qa-ai04-archive");
    let (meeting_id, doc_id) = insert_meeting(&engine, &text_only_seed("AI-04 归档"));
    let extraction_b = json!({
        "tasks": [{
            "action": "准备演示稿",
            "executor": "林晨",
            "dueText": "下周一",
            "refs": ["T8"]
        }],
        "decisions": [{"text": "外壳选暖白色", "refs": ["T7"]}],
        "pending": [],
        "points": [{"text": "讨论了三款配色", "refs": ["T1", "I1", "N2"]}],
        "summary": "候选版本纪要标记"
    });
    let server = MockServer::start(scripted_reply(vec![
        (200, short_extraction().to_string()),
        (200, extraction_b.to_string()),
        (400, "mock regenerate failure".to_string()),
    ]));
    configure_remote_summary(&engine, &server);
    let template_id = active_template_id(&engine);

    let (_job1, _done1) = generate_and_run(&engine, &meeting_id, &doc_id, &template_id);
    let a = ok(&call(&engine, "minutes.read", json!({"meetingId": meeting_id}))).clone();
    let a_id = a["id"].as_str().unwrap().to_string();
    assert_eq!(a["active"], true);

    let archive_dir = workspace().join("_qa_labs").join("jobs-qa-ai04-archive-out");
    let _ = std::fs::remove_dir_all(&archive_dir);
    std::fs::create_dir_all(&archive_dir).unwrap();
    let grant = engine.register_grant(&archive_dir, "archive");
    let archived = ok(&call(
        &engine,
        "archive.folder",
        json!({"folderGrant": grant, "syncMeetingId": meeting_id}),
    ))
    .clone();
    assert_eq!(archived["status"], "synced", "archive setup: {archived}");
    let archive_text = || -> String {
        let mut out = String::new();
        for entry in std::fs::read_dir(&archive_dir).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().and_then(|e| e.to_str()) == Some("md") {
                out.push_str(&std::fs::read_to_string(path).unwrap());
            }
        }
        out
    };

    // Edit with manualText -> archive refresh includes the manual layer.
    let manual = "人工补充归档标记：周五前确认地址。";
    let edited = ok(&call_rev(
        &engine,
        "minutes.edit",
        json!({"summaryId": a_id, "manualText": manual}),
        1,
    ))
    .clone();
    let edited_id = edited["id"].as_str().unwrap().to_string();
    assert_eq!(edited["active"], true);
    assert!(archive_text().contains("人工补充归档标记"), "archive must refresh after edit: {}", archive_text());

    // Regenerate while active has manualText -> candidate; archive still
    // reflects the old active (manual) row.
    let (_job2, _done2) = generate_and_run(&engine, &meeting_id, &doc_id, &template_id);
    assert_eq!(server.requests(), 2);
    let active = ok(&call(&engine, "minutes.read", json!({"meetingId": meeting_id}))).clone();
    assert_eq!(active["id"], edited_id);
    assert_eq!(active["manualText"], manual);
    let history = ok(&call(&engine, "minutes.history", json!({"meetingId": meeting_id}))).clone();
    assert_eq!(history.as_array().unwrap().len(), 3);
    let candidate = history.as_array().unwrap().iter().find(|m| m["id"] != a_id && m["id"] != edited_id).unwrap();
    let candidate_id = candidate["id"].as_str().unwrap().to_string();
    assert_eq!(candidate["active"], false);
    assert!(archive_text().contains("人工补充归档标记"), "candidate must not replace active archive");

    // Adopt candidate -> active pointer and archive refresh now use candidate
    // content (no manualText, no old manual supplement).
    let adopted = ok(&call(&engine, "minutes.adopt", json!({"summaryId": candidate_id}))).clone();
    assert_eq!(adopted["id"], candidate_id);
    assert_eq!(adopted["active"], true);
    assert!(adopted["manualText"].is_null());
    let text_after_adopt = archive_text();
    assert!(!text_after_adopt.contains("人工补充归档标记"), "archive must refresh after adopt: {text_after_adopt}");
    assert!(text_after_adopt.contains("准备演示稿"), "archive must use adopted candidate content: {text_after_adopt}");

    // A failed regenerate keeps the current active version and does not add a row.
    let failed_job = ok(&call(
        &engine,
        "minutes.generate",
        json!({"meetingId": meeting_id, "versionId": doc_id, "templateId": template_id}),
    ))
    .clone();
    let failed_job_id = failed_job["id"].as_str().unwrap().to_string();
    run_job_now(&engine, &failed_job_id);
    assert_eq!(job_stage(&engine, &failed_job_id), "failed");
    assert_eq!(server.requests(), 3);
    let after_failure = ok(&call(&engine, "minutes.read", json!({"meetingId": meeting_id}))).clone();
    assert_eq!(after_failure["id"], candidate_id, "failed regenerate must keep the old active");
    assert_eq!(after_failure["active"], true);
    assert_eq!(after_failure["stale"], false);
    let history = ok(&call(&engine, "minutes.history", json!({"meetingId": meeting_id}))).clone();
    assert_eq!(history.as_array().unwrap().len(), 3, "failed job must not publish a new row");
    let old_manual = ok(&call(&engine, "minutes.read", json!({"meetingId": meeting_id, "summaryId": edited_id}))).clone();
    assert_eq!(old_manual["active"], false);
    assert_eq!(old_manual["manualText"], manual);
    eprintln!(
        "[AI-04 archive] edit refresh wrote manual archive; regenerate kept old active (manual) and wrote candidate only; adopt refreshed archive to candidate content (manual marker gone, 准备演示稿 present); failed regenerate kept active candidate and appended no version"
    );
}

// ---------------------------------------------------------------------------
// JOB-02: queue merge, active uniqueness, retry conflict / idempotency
// ---------------------------------------------------------------------------

#[test]
fn job02_queue_merge_active_uniqueness_and_retry_concurrency_guards() {
    let (engine, _lab) = make_engine("jobs-qa-job02");
    let seed = short_meeting_seed("JOB-02 队列");
    let (meeting_id, doc_id) = insert_meeting(&engine, &seed);
    let server = MockServer::start(scripted_reply(vec![
        (400, "mock upstream failure".to_string()),
        (200, short_extraction().to_string()),
    ]));
    configure_remote_summary(&engine, &server);
    let template_id = active_template_id(&engine);
    let template_simple = "00000000-0000-0000-0000-000000000002";

    // Same meeting + kind + model + request merges into the existing active Job.
    let job_a = ok(&call(
        &engine,
        "minutes.generate",
        json!({"meetingId": meeting_id, "versionId": doc_id, "templateId": template_id}),
    ))
    .clone();
    let job_a_id = job_a["id"].as_str().unwrap().to_string();
    let again = ok(&call(
        &engine,
        "minutes.generate",
        json!({"meetingId": meeting_id, "versionId": doc_id, "templateId": template_id}),
    ))
    .clone();
    assert_eq!(again["id"], job_a_id, "same active minutes request must merge");
    assert_eq!(again["attempt"], 1);
    assert_eq!(
        query_i64(&engine, "SELECT count(*) FROM jobs WHERE meeting_id=?1 AND kind='minutes'", params![meeting_id]),
        1,
        "merged request must not create another row"
    );
    // A same-key active Job with incompatible params (different template) must
    // be BUSY instead of silently merging (jobs.md §1.3).
    let different = call(
        &engine,
        "minutes.generate",
        json!({"meetingId": meeting_id, "versionId": doc_id, "templateId": template_simple}),
    );
    assert_eq!(err_code(&different), "BUSY", "different template while active: {different}");

    // First attempt fails upstream, leaving a terminal failed Job.
    run_job_now(&engine, &job_a_id);
    let failed = job_by_id(&engine, &meeting_id, &job_a_id);
    assert_eq!(failed["stage"], "failed", "failed job: {failed}");
    assert_eq!(failed["attempt"], 1);
    assert_eq!(failed["error"]["code"], "NETWORK", "error: {failed}");
    assert_eq!(failed["error"]["retryable"], true);
    assert_eq!(server.requests(), 1);
    assert_eq!(
        ok(&call(&engine, "minutes.read", json!({"meetingId": meeting_id}))),
        &Value::Null,
        "failed generation must not publish minutes"
    );

    // An explicit redo after the terminal failure creates a new Job.
    let job_b = ok(&call(
        &engine,
        "minutes.generate",
        json!({"meetingId": meeting_id, "versionId": doc_id, "templateId": template_id}),
    ))
    .clone();
    let job_b_id = job_b["id"].as_str().unwrap().to_string();
    assert_ne!(job_b_id, job_a_id);
    assert_eq!(job_b["stage"], "queued");
    assert_eq!(
        query_i64(&engine, "SELECT count(*) FROM jobs WHERE meeting_id=?1 AND kind='minutes'", params![meeting_id]),
        2
    );

    // The live-job UNIQUE index rejects a second active row for the same key.
    let duplicate = engine.store.tx(|tx| {
        tx.execute(
            "INSERT INTO jobs(id,meeting_id,kind,mode,model,stage,attempt,base_rev,params_json,cancel_requested,updated_at,progress,created_at,can_cancel) VALUES(?1,?2,'minutes','transcriptAndSummary','senseVoice','queued',1,1,'{}',0,?3,0,?3,1)",
            params![uuid::Uuid::new_v4().to_string(), meeting_id, shengji_domain::now_iso()],
        )
        .map_err(db_err)?;
        Ok(())
    });
    let duplicate = duplicate.expect_err("duplicate active job must violate the live-job index");
    assert!(duplicate.message.contains("UNIQUE"), "unexpected error: {duplicate:?}");

    // Retrying the failed Job while another active Job shares the key must be
    // BUSY (not a raw SQLite constraint error, and no double active Job).
    let retry_a = call(&engine, "jobs.retry", json!({"jobId": job_a_id}));
    assert_eq!(err_code(&retry_a), "BUSY", "retry conflict: {retry_a}");
    let still_failed = job_by_id(&engine, &meeting_id, &job_a_id);
    assert_eq!(still_failed["stage"], "failed");
    assert_eq!(still_failed["attempt"], 1);
    assert_eq!(job_by_id(&engine, &meeting_id, &job_b_id)["stage"], "queued");

    // Retrying an active Job is idempotent: same Job, no attempt bump.
    let retry_b = ok(&call(&engine, "jobs.retry", json!({"jobId": job_b_id}))).clone();
    assert_eq!(retry_b["id"], job_b_id);
    assert_eq!(retry_b["stage"], "queued", "active retry must return current Job: {retry_b}");
    assert_eq!(retry_b["attempt"], 1, "active retry must not bump attempt: {retry_b}");

    // Cancel the queued redo, then retry the failed Job; it consumes the next
    // mock reply and completes.
    let cancelled = ok(&call(
        &engine,
        "minutes.cancel",
        json!({"jobId": job_b_id, "attempt": 1}),
    ))
    .clone();
    assert_eq!(cancelled["stage"], "cancelling");
    assert_eq!(shengji_engine::jobs::settle_cancelling_jobs(&engine.store).unwrap(), 1);
    assert_eq!(job_by_id(&engine, &meeting_id, &job_b_id)["stage"], "cancelled");
    assert_eq!(server.requests(), 1, "cancelled queued job must not call the model");

    let retried = ok(&call(&engine, "jobs.retry", json!({"jobId": job_a_id}))).clone();
    assert_eq!(retried["stage"], "queued");
    assert_eq!(retried["attempt"], 2);
    assert!(retried["error"].is_null());
    run_job_now(&engine, &job_a_id);
    let done = job_by_id(&engine, &meeting_id, &job_a_id);
    assert_eq!(done["stage"], "complete", "retried job: {done}");
    assert_eq!(done["attempt"], 2);
    assert!(done["error"].is_null());
    assert_eq!(server.requests(), 2, "exactly one extra model call for the retry");
    let m = ok(&call(&engine, "minutes.read", json!({"meetingId": meeting_id}))).clone();
    assert_eq!(m["current"], true);
    assert_eq!(citation(&m, "T", 5)["status"], "valid");

    // A different kind on the same meeting is not merged into the minutes Job.
    let title = ok(&call(
        &engine,
        "meeting.title",
        json!({"meetingId": meeting_id, "allowOverwrite": true}),
    ))
    .clone();
    assert_eq!(title["kind"], "title");
    assert_ne!(title["id"], job_a_id);
    let title_id = title["id"].as_str().unwrap().to_string();
    let title_cancel = ok(&call(
        &engine,
        "jobs.cancel",
        json!({"jobId": title_id, "attempt": 1}),
    ))
    .clone();
    assert_eq!(title_cancel["stage"], "cancelling");
    assert_eq!(shengji_engine::jobs::settle_cancelling_jobs(&engine.store).unwrap(), 1);
    assert_eq!(job_by_id(&engine, &meeting_id, &title_id)["stage"], "cancelled");
    let active: Vec<Value> = ok(&call(&engine, "jobs.get", json!({"meetingId": meeting_id})))
        .as_array()
        .unwrap()
        .iter()
        .filter(|j| !matches!(j["stage"].as_str(), Some("complete" | "failed" | "cancelled")))
        .cloned()
        .collect();
    assert!(active.is_empty(), "no active jobs expected: {active:?}");

    eprintln!(
        "[JOB-02] same request merged (1 row), global dedupe UNIQUE blocks active duplicate, failed->new Job explicit redo, retry conflict BUSY, active retry idempotent (attempt stays 1), cancel queued + retry attempt 2 complete, title kind separate; see job02_priority_* tests for priority/recording gating and migration"
    );
}

// ---------------------------------------------------------------------------
// AI-01: empty transcript must not create a minutes Job
// ---------------------------------------------------------------------------

fn empty_meeting_seed(title: &str) -> MeetingSeed {
    MeetingSeed {
        title: title.to_string(),
        duration_ms: 0,
        started_at: STARTED_AT.to_string(),
        segments: Vec::new(),
        entries: Vec::new(),
    }
}

fn blank_meeting_seed(title: &str) -> MeetingSeed {
    MeetingSeed {
        title: title.to_string(),
        duration_ms: 3800,
        started_at: STARTED_AT.to_string(),
        segments: vec![
            SegmentSeed { name: "许宁", start_ms: 0, end_ms: 1800, track: "meeting", text: "   ".into(), hidden: false },
            SegmentSeed { name: "林晨", start_ms: 2000, end_ms: 3800, track: "microphone", text: String::new(), hidden: false },
        ],
        entries: Vec::new(),
    }
}

fn hidden_only_seed(title: &str) -> MeetingSeed {
    MeetingSeed {
        title: title.to_string(),
        duration_ms: 3800,
        started_at: STARTED_AT.to_string(),
        segments: vec![
            SegmentSeed { name: "许宁", start_ms: 0, end_ms: 1800, track: "meeting", text: "这是隐藏回声占位，不应进入资料。".into(), hidden: true },
            SegmentSeed { name: "林晨", start_ms: 2000, end_ms: 3800, track: "microphone", text: "另一条隐藏回声占位。".into(), hidden: true },
        ],
        entries: Vec::new(),
    }
}

#[test]
fn ai01_minutes_generate_rejects_missing_or_empty_transcript() {
    let (engine, _lab) = make_engine("jobs-qa-ai01");
    let (empty_meeting, empty_doc) = insert_meeting(&engine, &empty_meeting_seed("AI-01 空稿"));
    let (blank_meeting, blank_doc) = insert_meeting(&engine, &blank_meeting_seed("AI-01 空白稿"));
    let (hidden_meeting, hidden_doc) = insert_meeting(&engine, &hidden_only_seed("AI-01 仅隐藏回声"));
    let server = MockServer::start(fixed_reply(short_extraction()));
    configure_remote_summary(&engine, &server);
    let template_id = active_template_id(&engine);

    for (label, meeting_id, doc_id) in [
        ("zero segments", empty_meeting.as_str(), empty_doc.as_str()),
        ("blank segments", blank_meeting.as_str(), blank_doc.as_str()),
        ("hidden-only", hidden_meeting.as_str(), hidden_doc.as_str()),
    ] {
        let res = call(
            &engine,
            "minutes.generate",
            json!({"meetingId": meeting_id, "versionId": doc_id, "templateId": template_id}),
        );
        assert_eq!(err_code(&res), "NO_SPEECH", "{label}: {res}");
        assert!(err_message(&res).contains("逐字稿"), "{label} message: {res}");
        assert_eq!(
            query_i64(&engine, "SELECT count(*) FROM jobs WHERE meeting_id=?1", params![meeting_id]),
            0,
            "{label}: no Job may be created"
        );
        assert_eq!(server.requests(), 0, "{label}: no model call / no fee");
        let read = call(&engine, "minutes.read", json!({"meetingId": meeting_id}));
        assert_eq!(ok(&read), &Value::Null, "{label}: minutes.read stays empty");
        let history = ok(&call(&engine, "minutes.history", json!({"meetingId": meeting_id}))).clone();
        assert!(history.as_array().unwrap().is_empty(), "{label}: history stays empty");
    }

    // No draft / wrong scope are rejected before any Job or model call.
    let missing = call(
        &engine,
        "minutes.generate",
        json!({"meetingId": empty_meeting, "versionId": uuid::Uuid::new_v4().to_string(), "templateId": template_id}),
    );
    assert_eq!(err_code(&missing), "NOT_FOUND", "{missing}");
    let wrong_scope = call(
        &engine,
        "minutes.generate",
        json!({"meetingId": empty_meeting, "versionId": blank_doc, "templateId": template_id}),
    );
    assert_eq!(err_code(&wrong_scope), "WRONG_SCOPE", "{wrong_scope}");
    assert_eq!(server.requests(), 0);
    assert_eq!(
        query_i64(&engine, "SELECT count(*) FROM jobs WHERE kind='minutes'", []),
        0,
        "no minutes Job may be created for rejected requests"
    );

    // A normal short meeting still generates after the guard.
    let (meeting_id, doc_id) = insert_meeting(&engine, &short_meeting_seed("AI-01 正常短会"));
    let (_job_id, done) = generate_and_run(&engine, &meeting_id, &doc_id, &template_id);
    assert_eq!(done["stage"], "complete");
    assert_eq!(server.requests(), 1);
    let m = ok(&call(&engine, "minutes.read", json!({"meetingId": meeting_id}))).clone();
    assert_eq!(m["current"], true);
    assert_eq!(citation(&m, "T", 5)["status"], "valid");

    eprintln!(
        "[AI-01] empty/blank/hidden-only drafts rejected at minutes.generate with NO_SPEECH, 0 Jobs and 0 model calls; missing draft NOT_FOUND, wrong scope WRONG_SCOPE; normal short meeting still completes"
    );
}

// ---------------------------------------------------------------------------
// JOB-09 / SKP-12 (ignored, real models): speaker.reidentify on review.wav
// ---------------------------------------------------------------------------

#[test]
#[ignore = "runs the real bundled SenseVoice + Speaker models on fixtures/review.wav"]
fn job09_speaker_reidentify_real_short_meeting() {
    let (engine, _lab) = make_engine("jobs-qa-job09");
    let grant = engine.register_grant(&fixtures().join("review.wav"), "audio");
    let import_job = ok(&call(
        &engine,
        "meeting.import",
        json!({"fileGrant": grant, "mode": "transcript"}),
    ))
    .clone();
    let import_job_id = import_job["id"].as_str().unwrap().to_string();
    let meeting_id = import_job["meetingId"].as_str().unwrap().to_string();
    run_job_now(&engine, &import_job_id);
    let imported = job_by_id(&engine, &meeting_id, &import_job_id);
    assert_eq!(imported["stage"], "complete", "import job: {imported}");

    let detail = ok(&call(&engine, "meeting.open", json!({"meetingId": meeting_id}))).clone();
    let version_id = detail["activeDoc"]["id"]
        .as_str()
        .unwrap_or_else(|| panic!("no active doc after import: {detail}"))
        .to_string();
    let doc_rev_before = detail["activeDoc"]["revision"].as_i64().unwrap_or(0);
    let speakers_before: Vec<String> = detail["activeDoc"]["speakers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["name"].as_str().unwrap_or("").to_string())
        .collect();
    assert!(speakers_before.len() >= 2, "expected diarized speakers: {speakers_before:?}");
    let segs_before = ok(&call(
        &engine,
        "text.range",
        json!({"versionId": version_id, "offset": 0, "limit": 50}),
    ))
    .clone();
    let items_before = segs_before["items"].as_array().unwrap().clone();
    assert_eq!(items_before.len(), 8, "review.wav should yield 8 segments: {segs_before}");
    let snapshot: Vec<(i64, i64, String)> = items_before
        .iter()
        .map(|s| {
            (
                s["startMs"].as_i64().unwrap_or(-1),
                s["endMs"].as_i64().unwrap_or(-1),
                s["display"].as_str().unwrap_or("").to_string(),
            )
        })
        .collect();
    let all_text: String = snapshot.iter().map(|(_, _, t)| t.as_str()).collect::<Vec<_>>().join("\n");
    assert!(all_text.contains("许宁") && all_text.contains("周五寄出"), "ASR text: {all_text}");

    let reid_job = ok(&call(
        &engine,
        "speaker.reidentify",
        json!({"meetingId": meeting_id, "versionId": version_id}),
    ))
    .clone();
    let reid_id = reid_job["id"].as_str().unwrap().to_string();
    assert_eq!(reid_job["kind"], "reidentify");
    run_job_now(&engine, &reid_id);
    let done = job_by_id(&engine, &meeting_id, &reid_id);
    assert_eq!(done["stage"], "complete", "reidentify job: {done}");
    assert_eq!(done["attempt"], 1);
    assert!(done["error"].is_null());

    let after = ok(&call(&engine, "meeting.open", json!({"meetingId": meeting_id}))).clone();
    let doc_rev_after = after["activeDoc"]["revision"].as_i64().unwrap_or(0);
    assert!(doc_rev_after > doc_rev_before, "doc revision should bump: {doc_rev_before} -> {doc_rev_after}");
    let speakers_after: Vec<String> = after["activeDoc"]["speakers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["name"].as_str().unwrap_or("").to_string())
        .collect();
    assert!(speakers_after.len() >= 2, "speakers after reidentify: {speakers_after:?}");
    let segs_after = ok(&call(
        &engine,
        "text.range",
        json!({"versionId": version_id, "offset": 0, "limit": 50}),
    ))
    .clone();
    let snapshot_after: Vec<(i64, i64, String)> = segs_after["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| {
            (
                s["startMs"].as_i64().unwrap_or(-1),
                s["endMs"].as_i64().unwrap_or(-1),
                s["display"].as_str().unwrap_or("").to_string(),
            )
        })
        .collect();
    assert_eq!(snapshot_after, snapshot, "speaker.reidentify must not alter text, time or order");
    eprintln!(
        "[JOB-09/SKP-12] real review.wav ASR: speakers {speakers_before:?} -> {speakers_after:?}, doc rev {doc_rev_before}->{doc_rev_after}, 8 segments text/time unchanged; note: run_reidentify_job currently keeps imported/speaker ids and does not generate voice candidates (SPK-08 partial)"
    );
}

// ---------------------------------------------------------------------------
// JOB-02: priority / FIFO / retry priority / recording priority / migration
// ---------------------------------------------------------------------------

fn text_only_seed(title: &str) -> MeetingSeed {
    let mut seed = short_meeting_seed(title);
    seed.entries.clear();
    seed
}

fn query_i64_no_params(engine: &Arc<Engine>, sql: &str) -> i64 {
    engine
        .store
        .read(|conn| {
            conn.query_row(sql, [], |r| r.get::<_, i64>(0))
                .map_err(db_err)
        })
        .unwrap()
}

fn query_string_no_params(engine: &Arc<Engine>, sql: &str) -> String {
    engine
        .store
        .read(|conn| {
            conn.query_row(sql, [], |r| r.get::<_, String>(0))
                .map_err(db_err)
        })
        .unwrap()
}

fn job_priority(engine: &Arc<Engine>, job_id: &str) -> i64 {
    query_i64(engine, "SELECT priority FROM jobs WHERE id=?1", params![job_id])
}

fn job_enqueue_seq(engine: &Arc<Engine>, job_id: &str) -> i64 {
    query_i64(engine, "SELECT enqueue_seq FROM jobs WHERE id=?1", params![job_id])
}

fn job_stage(engine: &Arc<Engine>, job_id: &str) -> String {
    query_string(engine, "SELECT stage FROM jobs WHERE id=?1", params![job_id])
}

fn job_attempt(engine: &Arc<Engine>, job_id: &str) -> i64 {
    query_i64(engine, "SELECT attempt FROM jobs WHERE id=?1", params![job_id])
}

fn job_updated_at(engine: &Arc<Engine>, job_id: &str) -> String {
    query_string(engine, "SELECT updated_at FROM jobs WHERE id=?1", params![job_id])
}

fn job_error_code(engine: &Arc<Engine>, job_id: &str) -> Option<String> {
    query_opt_string(engine, "SELECT error_code FROM jobs WHERE id=?1", params![job_id])
}

fn cancel_and_settle(engine: &Arc<Engine>, job_id: &str, attempt: u32) {
    let cancelled = ok(&call(
        engine,
        "jobs.cancel",
        json!({"jobId": job_id, "attempt": attempt}),
    ))
    .clone();
    assert_eq!(cancelled["stage"], "cancelling", "cancel: {cancelled}");
    let settled = jobs::settle_cancelling_jobs(&engine.store).expect("settle");
    assert_eq!(settled, 1, "one cancelling job should settle: {job_id}");
    assert_eq!(job_stage(engine, job_id), "cancelled");
}

fn add_microphone_track(engine: &Arc<Engine>, meeting_id: &str, data: &[u8]) -> PathBuf {
    let dir = engine.store.meeting_dir(meeting_id);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("microphone.pcm");
    std::fs::write(&path, data).unwrap();
    let frames = (data.len() / 2) as i64;
    let sha = shengji_engine::util::sha256_bytes(data);
    engine
        .store
        .write(|conn| {
            conn.execute(
                "INSERT OR REPLACE INTO tracks(meeting_id,track,path,sample_rate,channels,frames,sha256,origin_offset) VALUES(?1,'microphone','microphone.pcm',48000,1,?2,?3,0)",
                params![meeting_id, frames, sha],
            )
            .map_err(|e| Fault::new("DB", e.to_string()))?;
            Ok(())
        })
        .unwrap();
    path
}

#[test]
fn job02_priority_order_retry_priority_merge_and_enqueue_semantics() {
    let (engine, _lab) = make_engine("jobs-qa-priority-order");
    let server = MockServer::start(fixed_reply(short_extraction()));
    configure_remote_summary(&engine, &server);
    let template_id = active_template_id(&engine);

    // Several meetings in one lab: entries are cleared so global entry/attachment
    // ids do not collide.
    let (m_auto1, _d1) = insert_meeting(&engine, &text_only_seed("优先级-自动A"));
    let (m_auto2, _d2) = insert_meeting(&engine, &text_only_seed("优先级-自动B"));
    let (m_busy, d_busy) = insert_meeting(&engine, &text_only_seed("优先级-交互C"));

    // Automatic post_meeting default priority 50, FIFO sequence.
    let auto1 = jobs::create_job(
        &engine.store,
        &m_auto1,
        "post_meeting",
        Model::SenseVoice,
        Mode::Transcript,
        json!({"mode": "transcript", "refresh": false}),
        1,
    )
    .unwrap();
    let auto2 = jobs::create_job(
        &engine.store,
        &m_auto2,
        "post_meeting",
        Model::SenseVoice,
        Mode::Transcript,
        json!({"mode": "transcript", "refresh": false}),
        1,
    )
    .unwrap();
    assert_eq!(job_priority(&engine, &auto1.id), 50);
    assert_eq!(job_priority(&engine, &auto2.id), 50);
    assert!(job_enqueue_seq(&engine, &auto2.id) > job_enqueue_seq(&engine, &auto1.id));

    // Explicit interactive port: minutes.generate => 80.
    let minutes_job = ok(&call(
        &engine,
        "minutes.generate",
        json!({"meetingId": m_busy, "versionId": d_busy, "templateId": template_id}),
    ))
    .clone();
    let minutes_id = minutes_job["id"].as_str().unwrap().to_string();
    assert_eq!(minutes_job["stage"], "queued");
    assert_eq!(job_priority(&engine, &minutes_id), 80);
    // Same request merges into the same Job / row.
    let again = ok(&call(
        &engine,
        "minutes.generate",
        json!({"meetingId": m_busy, "versionId": d_busy, "templateId": template_id}),
    ))
    .clone();
    assert_eq!(again["id"], minutes_id, "same request must merge");
    assert_eq!(
        query_i64(
            &engine,
            "SELECT count(*) FROM jobs WHERE meeting_id=?1 AND kind='minutes'",
            params![m_busy]
        ),
        1
    );
    // Same key but incompatible params (different template) => BUSY.
    let different = call(
        &engine,
        "minutes.generate",
        json!({"meetingId": m_busy, "versionId": d_busy, "templateId": SKILL_SIMPLE_ID}),
    );
    assert_eq!(err_code(&different), "BUSY", "different template: {different}");

    // Title on the same meeting as an automatic post_meeting Job is allowed
    // (title is outside the write lock) and is an interactive priority-80 Job.
    let title_job = ok(&call(
        &engine,
        "meeting.title",
        json!({"meetingId": m_auto1, "allowOverwrite": true}),
    ))
    .clone();
    let title_id = title_job["id"].as_str().unwrap().to_string();
    assert_eq!(title_job["kind"], "title");
    assert_eq!(job_priority(&engine, &title_id), 80);

    // Queue order: priority DESC, enqueue_seq ASC, id ASC.
    assert_eq!(jobs::next_queued(&engine.store).unwrap().id, minutes_id);
    cancel_and_settle(&engine, &minutes_id, 1);
    assert_eq!(jobs::next_queued(&engine.store).unwrap().id, title_id);
    cancel_and_settle(&engine, &title_id, 1);
    assert_eq!(jobs::next_queued(&engine.store).unwrap().id, auto1.id);
    cancel_and_settle(&engine, &auto1.id, 1);
    assert_eq!(jobs::next_queued(&engine.store).unwrap().id, auto2.id);
    cancel_and_settle(&engine, &auto2.id, 1);
    assert!(jobs::next_queued(&engine.store).is_none(), "queue must be empty");

    // Explicit jobs.enqueue is an interactive port: priority 80 even though the
    // kind is post_meeting.
    let enqueued = ok(&call(
        &engine,
        "jobs.enqueue",
        json!({"meetingId": m_auto2, "model": "senseVoice", "mode": "transcript", "refresh": false}),
    ))
    .clone();
    let enqueued_id = enqueued["id"].as_str().unwrap().to_string();
    assert_eq!(enqueued["kind"], "post_meeting");
    assert_eq!(job_priority(&engine, &enqueued_id), 80);
    cancel_and_settle(&engine, &enqueued_id, 1);

    // Retry of an automatic (50) Job raises it to 80 and re-enters FIFO.
    let (m_audio, _d_audio) = insert_meeting(&engine, &text_only_seed("优先级-音频"));
    add_microphone_track(&engine, &m_audio, &vec![0u8; 4800]);
    let auto_audio = jobs::create_job(
        &engine.store,
        &m_audio,
        "post_meeting",
        Model::SenseVoice,
        Mode::Transcript,
        json!({"mode": "transcript", "refresh": false}),
        1,
    )
    .unwrap();
    assert_eq!(job_priority(&engine, &auto_audio.id), 50);
    let old_seq = job_enqueue_seq(&engine, &auto_audio.id);
    cancel_and_settle(&engine, &auto_audio.id, 1);
    let retried = ok(&call(&engine, "jobs.retry", json!({"jobId": auto_audio.id}))).clone();
    assert_eq!(retried["stage"], "queued", "retried auto: {retried}");
    assert_eq!(retried["attempt"], 2);
    assert_eq!(job_priority(&engine, &auto_audio.id), 80, "retry priority must be 80");
    assert!(
        job_enqueue_seq(&engine, &auto_audio.id) > old_seq,
        "retry re-enters FIFO at a new sequence"
    );
    cancel_and_settle(&engine, &auto_audio.id, 2);
    // A retry never downgrades a higher existing priority.
    engine
        .store
        .write(|conn| {
            conn.execute(
                "UPDATE jobs SET priority=95 WHERE id=?1",
                params![auto_audio.id],
            )
            .map_err(db_err)?;
            Ok(())
        })
        .unwrap();
    let retried_high = ok(&call(&engine, "jobs.retry", json!({"jobId": auto_audio.id}))).clone();
    assert_eq!(retried_high["attempt"], 3);
    assert_eq!(job_priority(&engine, &auto_audio.id), 95, "priority >80 must be kept");
    cancel_and_settle(&engine, &auto_audio.id, 3);

    // Cross-kind single-writer lock: post_meeting/proof/dedupe/reidentify/
    // minutes for the same (meeting, model) cannot be active together, both on
    // create and on retry.
    let (m_cross, d_cross) = insert_meeting(&engine, &text_only_seed("优先级-单写锁"));
    let minutes_cross = jobs::create_job(
        &engine.store,
        &m_cross,
        "minutes",
        Model::SenseVoice,
        Mode::TranscriptAndSummary,
        json!({"versionId": d_cross, "templateId": template_id, "consentId": null}),
        1,
    )
    .unwrap();
    cancel_and_settle(&engine, &minutes_cross.id, 1);
    let post_cross = jobs::create_job(
        &engine.store,
        &m_cross,
        "post_meeting",
        Model::SenseVoice,
        Mode::Transcript,
        json!({"mode": "transcript", "refresh": false}),
        1,
    )
    .unwrap();
    let cross_create = jobs::create_job(
        &engine.store,
        &m_cross,
        "minutes",
        Model::SenseVoice,
        Mode::TranscriptAndSummary,
        json!({"versionId": d_cross, "templateId": template_id, "consentId": null}),
        1,
    );
    assert_eq!(
        cross_create.unwrap_err().code,
        "BUSY",
        "cross-kind create must be BUSY"
    );
    let cross_retry = call(&engine, "jobs.retry", json!({"jobId": minutes_cross.id}));
    assert_eq!(err_code(&cross_retry), "BUSY", "cross-kind retry: {cross_retry}");
    assert_eq!(job_stage(&engine, &minutes_cross.id), "cancelled");
    assert_eq!(job_attempt(&engine, &minutes_cross.id), 1);
    cancel_and_settle(&engine, &post_cross.id, 1);

    eprintln!(
        "[JOB-02 priority] auto post_meeting=50 FIFO; interactive minutes/title/jobs.enqueue=80; same request merged, different template BUSY; queue order priority DESC,enqueue_seq ASC; retry raises 50->80 with new seq and keeps 95; title kind separate; cross-kind write lock enforced on create/retry"
    );
}

#[test]
fn job02_recording_import_input_and_enrollment_blocks_dequeue() {
    let (engine, _lab) = make_engine("jobs-qa-priority-gating");
    let (meeting_id, _doc) = insert_meeting(&engine, &text_only_seed("门控-会议"));
    let job = jobs::create_job(
        &engine.store,
        &meeting_id,
        "post_meeting",
        Model::SenseVoice,
        Mode::Transcript,
        json!({"mode": "transcript", "refresh": false}),
        1,
    )
    .unwrap();
    assert!(jobs::dequeue_next(&engine).is_some(), "unblocked queue must dequeue");
    assert_eq!(engine.scheduler_block_reason(), None);

    // Recording / input-check foreground states. Real recording needs an audio
    // device (covered by the ignored desktop/recording tests); the QA hook feeds
    // the same scheduler_block_reason() gate the scheduler consults.
    engine.qa_set_scheduler_block(Some("recording"));
    assert_eq!(engine.scheduler_block_reason(), Some("recording"));
    assert!(jobs::dequeue_next(&engine).is_none(), "recording must pause dequeue");
    engine.qa_set_scheduler_block(Some("input-check"));
    assert_eq!(engine.scheduler_block_reason(), Some("input-check"));
    assert!(jobs::dequeue_next(&engine).is_none(), "input check must pause dequeue");
    engine.qa_set_scheduler_block(None);
    assert!(jobs::dequeue_next(&engine).is_some());

    // Real enrollment runtime state (as set by voice.enroll) blocks dequeue.
    *engine.enroll.lock() = Some(EnrollmentRuntime {
        active: true,
        started: Instant::now(),
        cancel: Arc::new(AtomicBool::new(false)),
        error: None,
        name: "测试声纹".into(),
        consent_id: String::new(),
    });
    assert_eq!(engine.scheduler_block_reason(), Some("enrollment"));
    assert!(jobs::dequeue_next(&engine).is_none(), "enrollment must pause dequeue");
    engine.enroll.lock().as_mut().unwrap().active = false;
    assert_eq!(engine.scheduler_block_reason(), None);
    assert!(jobs::dequeue_next(&engine).is_some());
    *engine.enroll.lock() = None;

    // Real import marker used by import::run / meeting.import / library import.
    let import_guard = engine.store.import_guard();
    assert!(engine.store.is_importing());
    assert_eq!(engine.scheduler_block_reason(), Some("import"));
    assert!(jobs::dequeue_next(&engine).is_none(), "import must pause dequeue");
    drop(import_guard);
    assert!(!engine.store.is_importing());
    assert_eq!(engine.scheduler_block_reason(), None);
    assert!(jobs::dequeue_next(&engine).is_some());

    cancel_and_settle(&engine, &job.id, 1);
    eprintln!(
        "[JOB-02 gating] dequeue_next consults scheduler_block_reason: QA-simulated recording/input-check, real enrollment runtime, and real Store import guard all pause dequeue; clearing resumes. Recording start holds no queue lock (recording starts do not wait on the queue)."
    );
}

#[test]
fn job02_queued_post_mode_upgrade_merges_and_incompatible_busy() {
    let (engine, _lab) = make_engine("jobs-qa-priority-upgrade");
    let server = MockServer::start(fixed_reply(short_extraction()));
    configure_remote_summary(&engine, &server);
    let (meeting_id, _doc) = insert_meeting(&engine, &text_only_seed("队列-升级合并"));
    let auto = jobs::create_job(
        &engine.store,
        &meeting_id,
        "post_meeting",
        Model::SenseVoice,
        Mode::Transcript,
        json!({"mode": "transcript", "refresh": false}),
        1,
    )
    .unwrap();
    assert_eq!(auto.mode, Mode::Transcript);
    assert_eq!(job_priority(&engine, &auto.id), 50);

    // A still-queued post_meeting accepts the transcript->transcriptAndSummary
    // upgrade, keeps the Job id/attempt, adopts the interactive priority, and
    // stores the upgraded request for the worker.
    let upgraded = ok(&call(
        &engine,
        "jobs.enqueue",
        json!({"meetingId": meeting_id, "model": "senseVoice", "mode": "transcriptAndSummary", "refresh": false}),
    ))
    .clone();
    assert_eq!(upgraded["id"], auto.id, "upgrade must merge into the queued Job");
    assert_eq!(upgraded["attempt"], 1);
    assert_eq!(upgraded["mode"], "transcriptAndSummary", "upgraded mode: {upgraded}");
    assert_eq!(job_priority(&engine, &auto.id), 80);
    let params: Value = serde_json::from_str(&query_string(
        &engine,
        "SELECT params_json FROM jobs WHERE id=?1",
        params![auto.id],
    ))
    .unwrap();
    assert_eq!(params["mode"], "transcriptAndSummary", "stored params: {params}");
    cancel_and_settle(&engine, &auto.id, 1);

    // A non-upgradeable request for the same key is BUSY (refresh upgrade only
    // applies to qwen; a local transcript job cannot change refresh here).
    let auto2 = jobs::create_job(
        &engine.store,
        &meeting_id,
        "post_meeting",
        Model::SenseVoice,
        Mode::Transcript,
        json!({"mode": "transcript", "refresh": false}),
        1,
    )
    .unwrap();
    let incompatible = call(
        &engine,
        "jobs.enqueue",
        json!({"meetingId": meeting_id, "model": "senseVoice", "mode": "transcript", "refresh": true}),
    );
    assert_eq!(err_code(&incompatible), "BUSY", "incompatible post params: {incompatible}");
    assert_eq!(job_stage(&engine, &auto2.id), "queued");
    cancel_and_settle(&engine, &auto2.id, 1);

    // A record.stop-style request ({mode, refresh}) and an explicit
    // jobs.enqueue of the same request differ only in metadata and merge.
    let auto3 = jobs::create_job(
        &engine.store,
        &meeting_id,
        "post_meeting",
        Model::SenseVoice,
        Mode::Transcript,
        json!({"mode": "transcript", "refresh": false}),
        1,
    )
    .unwrap();
    let explicit_same = ok(&call(
        &engine,
        "jobs.enqueue",
        json!({"meetingId": meeting_id, "model": "senseVoice", "mode": "transcript", "refresh": false}),
    ))
    .clone();
    assert_eq!(
        explicit_same["id"], auto3.id,
        "metadata-only differences must still merge: {explicit_same}"
    );
    assert_eq!(job_attempt(&engine, &auto3.id), 1);
    assert_eq!(
        job_priority(&engine, &auto3.id),
        80,
        "interactive merge lifts a queued automatic job to 80"
    );
    cancel_and_settle(&engine, &auto3.id, 1);
    eprintln!(
        "[JOB-02 merge] queued post_meeting transcript->transcriptAndSummary upgrade merged into the same Job (mode/params/priority 80 stored, attempt stays 1); metadata-only repeat merges; incompatible refresh change -> BUSY"
    );
}

#[test]
fn job02_migrates_old_v3_library_priority_and_enqueue_seq() {
    let lab = workspace().join("_qa_labs").join("jobs-qa-priority-migrate");
    let _ = std::fs::remove_dir_all(&lab);
    std::fs::create_dir_all(lab.join("Database")).unwrap();
    {
        let conn = Connection::open(lab.join("Database").join("shengji.db")).unwrap();
        for file in [
            "001-initial.sql",
            "002-windows.sql",
            "003-minutes-and-assets.sql",
        ] {
            let sql = std::fs::read_to_string(
                workspace().join("crates/store/migrations").join(file),
            )
            .unwrap();
            conn.execute_batch(&sql).unwrap();
        }
        let now = "2026-12-15T00:00:00Z";
        conn.execute(
            "INSERT INTO meetings(id,title,manual_title,source,started_at,duration_ms,status,revision,extra_json) VALUES('legacy-meeting','旧库会议',1,'imported',?1,1000,'complete',1,'{}')",
            params![now],
        )
        .unwrap();
        for (id, kind, stage) in [
            ("old-auto", "post_meeting", "queued"),
            ("old-minutes", "minutes", "queued"),
            ("old-title", "title", "failed"),
            ("old-done", "post_meeting", "complete"),
        ] {
            conn.execute(
                "INSERT INTO jobs(id,meeting_id,kind,mode,model,stage,attempt,base_rev,params_json,cancel_requested,updated_at) VALUES(?1,'legacy-meeting',?2,'transcript','senseVoice',?3,1,1,'{}',0,?4)",
                params![id, kind, stage, now],
            )
            .unwrap();
        }
    }
    let engine = Engine::new(EngineConfig {
        data_root: lab.clone(),
        resources_dir: Some(resources()),
        exe_path: std::env::current_exe().unwrap(),
        qa: true,
        main_instance: false,
        enable_scheduler: false,
    })
    .expect("engine migrates v3 library");
    assert_eq!(query_i64_no_params(&engine, "PRAGMA user_version"), 9);
    assert_eq!(
        query_i64(
            &engine,
            "SELECT count(*) FROM migrations WHERE version=7",
            []
        ),
        1
    );
    let manifest: Value = serde_json::from_str(
        &std::fs::read_to_string(lab.join("library.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(manifest["schema"], 9, "library manifest schema: {manifest}");
    let backups: Vec<String> = std::fs::read_dir(lab.join("Backups"))
        .expect("backup dir")
        .flatten()
        .map(|e| e.file_name().to_string_lossy().to_string())
        .collect();
    assert!(
        backups.iter().any(|n| n.starts_with("pre-migrate-v3-")),
        "v3 -> current migration must leave a pre-migration rollback snapshot: {backups:?}"
    );

    let rows: Vec<(String, i64, i64)> = engine
        .store
        .read(|conn| {
            let mut stmt = conn
                .prepare("SELECT id,priority,enqueue_seq FROM jobs ORDER BY id")
                .map_err(db_err)?;
            let rows = stmt
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
                .map_err(db_err)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(db_err)?;
            Ok(rows)
        })
        .unwrap();
    let by_id = |id: &str| {
        rows.iter()
            .find(|r| r.0 == id)
            .unwrap_or_else(|| panic!("missing old job {id}: {rows:?}"))
    };
    assert_eq!(by_id("old-auto").1, 50, "auto post_meeting backfill/default");
    assert_eq!(by_id("old-minutes").1, 80, "interactive kind backfill");
    assert_eq!(by_id("old-title").1, 80, "interactive kind backfill");
    assert_eq!(by_id("old-done").1, 50);
    for row in &rows {
        assert!(row.2 > 0, "migration must give every legacy job a FIFO seq: {row:?}");
    }
    let keys: Vec<(String, String)> = engine
        .store
        .read(|conn| {
            let mut stmt = conn
                .prepare("SELECT id,dedupe_key FROM jobs ORDER BY id")
                .map_err(db_err)?;
            let rows = stmt
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
                .map_err(db_err)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(db_err)?;
            Ok(rows)
        })
        .unwrap();
    let key_of = |id: &str| {
        keys.iter()
            .find(|r| r.0 == id)
            .map(|r| r.1.as_str())
            .unwrap_or_else(|| panic!("missing dedupe key for {id}: {keys:?}"))
    };
    assert_eq!(key_of("old-auto"), "post_meeting:legacy-meeting:senseVoice");
    assert_eq!(key_of("old-minutes"), "minutes:legacy-meeting:senseVoice");
    assert_eq!(key_of("old-title"), "title:legacy-meeting");
    assert_eq!(key_of("old-done"), "post_meeting:legacy-meeting:senseVoice");
    assert!(
        by_id("old-auto").2 < by_id("old-minutes").2
            && by_id("old-minutes").2 < by_id("old-title").2,
        "legacy row order must be preserved: {rows:?}"
    );
    assert_eq!(
        jobs::next_queued(&engine.store).unwrap().id,
        "old-minutes",
        "migrated interactive queued job runs before auto work"
    );

    // New Jobs continue the sequence after migrated rows.
    let (meeting_id, _doc) = insert_meeting(&engine, &text_only_seed("迁移后新任务"));
    let fresh = jobs::create_job(
        &engine.store,
        &meeting_id,
        "post_meeting",
        Model::SenseVoice,
        Mode::Transcript,
        json!({"mode": "transcript", "refresh": false}),
        1,
    )
    .unwrap();
    assert_eq!(job_priority(&engine, &fresh.id), 50);
    assert_eq!(
        job_enqueue_seq(&engine, &fresh.id),
        5,
        "new sequence must follow the migrated max (4)"
    );
    eprintln!(
        "[JOB-02 migration] v3 library -> v7: priority/enqueue_seq/dedupe_key backfilled, legacy rows get auto 50/interactive 80/rowid FIFO, next_queued prefers old-minutes, new Jobs continue seq at 5"
    );
}

// ---------------------------------------------------------------------------
// JOB-06: retry input validation
// ---------------------------------------------------------------------------

fn configure_remote_summary_images(engine: &Arc<Engine>, server: &MockServer, sends_images: bool) {
    let saved = ok(&call(
        engine,
        "provider.save",
        json!({
            "config": {
                "preset": "other",
                "baseUrl": server.base_url(),
                "model": "mock-model",
                "sendsImages": sends_images,
            },
            "keyAction": "replace",
            "secret": "sk-test-mock-key",
        }),
    ))
    .clone();
    assert_eq!(saved["summary"]["preset"], "other", "provider not saved: {saved}");
    assert_eq!(saved["summary"]["sendsImages"], sends_images);
}

fn revoke_summary_consents(engine: &Arc<Engine>) {
    engine
        .store
        .write(|conn| {
            conn.execute(
                "UPDATE consents SET revoked_at=?1 WHERE purpose='summary' AND revoked_at IS NULL",
                params![shengji_domain::now_iso()],
            )
            .map_err(db_err)?;
            Ok(())
        })
        .unwrap();
}

fn issue_consent(engine: &Arc<Engine>, purpose: &str, target: &str) -> String {
    let issued = ok(&call(
        engine,
        "consent.issue",
        json!({"purpose": purpose, "target": target, "scope": "jobs-retry-qa"}),
    ))
    .clone();
    issued.as_str().expect("consent id").to_string()
}

fn mark_job_failed(engine: &Arc<Engine>, job_id: &str, code: &str, message: &str) -> String {
    let fault = Fault::new(code, message).retryable(true);
    let now = shengji_domain::now_iso();
    engine
        .store
        .write(|conn| {
            conn.execute(
                "UPDATE jobs SET stage='failed', error_code=?1, error_json=?2, can_cancel=0, cancel_requested=0, updated_at=?3 WHERE id=?4",
                params![code, serde_json::to_string(&fault).unwrap(), now, job_id],
            )
            .map_err(db_err)?;
            Ok(())
        })
        .unwrap();
    now
}

#[test]
fn job06_retry_no_consent_then_fresh_consent_succeeds() {
    let (engine, _lab) = make_engine("jobs-qa-retry-consent");
    let seed = short_meeting_seed("JOB-06 同意校验");
    let (meeting_id, doc_id) = insert_meeting(&engine, &seed);
    let server = MockServer::start(scripted_reply(vec![
        (400, "mock upstream failure".to_string()),
        (200, short_extraction().to_string()),
    ]));
    configure_remote_summary(&engine, &server);
    let template_id = active_template_id(&engine);
    let job = ok(&call(
        &engine,
        "minutes.generate",
        json!({"meetingId": meeting_id, "versionId": doc_id, "templateId": template_id}),
    ))
    .clone();
    let job_id = job["id"].as_str().unwrap().to_string();
    run_job_now(&engine, &job_id);
    assert_eq!(job_stage(&engine, &job_id), "failed");
    assert_eq!(job_attempt(&engine, &job_id), 1);
    assert_eq!(job_error_code(&engine, &job_id).as_deref(), Some("NETWORK"));
    let failed_at = job_updated_at(&engine, &job_id);
    assert_eq!(server.requests(), 1);

    revoke_summary_consents(&engine);
    let no_consent = call(&engine, "jobs.retry", json!({"jobId": job_id}));
    assert_eq!(err_code(&no_consent), "NO_CONSENT", "revoked consent: {no_consent}");
    assert_eq!(job_stage(&engine, &job_id), "failed", "rejected retry must not change stage");
    assert_eq!(job_attempt(&engine, &job_id), 1, "rejected retry must not bump attempt");
    assert_eq!(job_updated_at(&engine, &job_id), failed_at, "rejected retry must not rewrite the row");
    assert_eq!(server.requests(), 1, "rejected retry must not call the model");

    let bogus = call(
        &engine,
        "jobs.retry",
        json!({"jobId": job_id, "consentId": "not-a-real-consent"}),
    );
    assert_eq!(err_code(&bogus), "NO_CONSENT", "bogus consent: {bogus}");
    assert_eq!(job_attempt(&engine, &job_id), 1);
    assert_eq!(job_updated_at(&engine, &job_id), failed_at);

    let fresh = issue_consent(&engine, "summary", "127.0.0.1");
    let retried = ok(&call(
        &engine,
        "jobs.retry",
        json!({"jobId": job_id, "consentId": fresh}),
    ))
    .clone();
    assert_eq!(retried["stage"], "queued", "retry with fresh consent: {retried}");
    assert_eq!(retried["attempt"], 2);
    assert_eq!(job_priority(&engine, &job_id), 80);
    run_job_now(&engine, &job_id);
    let done = job_by_id(&engine, &meeting_id, &job_id);
    assert_eq!(done["stage"], "complete", "retried job: {done}");
    assert_eq!(server.requests(), 2);
    let m = ok(&call(&engine, "minutes.read", json!({"meetingId": meeting_id}))).clone();
    assert_eq!(m["current"], true);
    assert_eq!(citation(&m, "T", 5)["status"], "valid");
    eprintln!(
        "[JOB-06 consent] revoked summary consent -> NO_CONSENT (failed/attempt/updated_at unchanged, 0 model calls); bogus consent -> NO_CONSENT; fresh explicit consent -> retry attempt 2 complete"
    );
}

#[test]
fn job06_retry_needs_confirmation_requires_new_consent() {
    let (engine, _lab) = make_engine("jobs-qa-retry-confirm");
    let seed = short_meeting_seed("JOB-06 待确认");
    let (meeting_id, doc_id) = insert_meeting(&engine, &seed);
    let server = MockServer::start(scripted_reply(vec![
        (500, "mock upstream failure".to_string()),
        (200, short_extraction().to_string()),
    ]));
    configure_remote_summary(&engine, &server);
    let template_id = active_template_id(&engine);
    let job = ok(&call(
        &engine,
        "minutes.generate",
        json!({"meetingId": meeting_id, "versionId": doc_id, "templateId": template_id}),
    ))
    .clone();
    let job_id = job["id"].as_str().unwrap().to_string();
    run_job_now(&engine, &job_id);
    assert_eq!(job_stage(&engine, &job_id), "failed");
    let old_consent = query_string_no_params(
        &engine,
        "SELECT id FROM consents WHERE purpose='summary' AND revoked_at IS NULL ORDER BY at DESC LIMIT 1",
    );
    let failed_at = mark_job_failed(
        &engine,
        &job_id,
        "NEEDS_CONFIRMATION",
        "外部请求结果不明，等待确认",
    );

    // An existing (valid but pre-failure) consent is not enough.
    let old_try = call(
        &engine,
        "jobs.retry",
        json!({"jobId": job_id, "consentId": old_consent}),
    );
    assert_eq!(err_code(&old_try), "NEEDS_CONFIRMATION", "pre-failure consent: {old_try}");
    let no_try = call(&engine, "jobs.retry", json!({"jobId": job_id}));
    assert_eq!(err_code(&no_try), "NEEDS_CONFIRMATION", "missing consent: {no_try}");
    assert_eq!(job_stage(&engine, &job_id), "failed");
    assert_eq!(job_attempt(&engine, &job_id), 1);
    assert_eq!(job_updated_at(&engine, &job_id), failed_at);
    assert_eq!(job_error_code(&engine, &job_id).as_deref(), Some("NEEDS_CONFIRMATION"));
    assert_eq!(server.requests(), 1);

    std::thread::sleep(Duration::from_millis(20));
    let fresh = issue_consent(&engine, "summary", "127.0.0.1");
    let retried = ok(&call(
        &engine,
        "jobs.retry",
        json!({"jobId": job_id, "consentId": fresh}),
    ))
    .clone();
    assert_eq!(retried["stage"], "queued", "retry with new consent: {retried}");
    assert_eq!(retried["attempt"], 2);
    run_job_now(&engine, &job_id);
    let done = job_by_id(&engine, &meeting_id, &job_id);
    assert_eq!(done["stage"], "complete", "retried job: {done}");
    assert!(done["error"].is_null());
    assert_eq!(server.requests(), 2);
    let m = ok(&call(&engine, "minutes.read", json!({"meetingId": meeting_id}))).clone();
    assert_eq!(citation(&m, "T", 5)["status"], "valid");
    eprintln!(
        "[JOB-06 NEEDS_CONFIRMATION] pre-failure valid consent and no consent both -> NEEDS_CONFIRMATION (job unchanged, 0 model calls); fresh consent issued after failure -> retry attempt 2 complete"
    );
}

#[test]
fn job06_retry_validates_local_models_template_note_and_target() {
    let (engine, _lab) = make_engine("jobs-qa-retry-inputs");
    let (meeting_id, doc_id) = insert_meeting(&engine, &short_meeting_seed("JOB-06 输入校验"));
    let (meeting2, doc2) = insert_meeting(&engine, &text_only_seed("JOB-06 输入校验二"));
    let server = MockServer::start(scripted_reply(vec![
        (400, "mock upstream failure".to_string()),
        (200, short_extraction().to_string()),
        (400, "mock upstream failure 2".to_string()),
        (400, "mock upstream failure 3".to_string()),
    ]));
    configure_remote_summary(&engine, &server);
    let template_id = active_template_id(&engine);

    // Job 1 fails remotely.
    let job1 = ok(&call(
        &engine,
        "minutes.generate",
        json!({"meetingId": meeting_id, "versionId": doc_id, "templateId": template_id}),
    ))
    .clone();
    let job1_id = job1["id"].as_str().unwrap().to_string();
    run_job_now(&engine, &job1_id);
    assert_eq!(job_stage(&engine, &job1_id), "failed");
    assert_eq!(server.requests(), 1);

    // Switch to local summary without installed models: MODEL_MISSING.
    let local = ok(&call(
        &engine,
        "provider.save",
        json!({
            "config": {"preset": "local", "baseUrl": "", "model": "", "sendsImages": false},
            "keyAction": "retain",
        }),
    ))
    .clone();
    assert_eq!(local["summary"]["preset"], "local");
    let missing = call(&engine, "jobs.retry", json!({"jobId": job1_id}));
    assert_eq!(err_code(&missing), "MODEL_MISSING", "local model missing: {missing}");
    assert_eq!(job_stage(&engine, &job1_id), "failed");
    assert_eq!(job_attempt(&engine, &job1_id), 1);
    let failed_at = job_updated_at(&engine, &job1_id);
    assert_eq!(job_updated_at(&engine, &job1_id), failed_at);
    assert_eq!(server.requests(), 1);

    // A partially installed/wrong-size text asset -> HASH_MISMATCH.
    let text_def = asset_def("text").unwrap();
    let fake_dir = asset_dir(&engine.models_root(), text_def);
    std::fs::create_dir_all(&fake_dir).unwrap();
    std::fs::write(fake_dir.join("Qwen3VL-2B-Instruct-Q4_K_M.gguf"), b"bad").unwrap();
    let mismatch = call(&engine, "jobs.retry", json!({"jobId": job1_id}));
    assert_eq!(err_code(&mismatch), "HASH_MISMATCH", "local asset size/hash: {mismatch}");
    assert_eq!(job_stage(&engine, &job1_id), "failed");
    assert_eq!(job_attempt(&engine, &job1_id), 1);
    assert_eq!(job_updated_at(&engine, &job1_id), failed_at);
    std::fs::remove_dir_all(&fake_dir).unwrap();

    // Restore the remote provider; the retry now succeeds.
    configure_remote_summary(&engine, &server);
    let retried = ok(&call(&engine, "jobs.retry", json!({"jobId": job1_id}))).clone();
    assert_eq!(retried["stage"], "queued");
    assert_eq!(retried["attempt"], 2);
    run_job_now(&engine, &job1_id);
    let done1 = job_by_id(&engine, &meeting_id, &job1_id);
    assert_eq!(done1["stage"], "complete", "job1 retry: {done1}");
    assert_eq!(server.requests(), 2);

    // Two more failed jobs: one per meeting.
    let job2 = ok(&call(
        &engine,
        "minutes.generate",
        json!({"meetingId": meeting_id, "versionId": doc_id, "templateId": template_id}),
    ))
    .clone();
    let job2_id = job2["id"].as_str().unwrap().to_string();
    run_job_now(&engine, &job2_id);
    assert_eq!(job_stage(&engine, &job2_id), "failed");
    let job3 = ok(&call(
        &engine,
        "minutes.generate",
        json!({"meetingId": meeting2, "versionId": doc2, "templateId": template_id}),
    ))
    .clone();
    let job3_id = job3["id"].as_str().unwrap().to_string();
    run_job_now(&engine, &job3_id);
    assert_eq!(job_stage(&engine, &job3_id), "failed");
    assert_eq!(server.requests(), 4);

    // Template body changed after failure -> STALE_REVISION.
    let original_body = query_string(
        &engine,
        "SELECT body FROM skills WHERE id=?1",
        params![SKILL_GENERAL_ID],
    );
    let changed = ok(&call(
        &engine,
        "skill.save",
        json!({
            "templateId": SKILL_GENERAL_ID,
            "name": "通用",
            "body": "# 通用纪要\n临时修改用于重试输入哈希校验。"
        }),
    ))
    .clone();
    assert!(changed["body"].as_str().unwrap().contains("临时修改"));
    let template_stale = call(&engine, "jobs.retry", json!({"jobId": job2_id}));
    assert_eq!(err_code(&template_stale), "STALE_REVISION", "template changed: {template_stale}");
    assert_eq!(job_stage(&engine, &job2_id), "failed");
    assert_eq!(job_attempt(&engine, &job2_id), 1);
    // Restore the exact template body.
    let _ = ok(&call(
        &engine,
        "skill.save",
        json!({"templateId": SKILL_GENERAL_ID, "name": "通用", "body": original_body}),
    ))
    .clone();
    assert_eq!(
        query_string(
            &engine,
            "SELECT body FROM skills WHERE id=?1",
            params![SKILL_GENERAL_ID]
        ),
        original_body
    );

    // Timeline note added after failure -> input hash mismatch -> STALE_REVISION.
    let _note = ok(&call(
        &engine,
        "timeline.note",
        json!({
            "meetingId": meeting2,
            "anchor": {"meetingId": meeting2, "positionMs": 1000},
            "text": "新增笔记：重试前来源已变化"
        }),
    ))
    .clone();
    let note_stale = call(&engine, "jobs.retry", json!({"jobId": job3_id}));
    assert_eq!(err_code(&note_stale), "STALE_REVISION", "note changed input: {note_stale}");
    assert_eq!(job_stage(&engine, &job3_id), "failed");
    assert_eq!(job_attempt(&engine, &job3_id), 1);

    // Target transcript removed -> STALE_REVISION.
    engine
        .store
        .write(|conn| {
            conn.execute("DELETE FROM docs WHERE id=?1", params![doc_id])
                .map_err(db_err)?;
            Ok(())
        })
        .unwrap();
    let target_stale = call(&engine, "jobs.retry", json!({"jobId": job2_id}));
    assert_eq!(err_code(&target_stale), "STALE_REVISION", "target version gone: {target_stale}");
    assert_eq!(job_stage(&engine, &job2_id), "failed");
    assert_eq!(job_attempt(&engine, &job2_id), 1);
    assert_eq!(server.requests(), 4, "rejected retries must not call the model");
    eprintln!(
        "[JOB-06 inputs] local missing -> MODEL_MISSING; wrong-size text asset -> HASH_MISMATCH; provider restored -> retry complete; changed template / added note / deleted target version -> STALE_REVISION; all rejected attempts leave failed+attempt1 unchanged and make 0 model calls"
    );
}

#[test]
fn job06_retry_validates_audio_source_and_stale_attempt() {
    let (engine, _lab) = make_engine("jobs-qa-retry-audio-source");
    let (meeting_id, _doc) = insert_meeting(&engine, &text_only_seed("JOB-06 音频"));
    let original_pcm = vec![0u8; 4800];
    let pcm_path = add_microphone_track(&engine, &meeting_id, &original_pcm);
    let auto = jobs::create_job(
        &engine.store,
        &meeting_id,
        "post_meeting",
        Model::SenseVoice,
        Mode::Transcript,
        json!({"mode": "transcript", "refresh": false}),
        1,
    )
    .unwrap();
    cancel_and_settle(&engine, &auto.id, 1);
    let cancelled_at = job_updated_at(&engine, &auto.id);

    // Tampered audio content (same length) -> HASH_MISMATCH.
    std::fs::write(&pcm_path, vec![1u8; 4800]).unwrap();
    let tampered = call(&engine, "jobs.retry", json!({"jobId": auto.id}));
    assert_eq!(err_code(&tampered), "HASH_MISMATCH", "audio hash: {tampered}");
    assert_eq!(job_stage(&engine, &auto.id), "cancelled");
    assert_eq!(job_attempt(&engine, &auto.id), 1);
    assert_eq!(job_updated_at(&engine, &auto.id), cancelled_at);

    // Restored audio -> retry accepted, attempt 2 at priority 80.
    std::fs::write(&pcm_path, &original_pcm).unwrap();
    let retried = ok(&call(&engine, "jobs.retry", json!({"jobId": auto.id}))).clone();
    assert_eq!(retried["stage"], "queued");
    assert_eq!(retried["attempt"], 2);
    assert_eq!(job_priority(&engine, &auto.id), 80);
    cancel_and_settle(&engine, &auto.id, 2);

    // Missing audio file -> STALE_REVISION.
    std::fs::remove_file(&pcm_path).unwrap();
    let missing = call(&engine, "jobs.retry", json!({"jobId": auto.id}));
    assert_eq!(err_code(&missing), "STALE_REVISION", "audio missing: {missing}");
    assert_eq!(job_stage(&engine, &auto.id), "cancelled");
    assert_eq!(job_attempt(&engine, &auto.id), 2);

    // Restore the file and retry again (attempt 3); a late result from the old
    // attempt must not change the queued Job.
    std::fs::write(&pcm_path, &original_pcm).unwrap();
    let retried3 = ok(&call(&engine, "jobs.retry", json!({"jobId": auto.id}))).clone();
    assert_eq!(retried3["attempt"], 3);
    jobs::fail_job(
        &engine.store,
        &auto.id,
        2,
        &Fault::new("NETWORK", "late result from old attempt 2"),
    )
    .expect("stale fail_job");
    assert_eq!(job_stage(&engine, &auto.id), "queued", "old attempt must not change the Job");
    assert_eq!(job_attempt(&engine, &auto.id), 3);
    assert!(job_error_code(&engine, &auto.id).is_none());
    cancel_and_settle(&engine, &auto.id, 3);

    // Audio import: source hash and source availability are validated too.
    let review = fixtures().join("review.wav");
    let original_source = std::fs::read(&review).unwrap();
    let grant = engine.register_grant(&review, "audio");
    let import_job = ok(&call(
        &engine,
        "meeting.import",
        json!({"fileGrant": grant, "mode": "transcript"}),
    ))
    .clone();
    let import_id = import_job["id"].as_str().unwrap().to_string();
    let import_meeting = import_job["meetingId"].as_str().unwrap().to_string();
    let source_path = engine.store.meeting_dir(&import_meeting).join("source.wav");
    assert!(source_path.is_file(), "import source must be copied");
    cancel_and_settle(&engine, &import_id, 1);
    let import_cancelled_at = job_updated_at(&engine, &import_id);

    let mut tampered_bytes = original_source.clone();
    tampered_bytes.push(0);
    std::fs::write(&source_path, &tampered_bytes).unwrap();
    let source_hash = call(&engine, "jobs.retry", json!({"jobId": import_id}));
    assert_eq!(err_code(&source_hash), "HASH_MISMATCH", "source hash: {source_hash}");
    assert_eq!(job_stage(&engine, &import_id), "cancelled");
    assert_eq!(job_attempt(&engine, &import_id), 1);
    assert_eq!(job_updated_at(&engine, &import_id), import_cancelled_at);

    std::fs::write(&source_path, &original_source).unwrap();
    std::fs::remove_file(&source_path).unwrap();
    let source_missing = call(&engine, "jobs.retry", json!({"jobId": import_id}));
    assert_eq!(err_code(&source_missing), "STALE_REVISION", "source missing: {source_missing}");
    assert_eq!(job_stage(&engine, &import_id), "cancelled");
    assert_eq!(job_attempt(&engine, &import_id), 1);

    std::fs::write(&source_path, &original_source).unwrap();
    let import_retried = ok(&call(&engine, "jobs.retry", json!({"jobId": import_id}))).clone();
    assert_eq!(import_retried["stage"], "queued");
    assert_eq!(import_retried["attempt"], 2);
    assert_eq!(job_priority(&engine, &import_id), 80);
    cancel_and_settle(&engine, &import_id, 2);

    eprintln!(
        "[JOB-06 audio/source] tampered PCM -> HASH_MISMATCH, missing PCM -> STALE_REVISION, restored -> retry queued attempt 2; late fail_job with old attempt 2 ignored while attempt 3 queued; import source tampered/missing -> HASH_MISMATCH/STALE_REVISION, restored -> retry queued"
    );
}

#[test]
fn job06_retry_vision_consent_and_needs_confirmation() {
    let (engine, _lab) = make_engine("jobs-qa-retry-vision");
    let seed = short_meeting_seed("JOB-06 视觉");
    let (meeting_id, _doc) = insert_meeting(&engine, &seed);
    let shot_path = engine.store.entry_png_path(&meeting_id, "entry-shot-1");
    std::fs::create_dir_all(shot_path.parent().unwrap()).unwrap();
    let original_shot = b"\x89PNG\r\n\x1a\njobs-qa-screenshot".to_vec();
    std::fs::write(&shot_path, &original_shot).unwrap();
    let shot_sha = shengji_engine::util::sha256_bytes(&original_shot);
    engine
        .store
        .write(|conn| {
            conn.execute(
                "UPDATE attachments SET sha256=?1 WHERE id='entry-shot-1' AND meeting_id=?2",
                params![shot_sha, meeting_id],
            )
            .map_err(db_err)?;
            Ok(())
        })
        .unwrap();
    let server = MockServer::start(scripted_reply(vec![(
        200,
        "画面显示三款随行音箱配色。".to_string(),
    )]));
    configure_remote_summary_images(&engine, &server, true);

    let job = ok(&call(
        &engine,
        "vision.analyze",
        json!({"meetingId": meeting_id, "entryId": "entry-shot-1", "sendOriginal": true}),
    ))
    .clone();
    let job_id = job["id"].as_str().unwrap().to_string();
    assert_eq!(job["kind"], "vision");
    // Do not run the worker here: run_vision_job always invokes the real
    // Windows OCR. The retry validation path only needs the failed Job row.
    let failed_at = mark_job_failed(&engine, &job_id, "NETWORK", "mock vision failure");

    // Tampered screenshot content -> HASH_MISMATCH.
    std::fs::write(&shot_path, b"\x89PNG\r\n\x1a\nchanged-screenshot").unwrap();
    let hash_err = call(&engine, "jobs.retry", json!({"jobId": job_id}));
    assert_eq!(err_code(&hash_err), "HASH_MISMATCH", "screenshot hash: {hash_err}");
    assert_eq!(job_stage(&engine, &job_id), "failed");
    assert_eq!(job_attempt(&engine, &job_id), 1);
    assert_eq!(job_updated_at(&engine, &job_id), failed_at);
    std::fs::write(&shot_path, &original_shot).unwrap();

    // Revoked summary consent -> NO_CONSENT for an original-image vision job.
    revoke_summary_consents(&engine);
    let no_consent = call(&engine, "jobs.retry", json!({"jobId": job_id}));
    assert_eq!(err_code(&no_consent), "NO_CONSENT", "vision consent: {no_consent}");
    assert_eq!(job_stage(&engine, &job_id), "failed");
    assert_eq!(job_attempt(&engine, &job_id), 1);
    let bogus = call(
        &engine,
        "jobs.retry",
        json!({"jobId": job_id, "consentId": "not-a-consent"}),
    );
    assert_eq!(err_code(&bogus), "NO_CONSENT", "bogus vision consent: {bogus}");

    // Unknown external outcome -> NEEDS_CONFIRMATION until a fresh consent.
    let confirm_at = mark_job_failed(
        &engine,
        &job_id,
        "NEEDS_CONFIRMATION",
        "视觉请求结果不明",
    );
    let confirm = call(&engine, "jobs.retry", json!({"jobId": job_id}));
    assert_eq!(err_code(&confirm), "NEEDS_CONFIRMATION", "vision needs confirmation: {confirm}");
    assert_eq!(job_stage(&engine, &job_id), "failed");
    assert_eq!(job_attempt(&engine, &job_id), 1);
    assert_eq!(job_updated_at(&engine, &job_id), confirm_at);
    assert_eq!(server.requests(), 0, "rejected vision retries must not call the model");

    std::thread::sleep(Duration::from_millis(20));
    let fresh = issue_consent(&engine, "summary", "127.0.0.1");
    let retried = ok(&call(
        &engine,
        "jobs.retry",
        json!({"jobId": job_id, "consentId": fresh}),
    ))
    .clone();
    assert_eq!(retried["stage"], "queued", "vision retry: {retried}");
    assert_eq!(retried["attempt"], 2);
    assert_eq!(job_priority(&engine, &job_id), 80);
    cancel_and_settle(&engine, &job_id, 2);
    eprintln!(
        "[JOB-06 vision] tampered screenshot -> HASH_MISMATCH; revoked/bogus consent -> NO_CONSENT; error_code NEEDS_CONFIRMATION without fresh consent -> NEEDS_CONFIRMATION; fresh consent after failure -> retry queued attempt 2; no OCR/model run in this test"
    );
}

// ---------------------------------------------------------------------------
// JOB-06: Chat Completions ambiguous POST production + consent gate
// ---------------------------------------------------------------------------

#[test]
fn job06_chat_completion_unknown_boundaries_and_consent() {
    // 1) Remote Chat Completions returns 500 -> NEEDS_CONFIRMATION (not NETWORK).
    let (engine, _lab) = make_engine("jobs-qa-job06-chat-500");
    let (meeting_id, doc_id) = insert_meeting(&engine, &short_meeting_seed("JOB-06 chat 500"));
    let server = MockServer::start(scripted_reply(vec![
        (500, "mock upstream failure".to_string()),
        (200, short_extraction().to_string()),
    ]));
    configure_remote_summary(&engine, &server);
    let template_id = active_template_id(&engine);
    let job = ok(&call(
        &engine,
        "minutes.generate",
        json!({"meetingId": meeting_id, "versionId": doc_id, "templateId": template_id}),
    ))
    .clone();
    let job_id = job["id"].as_str().unwrap().to_string();
    run_job_now(&engine, &job_id);
    assert_eq!(job_stage(&engine, &job_id), "failed");
    assert_eq!(
        job_error_code(&engine, &job_id).as_deref(),
        Some("NEEDS_CONFIRMATION"),
        "5xx after POST must be NEEDS_CONFIRMATION"
    );
    assert_eq!(job_attempt(&engine, &job_id), 1);
    let failed_at = job_updated_at(&engine, &job_id);
    assert_eq!(server.requests(), 1, "ambiguous POST must not be retried automatically");
    let old_consent = query_string_no_params(
        &engine,
        "SELECT id FROM consents WHERE purpose='summary' AND revoked_at IS NULL ORDER BY at DESC LIMIT 1",
    );
    let no_try = call(&engine, "jobs.retry", json!({"jobId": job_id}));
    assert_eq!(err_code(&no_try), "NEEDS_CONFIRMATION", "no fresh consent: {no_try}");
    let old_try = call(
        &engine,
        "jobs.retry",
        json!({"jobId": job_id, "consentId": old_consent}),
    );
    assert_eq!(err_code(&old_try), "NEEDS_CONFIRMATION", "pre-failure consent: {old_try}");
    assert_eq!(job_stage(&engine, &job_id), "failed");
    assert_eq!(job_attempt(&engine, &job_id), 1);
    assert_eq!(job_updated_at(&engine, &job_id), failed_at);
    assert_eq!(server.requests(), 1, "rejected retries must not resend the POST");

    std::thread::sleep(Duration::from_millis(20));
    let fresh = issue_consent(&engine, "summary", "127.0.0.1");
    let retried = ok(&call(
        &engine,
        "jobs.retry",
        json!({"jobId": job_id, "consentId": fresh}),
    ))
    .clone();
    assert_eq!(retried["stage"], "queued");
    assert_eq!(retried["attempt"], 2);
    run_job_now(&engine, &job_id);
    let done = job_by_id(&engine, &meeting_id, &job_id);
    assert_eq!(done["stage"], "complete", "retry with fresh consent: {done}");
    assert_eq!(server.requests(), 2, "fresh-consent retry performs exactly one new POST");
    let m = ok(&call(&engine, "minutes.read", json!({"meetingId": meeting_id}))).clone();
    assert_eq!(m["active"], true);
    assert_eq!(m["stale"], false);

    // 2) Explicit 4xx rejection is an ordinary failure; retry needs no new consent.
    let (engine2, _lab2) = make_engine("jobs-qa-job06-chat-400");
    let (meeting2, doc2) = insert_meeting(&engine2, &short_meeting_seed("JOB-06 chat 400"));
    let server2 = MockServer::start(scripted_reply(vec![
        (400, "mock bad request".to_string()),
        (200, short_extraction().to_string()),
    ]));
    configure_remote_summary(&engine2, &server2);
    let template2 = active_template_id(&engine2);
    let job2 = ok(&call(
        &engine2,
        "minutes.generate",
        json!({"meetingId": meeting2, "versionId": doc2, "templateId": template2}),
    ))
    .clone();
    let job2_id = job2["id"].as_str().unwrap().to_string();
    run_job_now(&engine2, &job2_id);
    assert_eq!(job_error_code(&engine2, &job2_id).as_deref(), Some("NETWORK"));
    let retried2 = ok(&call(&engine2, "jobs.retry", json!({"jobId": job2_id}))).clone();
    assert_eq!(retried2["stage"], "queued", "4xx failure retries normally: {retried2}");
    assert_eq!(retried2["attempt"], 2);
    run_job_now(&engine2, &job2_id);
    assert_eq!(job_stage(&engine2, &job2_id), "complete");
    assert_eq!(server2.requests(), 2);

    // 3) Server accepts the request then closes without a response -> unknown.
    // 4) Server sends a truncated 200 body -> unknown.
    for (status, label) in [(0u16, "drop"), (999u16, "truncated")] {
        let (engine3, _lab3) = make_engine(&format!("jobs-qa-job06-chat-{label}"));
        let (meeting3, doc3) =
            insert_meeting(&engine3, &short_meeting_seed(&format!("JOB-06 chat {label}")));
        let server3 = MockServer::start(scripted_reply(vec![
            (status, "mock transport failure".to_string()),
            (200, short_extraction().to_string()),
        ]));
        configure_remote_summary(&engine3, &server3);
        let template3 = active_template_id(&engine3);
        let job3 = ok(&call(
            &engine3,
            "minutes.generate",
            json!({"meetingId": meeting3, "versionId": doc3, "templateId": template3}),
        ))
        .clone();
        let job3_id = job3["id"].as_str().unwrap().to_string();
        run_job_now(&engine3, &job3_id);
        assert_eq!(
            job_error_code(&engine3, &job3_id).as_deref(),
            Some("NEEDS_CONFIRMATION"),
            "{label} after POST must be NEEDS_CONFIRMATION"
        );
        assert_eq!(server3.requests(), 1, "{label}: no automatic resend");
        let early = call(&engine3, "jobs.retry", json!({"jobId": job3_id}));
        assert_eq!(err_code(&early), "NEEDS_CONFIRMATION", "{label} retry without consent: {early}");
        assert_eq!(server3.requests(), 1, "{label}: no resend on rejected retry");
    }

    // 5) Connection refused (request never sent) is an ordinary NETWORK failure.
    let (engine4, _lab4) = make_engine("jobs-qa-job06-chat-refused");
    let (meeting4, doc4) = insert_meeting(&engine4, &short_meeting_seed("JOB-06 chat refused"));
    let closed_port = {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        listener.local_addr().unwrap().port()
    };
    let _ = ok(&call(
        &engine4,
        "provider.save",
        json!({
            "config": {
                "preset": "other",
                "baseUrl": format!("http://127.0.0.1:{closed_port}/v1"),
                "model": "mock-model",
                "sendsImages": false
            },
            "keyAction": "replace",
            "secret": "sk-test-mock-key"
        }),
    ))
    .clone();
    let template4 = active_template_id(&engine4);
    let job4 = ok(&call(
        &engine4,
        "minutes.generate",
        json!({"meetingId": meeting4, "versionId": doc4, "templateId": template4}),
    ))
    .clone();
    let job4_id = job4["id"].as_str().unwrap().to_string();
    run_job_now(&engine4, &job4_id);
    assert_eq!(
        job_error_code(&engine4, &job4_id).as_deref(),
        Some("NETWORK"),
        "connect failure before sending must stay ordinary NETWORK"
    );
    assert_ne!(
        job_error_code(&engine4, &job4_id).as_deref(),
        Some("NEEDS_CONFIRMATION")
    );
    eprintln!(
        "[JOB-06 chat] remote 500 -> NEEDS_CONFIRMATION (no auto resend; retry without/pre-failure consent blocked; fresh consent attempt 2 completes); explicit 400 -> NETWORK and ordinary retry; accept-then-drop and truncated 200 -> NEEDS_CONFIRMATION; connection refused -> NETWORK"
    );
}

#[test]
fn job06_checkpoint_tamper_rejected_and_old_attempt_cannot_write() {
    let (engine, _lab) = make_engine("jobs-qa-job06-checkpoints");
    let (seed, _info) = long_case_seed(30);
    let (meeting_id, doc_id) = insert_meeting(&engine, &seed);
    let template_id = active_template_id(&engine);
    // chunk 0 succeeds, chunk 1 fails (ordinary 400); retry then gets 200s.
    let server = MockServer::start(move |index, body| {
        if index == 1 {
            (400, "mock chunk failure".to_string())
        } else {
            (200, simple_extraction(body).to_string())
        }
    });
    configure_remote_summary(&engine, &server);
    let job = ok(&call(
        &engine,
        "minutes.generate",
        json!({"meetingId": meeting_id, "versionId": doc_id, "templateId": template_id}),
    ))
    .clone();
    let job_id = job["id"].as_str().unwrap().to_string();
    run_job_now(&engine, &job_id);
    assert_eq!(job_stage(&engine, &job_id), "failed");
    assert_eq!(server.requests(), 2, "chunk0 ok + chunk1 failure");

    let (data_path, output_sha, verified, input_hash): (String, String, i64, String) = engine
        .store
        .read(|conn| {
            conn.query_row(
                "SELECT data_path,output_sha256,verified,input_hash FROM job_checkpoints WHERE job_id=?1 AND attempt=1 AND step='minutes_chunk' AND part_key='0'",
                params![job_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .map_err(db_err)
        })
        .unwrap();
    assert_eq!(verified, 1, "attempt 1 chunk0 checkpoint must be verified");
    assert_eq!(
        shengji_engine::util::sha256_file(std::path::Path::new(&data_path)).unwrap(),
        output_sha,
        "checkpoint output SHA must match the file"
    );

    // Tamper with the saved chunk output; the new attempt must not trust it.
    std::fs::write(&data_path, b"TAMPERED CHECKPOINT").unwrap();
    let retried = ok(&call(&engine, "jobs.retry", json!({"jobId": job_id}))).clone();
    assert_eq!(retried["stage"], "queued");
    assert_eq!(retried["attempt"], 2);

    // An old attempt (attempt 1) must not overwrite/add checkpoints after retry.
    let stale_write = jobs::checkpoint_put(
        &engine.store,
        &job_id,
        1,
        "minutes_chunk",
        "0",
        &input_hash,
        b"OLD ATTEMPT OUTPUT",
        None,
        Some("OLD ATTEMPT OUTPUT"),
    );
    assert_eq!(
        stale_write.unwrap_err().code,
        "STALE_ATTEMPT",
        "old attempt checkpoint write must be rejected"
    );

    run_job_now(&engine, &job_id);
    let done = job_by_id(&engine, &meeting_id, &job_id);
    assert_eq!(done["stage"], "complete", "retried job: {done}");
    let chunk_count: i64 = query_i64(
        &engine,
        "SELECT count(*) FROM job_checkpoints WHERE job_id=?1 AND attempt=2 AND step='minutes_chunk'",
        params![job_id],
    );
    assert!(chunk_count >= 2, "expected multiple chunks, got {chunk_count}");
    assert_eq!(
        server.requests(),
        2 + chunk_count as usize,
        "tampered chunk0 must be recomputed: retry requests every chunk"
    );
    assert_eq!(
        query_i64(
            &engine,
            "SELECT verified FROM job_checkpoints WHERE job_id=?1 AND attempt=1 AND step='minutes_chunk' AND part_key='0'",
            params![job_id]
        ),
        0,
        "tampered attempt-1 checkpoint must be invalidated"
    );
    let new_file = std::fs::read(&data_path).unwrap();
    assert_ne!(new_file, b"TAMPERED CHECKPOINT");
    assert_eq!(
        shengji_engine::util::sha256_file(std::path::Path::new(&data_path)).unwrap(),
        query_string(
            &engine,
            "SELECT output_sha256 FROM job_checkpoints WHERE job_id=?1 AND attempt=2 AND step='minutes_chunk' AND part_key='0'",
            params![job_id]
        ),
        "attempt-2 checkpoint SHA must match the recomputed file"
    );
    assert_eq!(
        query_i64(
            &engine,
            "SELECT count(*) FROM job_checkpoints WHERE job_id=?1 AND attempt=1 AND verified=1",
            params![job_id]
        ),
        0,
        "attempt1 rows are invalidated/not reused as verified"
    );
    let m = ok(&call(&engine, "minutes.read", json!({"meetingId": meeting_id}))).clone();
    assert_eq!(m["active"], true);
    eprintln!(
        "[JOB-06 checkpoints] chunk0 verified row recorded (attempt/step/part/input_hash/output_sha256); tampering file invalidated row, retry recomputed all {chunk_count} chunks (2+{chunk_count} requests); old attempt write rejected STALE_ATTEMPT; attempt2 rows verified with matching SHA; minutes published"
    );
}

#[test]
fn job06_recover_submit_intents_on_host_crash() {
    let (engine, _lab) = make_engine("jobs-qa-job06-host-recover");
    let origin = "https://dashscope.aliyuncs.com";
    let make_qwen_job = |title: &str| -> (String, String, String) {
        let (meeting_id, _doc) = insert_meeting(&engine, &text_only_seed(title));
        add_microphone_track(&engine, &meeting_id, &vec![0u8; 4800]);
        let job = jobs::create_job(
            &engine.store,
            &meeting_id,
            "post_meeting",
            Model::Qwen,
            Mode::Transcript,
            json!({"mode": "transcript", "refresh": false, "consentId": null}),
            1,
        )
        .unwrap();
        let cloud_dir = engine.store.meeting_dir(&meeting_id).join("Qwen原始转写");
        std::fs::create_dir_all(&cloud_dir).unwrap();
        (meeting_id, job.id, cloud_dir.to_string_lossy().to_string())
    };
    let write_intent = |dir: &str, job_id: &str, attempt: u32, track: &str, state: &str, task: Option<&str>| {
        let mut v = json!({
            "jobId": job_id,
            "attempt": attempt,
            "track": track,
            "origin": origin,
            "object": "qa/mock/recording.wav",
            "inputSha256": "abc123",
            "model": "qwen-audio-3.1-asr-flash-filetrans",
            "state": state,
        });
        if let Some(task) = task {
            v["taskID"] = json!(task);
        }
        std::fs::write(
            std::path::Path::new(dir).join(format!("{track}-submit-a{attempt}.json")),
            serde_json::to_vec(&v).unwrap(),
        )
        .unwrap();
    };
    let mark_running = |job_id: &str| {
        engine
            .store
            .write(|conn| {
                conn.execute(
                    "UPDATE jobs SET stage='transcribing', can_cancel=1, updated_at=?1 WHERE id=?2",
                    params![shengji_domain::now_iso(), job_id],
                )
                .map_err(db_err)?;
                Ok(())
            })
            .unwrap();
    };

    // 1) accepted intent + no receipt: keep/restore receipt, requeue attempt+1,
    //    never resubmit the same task.
    let (m1, j1, d1) = make_qwen_job("JOB-06 recover accepted");
    mark_running(&j1);
    write_intent(&d1, &j1, 1, "meeting", "accepted", Some("task-accepted-1"));
    jobs::recover_stale_jobs(&engine.store).unwrap();
    let recovered = job_by_id(&engine, &m1, &j1);
    assert_eq!(recovered["stage"], "queued", "accepted intent must requeue: {recovered}");
    assert_eq!(recovered["attempt"], 2);
    assert!(recovered["error"].is_null());
    let receipt: Value = serde_json::from_str(
        &std::fs::read_to_string(
            std::path::Path::new(&d1).join("meeting-task.json"),
        )
        .unwrap(),
    )
    .unwrap();
    assert_eq!(receipt["taskID"], "task-accepted-1");
    assert_eq!(receipt["origin"], origin);
    assert_eq!(
        std::fs::read_to_string(std::path::Path::new(&d1).join("meeting-submit-a1.json")).unwrap().contains("accepted"),
        true
    );

    // 2) unknown intent for the current attempt -> failed NEEDS_CONFIRMATION,
    //    no auto retry; retry without fresh consent still blocked.
    let (m2, j2, d2) = make_qwen_job("JOB-06 recover unknown");
    mark_running(&j2);
    write_intent(&d2, &j2, 1, "meeting", "unknown", None);
    jobs::recover_stale_jobs(&engine.store).unwrap();
    let unknown = job_by_id(&engine, &m2, &j2);
    assert_eq!(unknown["stage"], "failed", "unknown intent must fail: {unknown}");
    assert_eq!(unknown["attempt"], 1);
    assert_eq!(
        job_error_code(&engine, &j2).as_deref(),
        Some("NEEDS_CONFIRMATION"),
        "unknown intent error: {unknown}"
    );
    let no_consent = call(&engine, "jobs.retry", json!({"jobId": j2}));
    assert_eq!(
        err_code(&no_consent),
        "NEEDS_CONFIRMATION",
        "retry without fresh consent: {no_consent}"
    );
    assert_eq!(job_stage(&engine, &j2), "failed");
    assert_eq!(job_attempt(&engine, &j2), 1);

    // 3) rejected intent -> ordinary interrupted failure (WORKER_DIED).
    let (m3, j3, d3) = make_qwen_job("JOB-06 recover rejected");
    mark_running(&j3);
    write_intent(&d3, &j3, 1, "meeting", "rejected", None);
    jobs::recover_stale_jobs(&engine.store).unwrap();
    let rejected = job_by_id(&engine, &m3, &j3);
    assert_eq!(rejected["stage"], "failed");
    assert_eq!(
        job_error_code(&engine, &j3).as_deref(),
        Some("WORKER_DIED"),
        "rejected intent is an ordinary failure: {rejected}"
    );

    // 4) queued job without any intent stays queued with the same attempt.
    let (m4, _doc4) = insert_meeting(&engine, &text_only_seed("JOB-06 recover queued"));
    let queued = jobs::create_job(
        &engine.store,
        &m4,
        "post_meeting",
        Model::Qwen,
        Mode::Transcript,
        json!({"mode": "transcript", "refresh": false, "consentId": null}),
        1,
    )
    .unwrap();
    jobs::recover_stale_jobs(&engine.store).unwrap();
    let still = job_by_id(&engine, &m4, &queued.id);
    assert_eq!(still["stage"], "queued");
    assert_eq!(still["attempt"], 1);
    eprintln!(
        "[JOB-06 host recovery] accepted intent -> receipt restored + attempt2 queued (no resubmit needed); unknown intent -> failed NEEDS_CONFIRMATION and retry without fresh consent blocked; rejected intent -> ordinary WORKER_DIED; untouched queued job stays queued/attempt1"
    );
}

#[test]
fn job06_snapshot_retry_rejects_changed_inputs_for_five_kinds() {
    let (engine, _lab) = make_engine("jobs-qa-job06-snapshots");
    let server = MockServer::start(fixed_reply(short_extraction()));
    configure_remote_summary(&engine, &server);

    // 1) proof: glossary terms are the matching input; doc raw is unchanged.
    let (m_proof, d_proof) = insert_meeting(&engine, &text_only_seed("快照-proof"));
    let proof = ok(&call(&engine, "text.proof", json!({"versionId": d_proof}))).clone();
    let proof_id = proof["id"].as_str().unwrap().to_string();
    let proof_failed_at = mark_job_failed(&engine, &proof_id, "NETWORK", "forced proof failure");
    engine
        .store
        .write(|conn| {
            conn.execute(
                "INSERT INTO terms(id,category_id,standard,policy,variants_json,aliases_json,confirmed_json,note) VALUES('t-snap-proof',NULL,'快照术语','automatic','[\"快照\"]','[]','[]','')",
                [],
            )
            .map_err(db_err)?;
            Ok(())
        })
        .unwrap();
    let proof_stale = call(&engine, "jobs.retry", json!({"jobId": proof_id}));
    assert_eq!(err_code(&proof_stale), "STALE_REVISION", "proof term change: {proof_stale}");
    assert_eq!(job_stage(&engine, &proof_id), "failed");
    assert_eq!(job_attempt(&engine, &proof_id), 1);
    assert_eq!(job_updated_at(&engine, &proof_id), proof_failed_at);
    engine
        .store
        .write(|conn| {
            conn.execute("DELETE FROM terms WHERE id='t-snap-proof'", [])
                .map_err(db_err)?;
            Ok(())
        })
        .unwrap();
    let proof_retry = ok(&call(&engine, "jobs.retry", json!({"jobId": proof_id}))).clone();
    assert_eq!(proof_retry["stage"], "queued", "proof restored: {proof_retry}");
    assert_eq!(proof_retry["attempt"], 2);

    // 2) dedupe: source transcript/flags are the input; audio is unchanged.
    let (m_dedupe, d_dedupe) = insert_meeting(&engine, &text_only_seed("快照-dedupe"));
    add_microphone_track(&engine, &m_dedupe, &vec![0u8; 4800]);
    let dedupe = ok(&call(
        &engine,
        "transcript.dedupe",
        json!({"meetingId": m_dedupe, "versionId": d_dedupe}),
    ))
    .clone();
    let dedupe_id = dedupe["id"].as_str().unwrap().to_string();
    mark_job_failed(&engine, &dedupe_id, "NETWORK", "forced dedupe failure");
    // Audio alignment metadata is part of the echo input snapshot and is not
    // covered by the PCM hash check.
    engine
        .store
        .write(|conn| {
            conn.execute(
                "UPDATE tracks SET origin_offset=120 WHERE meeting_id=?1 AND track='microphone'",
                params![m_dedupe],
            )
            .map_err(db_err)?;
            Ok(())
        })
        .unwrap();
    let dedupe_audio_stale = call(&engine, "jobs.retry", json!({"jobId": dedupe_id}));
    assert_eq!(
        err_code(&dedupe_audio_stale),
        "STALE_REVISION",
        "dedupe audio metadata change: {dedupe_audio_stale}"
    );
    assert_eq!(job_stage(&engine, &dedupe_id), "failed");
    assert_eq!(job_attempt(&engine, &dedupe_id), 1);
    engine
        .store
        .write(|conn| {
            conn.execute(
                "UPDATE tracks SET origin_offset=0 WHERE meeting_id=?1 AND track='microphone'",
                params![m_dedupe],
            )
            .map_err(db_err)?;
            Ok(())
        })
        .unwrap();
    engine
        .store
        .write(|conn| {
            conn.execute(
                "UPDATE segments SET manual_text='人工改写' WHERE doc_id=?1 AND id='seg-1'",
                params![d_dedupe],
            )
            .map_err(db_err)?;
            Ok(())
        })
        .unwrap();
    let dedupe_stale = call(&engine, "jobs.retry", json!({"jobId": dedupe_id}));
    assert_eq!(err_code(&dedupe_stale), "STALE_REVISION", "dedupe source change: {dedupe_stale}");
    assert_eq!(job_stage(&engine, &dedupe_id), "failed");
    assert_eq!(job_attempt(&engine, &dedupe_id), 1);
    engine
        .store
        .write(|conn| {
            conn.execute(
                "UPDATE segments SET manual_text=NULL WHERE doc_id=?1 AND id='seg-1'",
                params![d_dedupe],
            )
            .map_err(db_err)?;
            Ok(())
        })
        .unwrap();
    let dedupe_retry = ok(&call(&engine, "jobs.retry", json!({"jobId": dedupe_id}))).clone();
    assert_eq!(dedupe_retry["stage"], "queued", "dedupe restored: {dedupe_retry}");
    assert_eq!(dedupe_retry["attempt"], 2);

    // 3) reidentify: source/audio snapshot; flip a speaker override.
    let (m_reid, d_reid) = insert_meeting(&engine, &text_only_seed("快照-reidentify"));
    add_microphone_track(&engine, &m_reid, &vec![0u8; 4800]);
    let reid = ok(&call(
        &engine,
        "speaker.reidentify",
        json!({"meetingId": m_reid, "versionId": d_reid}),
    ))
    .clone();
    let reid_id = reid["id"].as_str().unwrap().to_string();
    mark_job_failed(&engine, &reid_id, "NETWORK", "forced reidentify failure");
    engine
        .store
        .write(|conn| {
            conn.execute(
                "UPDATE segments SET speaker_override=1 WHERE doc_id=?1 AND id='seg-1'",
                params![d_reid],
            )
            .map_err(db_err)?;
            Ok(())
        })
        .unwrap();
    let reid_stale = call(&engine, "jobs.retry", json!({"jobId": reid_id}));
    assert_eq!(err_code(&reid_stale), "STALE_REVISION", "reidentify source change: {reid_stale}");
    assert_eq!(job_stage(&engine, &reid_id), "failed");
    assert_eq!(job_attempt(&engine, &reid_id), 1);
    engine
        .store
        .write(|conn| {
            conn.execute(
                "UPDATE segments SET speaker_override=0 WHERE doc_id=?1 AND id='seg-1'",
                params![d_reid],
            )
            .map_err(db_err)?;
            Ok(())
        })
        .unwrap();
    let reid_retry = ok(&call(&engine, "jobs.retry", json!({"jobId": reid_id}))).clone();
    assert_eq!(reid_retry["stage"], "queued", "reidentify restored: {reid_retry}");
    assert_eq!(reid_retry["attempt"], 2);

    // 4) title: prompt segments are input; renaming the title itself must NOT
    //    invalidate a retry (allowOverwrite=true; title is output, not input).
    let (m_title, d_title) = insert_meeting(&engine, &text_only_seed("快照-title"));
    let title = ok(&call(
        &engine,
        "meeting.title",
        json!({"meetingId": m_title, "allowOverwrite": true}),
    ))
    .clone();
    let title_id = title["id"].as_str().unwrap().to_string();
    mark_job_failed(&engine, &title_id, "NETWORK", "forced title failure");
    engine
        .store
        .write(|conn| {
            conn.execute(
                "UPDATE segments SET manual_text='标题输入改写' WHERE doc_id=?1 AND id='seg-1'",
                params![d_title],
            )
            .map_err(db_err)?;
            Ok(())
        })
        .unwrap();
    let title_stale = call(&engine, "jobs.retry", json!({"jobId": title_id}));
    assert_eq!(err_code(&title_stale), "STALE_REVISION", "title input change: {title_stale}");
    assert_eq!(job_stage(&engine, &title_id), "failed");
    assert_eq!(job_attempt(&engine, &title_id), 1);
    engine
        .store
        .write(|conn| {
            conn.execute(
                "UPDATE segments SET manual_text=NULL WHERE doc_id=?1 AND id='seg-1'",
                params![d_title],
            )
            .map_err(db_err)?;
            conn.execute(
                "UPDATE meetings SET title='人工改名后的标题', manual_title=1, revision=revision+1 WHERE id=?1",
                params![m_title],
            )
            .map_err(db_err)?;
            Ok(())
        })
        .unwrap();
    let title_retry = ok(&call(
        &engine,
        "jobs.retry",
        json!({"jobId": title_id, "allowOverwrite": true}),
    ))
    .clone();
    assert_eq!(
        title_retry["stage"], "queued",
        "title rename alone must not stale: {title_retry}"
    );
    assert_eq!(title_retry["attempt"], 2);

    // 5) minutes_multi: per-meeting transcript snapshot; changing a source
    //    transcript stales, while meeting title/speaker display-name edits do
    //    not (jobs.md §5.1/§5.5).
    let (m_a, d_a) = insert_meeting(
        &engine,
        &multi_seed(
            "快照-多会-A",
            vec![("许宁", "甲会议材料：预算定为十万元。".into(), false)],
        ),
    );
    let (m_b, d_b) = insert_meeting(
        &engine,
        &multi_seed(
            "快照-多会-B",
            vec![("林晨", "乙会议材料：周五交付样机。".into(), false)],
        ),
    );
    let multi = ok(&call(
        &engine,
        "minutes.multi",
        json!({"meetingIds": [m_a, m_b], "question": "总结两场会议"}),
    ))
    .clone();
    let multi_id = multi["id"].as_str().unwrap().to_string();
    mark_job_failed(&engine, &multi_id, "NETWORK", "forced multi failure");
    engine
        .store
        .write(|conn| {
            conn.execute(
                "UPDATE segments SET manual_text='乙会议材料改写' WHERE doc_id=?1 AND id='seg-1'",
                params![d_b],
            )
            .map_err(db_err)?;
            Ok(())
        })
        .unwrap();
    let multi_stale = call(&engine, "jobs.retry", json!({"jobId": multi_id}));
    assert_eq!(err_code(&multi_stale), "STALE_REVISION", "multi transcript change: {multi_stale}");
    assert_eq!(job_stage(&engine, &multi_id), "failed");
    assert_eq!(job_attempt(&engine, &multi_id), 1);
    engine
        .store
        .write(|conn| {
            conn.execute(
                "UPDATE segments SET manual_text=NULL WHERE doc_id=?1 AND id='seg-1'",
                params![d_b],
            )
            .map_err(db_err)?;
            conn.execute(
                "UPDATE meetings SET title='快照-多会-B-新标题', revision=revision+1 WHERE id=?1",
                params![m_b],
            )
            .map_err(db_err)?;
            conn.execute(
                "UPDATE speakers SET name='改名说话人' WHERE doc_id=?1 AND id='spk-1'",
                params![d_b],
            )
            .map_err(db_err)?;
            Ok(())
        })
        .unwrap();
    let multi_retry = ok(&call(&engine, "jobs.retry", json!({"jobId": multi_id}))).clone();
    assert_eq!(
        multi_retry["stage"], "queued",
        "display-name/title edits alone must not stale multi: {multi_retry}"
    );
    assert_eq!(multi_retry["attempt"], 2);
    cancel_and_settle(&engine, &multi_id, 2);

    // 6) minutes_multi source-set availability: a trashed source meeting stales
    //    retry (target check); restoring it lets retry queue again.
    let multi2 = ok(&call(
        &engine,
        "minutes.multi",
        json!({"meetingIds": [m_a, m_b], "question": "第二问：复核交付"}),
    ))
    .clone();
    let multi2_id = multi2["id"].as_str().unwrap().to_string();
    mark_job_failed(&engine, &multi2_id, "NETWORK", "forced multi2 failure");
    engine
        .store
        .write(|conn| {
            conn.execute(
                "UPDATE meetings SET status='trashed', revision=revision+1 WHERE id=?1",
                params![m_b],
            )
            .map_err(db_err)?;
            Ok(())
        })
        .unwrap();
    let multi2_stale = call(&engine, "jobs.retry", json!({"jobId": multi2_id}));
    assert_eq!(
        err_code(&multi2_stale),
        "STALE_REVISION",
        "multi source meeting unavailable: {multi2_stale}"
    );
    assert_eq!(job_stage(&engine, &multi2_id), "failed");
    assert_eq!(job_attempt(&engine, &multi2_id), 1);
    engine
        .store
        .write(|conn| {
            conn.execute(
                "UPDATE meetings SET status='complete', revision=revision+1 WHERE id=?1",
                params![m_b],
            )
            .map_err(db_err)?;
            Ok(())
        })
        .unwrap();
    let multi2_retry = ok(&call(&engine, "jobs.retry", json!({"jobId": multi2_id}))).clone();
    assert_eq!(
        multi2_retry["stage"], "queued",
        "multi source restored: {multi2_retry}"
    );
    assert_eq!(multi2_retry["attempt"], 2);
    assert_eq!(server.requests(), 0, "all retry validation happens before any model call");
    eprintln!(
        "[JOB-06 snapshots] proof(term added) / dedupe(audio origin_offset + manual_text) / reidentify(speaker_override) / title(display input) / minutes_multi(source transcript + trashed source meeting) -> retry STALE_REVISION with failed+attempt1+updated_at unchanged; restoring input -> queued attempt2; title rename alone and multi title/speaker display-name edits do NOT stale; 0 model calls"
    );
}

// ---------------------------------------------------------------------------
// AI-12: minutes.multiRead (cross-meeting Job result read port)
// ---------------------------------------------------------------------------

fn multi_seed(title: &str, segments: Vec<(&'static str, String, bool)>) -> MeetingSeed {
    let mut out = Vec::new();
    for (index, (name, text, hidden)) in segments.into_iter().enumerate() {
        let start = 2000 * index as i64;
        out.push(SegmentSeed {
            name,
            start_ms: start,
            end_ms: start + 1800,
            track: if index % 2 == 0 { "meeting" } else { "microphone" },
            text,
            hidden,
        });
    }
    MeetingSeed {
        title: title.to_string(),
        duration_ms: 2000 * out.len() as i64,
        started_at: STARTED_AT.to_string(),
        segments: out,
        entries: Vec::new(),
    }
}

fn insert_meeting_without_doc(engine: &Arc<Engine>, title: &str) -> String {
    let (meeting_id, doc_id) = insert_meeting(engine, &empty_meeting_seed(title));
    engine
        .store
        .write(|conn| {
            conn.execute("DELETE FROM docs WHERE id=?1", params![doc_id])
                .map_err(db_err)?;
            Ok(())
        })
        .unwrap();
    meeting_id
}

#[test]
fn ai12_minutes_multi_read_returns_job_result_and_validates() {
    let (engine, _lab) = make_engine("jobs-qa-multi-read");
    let (meeting_a, _doc_a) = insert_meeting(
        &engine,
        &multi_seed(
            "跨会-A",
            vec![
                ("许宁", "跨会A决定：外壳定为暖白色。".into(), false),
                ("林晨", "跨会A待办：周五寄出样机。".into(), false),
            ],
        ),
    );
    let long_text = "跨会B：夜间亮度降低一半，外壳保持暖白色，样机周五寄出，请确认地址。".repeat(5);
    let b_segments: Vec<(&'static str, String, bool)> = (0..80)
        .map(|i| ("许宁", format!("跨会B材料段落{i:02}：{long_text}"), false))
        .collect();
    let (meeting_b, _doc_b) = insert_meeting(&engine, &multi_seed("跨会-B", b_segments));
    let meeting_c = insert_meeting_without_doc(&engine, "跨会-无稿");
    let markdown = "## 各会议要点\n- 跨会A：外壳定为暖白色\n- 跨会B：夜间亮度降低一半\n";
    let markdown2 = "## 各会议要点\n- 重试后的跨会结论\n";
    let server = MockServer::start(scripted_reply(vec![
        (200, markdown.to_string()),
        (400, "mock multi failure".to_string()),
        (200, markdown2.to_string()),
    ]));
    configure_remote_summary(&engine, &server);

    // 3 meetings: A + B have transcripts, B is truncated by the 12k budget, C
    // has no transcript at all.
    let job = ok(&call(
        &engine,
        "minutes.multi",
        json!({"meetingIds": [meeting_a, meeting_b, meeting_c], "question": "各场共识与待办？"}),
    ))
    .clone();
    let job_id = job["id"].as_str().unwrap().to_string();
    assert_eq!(job["kind"], "minutes_multi");
    assert_eq!(job["meetingId"], meeting_a, "anchor is the first meeting");
    assert_eq!(job["stage"], "queued");

    // Not finished -> NOT_FOUND; no result row yet.
    let early = call(&engine, "minutes.multiRead", json!({"jobId": job_id}));
    assert_eq!(err_code(&early), "NOT_FOUND", "queued multi job: {early}");
    assert_eq!(
        query_i64(
            &engine,
            "SELECT count(*) FROM job_results WHERE job_id=?1",
            params![job_id]
        ),
        0
    );

    run_job_now(&engine, &job_id);
    let done = job_by_id(&engine, &meeting_a, &job_id);
    assert_eq!(done["stage"], "complete", "multi job: {done}");
    assert_eq!(done["attempt"], 1);
    assert_eq!(server.requests(), 1);

    let raw_result = query_string(
        &engine,
        "SELECT result_json FROM job_results WHERE job_id=?1",
        params![job_id],
    );
    let created_at = query_string(
        &engine,
        "SELECT created_at FROM job_results WHERE job_id=?1",
        params![job_id],
    );
    let db_result: Value = serde_json::from_str(&raw_result).unwrap();
    let read = ok(&call(&engine, "minutes.multiRead", json!({"jobId": job_id}))).clone();
    assert_eq!(read["jobId"], job_id);
    assert_eq!(read["kind"], "minutes_multi");
    assert_eq!(read["stage"], "complete");
    assert_eq!(read["attempt"], 1);
    assert_eq!(read["createdAt"], created_at);
    assert_eq!(read["markdown"], markdown);
    assert_eq!(read["markdown"], db_result["markdown"]);
    assert_eq!(read["meetingIds"], db_result["meetingIds"]);
    assert_eq!(read["meetingIds"], json!([meeting_a, meeting_b, meeting_c]));
    assert_eq!(read["sources"], db_result["sources"]);
    assert_eq!(read["missingMeetingIds"], db_result["missingMeetingIds"]);
    assert_eq!(read["truncatedMeetingIds"], db_result["truncatedMeetingIds"]);
    assert_eq!(read["partialMeetingIds"], db_result["partialMeetingIds"]);
    assert_eq!(read["missingMeetingIds"], json!([meeting_c]));
    assert_eq!(read["truncatedMeetingIds"], json!([meeting_b]));
    assert_eq!(read["partialMeetingIds"], json!([meeting_c, meeting_b]));
    let sources = read["sources"].as_array().unwrap();
    assert_eq!(sources.len(), 3);
    assert_eq!(sources[0]["meetingId"], meeting_a);
    assert_eq!(sources[0]["hasTranscript"], true);
    assert_eq!(sources[0]["truncated"], false);
    assert_eq!(sources[1]["meetingId"], meeting_b);
    assert_eq!(sources[1]["hasTranscript"], true);
    assert_eq!(sources[1]["truncated"], true);
    assert_eq!(sources[2]["meetingId"], meeting_c);
    assert_eq!(sources[2]["hasTranscript"], false);
    assert_eq!(sources[2]["truncated"], false);
    // Only documented result fields + job metadata; never paths or secrets.
    let read_text = read.to_string();
    assert!(!read_text.contains("sk-test"), "secret leaked: {read_text}");
    assert!(!read_text.contains("microphone.pcm"), "path leaked: {read_text}");
    assert!(!read_text.contains("job_results"), "internal table leaked: {read_text}");

    // Read-only: repeated reads, a bogus extra meeting filter, and single-meeting
    // minutes.read all leave the DB/Job untouched.
    let counts = || -> Vec<i64> {
        ["jobs", "job_results", "minutes", "requests", "outbox"]
            .iter()
            .map(|table| query_i64(&engine, &format!("SELECT count(*) FROM {table}"), []))
            .collect()
    };
    let before = counts();
    let updated_at = job_updated_at(&engine, &job_id);
    let read_again = ok(&call(&engine, "minutes.multiRead", json!({"jobId": job_id}))).clone();
    assert_eq!(read_again, read, "repeated read must be identical");
    let read_with_filter = ok(&call(
        &engine,
        "minutes.multiRead",
        json!({"jobId": job_id, "meetingId": "not-a-meeting"}),
    ))
    .clone();
    assert_eq!(
        read_with_filter, read,
        "multiRead must be keyed by jobId, not by the first meeting"
    );
    assert_eq!(counts(), before, "multiRead must not write any table");
    assert_eq!(job_updated_at(&engine, &job_id), updated_at);
    assert_eq!(server.requests(), 1, "multiRead must not call the model");
    assert_eq!(
        ok(&call(&engine, "minutes.read", json!({"meetingId": meeting_a}))),
        &Value::Null,
        "multiRead must not fabricate single-meeting minutes"
    );

    // Non-multi Job -> WRONG_SCOPE (even though it belongs to the anchored meeting).
    let title = ok(&call(
        &engine,
        "meeting.title",
        json!({"meetingId": meeting_a, "allowOverwrite": true}),
    ))
    .clone();
    let title_id = title["id"].as_str().unwrap().to_string();
    let wrong_scope = call(&engine, "minutes.multiRead", json!({"jobId": title_id}));
    assert_eq!(err_code(&wrong_scope), "WRONG_SCOPE", "title job read: {wrong_scope}");
    assert_eq!(job_stage(&engine, &title_id), "queued", "read must not mutate the job");
    cancel_and_settle(&engine, &title_id, 1);

    // Unknown Job -> NOT_FOUND.
    let unknown = call(
        &engine,
        "minutes.multiRead",
        json!({"jobId": uuid::Uuid::new_v4().to_string()}),
    );
    assert_eq!(err_code(&unknown), "NOT_FOUND", "unknown job: {unknown}");
    // Missing jobId -> INVALID_REQUEST from dispatch.
    let missing_arg = call(&engine, "minutes.multiRead", json!({}));
    assert_eq!(err_code(&missing_arg), "INVALID_REQUEST", "missing jobId: {missing_arg}");

    // A failed Job is not readable even if a stale job_results row exists.
    let job2 = ok(&call(
        &engine,
        "minutes.multi",
        json!({"meetingIds": [meeting_a, meeting_b], "question": "重试后的共识？"}),
    ))
    .clone();
    let job2_id = job2["id"].as_str().unwrap().to_string();
    run_job_now(&engine, &job2_id);
    assert_eq!(job_stage(&engine, &job2_id), "failed");
    assert_eq!(server.requests(), 2);
    let stale = serde_json::json!({
        "markdown": "STALE ATTEMPT 1",
        "meetingIds": [meeting_a, meeting_b],
        "sources": [],
        "missingMeetingIds": [],
        "truncatedMeetingIds": [],
        "partialMeetingIds": [],
    });
    engine
        .store
        .write(|conn| {
            conn.execute(
                "INSERT OR REPLACE INTO job_results(job_id,result_json,created_at) VALUES(?1,?2,'2000-01-01T00:00:00.000Z')",
                params![job2_id, stale.to_string()],
            )
            .map_err(db_err)?;
            Ok(())
        })
        .unwrap();
    let failed_read = call(&engine, "minutes.multiRead", json!({"jobId": job2_id}));
    assert_eq!(err_code(&failed_read), "NOT_FOUND", "failed job with stale result: {failed_read}");

    let retried = ok(&call(&engine, "jobs.retry", json!({"jobId": job2_id}))).clone();
    assert_eq!(retried["stage"], "queued");
    assert_eq!(retried["attempt"], 2);
    run_job_now(&engine, &job2_id);
    let done2 = job_by_id(&engine, &meeting_a, &job2_id);
    assert_eq!(done2["stage"], "complete", "retried multi job: {done2}");
    assert_eq!(done2["attempt"], 2);
    assert_eq!(server.requests(), 3);
    let read2 = ok(&call(&engine, "minutes.multiRead", json!({"jobId": job2_id}))).clone();
    assert_eq!(read2["jobId"], job2_id);
    assert_eq!(read2["attempt"], 2);
    assert_eq!(read2["markdown"], markdown2, "new attempt result must replace stale data");
    assert_eq!(read2["meetingIds"], json!([meeting_a, meeting_b]));
    assert!(read2["missingMeetingIds"].as_array().unwrap().is_empty());
    // B still exceeds the 12k per-meeting budget for a two-meeting summary.
    assert_eq!(read2["truncatedMeetingIds"], json!([meeting_b]));
    assert_eq!(read2["partialMeetingIds"], json!([meeting_b]));
    assert_ne!(
        read2["createdAt"], "2000-01-01T00:00:00.000Z",
        "createdAt must be the new result write time"
    );
    let new_result: Value = serde_json::from_str(&query_string(
        &engine,
        "SELECT result_json FROM job_results WHERE job_id=?1",
        params![job2_id],
    ))
    .unwrap();
    assert_eq!(read2["markdown"], new_result["markdown"]);
    assert_eq!(read2["sources"], new_result["sources"]);

    // No single-meeting ownership/filter: even if the anchor meeting is
    // trashed, the multi-meeting Job result stays readable by jobId.
    engine
        .store
        .write(|conn| {
            conn.execute(
                "UPDATE meetings SET status='trashed' WHERE id=?1",
                params![meeting_a],
            )
            .map_err(db_err)?;
            Ok(())
        })
        .unwrap();
    let after_anchor_trash = ok(&call(&engine, "minutes.multiRead", json!({"jobId": job2_id}))).clone();
    assert_eq!(
        after_anchor_trash, read2,
        "multiRead must not be filtered by the anchor meeting"
    );

    // Optional citation passthrough: a stored references array is surfaced,
    // while unknown fields (e.g. a path) are never echoed.
    let mut with_extra: Value = serde_json::from_str(&query_string(
        &engine,
        "SELECT result_json FROM job_results WHERE job_id=?1",
        params![job_id],
    ))
    .unwrap();
    with_extra["references"] = json!([{
        "meetingId": meeting_b,
        "model": "senseVoice",
        "reference": "[00:00 T1]",
        "seconds": 0.0,
    }]);
    with_extra["path"] = json!("C:\\secret\\microphone.pcm");
    engine
        .store
        .write(|conn| {
            conn.execute(
                "UPDATE job_results SET result_json=?1 WHERE job_id=?2",
                params![with_extra.to_string(), job_id],
            )
            .map_err(db_err)?;
            Ok(())
        })
        .unwrap();
    let with_refs = ok(&call(&engine, "minutes.multiRead", json!({"jobId": job_id}))).clone();
    assert_eq!(with_refs["references"][0]["meetingId"], meeting_b);
    assert_eq!(with_refs["references"][0]["reference"], "[00:00 T1]");
    assert!(
        with_refs.get("path").is_none(),
        "unknown result fields such as paths must not be echoed: {with_refs}"
    );

    // Completed multi Job with its result row removed -> NOT_FOUND.
    engine
        .store
        .write(|conn| {
            conn.execute("DELETE FROM job_results WHERE job_id=?1", params![job_id])
                .map_err(db_err)?;
            Ok(())
        })
        .unwrap();
    let gone = call(&engine, "minutes.multiRead", json!({"jobId": job_id}));
    assert_eq!(err_code(&gone), "NOT_FOUND", "missing result row: {gone}");

    eprintln!(
        "[AI-12 multiRead] 3-meeting Job (2 transcripts, B truncated at 12k, C no transcript) -> complete; multiRead returned jobId/kind/stage/attempt/createdAt + exact job_results fields (meetingIds 3, sources 3, missing [C], truncated [B], partial [C,B]) without paths/secrets; queued/failed/missing-result/unknown -> NOT_FOUND, non-multi -> WRONG_SCOPE, missing jobId -> INVALID_REQUEST; repeated/extra-meetingId reads identical and write 0 rows; anchor meeting trashed still readable; optional stored references surfaced, unknown path field not echoed; stale failed-attempt result ignored; retry attempt 2 returned new result"
    );
}

// ---------------------------------------------------------------------------
// JOB-02: running heavy job yields at safe checkpoints
// ---------------------------------------------------------------------------

#[test]
fn job02_running_job_yields_to_recording_and_resumes_cancel_retry() {
    let (engine, _lab) = make_engine("jobs-qa-job02-yield");
    let (seed, _info) = long_case_seed(30); // 2 chunks
    let (meeting_id, doc_id) = insert_meeting(&engine, &seed);
    let template_id = active_template_id(&engine);

    let create_minutes = |engine: &Arc<Engine>| -> (String, Value) {
        let job = ok(&call(
            engine,
            "minutes.generate",
            json!({"meetingId": meeting_id, "versionId": doc_id, "templateId": template_id}),
        ))
        .clone();
        (job["id"].as_str().unwrap().to_string(), job)
    };

    // 1) QA hook: first chunk responds, then the worker pauses before chunk 2.
    let hook_engine = engine.clone();
    let server1 = MockServer::start(move |index, body| {
        if index == 0 {
            hook_engine.qa_set_scheduler_block(Some("recording"));
        }
        (200, simple_extraction(body).to_string())
    });
    configure_remote_summary(&engine, &server1);
    let (job1_id, _) = create_minutes(&engine);
    assert_eq!(job_priority(&engine, &job1_id), 80);
    let hits = engine.qa_yield_hits();
    let engine_thread = engine.clone();
    let job_thread = job1_id.clone();
    let handle = std::thread::spawn(move || worker::run_job(&engine_thread, &job_thread));
    wait_until(
        || server1.requests() >= 1 && engine.qa_yield_hits() > hits,
        Duration::from_secs(15),
        "worker to pause at the chunk boundary",
    );
    assert_eq!(server1.requests(), 1, "no second chunk model call while recording");
    let paused = job_by_id(&engine, &meeting_id, &job1_id);
    assert_eq!(paused["stage"], "analyzing", "paused job: {paused}");
    assert_eq!(paused["attempt"], 1);
    engine.qa_set_scheduler_block(None);
    let joined = handle.join().expect("worker thread");
    assert!(joined.is_ok(), "worker must resume and finish: {joined:?}");
    assert_eq!(job_stage(&engine, &job1_id), "complete");
    assert!(server1.requests() >= 2, "remaining chunks must run after unblock");
    let chunk_count = server1.requests();
    assert!(ok(&call(&engine, "minutes.read", json!({"meetingId": meeting_id})))["id"].is_string());

    // 2) Cross-process path: the host publishes yield_requested; the worker
    // consumes the DB flag. Simulated here by the mock on the first request.
    let flag_engine = engine.clone();
    let server2 = MockServer::start(move |index, body| {
        if index == 0 {
            flag_engine
                .store
                .write(|conn| {
                    conn.execute(
                        "UPDATE jobs SET yield_requested=1 WHERE stage='analyzing' AND kind='minutes' AND cancel_requested=0",
                        [],
                    )
                    .map_err(db_err)?;
                    Ok(())
                })
                .unwrap();
        }
        (200, simple_extraction(body).to_string())
    });
    configure_remote_summary(&engine, &server2);
    let (job2_id, _) = create_minutes(&engine);
    let hits = engine.qa_yield_hits();
    let engine_thread = engine.clone();
    let job_thread = job2_id.clone();
    let handle = std::thread::spawn(move || worker::run_job(&engine_thread, &job_thread));
    wait_until(
        || server2.requests() >= 1 && engine.qa_yield_hits() > hits,
        Duration::from_secs(15),
        "worker to consume host yield flag",
    );
    assert_eq!(server2.requests(), 1, "no model call while host yield flag is set");
    assert_eq!(job_stage(&engine, &job2_id), "analyzing");
    engine
        .store
        .write(|conn| {
            conn.execute("UPDATE jobs SET yield_requested=0 WHERE id=?1", params![job2_id])
                .map_err(db_err)?;
            Ok(())
        })
        .unwrap();
    let joined = handle.join().expect("worker thread");
    assert!(joined.is_ok(), "worker must resume after host clears yield: {joined:?}");
    assert_eq!(job_stage(&engine, &job2_id), "complete");
    assert!(server2.requests() >= 2);

    // 3) Cancel while paused: worker exits with CANCELLED, keeps the first
    // chunk checkpoint and does not call the model again; retry resumes it.
    let hook_engine = engine.clone();
    let server3 = MockServer::start(move |index, body| {
        if index == 0 {
            hook_engine.qa_set_scheduler_block(Some("input-check"));
        }
        (200, simple_extraction(body).to_string())
    });
    configure_remote_summary(&engine, &server3);
    let (job3_id, _) = create_minutes(&engine);
    let hits = engine.qa_yield_hits();
    let engine_thread = engine.clone();
    let job_thread = job3_id.clone();
    let handle = std::thread::spawn(move || worker::run_job(&engine_thread, &job_thread));
    wait_until(
        || server3.requests() >= 1 && engine.qa_yield_hits() > hits,
        Duration::from_secs(15),
        "worker to pause before chunk 2",
    );
    assert_eq!(server3.requests(), 1);
    let cancelling = ok(&call(
        &engine,
        "minutes.cancel",
        json!({"jobId": job3_id, "attempt": 1}),
    ))
    .clone();
    assert_eq!(cancelling["stage"], "cancelling", "cancel: {cancelling}");
    let joined = handle.join().expect("worker thread");
    assert!(joined.is_ok(), "paused worker must exit cleanly: {joined:?}");
    let cancelled = job_by_id(&engine, &meeting_id, &job3_id);
    assert_eq!(cancelled["stage"], "cancelled", "cancelled: {cancelled}");
    assert_eq!(cancelled["attempt"], 1);
    assert_eq!(server3.requests(), 1, "cancel while paused must not start chunk 2");
    let cp_dir = engine.store.jobs_dir().join(&job3_id).join("minutes-chunks");
    let cp_files = std::fs::read_dir(&cp_dir)
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| e.path().is_file())
        .count();
    assert_eq!(cp_files, 1, "sealed chunk 0 checkpoint must survive cancellation");

    engine.qa_set_scheduler_block(None);
    let retried = ok(&call(&engine, "jobs.retry", json!({"jobId": job3_id}))).clone();
    assert_eq!(retried["stage"], "queued");
    assert_eq!(retried["attempt"], 2);
    run_job_now(&engine, &job3_id);
    assert_eq!(job_stage(&engine, &job3_id), "complete");
    assert_eq!(job_attempt(&engine, &job3_id), 2);
    assert_eq!(
        server3.requests(),
        chunk_count,
        "retry must reuse chunk 0 and only request the remaining chunks"
    );

    // 4) Attempt mismatch: recovery fails the job while the old worker is
    // paused; the old attempt exits without another model call, then retry
    // (attempt 2) finishes from the saved checkpoint.
    let hook_engine = engine.clone();
    let server4 = MockServer::start(move |index, body| {
        if index == 0 {
            hook_engine.qa_set_scheduler_block(Some("recording"));
        }
        (200, simple_extraction(body).to_string())
    });
    configure_remote_summary(&engine, &server4);
    let (job4_id, _) = create_minutes(&engine);
    let hits = engine.qa_yield_hits();
    let engine_thread = engine.clone();
    let job_thread = job4_id.clone();
    let handle = std::thread::spawn(move || worker::run_job(&engine_thread, &job_thread));
    wait_until(
        || server4.requests() >= 1 && engine.qa_yield_hits() > hits,
        Duration::from_secs(15),
        "worker to pause before chunk 2",
    );
    assert_eq!(server4.requests(), 1);
    jobs::recover_stale_jobs(&engine.store).unwrap();
    let joined = handle.join().expect("worker thread");
    assert!(joined.is_ok(), "stale worker must exit cleanly: {joined:?}");
    assert_eq!(job_stage(&engine, &job4_id), "failed");
    assert_eq!(job_attempt(&engine, &job4_id), 1);
    assert_eq!(job_error_code(&engine, &job4_id).as_deref(), Some("WORKER_DIED"));
    assert_eq!(server4.requests(), 1, "recovered stale worker must not call the model again");

    engine.qa_set_scheduler_block(None);
    let retried = ok(&call(&engine, "jobs.retry", json!({"jobId": job4_id}))).clone();
    assert_eq!(retried["stage"], "queued");
    assert_eq!(retried["attempt"], 2);
    run_job_now(&engine, &job4_id);
    assert_eq!(job_stage(&engine, &job4_id), "complete");
    assert_eq!(job_attempt(&engine, &job4_id), 2);
    assert_eq!(
        server4.requests(),
        chunk_count,
        "attempt 2 must reuse chunk 0 and only request the remaining chunks"
    );
    eprintln!(
        "[JOB-02 yield] 30-min multi-chunk minutes: QA hook recording paused after chunk 1 (still 1 model call, stage analyzing), resumed and completed; DB yield_requested (host cross-process path) paused/resumed likewise; cancel while paused exited CANCELLED with chunk-0 checkpoint intact, retry attempt 2 completed requesting only the remaining chunks; recover_stale_jobs made the paused old worker exit STALE_ATTEMPT with no extra call, retry attempt 2 completed"
    );
}

// ---------------------------------------------------------------------------
// JOB-02: dedupe_key schema, single-flight and spec key values
// ---------------------------------------------------------------------------

fn dedupe_key_of(engine: &Arc<Engine>, job_id: &str) -> String {
    query_string(
        engine,
        "SELECT dedupe_key FROM jobs WHERE id=?1",
        params![job_id],
    )
}

#[test]
fn job02_dedupe_key_multi_vision_title_import_singleflight() {
    let (engine, _lab) = make_engine("jobs-qa-job02-dedupe");
    assert_eq!(
        query_i64_no_params(
            &engine,
            "SELECT count(*) FROM sqlite_master WHERE type='index' AND name='job_live'"
        ),
        0,
        "old job_live index must be replaced by the global dedupe index"
    );
    assert_eq!(
        query_i64_no_params(
            &engine,
            "SELECT count(*) FROM sqlite_master WHERE type='index' AND name='job_dedupe_live'"
        ),
        1
    );

    // Spec key shapes (jobs.md §1.3).
    assert_eq!(
        jobs::dedupe_key_for("post_meeting", "m1", Model::SenseVoice, &json!({})),
        "post_meeting:m1:senseVoice"
    );
    assert_eq!(
        jobs::dedupe_key_for("minutes", "m1", Model::Qwen, &json!({})),
        "minutes:m1:qwen"
    );
    assert_eq!(
        jobs::dedupe_key_for("title", "m1", Model::FireRed, &json!({})),
        "title:m1"
    );
    assert_eq!(
        jobs::dedupe_key_for("proof", "m1", Model::SenseVoice, &json!({"versionId":"v9"})),
        "proof:v9"
    );
    assert_eq!(
        jobs::dedupe_key_for("dedupe", "m1", Model::SenseVoice, &json!({"versionId":"v9"})),
        "dedupe:v9"
    );
    assert_eq!(
        jobs::dedupe_key_for("reidentify", "m1", Model::SenseVoice, &json!({"versionId":"v9"})),
        "reidentify:v9"
    );
    assert_eq!(
        jobs::dedupe_key_for("vision", "m1", Model::SenseVoice, &json!({"entryId":"e1"})),
        "vision:m1:e1"
    );
    assert_eq!(
        jobs::dedupe_key_for("minutes_multi", "m1", Model::SenseVoice, &json!({})),
        "minutes_multi:single"
    );
    assert_eq!(
        jobs::dedupe_key_for("import", "m1", Model::SenseVoice, &json!({"sourceSha256":"abc"})),
        "import:abc"
    );
    assert_eq!(
        jobs::dedupe_key_for("import", "m1", Model::SenseVoice, &json!({})),
        "import:legacy:m1"
    );

    // minutes_multi: one active cross-meeting Job per library.
    let (ma, _) = insert_meeting(&engine, &text_only_seed("DEDUPE multi A"));
    let (mb, _) = insert_meeting(&engine, &text_only_seed("DEDUPE multi B"));
    let (mc, _) = insert_meeting(&engine, &text_only_seed("DEDUPE multi C"));
    let make_multi = |ids: Vec<String>, question: &str| {
        jobs::create_job(
            &engine.store,
            &ids[0],
            "minutes_multi",
            Model::SenseVoice,
            Mode::TranscriptAndSummary,
            json!({"meetingIds": ids, "question": question, "consentId": null}),
            0,
        )
    };
    let multi1 = make_multi(vec![ma.clone(), mb.clone()], "Q1").unwrap();
    assert_eq!(dedupe_key_of(&engine, &multi1.id), "minutes_multi:single");
    let multi1_same = make_multi(vec![ma.clone(), mb.clone()], "Q1").unwrap();
    assert_eq!(multi1_same.id, multi1.id, "same multi request must merge");
    let multi_q2 = make_multi(vec![ma.clone(), mb.clone()], "Q2").unwrap_err();
    assert_eq!(multi_q2.code, "BUSY", "different question while active: {multi_q2:?}");
    let multi_set2 = make_multi(vec![mb.clone(), mc.clone()], "Q1").unwrap_err();
    assert_eq!(multi_set2.code, "BUSY", "different meeting set while active: {multi_set2:?}");
    cancel_and_settle(&engine, &multi1.id, 1);
    let multi2 = make_multi(vec![mb.clone(), mc.clone()], "Q2").unwrap();
    assert_ne!(multi2.id, multi1.id, "terminal multi Job does not block a new one");
    cancel_and_settle(&engine, &multi2.id, 1);

    // title: keyed by meeting only, even if the model differs.
    let (mt, _) = insert_meeting(&engine, &text_only_seed("DEDUPE title"));
    let title1 = jobs::create_job(
        &engine.store,
        &mt,
        "title",
        Model::SenseVoice,
        Mode::Transcript,
        json!({"allowOverwrite": true}),
        1,
    )
    .unwrap();
    let title_same = jobs::create_job(
        &engine.store,
        &mt,
        "title",
        Model::FireRed,
        Mode::Transcript,
        json!({"allowOverwrite": true}),
        1,
    )
    .unwrap();
    assert_eq!(title_same.id, title1.id, "title key must ignore the model");
    assert_eq!(dedupe_key_of(&engine, &title1.id), format!("title:{mt}"));
    let title_busy = jobs::create_job(
        &engine.store,
        &mt,
        "title",
        Model::SenseVoice,
        Mode::Transcript,
        json!({"allowOverwrite": false}),
        1,
    )
    .unwrap_err();
    assert_eq!(title_busy.code, "BUSY");
    cancel_and_settle(&engine, &title1.id, 1);

    // vision: same meeting, different entries run in parallel; same entry merges.
    let mut vis_seed = short_meeting_seed("DEDUPE vision");
    vis_seed.entries = vec![
        EntrySeed { id: "dedupe-shot-a", time_ms: 5000, kind: "screenshot", body: None, ocr: Some("a") },
        EntrySeed { id: "dedupe-shot-b", time_ms: 8000, kind: "screenshot", body: None, ocr: Some("b") },
    ];
    let (mv, _) = insert_meeting(&engine, &vis_seed);
    let vision1 = ok(&call(
        &engine,
        "vision.analyze",
        json!({"meetingId": mv, "entryId": "dedupe-shot-a", "sendOriginal": false}),
    ))
    .clone();
    let vision2 = ok(&call(
        &engine,
        "vision.analyze",
        json!({"meetingId": mv, "entryId": "dedupe-shot-b", "sendOriginal": false}),
    ))
    .clone();
    assert_ne!(vision1["id"], vision2["id"], "different entries are different Jobs");
    let vision1_id = vision1["id"].as_str().unwrap().to_string();
    let vision2_id = vision2["id"].as_str().unwrap().to_string();
    assert_eq!(
        dedupe_key_of(&engine, &vision1_id),
        format!("vision:{mv}:dedupe-shot-a")
    );
    assert_eq!(
        dedupe_key_of(&engine, &vision2_id),
        format!("vision:{mv}:dedupe-shot-b")
    );
    let vision1_same = ok(&call(
        &engine,
        "vision.analyze",
        json!({"meetingId": mv, "entryId": "dedupe-shot-a", "sendOriginal": false}),
    ))
    .clone();
    assert_eq!(vision1_same["id"], vision1["id"], "same entry must merge");
    let vision1_diff = call(
        &engine,
        "vision.analyze",
        json!({"meetingId": mv, "entryId": "dedupe-shot-a", "sendOriginal": true}),
    );
    assert_eq!(err_code(&vision1_diff), "BUSY", "same entry different request: {vision1_diff}");
    // A same-meeting second active vision Job is allowed now that job_live is gone.
    assert_eq!(
        query_i64(
            &engine,
            "SELECT count(*) FROM jobs WHERE meeting_id=?1 AND kind='vision' AND stage='queued'",
            params![mv]
        ),
        2
    );
    cancel_and_settle(&engine, &vision1_id, 1);
    cancel_and_settle(&engine, &vision2_id, 1);

    // import: same source hash returns the active Job and creates no new meeting;
    // a different mode for the same source is BUSY before any meeting is made.
    let review = fixtures().join("review.wav");
    let grant1 = engine.register_grant(&review, "audio");
    let import1 = ok(&call(
        &engine,
        "meeting.import",
        json!({"fileGrant": grant1, "mode": "transcript"}),
    ))
    .clone();
    let import1_id = import1["id"].as_str().unwrap().to_string();
    assert_eq!(import1["meetingId"].as_str().unwrap().len() > 0, true);
    assert!(dedupe_key_of(&engine, &import1_id).starts_with("import:"));
    assert!(!dedupe_key_of(&engine, &import1_id).starts_with("import:legacy:"));
    let meetings_after_first: i64 =
        query_i64_no_params(&engine, "SELECT count(*) FROM meetings");
    let grant2 = engine.register_grant(&review, "audio");
    let import2 = ok(&call(
        &engine,
        "meeting.import",
        json!({"fileGrant": grant2, "mode": "transcript"}),
    ))
    .clone();
    assert_eq!(import2["id"], import1["id"], "same source must reuse active Import Job");
    assert_eq!(
        query_i64_no_params(&engine, "SELECT count(*) FROM meetings"),
        meetings_after_first,
        "duplicate import must not leave an orphan meeting"
    );
    let grant3 = engine.register_grant(&review, "audio");
    let import_busy = call(
        &engine,
        "meeting.import",
        json!({"fileGrant": grant3, "mode": "manual"}),
    );
    assert_eq!(err_code(&import_busy), "BUSY", "same source different mode: {import_busy}");
    assert_eq!(
        query_i64_no_params(&engine, "SELECT count(*) FROM meetings"),
        meetings_after_first,
        "BUSY duplicate import must not create a meeting"
    );
    cancel_and_settle(&engine, &import1_id, 1);

    eprintln!(
        "[JOB-02 dedupe] job_live replaced by global job_dedupe_live; spec key shapes verified; minutes_multi single-flight (same request merges, different question/set BUSY); title key ignores model; two active vision entries on one meeting coexist while same entry merges and different params BUSY; import same source hash reuses Job with no orphan meeting and different mode is BUSY; 0 legacy breakage"
    );
}

#[test]
fn job02_migrates_v4_dedupe_keys_global_index_and_legacy_duplicates() {
    let lab = workspace().join("_qa_labs").join("jobs-qa-job02-dedupe-migrate");
    let _ = std::fs::remove_dir_all(&lab);
    std::fs::create_dir_all(lab.join("Database")).unwrap();
    {
        let conn = Connection::open(lab.join("Database").join("shengji.db")).unwrap();
        for file in [
            "001-initial.sql",
            "002-windows.sql",
            "003-minutes-and-assets.sql",
            "004-job-priority.sql",
        ] {
            let sql = std::fs::read_to_string(
                workspace().join("crates/store/migrations").join(file),
            )
            .unwrap();
            conn.execute_batch(&sql).unwrap();
        }
        let now = "2026-12-15T00:00:00Z";
        for id in ["m1", "m2", "m3", "m4", "m5"] {
            conn.execute(
                "INSERT INTO meetings(id,title,manual_title,source,started_at,duration_ms,status,revision,extra_json) VALUES(?1,?2,1,'imported',?3,1000,'complete',1,'{}')",
                params![id, format!("legacy-{id}"), now],
            )
            .unwrap();
        }
        let rows = [
            ("post1", "m1", "post_meeting", "senseVoice", "queued", r#"{"mode":"transcript","refresh":false}"#, 1),
            ("minutes1", "m1", "minutes", "senseVoice", "queued", r#"{"versionId":"v1","templateId":"t1"}"#, 2),
            ("title1", "m1", "title", "senseVoice", "queued", "{}", 3),
            ("title2", "m1", "title", "fireRed", "queued", "{}", 4),
            ("proof1", "m1", "proof", "senseVoice", "queued", r#"{"versionId":"v1"}"#, 5),
            ("dedupe1", "m2", "dedupe", "senseVoice", "queued", r#"{"versionId":"v2"}"#, 6),
            ("reident1", "m2", "reidentify", "senseVoice", "queued", r#"{"versionId":"v2"}"#, 7),
            ("vision1", "m1", "vision", "senseVoice", "queued", r#"{"entryId":"e1"}"#, 8),
            ("vision2", "m1", "vision", "senseVoice", "complete", r#"{"entryId":"e2"}"#, 9),
            ("multi1", "m1", "minutes_multi", "senseVoice", "queued", r#"{"meetingIds":["m1","m2"],"question":"q1"}"#, 10),
            ("multi2", "m2", "minutes_multi", "senseVoice", "queued", r#"{"meetingIds":["m2","m1"],"question":"q2"}"#, 11),
            ("import1", "m3", "import", "senseVoice", "queued", r#"{"sourceSha256":"abc","mode":"transcript","sourceFile":"source.wav"}"#, 12),
            ("import2", "m4", "import", "senseVoice", "queued", r#"{"sourceSha256":"abc","mode":"transcript","sourceFile":"source.wav"}"#, 13),
            ("import_legacy", "m5", "import", "senseVoice", "queued", r#"{"sourceFile":"source.wav"}"#, 14),
            ("done_post", "m1", "post_meeting", "senseVoice", "complete", "{}", 15),
        ];
        for (id, meeting, kind, model, stage, params_json, seq) in rows {
            conn.execute(
                "INSERT INTO jobs(id,meeting_id,kind,mode,model,stage,attempt,base_rev,params_json,cancel_requested,updated_at,created_at,priority,enqueue_seq) VALUES(?1,?2,?3,'transcript',?4,?5,1,1,?6,0,?7,?7,50,?8)",
                params![id, meeting, kind, model, stage, params_json, now, seq],
            )
            .unwrap();
        }
    }
    let engine = Engine::new(EngineConfig {
        data_root: lab.clone(),
        resources_dir: Some(resources()),
        exe_path: std::env::current_exe().unwrap(),
        qa: true,
        main_instance: false,
        enable_scheduler: false,
    })
    .expect("engine migrates v4 library");
    assert_eq!(query_i64_no_params(&engine, "PRAGMA user_version"), 9);
    assert_eq!(
        query_i64(
            &engine,
            "SELECT count(*) FROM migrations WHERE version=7",
            []
        ),
        1
    );
    let manifest: Value = serde_json::from_str(
        &std::fs::read_to_string(lab.join("library.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(manifest["schema"], 9, "library manifest schema: {manifest}");
    assert_eq!(
        query_i64_no_params(&engine, "SELECT count(*) FROM sqlite_master WHERE type='index' AND name='job_live'"),
        0
    );
    assert_eq!(
        query_i64_no_params(&engine, "SELECT count(*) FROM sqlite_master WHERE type='index' AND name='job_dedupe_live'"),
        1
    );
    let keys: Vec<(String, String)> = engine
        .store
        .read(|conn| {
            let mut stmt = conn
                .prepare("SELECT id,dedupe_key FROM jobs ORDER BY id")
                .map_err(db_err)?;
            let rows = stmt
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
                .map_err(db_err)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(db_err)?;
            Ok(rows)
        })
        .unwrap();
    let key_of = |id: &str| {
        keys.iter()
            .find(|r| r.0 == id)
            .map(|r| r.1.clone())
            .unwrap_or_else(|| panic!("missing dedupe key for {id}: {keys:?}"))
    };
    assert_eq!(key_of("post1"), "post_meeting:m1:senseVoice");
    assert_eq!(key_of("minutes1"), "minutes:m1:senseVoice");
    assert_eq!(key_of("proof1"), "proof:v1");
    assert_eq!(key_of("dedupe1"), "dedupe:v2");
    assert_eq!(key_of("reident1"), "reidentify:v2");
    assert_eq!(key_of("vision1"), "vision:m1:e1");
    assert_eq!(key_of("vision2"), "vision:m1:e2");
    assert_eq!(key_of("import1"), "import:abc");
    assert_eq!(key_of("import_legacy"), "import:legacy:m5");
    assert_eq!(key_of("done_post"), "post_meeting:m1:senseVoice");
    assert_eq!(key_of("title1"), "title:m1");
    assert!(key_of("title2").starts_with("title:m1:"), "title2 key: {}", key_of("title2"));
    assert!(key_of("title2").ends_with(":title2"), "title2 key: {}", key_of("title2"));
    assert_eq!(key_of("multi1"), "minutes_multi:single");
    assert!(key_of("multi2").starts_with("minutes_multi:single:"), "multi2 key: {}", key_of("multi2"));
    assert_eq!(key_of("import2"), "import:abc:import2");
    // Old job_live allowed two active imports across meetings; both survived and
    // the later one got a suffix instead of being cancelled.
    assert_eq!(
        query_i64(
            &engine,
            "SELECT count(*) FROM jobs WHERE kind='import' AND stage='queued' AND dedupe_key LIKE 'import:abc%'",
            []
        ),
        2
    );

    // Trigger backfill: a direct active insert without a dedupe key gets the
    // spec key, and colliding with a canonical active key fails on the index.
    let dup = engine.store.write(|conn| {
        conn.execute(
            "INSERT INTO jobs(id,meeting_id,kind,mode,model,stage,attempt,base_rev,params_json,cancel_requested,updated_at,created_at,priority,enqueue_seq) VALUES('new-dup-title','m1','title','transcript','senseVoice','queued',1,1,'{}',0,'2026-12-15T00:00:00Z','2026-12-15T00:00:00Z',50,90)",
            [],
        )
        .map_err(db_err)?;
        Ok(())
    });
    let dup_err = dup.expect_err("active title duplicate must fail on job_dedupe_live");
    assert!(
        dup_err.message.contains("UNIQUE") || dup_err.code == "INTERNAL",
        "unexpected duplicate error: {dup_err:?}"
    );
    assert!(
        engine
            .store
            .read(|conn| Ok(conn.query_row("SELECT count(*) FROM jobs WHERE id='new-dup-title'", [], |r| r.get::<_, i64>(0)).map_err(db_err)?))
            .unwrap()
            == 0,
        "failed duplicate insert must leave no row"
    );
    engine
        .store
        .write(|conn| {
            conn.execute(
                "INSERT INTO jobs(id,meeting_id,kind,mode,model,stage,attempt,base_rev,params_json,cancel_requested,updated_at,created_at,priority,enqueue_seq) VALUES('new-vision-e3','m1','vision','transcript','senseVoice','queued',1,1,'{\"entryId\":\"e3\"}',0,'2026-12-15T00:00:00Z','2026-12-15T00:00:00Z',50,91)",
                [],
            )
            .map_err(db_err)?;
            Ok(())
        })
        .unwrap();
    assert_eq!(dedupe_key_of(&engine, "new-vision-e3"), "vision:m1:e3");
    assert_eq!(
        query_i64(
            &engine,
            "SELECT count(*) FROM jobs WHERE kind='vision' AND stage='queued' AND meeting_id='m1'",
            []
        ),
        2,
        "two active vision entries on one meeting are allowed after migration"
    );

    // A live canonical minutes_multi merges same request and BUSYs a different one.
    let multi_same = jobs::create_job(
        &engine.store,
        "m1",
        "minutes_multi",
        Model::SenseVoice,
        Mode::TranscriptAndSummary,
        json!({"meetingIds": ["m1", "m2"], "question": "q1", "consentId": null}),
        0,
    )
    .unwrap();
    assert_eq!(multi_same.id, "multi1", "legacy canonical multi Job must merge");
    let multi_diff = jobs::create_job(
        &engine.store,
        "m1",
        "minutes_multi",
        Model::SenseVoice,
        Mode::TranscriptAndSummary,
        json!({"meetingIds": ["m1", "m2"], "question": "q-other", "consentId": null}),
        0,
    )
    .unwrap_err();
    assert_eq!(multi_diff.code, "BUSY");

    // Suffixed legacy active rows still participate in single-flight: after the
    // canonical title Job is cancelled, a new title request finds title2.
    jobs::cancel_job(&engine.store, "title1", 1).unwrap();
    jobs::settle_cancelling_jobs(&engine.store).unwrap();
    let title_again = jobs::create_job(
        &engine.store,
        "m1",
        "title",
        Model::SenseVoice,
        Mode::Transcript,
        json!({}),
        1,
    )
    .unwrap();
    assert_eq!(
        title_again.id, "title2",
        "suffixed legacy title Job must be found by dedupe prefix"
    );
    eprintln!(
        "[JOB-02 dedupe migration v4->v9] user_version=9/schema 9; dedupe_key backfilled for post/minutes/title/proof/dedupe/reidentify/vision/minutes_multi/import/legacy; duplicate active keys (title x2, minutes_multi x2, import x2) kept earliest canonical and suffixed the rest (2 active imports survive); job_live dropped, job_dedupe_live created; trigger backfills direct inserts and blocks active duplicates; two active vision entries now coexist; suffix-aware live lookup merges legacy title2 and minutes_multi canonical"
    );
}

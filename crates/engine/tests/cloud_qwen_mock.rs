//! End-to-end acceptance for Qwen cloud transcription against a local mock
//! Bailian (filetrans) HTTP server. No real network or Aliyun credentials are
//! used: every request goes to a `TcpListener` bound on `127.0.0.1`.
//!
//! How the loopback is allowed: the engine only accepts a mock cloud origin in
//! debug builds, and only when `SHENGJI_QA_CLOUD_ORIGIN` is explicitly set to
//! that mock origin. See `crates/engine/src/intelligence.rs`
//! (`qa_workspace_origin` / `qa_cloud_url_allowed`) and
//! `crates/engine/src/cloud.rs::host_trusted`. Release builds (`debug_assertions
//! == false`) compile the hook to `None`/`false`, so production still accepts
//! only the documented `*.aliyuncs.com` / `*.alibabacloud.com` HTTPS hosts.
//!
//! Run with:
//!   scripts\cargo.cmd test -p shengji-engine --test cloud_qwen_mock -- --ignored --nocapture
//!
//! Fixture: `fixtures/Mac-Example` (two tracks, 28 s, speaker + corpus fixtures).
//! The mock returns the six *meeting-track* sentences from
//! `fixtures/expected.json` as the cloud result, and ends the *microphone*
//! track with `ASR_RESPONSE_HAVE_NO_WORDS`. The two microphone sentences must
//! then come from the engine's local SenseVoice fallback, giving the same eight
//! segments as the fixture without duplicates. Expected data is never fed to
//! the engine as an answer: only the mock's HTTP responses carry it.

use serde_json::{json, Value};
use shengji_domain::{Fault, Model, Track};
use shengji_engine::dispatch::dispatch;
use shengji_engine::service::{Engine, EngineConfig};
use shengji_engine::worker;
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

const QA_ENV: &str = "SHENGJI_QA_CLOUD_ORIGIN";
const MODEL: &str = "qwen-audio-3.1-asr-flash-filetrans";
const API_KEY: &str = "sk-test";
const UPLOAD_DIR: &str = "qa/mock-upload";
const TRACK_PCM_BYTES: usize = 2_688_000; // 28 s * 48 kHz * 2 bytes, s16le mono

/// Meeting-track sentences from `fixtures/expected.json` / `fixtures/review.wav`.
/// Only the mock returns these; the two microphone-track sentences are
/// deliberately absent so the local fallback has to produce them.
const CLOUD_MEETING_SENTENCES: [(&str, i64, i64); 6] = [
    ("先看一下音箱的三款配色。", 0, 2250),
    ("外壳就用这款暖白色。", 5000, 7360),
    ("夜间模式下，指示灯亮度降低一半。", 8000, 11340),
    ("这批样机，许宁负责，周五寄出。", 12000, 14900),
    ("好，外壳就定暖白色。", 18400, 20400),
    ("大家一致同意，夜间亮度降低一半。", 21000, 23920),
];

// ---------------------------------------------------------------------------
// Mock cloud plan
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug)]
enum TrackPlan {
    /// First poll RUNNING, second poll SUCCEEDED with a `transcription_url`.
    CloudSuccess,
    /// SUCCEEDED task whose first subtask failed with `ASR_RESPONSE_HAVE_NO_WORDS`.
    NoWords,
    /// FAILED task carrying a provider error code.
    TaskFailed { code: &'static str },
    /// Task status the client does not know (e.g. `QUEUED`), not in the
    /// documented PENDING/RUNNING/SUCCEEDED/FAILED/CANCELED set.
    UnknownStatus { status: &'static str },
}

#[derive(Clone, Debug)]
struct MockPlan {
    meeting: TrackPlan,
    microphone: TrackPlan,
    submit_failures: Vec<SubmitFailure>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SubmitFailure {
    Ok,
    Reject400,
    Server500,
    Truncate,
    Drop,
    MissingTaskId,
}

impl MockPlan {
    fn success() -> Self {
        Self {
            meeting: TrackPlan::CloudSuccess,
            microphone: TrackPlan::NoWords,
            submit_failures: Vec::new(),
        }
    }

    fn failed() -> Self {
        Self {
            meeting: TrackPlan::TaskFailed {
                code: "ASR_TASK_FAILED",
            },
            microphone: TrackPlan::CloudSuccess,
            submit_failures: Vec::new(),
        }
    }

    fn unknown_status() -> Self {
        Self {
            meeting: TrackPlan::UnknownStatus { status: "QUEUED" },
            microphone: TrackPlan::CloudSuccess,
            submit_failures: Vec::new(),
        }
    }

    fn with_submit_failures(mut self, failures: Vec<SubmitFailure>) -> Self {
        self.submit_failures = failures;
        self
    }

    fn for_track(&self, track: &str) -> TrackPlan {
        if track == "meeting" {
            self.meeting
        } else {
            self.microphone
        }
    }
}

/// `cloud::transcribe_qwen` iterates tracks with `meeting` first and
/// `microphone` second (`ORDER BY CASE track WHEN 'meeting' THEN 0 ELSE 1 END`),
/// so the upload order identifies the track. The mock only ever sees uploads in
/// that order.
fn track_for_upload_index(index: usize) -> &'static str {
    if index % 2 == 0 {
        "meeting"
    } else {
        "microphone"
    }
}

// ---------------------------------------------------------------------------
// Mock HTTP server
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
struct RequestLog {
    method: String,
    target: String,
    headers: BTreeMap<String, String>,
    body_len: usize,
    body_text: String,
}

impl RequestLog {
    fn line(&self) -> String {
        format!("{} {}", self.method, self.target)
    }

    fn header(&self, name: &str) -> &str {
        self.headers
            .get(&name.to_ascii_lowercase())
            .map(String::as_str)
            .unwrap_or("")
    }
}

#[derive(Clone, Debug)]
struct MultipartPart {
    name: String,
    filename: Option<String>,
    content_type: Option<String>,
    body: Vec<u8>,
}

#[derive(Clone, Debug)]
struct UploadRecord {
    track: String,
    path: String,
    parts: Vec<MultipartPart>,
    fields: BTreeMap<String, String>,
}

impl UploadRecord {
    fn field(&self, name: &str) -> &str {
        self.fields.get(name).map(String::as_str).unwrap_or("")
    }

    fn file(&self) -> Option<&MultipartPart> {
        self.parts.iter().find(|p| p.name == "file")
    }
}

#[derive(Clone, Debug)]
struct TaskRecord {
    id: String,
    track: String,
    plan: TrackPlan,
    polls: u32,
}

struct MockState {
    origin: String,
    plan: MockPlan,
    requests: Vec<RequestLog>,
    uploads: Vec<UploadRecord>,
    tasks: BTreeMap<String, TaskRecord>,
    next_task: usize,
    submit_calls: usize,
}

impl MockState {
    fn task_for_track(&self, track: &str) -> Option<&TaskRecord> {
        self.tasks.values().find(|t| t.track == track)
    }
}

struct MockCloud {
    origin: String,
    state: Arc<Mutex<MockState>>,
}

impl MockCloud {
    fn start(plan: MockPlan) -> Self {
        let listener = TcpListener::bind(("127.0.0.1", 0)).expect("bind mock cloud listener");
        let port = listener.local_addr().expect("mock local_addr").port();
        let origin = format!("http://127.0.0.1:{port}");
        let state = Arc::new(Mutex::new(MockState {
            origin: origin.clone(),
            plan,
            requests: Vec::new(),
            uploads: Vec::new(),
            tasks: BTreeMap::new(),
            next_task: 0,
            submit_calls: 0,
        }));
        let thread_state = state.clone();
        std::thread::Builder::new()
            .name(format!("mock-bailian-{port}"))
            .spawn(move || serve(listener, thread_state))
            .expect("spawn mock cloud");
        Self { origin, state }
    }

    fn requests(&self) -> Vec<RequestLog> {
        self.state.lock().unwrap().requests.clone()
    }

    fn uploads(&self) -> Vec<UploadRecord> {
        self.state.lock().unwrap().uploads.clone()
    }

    fn task_id(&self, track: &str) -> String {
        self.state
            .lock()
            .unwrap()
            .task_for_track(track)
            .map(|t| t.id.clone())
            .unwrap_or_else(|| panic!("no mock task was created for track {track}"))
    }
}

fn serve(listener: TcpListener, state: Arc<Mutex<MockState>>) {
    for stream in listener.incoming() {
        let Ok(stream) = stream else { continue };
        let _ = handle_connection(stream, &state);
    }
}

fn handle_connection(mut stream: TcpStream, state: &Arc<Mutex<MockState>>) -> std::io::Result<()> {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(30)));
    let Some((method, target, headers, body)) = read_request(&mut stream) else {
        return Ok(());
    };
    let content_type = headers.get("content-type").cloned().unwrap_or_default();
    let body_text = if content_type.starts_with("application/json") {
        String::from_utf8_lossy(&body).to_string()
    } else if content_type.starts_with("multipart/") {
        format!("<multipart {} bytes>", body.len())
    } else {
        String::new()
    };
    let is_submit = method == "POST"
        && target.split('?').next().unwrap_or("")
            == "/api/v1/services/audio/asr/transcription";
    if is_submit {
        let failure = {
            let mut guard = state.lock().unwrap();
            let index = guard.submit_calls;
            guard.submit_calls += 1;
            guard.plan.submit_failures.get(index).copied()
        };
        if let Some(failure) = failure.filter(|f| *f != SubmitFailure::Ok) {
            {
                let mut guard = state.lock().unwrap();
                guard.requests.push(RequestLog {
                    method,
                    target,
                    headers,
                    body_len: body.len(),
                    body_text,
                });
            }
            match failure {
                SubmitFailure::Ok => {}
                SubmitFailure::Reject400 => {
                    write_response(
                        &mut stream,
                        &MockResponse::error(400, "Bad Request", "mock submit rejected"),
                    );
                }
                SubmitFailure::Server500 => {
                    write_response(
                        &mut stream,
                        &MockResponse::error(500, "Internal Server Error", "mock submit 5xx"),
                    );
                }
                SubmitFailure::MissingTaskId => {
                    write_response(
                        &mut stream,
                        &MockResponse::json(
                            200,
                            "OK",
                            json!({"output": {"task_status": "PENDING"}, "request_id": "mock-missing"}),
                        ),
                    );
                }
                SubmitFailure::Truncate => {
                    let head = "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 500\r\nConnection: close\r\n\r\n{\"output\":{\"task_id\":\"trunc";
                    let _ = stream.write_all(head.as_bytes());
                    let _ = stream.flush();
                    let _ = stream.shutdown(Shutdown::Both);
                }
                SubmitFailure::Drop => {
                    let _ = stream.shutdown(Shutdown::Both);
                }
            }
            return Ok(());
        }
    }
    let response = {
        let mut guard = state.lock().unwrap();
        let response = route(&mut guard, &method, &target, &headers, &body);
        guard.requests.push(RequestLog {
            method,
            target,
            headers,
            body_len: body.len(),
            body_text,
        });
        response
    };
    write_response(&mut stream, &response);
    Ok(())
}

// ---------------------------------------------------------------------------
// Request parsing / routing
// ---------------------------------------------------------------------------

fn read_request(
    stream: &mut TcpStream,
) -> Option<(String, String, BTreeMap<String, String>, Vec<u8>)> {
    let mut raw: Vec<u8> = Vec::new();
    let mut buf = [0u8; 16 * 1024];
    let header_end = loop {
        match stream.read(&mut buf) {
            Ok(0) => return None,
            Ok(n) => {
                raw.extend_from_slice(&buf[..n]);
                if let Some(pos) = find_bytes(&raw, b"\r\n\r\n", 0) {
                    break pos + 4;
                }
                if raw.len() > 128 * 1024 {
                    return None;
                }
            }
            Err(_) => return None,
        }
    };
    let head = String::from_utf8_lossy(&raw[..header_end]).to_string();
    let mut lines = head.split("\r\n");
    let mut request_line = lines.next()?.split_whitespace();
    let method = request_line.next()?.to_string();
    let target = request_line.next()?.to_string();
    let mut headers = BTreeMap::new();
    for line in lines {
        if line.is_empty() {
            continue;
        }
        if let Some((name, value)) = line.split_once(':') {
            headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_string());
        }
    }
    let mut body = raw[header_end..].to_vec();
    let chunked = headers
        .get("transfer-encoding")
        .map(|v| v.to_ascii_lowercase().contains("chunked"))
        .unwrap_or(false);
    if chunked {
        loop {
            if let Some(decoded) = decode_chunked(&body) {
                body = decoded;
                break;
            }
            match stream.read(&mut buf) {
                Ok(0) => return None,
                Ok(n) => body.extend_from_slice(&buf[..n]),
                Err(_) => return None,
            }
        }
    } else if let Some(len) = headers
        .get("content-length")
        .and_then(|v| v.parse::<usize>().ok())
    {
        while body.len() < len {
            match stream.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => body.extend_from_slice(&buf[..n]),
                Err(_) => break,
            }
        }
        body.truncate(len);
    }
    Some((method, target, headers, body))
}

fn decode_chunked(mut input: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    loop {
        let line_end = find_bytes(input, b"\r\n", 0)?;
        let size_line = std::str::from_utf8(&input[..line_end]).ok()?;
        let size = usize::from_str_radix(size_line.split(';').next()?.trim(), 16).ok()?;
        input = &input[line_end + 2..];
        if size == 0 {
            return (input.len() >= 2).then_some(out);
        }
        if input.len() < size + 2 {
            return None;
        }
        out.extend_from_slice(&input[..size]);
        input = &input[size + 2..];
    }
}

fn find_bytes(haystack: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() || from > haystack.len() - needle.len() {
        return None;
    }
    (from..=haystack.len() - needle.len()).find(|&i| &haystack[i..i + needle.len()] == needle)
}

struct MockResponse {
    status: u16,
    reason: &'static str,
    content_type: &'static str,
    body: Vec<u8>,
}

impl MockResponse {
    fn json(status: u16, reason: &'static str, value: Value) -> Self {
        Self {
            status,
            reason,
            content_type: "application/json",
            body: serde_json::to_vec(&value).unwrap_or_default(),
        }
    }

    fn empty(status: u16, reason: &'static str) -> Self {
        Self {
            status,
            reason,
            content_type: "text/plain",
            body: Vec::new(),
        }
    }

    fn error(status: u16, reason: &'static str, message: &str) -> Self {
        Self::json(status, reason, json!({"code": "mock_bad_request", "message": message}))
    }
}

fn write_response(stream: &mut TcpStream, response: &MockResponse) {
    let head = format!(
        "HTTP/1.1 {} {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        response.status,
        response.reason,
        response.content_type,
        response.body.len()
    );
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(&response.body);
    let _ = stream.flush();
    let _ = stream.shutdown(Shutdown::Write);
}

fn has_bearer(headers: &BTreeMap<String, String>, key: &str) -> bool {
    headers
        .get("authorization")
        .map(|value| value == &format!("Bearer {key}"))
        .unwrap_or(false)
}

fn route(
    state: &mut MockState,
    method: &str,
    target: &str,
    headers: &BTreeMap<String, String>,
    body: &[u8],
) -> MockResponse {
    let path = target.split('?').next().unwrap_or("");
    let query = target.split_once('?').map(|(_, q)| q).unwrap_or("");
    match (method, path) {
        ("GET", "/api/v1/uploads") => handle_policy(state, query, headers),
        ("POST", "/api/v1/services/audio/asr/transcription") => handle_submit(state, headers, body),
        ("GET", p) if p.starts_with("/api/v1/tasks/") => handle_task(state, p, headers),
        ("GET", p) if p.starts_with("/result/") => handle_result(p),
        // Any other POST is the OSS-style multipart upload target.
        ("POST", _) => handle_upload(state, target, headers, body),
        _ => MockResponse::error(
            404,
            "Not Found",
            &format!("unexpected request {method} {target}"),
        ),
    }
}

fn handle_policy(
    state: &MockState,
    query: &str,
    headers: &BTreeMap<String, String>,
) -> MockResponse {
    if !has_bearer(headers, API_KEY) {
        return MockResponse::error(401, "Unauthorized", "getPolicy requires the bearer key");
    }
    let params: BTreeMap<&str, &str> = query
        .split('&')
        .filter_map(|pair| pair.split_once('='))
        .collect();
    if params.get("action") != Some(&"getPolicy") {
        return MockResponse::error(400, "Bad Request", "getPolicy action is required");
    }
    if params.get("model") != Some(&MODEL) {
        return MockResponse::error(
            400,
            "Bad Request",
            &format!(
                "unexpected policy model {:?}, expected {MODEL}",
                params.get("model")
            ),
        );
    }
    MockResponse::json(
        200,
        "OK",
        json!({
            "data": {
                "upload_host": state.origin,
                "upload_dir": UPLOAD_DIR,
                "oss_access_key_id": "mock-access-key-id",
                "signature": "mock-signature",
                "policy": "mock-policy",
                "x_oss_object_acl": "private",
                "x_oss_forbid_overwrite": true
            }
        }),
    )
}

fn parse_multipart(boundary: &str, body: &[u8]) -> Result<Vec<MultipartPart>, String> {
    let marker = format!("--{boundary}");
    let marker = marker.as_bytes();
    let mut parts = Vec::new();
    let mut idx = find_bytes(body, marker, 0).ok_or_else(|| "no boundary in body".to_string())?;
    loop {
        let after = idx + marker.len();
        if body.get(after..after + 2) == Some(&b"--"[..]) {
            break;
        }
        if body.get(after..after + 2) != Some(&b"\r\n"[..]) {
            return Err("malformed multipart boundary".into());
        }
        let start = after + 2;
        let next = find_bytes(body, marker, start).ok_or_else(|| "unterminated multipart".to_string())?;
        let mut end = next;
        if end >= start + 2 && &body[end - 2..end] == b"\r\n" {
            end -= 2;
        }
        let part = &body[start..end];
        if let Some(split) = find_bytes(part, b"\r\n\r\n", 0) {
            let head = String::from_utf8_lossy(&part[..split]).to_string();
            let content = part[split + 4..].to_vec();
            let mut name = String::new();
            let mut filename = None;
            let mut content_type = None;
            for line in head.split("\r\n") {
                let Some((key, value)) = line.split_once(':') else {
                    continue;
                };
                match key.trim().to_ascii_lowercase().as_str() {
                    "content-disposition" => {
                        for seg in value.split(';') {
                            let seg = seg.trim();
                            if let Some(rest) = seg.strip_prefix("name=") {
                                name = rest.trim_matches('"').to_string();
                            } else if let Some(rest) = seg.strip_prefix("filename=") {
                                filename = Some(rest.trim_matches('"').to_string());
                            }
                        }
                    }
                    "content-type" => content_type = Some(value.trim().to_string()),
                    _ => {}
                }
            }
            parts.push(MultipartPart {
                name,
                filename,
                content_type,
                body: content,
            });
        }
        idx = next;
    }
    Ok(parts)
}

fn handle_upload(
    state: &mut MockState,
    target: &str,
    headers: &BTreeMap<String, String>,
    body: &[u8],
) -> MockResponse {
    let content_type = headers.get("content-type").cloned().unwrap_or_default();
    let Some(boundary) = content_type
        .split(';')
        .find_map(|seg| seg.trim().strip_prefix("boundary="))
    else {
        return MockResponse::error(400, "Bad Request", "upload requires multipart/form-data");
    };
    let parts = match parse_multipart(boundary.trim_matches('"'), body) {
        Ok(parts) => parts,
        Err(e) => return MockResponse::error(400, "Bad Request", &e),
    };
    let fields: BTreeMap<String, String> = parts
        .iter()
        .filter(|p| p.name != "file")
        .map(|p| (p.name.clone(), String::from_utf8_lossy(&p.body).to_string()))
        .collect();
    for required in [
        "OSSAccessKeyId",
        "Signature",
        "policy",
        "key",
        "x-oss-object-acl",
        "x-oss-forbid-overwrite",
        "success_action_status",
    ] {
        if !fields.contains_key(required) {
            return MockResponse::error(
                400,
                "Bad Request",
                &format!("multipart upload is missing field {required}"),
            );
        }
    }
    if fields.get("x-oss-object-acl").map(String::as_str) != Some("private") {
        return MockResponse::error(400, "Bad Request", "x-oss-object-acl must be private");
    }
    let Some(key) = fields.get("key").filter(|v| !v.is_empty()) else {
        return MockResponse::error(400, "Bad Request", "multipart upload has an empty object key");
    };
    let Some(file) = parts.iter().find(|p| p.name == "file") else {
        return MockResponse::error(400, "Bad Request", "multipart upload is missing the file part");
    };
    let file_name = file.filename.clone().unwrap_or_default();
    if !file_name.starts_with("recording-") || !file_name.ends_with(".wav") {
        return MockResponse::error(
            400,
            "Bad Request",
            &format!("unexpected file name {file_name:?}"),
        );
    }
    if file.body.len() != 44 + TRACK_PCM_BYTES
        || &file.body[..4] != b"RIFF"
        || &file.body[8..12] != b"WAVE"
    {
        return MockResponse::error(
            400,
            "Bad Request",
            &format!(
                "uploaded file is not the expected 48 kHz mono WAV ({} bytes)",
                file.body.len()
            ),
        );
    }
    let index = state.uploads.len();
    let track = track_for_upload_index(index);
    let _ = key;
    state.uploads.push(UploadRecord {
        track: track.to_string(),
        path: target.to_string(),
        parts,
        fields,
    });
    MockResponse::empty(200, "OK")
}

fn handle_submit(
    state: &mut MockState,
    headers: &BTreeMap<String, String>,
    body: &[u8],
) -> MockResponse {
    if !has_bearer(headers, API_KEY) {
        return MockResponse::error(401, "Unauthorized", "submit requires the bearer key");
    }
    if headers.get("x-dashscope-async").map(String::as_str) != Some("enable") {
        return MockResponse::error(400, "Bad Request", "X-DashScope-Async: enable is required");
    }
    if headers
        .get("x-dashscope-ossresourceresolve")
        .map(String::as_str)
        != Some("enable")
    {
        return MockResponse::error(
            400,
            "Bad Request",
            "X-DashScope-OssResourceResolve: enable is required",
        );
    }
    if !headers
        .get("content-type")
        .map(|v| v.to_ascii_lowercase().starts_with("application/json"))
        .unwrap_or(false)
    {
        return MockResponse::error(400, "Bad Request", "submit requires a JSON body");
    }
    let value: Value = match serde_json::from_slice(body) {
        Ok(value) => value,
        Err(e) => return MockResponse::error(400, "Bad Request", &format!("invalid JSON body: {e}")),
    };
    if value.get("model").and_then(|v| v.as_str()) != Some(MODEL) {
        return MockResponse::error(
            400,
            "Bad Request",
            &format!("unexpected submit model {:?}", value.get("model")),
        );
    }
    let urls = value
        .pointer("/input/file_urls")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    if urls.len() != 1 {
        return MockResponse::error(400, "Bad Request", "submit requires exactly one file_url");
    }
    let file_url = urls[0].as_str().unwrap_or("");
    let Some(object) = file_url.strip_prefix("oss://") else {
        return MockResponse::error(
            400,
            "Bad Request",
            &format!("file_url must be an oss:// object, got {file_url:?}"),
        );
    };
    let Some(upload) = state.uploads.iter().find(|u| u.field("key") == object) else {
        return MockResponse::error(
            400,
            "Bad Request",
            &format!("file_url {file_url:?} does not refer to an uploaded object"),
        );
    };
    let track = upload.track.clone();
    let plan = state.plan.for_track(&track);
    state.next_task += 1;
    let task_id = format!("task-{track}-{}", state.next_task);
    state.tasks.insert(
        task_id.clone(),
        TaskRecord {
            id: task_id.clone(),
            track: track.clone(),
            plan,
            polls: 0,
        },
    );
    MockResponse::json(
        200,
        "OK",
        json!({
            "output": {
                "task_id": task_id,
                "task_status": "PENDING"
            },
            "request_id": format!("mock-{task_id}")
        }),
    )
}

fn handle_task(
    state: &mut MockState,
    path: &str,
    headers: &BTreeMap<String, String>,
) -> MockResponse {
    if !has_bearer(headers, API_KEY) {
        return MockResponse::error(401, "Unauthorized", "task polling requires the bearer key");
    }
    let Some(id) = path.strip_prefix("/api/v1/tasks/") else {
        return MockResponse::error(404, "Not Found", "malformed task path");
    };
    let origin = state.origin.clone();
    let Some(task) = state.tasks.get_mut(id) else {
        return MockResponse::error(404, "Not Found", &format!("unknown task id {id:?}"));
    };
    task.polls += 1;
    let poll = task.polls;
    let task_id = task.id.clone();
    let track = task.track.clone();
    match task.plan {
        TrackPlan::CloudSuccess => {
            if poll == 1 {
                MockResponse::json(
                    200,
                    "OK",
                    json!({
                        "output": {"task_id": task_id, "task_status": "RUNNING"},
                        "request_id": format!("mock-poll-{poll}")
                    }),
                )
            } else {
                let url = format!("{origin}/result/{track}.json");
                MockResponse::json(
                    200,
                    "OK",
                    json!({
                        "output": {
                            "task_id": task_id,
                            "task_status": "SUCCEEDED",
                            "results": [{
                                "subtask_status": "SUCCEEDED",
                                "transcription_url": url
                            }]
                        },
                        "usage": {"input_tokens": 321, "output_tokens": 654}
                    }),
                )
            }
        }
        TrackPlan::NoWords => MockResponse::json(
            200,
            "OK",
            json!({
                "output": {
                    "task_id": task_id,
                    "task_status": "SUCCEEDED",
                    "results": [{
                        "subtask_status": "FAILED",
                        "code": "ASR_RESPONSE_HAVE_NO_WORDS"
                    }]
                },
                "usage": {"input_tokens": 7, "output_tokens": 0}
            }),
        ),
        TrackPlan::TaskFailed { code } => MockResponse::json(
            200,
            "OK",
            json!({
                "output": {
                    "task_id": task_id,
                    "task_status": "FAILED",
                    "code": code,
                    "results": [{
                        "subtask_status": "FAILED",
                        "code": code
                    }]
                },
                "usage": {"input_tokens": 7, "output_tokens": 0}
            }),
        ),
        TrackPlan::UnknownStatus { status } => MockResponse::json(
            200,
            "OK",
            json!({
                "output": {"task_id": task_id, "task_status": status}
            }),
        ),
    }
}

fn handle_result(path: &str) -> MockResponse {
    if path != "/result/meeting.json" {
        return MockResponse::error(
            404,
            "Not Found",
            &format!("unexpected result path {path:?}"),
        );
    }
    let sentences: Vec<Value> = CLOUD_MEETING_SENTENCES
        .iter()
        .map(|(text, begin, end)| {
            json!({"begin_time": begin, "end_time": end, "text": text})
        })
        .collect();
    MockResponse::json(
        200,
        "OK",
        json!({
            "transcripts": [{"sentences": sentences}],
            "file_url": format!("oss://{UPLOAD_DIR}/recording-input.wav"),
            "usage": {"input_tokens": 1, "output_tokens": 1},
            "mock_extra": {"preserved": true}
        }),
    )
}

// ---------------------------------------------------------------------------
// Test harness helpers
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

fn call(engine: &Arc<Engine>, command: &str, payload: Value, request: &str) -> Value {
    dispatch(
        engine,
        &json!({
            "apiVersion": 1,
            "command": command,
            "requestId": request,
            "payload": payload,
        }),
    )
}

fn data(v: &Value) -> &Value {
    if v.get("ok").and_then(|x| x.as_bool()) != Some(true) {
        panic!("dispatch failed: {v}");
    }
    v.get("data").unwrap()
}

static ENV_LOCK: Mutex<()> = Mutex::new(());

/// Serializes the ignored tests in this file (they share the process-wide QA
/// origin env var) and restores the environment when the test ends, including
/// on panic, so other tests are not affected.
struct EnvGuard {
    key: &'static str,
    previous: Option<String>,
    _lock: MutexGuard<'static, ()>,
}

impl EnvGuard {
    fn set(key: &'static str, value: &str) -> Self {
        let lock = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let previous = std::env::var(key).ok();
        std::env::set_var(key, value);
        Self {
            key,
            previous,
            _lock: lock,
        }
    }
}

impl Drop for EnvGuard {
    fn drop(&mut self) {
        match &self.previous {
            Some(value) => std::env::set_var(self.key, value),
            None => std::env::remove_var(self.key),
        }
    }
}

fn read_json(path: &Path) -> Value {
    let text = std::fs::read_to_string(path)
        .unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
    serde_json::from_str(&text)
        .unwrap_or_else(|e| panic!("parse {}: {e}\n{text}", path.display()))
}

fn list_dir(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .map(|rd| {
            rd.filter_map(|e| e.ok())
                .map(|e| e.file_name().to_string_lossy().to_string())
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names
}

fn import_mac_example(engine: &Arc<Engine>) -> String {
    let grant = engine.register_grant(&fixtures().join("Mac-Example"), "migration");
    let preview = data(&call(
        engine,
        "migration.run",
        json!({"folderGrant": grant, "preview": true}),
        "qa-mig-preview",
    ))
    .clone();
    assert!(
        preview["conflicts"]
            .as_array()
            .map(|a| a.is_empty())
            .unwrap_or(false),
        "unexpected conflicts: {preview}"
    );
    let confirmed = data(&call(
        engine,
        "migration.run",
        json!({"folderGrant": grant, "preview": false, "token": preview["token"]}),
        "qa-mig-confirm",
    ))
    .clone();
    assert!(
        confirmed["created"]
            .as_array()
            .map(|a| !a.is_empty())
            .unwrap_or(false),
        "nothing imported: {confirmed}"
    );
    let list = data(&call(
        engine,
        "meeting.list",
        json!({"offset": 0, "limit": 25}),
        "qa-list",
    ))
    .clone();
    let meetings = list["items"].as_array().expect("meeting list items");
    assert_eq!(meetings.len(), 1, "meeting list: {list}");
    let meeting_id = meetings[0]["id"].as_str().expect("meeting id").to_string();
    let tracks: Vec<(String, i64)> = engine
        .store
        .read(|conn| {
            let mut stmt = conn
                .prepare(
                    "SELECT track,frames FROM tracks WHERE meeting_id=?1
                     ORDER BY CASE track WHEN 'meeting' THEN 0 ELSE 1 END",
                )
                .map_err(|e| Fault::new("DB", e.to_string()))?;
            let rows = stmt
                .query_map([meeting_id.as_str()], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
                })
                .map_err(|e| Fault::new("DB", e.to_string()))?
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| Fault::new("DB", e.to_string()))?;
            Ok(rows)
        })
        .expect("tracks");
    assert_eq!(
        tracks.iter().map(|(t, _)| t.as_str()).collect::<Vec<_>>(),
        vec!["meeting", "microphone"],
        "fixture must import as a two-track meeting: {tracks:?}"
    );
    assert!(
        tracks.iter().all(|(_, frames)| *frames > 0),
        "both tracks need audio: {tracks:?}"
    );
    meeting_id
}

fn save_qwen_provider(engine: &Arc<Engine>, origin: &str) -> Value {
    data(&call(
        engine,
        "provider.save",
        json!({
            "config": {
                "preset": "qwen",
                "baseUrl": origin,
                "model": MODEL,
                "sendsImages": false
            },
            "keyAction": "replace",
            "secret": API_KEY,
            "purpose": "transcription"
        }),
        "qa-provider-save",
    ))
    .clone()
}

fn auto_consent_id(engine: &Arc<Engine>) -> String {
    engine
        .store
        .read(|conn| {
            conn.query_row(
                "SELECT id FROM consents
                 WHERE purpose='transcription' AND target='qwen' AND revoked_at IS NULL
                 ORDER BY at DESC, id DESC LIMIT 1",
                [],
                |r| r.get::<_, String>(0),
            )
            .map_err(|e| Fault::new("DB", e.to_string()))
        })
        .expect("provider.save must have inserted the transcription/qwen consent")
}

fn enqueue_qwen(
    engine: &Arc<Engine>,
    meeting_id: &str,
    consent_id: &str,
    refresh: bool,
    request: &str,
) -> String {
    let job = data(&call(
        engine,
        "jobs.enqueue",
        json!({
            "meetingId": meeting_id,
            "model": "qwen",
            "mode": "transcript",
            "refresh": refresh,
            "consentId": consent_id
        }),
        request,
    ))
    .clone();
    job["id"]
        .as_str()
        .unwrap_or_else(|| panic!("jobs.enqueue returned no id: {job}"))
        .to_string()
}

fn job_by_id(engine: &Arc<Engine>, meeting_id: &str, job_id: &str) -> Value {
    let jobs = data(&call(
        engine,
        "jobs.get",
        json!({"meetingId": meeting_id}),
        &format!("qa-jobs-{}", uuid::Uuid::new_v4()),
    ))
    .clone();
    jobs.as_array()
        .unwrap_or_else(|| panic!("jobs.get did not return an array: {jobs}"))
        .iter()
        .find(|j| j["id"].as_str() == Some(job_id))
        .cloned()
        .unwrap_or_else(|| panic!("job {job_id} missing: {jobs}"))
}

/// Returns the active Qwen doc summary and its ordered segments via the public
/// dispatch API (the same path the desktop uses).
fn qwen_doc_and_segments(engine: &Arc<Engine>, meeting_id: &str) -> (Value, Vec<Value>) {
    let detail = data(&call(
        engine,
        "meeting.open",
        json!({"meetingId": meeting_id, "model": "qwen"}),
        "qa-open",
    ))
    .clone();
    let doc = detail["activeDoc"].clone();
    assert!(!doc.is_null(), "no active qwen doc: {detail}");
    let version_id = doc["id"].as_str().expect("doc id").to_string();
    let page = data(&call(
        engine,
        "text.range",
        json!({"versionId": version_id, "offset": 0, "limit": 100}),
        "qa-range",
    ))
    .clone();
    let items = page["items"]
        .as_array()
        .cloned()
        .unwrap_or_else(|| panic!("text.range returned no items: {page}"));
    (detail, items)
}

fn normalize_text(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_whitespace() && !"，。、,.!?！？".contains(*c))
        .collect()
}

fn assert_debug_build() {
    assert!(
        cfg!(debug_assertions),
        "SHENGJI_QA_CLOUD_ORIGIN loopback cloud hook is compiled out of release builds; \
         run this acceptance test with the debug test profile"
    );
}

// ---------------------------------------------------------------------------
// Main acceptance: two tracks, empty-track fallback, cache reuse
// ---------------------------------------------------------------------------

#[test]
#[ignore = "starts a local mock Bailian server and runs the real Qwen cloud pipeline + SenseVoice fallback"]
fn qwen_cloud_mock_two_tracks_fallback_and_cache() {
    assert_debug_build();
    let (engine, lab) = make_engine("cloud-qwen-mock");
    let meeting_id = import_mac_example(&engine);

    let mock = MockCloud::start(MockPlan::success());
    let _env = EnvGuard::set(QA_ENV, &mock.origin);
    eprintln!("[cloud-mock] origin={} plan=success", mock.origin);

    // 1. Save the Qwen provider through the public command. The mock origin is
    //    accepted only because SHENGJI_QA_CLOUD_ORIGIN is set (debug builds).
    let saved = save_qwen_provider(&engine, &mock.origin);
    assert_eq!(saved["transcription"]["preset"], "qwen", "saved: {saved}");
    assert_eq!(
        saved["transcription"]["baseUrl"],
        mock.origin.as_str(),
        "saved: {saved}"
    );
    assert_eq!(saved["transcription"]["hasKey"], true, "saved: {saved}");

    // provider.save inserts the transcription/qwen consent itself; the desktop
    // reuses the stored consent instead of inventing a new permission.
    assert!(
        engine
            .has_valid_consent("transcription", "qwen")
            .expect("consent query"),
        "provider.save must make the Qwen transcription consent effective"
    );
    let consent_id = auto_consent_id(&engine);
    eprintln!("[cloud-mock] auto consent id={consent_id}");

    // 2. First run: no cached qwen doc, so the worker uploads both tracks.
    let job1 = enqueue_qwen(&engine, &meeting_id, &consent_id, false, "qa-enqueue-1");
    worker::run_job(&engine, &job1).expect("worker run");
    let j1 = job_by_id(&engine, &meeting_id, &job1);
    eprintln!("[cloud-mock] job1={}", serde_json::to_string(&j1).unwrap());
    assert_eq!(j1["stage"], "complete", "job1: {j1}");

    // 3. Per-track receipts and raw results are on disk; the lock is gone.
    let cloud_dir = engine.store.meeting_dir(&meeting_id).join("Qwen原始转写");
    assert!(cloud_dir.is_dir(), "missing {}", cloud_dir.display());
    let files = list_dir(&cloud_dir);
    eprintln!("[cloud-mock] Qwen原始转写 files: {files:?}");
    assert!(
        !cloud_dir.join(".lock").exists(),
        "lock must be cleaned up:{files:?}"
    );
    for name in [
        "meeting-task.json",
        "microphone-task.json",
        "meeting.json",
        "microphone.json",
    ] {
        assert!(
            cloud_dir.join(name).exists(),
            "missing {name} in {files:?}"
        );
    }

    let meeting_receipt = read_json(&cloud_dir.join("meeting-task.json"));
    let mic_receipt = read_json(&cloud_dir.join("microphone-task.json"));
    assert_eq!(
        meeting_receipt["origin"],
        mock.origin.as_str(),
        "receipt: {meeting_receipt}"
    );
    assert_eq!(
        mic_receipt["origin"],
        mock.origin.as_str(),
        "receipt: {mic_receipt}"
    );
    assert!(
        meeting_receipt.get("task_id").is_none() && mic_receipt.get("task_id").is_none(),
        "receipts use the Mac key name taskID, not task_id"
    );
    let meeting_task_id = meeting_receipt["taskID"].as_str().expect("meeting taskID").to_string();
    let mic_task_id = mic_receipt["taskID"].as_str().expect("microphone taskID").to_string();
    assert_ne!(meeting_task_id, mic_task_id, "task ids must differ per track");
    assert!(
        meeting_task_id.contains("meeting") && mic_task_id.contains("microphone"),
        "task ids should be distinguishable: meeting={meeting_task_id} microphone={mic_task_id}"
    );
    eprintln!(
        "[cloud-mock] task ids: meeting={meeting_task_id} microphone={mic_task_id}"
    );

    let meeting_raw = read_json(&cloud_dir.join("meeting.json"));
    let sentences = meeting_raw["transcripts"][0]["sentences"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    assert_eq!(
        sentences.len(),
        CLOUD_MEETING_SENTENCES.len(),
        "meeting raw result: {meeting_raw}"
    );
    assert!(
        meeting_raw.get("file_url").is_none(),
        "file_url must be stripped: {meeting_raw}"
    );
    assert_eq!(
        meeting_raw["usage"],
        json!({"input_tokens": 321, "output_tokens": 654}),
        "poll usage must override the result-file usage: {meeting_raw}"
    );
    assert_eq!(
        meeting_raw["mock_extra"],
        json!({"preserved": true}),
        "unknown raw fields must be preserved: {meeting_raw}"
    );
    let mic_raw = read_json(&cloud_dir.join("microphone.json"));
    assert_eq!(
        mic_raw["transcripts"],
        json!([]),
        "empty-track cache must be an empty transcript list: {mic_raw}"
    );
    assert_eq!(mic_raw["code"], "ASR_RESPONSE_HAVE_NO_WORDS");
    assert_eq!(
        mic_raw["usage"],
        json!({"input_tokens": 7, "output_tokens": 0}),
        "empty-track cache keeps usage: {mic_raw}"
    );

    // 4. Wire-level assertions: order, auth, DashScope headers, multipart fields.
    let requests = mock.requests();
    let lines: Vec<String> = requests.iter().map(RequestLog::line).collect();
    eprintln!("[cloud-mock] requests ({}):\n{}", lines.len(), lines.join("\n"));
    let expected_lines = vec![
        format!("GET /api/v1/uploads?action=getPolicy&model={MODEL}"),
        "POST /".to_string(),
        "POST /api/v1/services/audio/asr/transcription".to_string(),
        format!("GET /api/v1/tasks/{meeting_task_id}"),
        format!("GET /api/v1/tasks/{meeting_task_id}"),
        "GET /result/meeting.json".to_string(),
        format!("GET /api/v1/uploads?action=getPolicy&model={MODEL}"),
        "POST /".to_string(),
        "POST /api/v1/services/audio/asr/transcription".to_string(),
        format!("GET /api/v1/tasks/{mic_task_id}"),
    ];
    assert_eq!(lines, expected_lines, "request order/wire sequence changed");

    let bearer = format!("Bearer {API_KEY}");
    let policy_reqs: Vec<&RequestLog> = requests
        .iter()
        .filter(|r| r.method == "GET" && r.target.starts_with("/api/v1/uploads"))
        .collect();
    assert_eq!(policy_reqs.len(), 2);
    for r in &policy_reqs {
        assert_eq!(r.header("authorization"), bearer.as_str());
    }

    let upload_reqs: Vec<&RequestLog> = requests
        .iter()
        .filter(|r| r.method == "POST" && r.target == "/")
        .collect();
    assert_eq!(upload_reqs.len(), 2);
    for r in &upload_reqs {
        assert!(
            r.header("content-type")
                .starts_with("multipart/form-data; boundary="),
            "upload content type: {:?}",
            r.header("content-type")
        );
        assert_eq!(
            r.header("authorization"),
            "",
            "OSS multipart upload must not carry the Bailian bearer token"
        );
    }

    let submit_reqs: Vec<&RequestLog> = requests
        .iter()
        .filter(|r| r.target == "/api/v1/services/audio/asr/transcription")
        .collect();
    assert_eq!(submit_reqs.len(), 2);
    let uploads = mock.uploads();
    assert_eq!(uploads.len(), 2);
    assert_eq!(uploads[0].track, "meeting");
    assert_eq!(uploads[1].track, "microphone");
    let submit_bodies: Vec<Value> = submit_reqs
        .iter()
        .map(|r| serde_json::from_str(&r.body_text).expect("submit body JSON"))
        .collect();
    for (i, r) in submit_reqs.iter().enumerate() {
        assert_eq!(r.header("authorization"), bearer.as_str());
        assert_eq!(r.header("x-dashscope-async"), "enable");
        assert_eq!(r.header("x-dashscope-ossresourceresolve"), "enable");
        assert!(
            r.header("content-type").contains("application/json"),
            "submit content type: {:?}",
            r.header("content-type")
        );
        assert!(r.body_len > 0, "submit body must not be empty");
        let body = &submit_bodies[i];
        assert_eq!(body["model"], MODEL);
        assert_eq!(body["parameters"], json!({}));
        let urls = body["input"]["file_urls"].as_array().expect("file_urls");
        assert_eq!(urls.len(), 1);
        assert_eq!(
            urls[0],
            format!("oss://{}", uploads[i].field("key")),
            "submit must reference the uploaded object"
        );
    }

    let task_reqs: Vec<&RequestLog> = requests
        .iter()
        .filter(|r| r.target.starts_with("/api/v1/tasks/"))
        .collect();
    assert_eq!(
        task_reqs.len(),
        3,
        "meeting is polled twice (RUNNING -> SUCCEEDED), microphone once"
    );
    for r in &task_reqs {
        assert_eq!(r.header("authorization"), bearer.as_str());
    }
    let result_reqs: Vec<&RequestLog> = requests
        .iter()
        .filter(|r| r.target.starts_with("/result/"))
        .collect();
    assert_eq!(
        result_reqs.len(),
        1,
        "only the meeting track has a result URL; the microphone track is empty"
    );
    assert_eq!(result_reqs[0].target, "/result/meeting.json");
    assert_eq!(
        result_reqs[0].header("authorization"),
        "",
        "result download must not carry the Bailian bearer token"
    );

    // Multipart contents/order and the synthesized WAV upload.
    let key_re = regex::Regex::new(
        r"^qa/mock-upload/recording-[0-9A-F]{8}-[0-9A-F]{4}-[0-9A-F]{4}-[0-9A-F]{4}-[0-9A-F]{12}\.wav$",
    )
    .unwrap();
    let expected_part_order = [
        "OSSAccessKeyId",
        "Signature",
        "policy",
        "key",
        "x-oss-object-acl",
        "x-oss-forbid-overwrite",
        "success_action_status",
        "file",
    ];
    for (i, upload) in uploads.iter().enumerate() {
        let names: Vec<&str> = upload.parts.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(
            names, expected_part_order,
            "multipart field order for upload {i}"
        );
        assert_eq!(upload.path, "/");
        assert_eq!(upload.field("OSSAccessKeyId"), "mock-access-key-id");
        assert_eq!(upload.field("Signature"), "mock-signature");
        assert_eq!(upload.field("policy"), "mock-policy");
        assert_eq!(upload.field("x-oss-object-acl"), "private");
        assert_eq!(upload.field("x-oss-forbid-overwrite"), "true");
        assert_eq!(upload.field("success_action_status"), "200");
        let key = upload.field("key");
        assert!(key_re.is_match(key), "object key shape: {key:?}");
        let file = upload.file().expect("file part");
        let expected_name = key.rsplit('/').next().unwrap_or("");
        assert_eq!(file.filename.as_deref(), Some(expected_name));
        assert_eq!(file.content_type.as_deref(), Some("audio/wav"));
        assert_eq!(file.body.len(), 44 + TRACK_PCM_BYTES);
        assert_eq!(&file.body[..4], b"RIFF");
        assert_eq!(&file.body[8..12], b"WAVE");
        assert_eq!(
            u32::from_le_bytes(file.body[24..28].try_into().unwrap()),
            48_000,
            "WAV sample rate"
        );
        assert_eq!(
            u32::from_le_bytes(file.body[40..44].try_into().unwrap()) as usize,
            TRACK_PCM_BYTES,
            "WAV data chunk size"
        );
    }

    // 5. New qwen doc: six cloud sentences + two local fallback sentences,
    //    sorted, unique, and without duplicate timestamps.
    let (detail, segs) = qwen_doc_and_segments(&engine, &meeting_id);
    assert_eq!(detail["activeDoc"]["model"], "qwen");
    eprintln!(
        "[cloud-mock] qwen doc segments:\n{}",
        serde_json::to_string_pretty(&segs).unwrap()
    );
    assert_eq!(
        segs.len(),
        8,
        "expected 6 cloud + 2 local fallback segments, got {}: {}",
        segs.len(),
        serde_json::to_string_pretty(&segs).unwrap()
    );
    for pair in segs.windows(2) {
        let a_start = pair[0]["startMs"].as_i64().unwrap_or(-1);
        let b_start = pair[1]["startMs"].as_i64().unwrap_or(-1);
        assert!(
            a_start <= b_start,
            "segments are not ordered by start time: {} then {}",
            pair[0],
            pair[1]
        );
        assert!(
            pair[0]["ordinal"].as_i64().unwrap() < pair[1]["ordinal"].as_i64().unwrap(),
            "ordinals must increase"
        );
    }
    let mut raws: Vec<&str> = segs
        .iter()
        .map(|s| s["raw"].as_str().unwrap_or(""))
        .collect();
    assert!(
        raws.iter().all(|text| !text.trim().is_empty()),
        "empty transcript text: {raws:?}"
    );
    raws.sort();
    let unique_before = raws.len();
    raws.dedup();
    assert_eq!(unique_before, raws.len(), "duplicate transcript segments: {raws:?}");

    for (text, begin, end) in CLOUD_MEETING_SENTENCES {
        let seg = segs
            .iter()
            .find(|s| s["track"] == "meeting" && s["raw"].as_str() == Some(text))
            .unwrap_or_else(|| {
                panic!(
                    "missing cloud sentence {text:?} on the meeting track: {}",
                    serde_json::to_string_pretty(&segs).unwrap()
                )
            });
        assert_eq!(seg["startMs"], begin, "start time for {text:?}");
        assert_eq!(seg["endMs"], end, "end time for {text:?}");
        assert_eq!(seg["hiddenEcho"], false, "visible cloud segment: {seg}");
        assert!(seg["speakerId"].is_string(), "speaker missing: {seg}");
    }
    let meeting_segs = segs.iter().filter(|s| s["track"] == "meeting").count();
    assert_eq!(meeting_segs, 6, "six cloud meeting segments");
    let mic_segs: Vec<&Value> = segs.iter().filter(|s| s["track"] == "microphone").collect();
    assert_eq!(
        mic_segs.len(),
        2,
        "SenseVoice fallback must contribute exactly two microphone segments: {}",
        serde_json::to_string_pretty(&segs).unwrap()
    );

    // Fallback proof: the mock never returned microphone content (the raw
    // cache is empty and no */result/microphone.json* URL was fetched), and
    // running the bundled SenseVoice engine locally on microphone.pcm yields
    // the same text.
    assert_eq!(mic_raw["transcripts"], json!([]));
    assert!(
        !requests
            .iter()
            .any(|r| r.target.contains("microphone") && r.target.starts_with("/result/")),
        "mock must not have served a microphone cloud result"
    );
    let fallback_texts: Vec<String> = mic_segs
        .iter()
        .map(|s| s["raw"].as_str().unwrap_or("").to_string())
        .collect();
    let fallback_joined = normalize_text(&fallback_texts.concat());
    eprintln!("[cloud-mock] fallback microphone text: {fallback_texts:?}");
    assert!(
        fallback_joined.contains("柔和") || fallback_joined.contains("中间这款"),
        "fallback did not transcribe the first microphone utterance: {fallback_texts:?}"
    );
    assert!(
        fallback_joined.contains("地址"),
        "fallback did not transcribe the second microphone utterance: {fallback_texts:?}"
    );
    let cloud_texts: Vec<&str> = CLOUD_MEETING_SENTENCES.iter().map(|(t, _, _)| *t).collect();
    for seg in &mic_segs {
        let raw = seg["raw"].as_str().unwrap_or("");
        assert!(
            !cloud_texts.contains(&raw),
            "fallback segment duplicates a cloud sentence: {raw:?}"
        );
        assert_eq!(seg["hiddenEcho"], false, "visible fallback segment: {seg}");
    }
    let local_check_dir = lab.join("sensevoice-check");
    let mic_pcm = engine.store.pcm_path(&meeting_id, Track::Microphone);
    let local_segs = shengji_engine::asr::transcribe_track(
        Track::Microphone,
        &mic_pcm,
        Model::SenseVoice,
        &engine.resources,
        &engine.models_root(),
        &local_check_dir,
        4,
    )
    .expect("local SenseVoice check on microphone.pcm");
    let local_texts: Vec<String> = local_segs.iter().map(|s| s.text.clone()).collect();
    eprintln!("[cloud-mock] independent local SenseVoice text: {local_texts:?}");
    assert_eq!(
        normalize_text(&local_texts.concat()),
        fallback_joined,
        "the microphone segments must be the local SenseVoice fallback output"
    );
    let speakers = detail["activeDoc"]["speakers"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    assert!(
        speakers.len() >= 2,
        "expected diarized speakers after merging cloud + fallback: {speakers:?}"
    );

    // 6. Cache reuse: an existing qwen draft must not upload or poll again.
    //    (a) refresh:false skips cloud + re-proof entirely.
    let requests_before = mock.requests().len();
    let uploads_before = mock.uploads().len();
    let job2 = enqueue_qwen(&engine, &meeting_id, &consent_id, false, "qa-enqueue-cached");
    worker::run_job(&engine, &job2).expect("worker cached run");
    let j2 = job_by_id(&engine, &meeting_id, &job2);
    eprintln!("[cloud-mock] job2(cached refresh=false)={}", serde_json::to_string(&j2).unwrap());
    assert_eq!(j2["stage"], "complete", "cached job: {j2}");
    assert_ne!(job2, job1, "each enqueue creates a new job once the previous one is terminal");
    assert_eq!(
        mock.requests().len(),
        requests_before,
        "cached refresh=false must not upload, submit or poll"
    );
    assert_eq!(mock.uploads().len(), uploads_before);

    //    (b) refresh:true re-proofs the cached draft locally, still without
    //        re-uploading or re-polling.
    let job3 = enqueue_qwen(&engine, &meeting_id, &consent_id, true, "qa-enqueue-reproof");
    worker::run_job(&engine, &job3).expect("worker reproof run");
    let j3 = job_by_id(&engine, &meeting_id, &job3);
    eprintln!("[cloud-mock] job3(cached refresh=true)={}", serde_json::to_string(&j3).unwrap());
    assert_eq!(j3["stage"], "complete", "reproof job: {j3}");
    assert_eq!(
        mock.requests().len(),
        requests_before,
        "cached refresh=true must not upload, submit or poll"
    );
    assert_eq!(mock.uploads().len(), uploads_before);

    let (detail_after, segs_after) = qwen_doc_and_segments(&engine, &meeting_id);
    assert_eq!(
        detail_after["activeDoc"]["id"],
        detail["activeDoc"]["id"],
        "cache reuse/re-proof must keep the same qwen doc"
    );
    assert_eq!(segs_after.len(), 8, "segments stable after cache reuse");
    eprintln!(
        "[cloud-mock] OK: 8 segments (6 cloud + 2 local fallback), requests={} uploads={}",
        mock.requests().len(),
        mock.uploads().len()
    );
}

// ---------------------------------------------------------------------------
// Error branches
// ---------------------------------------------------------------------------

#[test]
#[ignore = "starts a local mock Bailian server; a FAILED task must delete its receipt"]
fn qwen_cloud_mock_failed_task_deletes_receipt() {
    assert_debug_build();
    let (engine, _lab) = make_engine("cloud-qwen-mock-failed");
    let meeting_id = import_mac_example(&engine);

    let mock = MockCloud::start(MockPlan::failed());
    let _env = EnvGuard::set(QA_ENV, &mock.origin);
    eprintln!("[cloud-mock] origin={} plan=failed", mock.origin);

    let saved = save_qwen_provider(&engine, &mock.origin);
    assert_eq!(saved["transcription"]["preset"], "qwen", "saved: {saved}");
    assert!(
        engine
            .has_valid_consent("transcription", "qwen")
            .expect("consent query")
    );
    let consent_id = auto_consent_id(&engine);

    let job_id = enqueue_qwen(&engine, &meeting_id, &consent_id, false, "qa-enqueue-failed");
    worker::run_job(&engine, &job_id).expect("worker run");
    let job = job_by_id(&engine, &meeting_id, &job_id);
    eprintln!("[cloud-mock] failed job={}", serde_json::to_string(&job).unwrap());
    assert_eq!(job["stage"], "failed", "job: {job}");
    assert_eq!(
        job["error"]["message"],
        "该音轨转写失败 · ASR_TASK_FAILED，继续时可重试该轨。",
        "job error: {job}"
    );
    assert_eq!(job["error"]["retryable"], true, "track failure must be retryable: {job}");

    let cloud_dir = engine.store.meeting_dir(&meeting_id).join("Qwen原始转写");
    let files = list_dir(&cloud_dir);
    eprintln!("[cloud-mock] Qwen原始转写 files after failure: {files:?}");
    assert!(
        !cloud_dir.join(".lock").exists(),
        "lock must be cleaned up after failure: {files:?}"
    );
    assert!(
        !cloud_dir.join("meeting-task.json").exists(),
        "a terminal non-empty failure must delete the receipt so the track can be retried: {files:?}"
    );
    assert!(
        !cloud_dir.join("meeting.json").exists(),
        "a failed track must not cache a result: {files:?}"
    );
    assert!(
        !cloud_dir.join("microphone-task.json").exists(),
        "the second track must not start after the first fails: {files:?}"
    );

    // It failed after submission, so the task id was issued and polled once.
    let task_id = mock.task_id("meeting");
    assert!(task_id.contains("meeting"), "task id {task_id}");
    let lines: Vec<String> = mock.requests().iter().map(RequestLog::line).collect();
    eprintln!("[cloud-mock] failed requests:\n{}", lines.join("\n"));
    assert_eq!(
        lines,
        vec![
            format!("GET /api/v1/uploads?action=getPolicy&model={MODEL}"),
            "POST /".to_string(),
            "POST /api/v1/services/audio/asr/transcription".to_string(),
            format!("GET /api/v1/tasks/{task_id}"),
        ]
    );

    let detail = data(&call(
        &engine,
        "meeting.open",
        json!({"meetingId": meeting_id, "model": "qwen"}),
        "qa-open-failed",
    ))
    .clone();
    assert!(
        detail["activeDoc"].is_null(),
        "failed job must not publish a qwen doc: {detail}"
    );
}

#[test]
#[ignore = "starts a local mock Bailian server; an unknown task status must keep the receipt"]
fn qwen_cloud_mock_unknown_status_retains_receipt() {
    assert_debug_build();
    let (engine, _lab) = make_engine("cloud-qwen-mock-unknown");
    let meeting_id = import_mac_example(&engine);

    let mock = MockCloud::start(MockPlan::unknown_status());
    let _env = EnvGuard::set(QA_ENV, &mock.origin);
    eprintln!("[cloud-mock] origin={} plan=unknown-status", mock.origin);

    let saved = save_qwen_provider(&engine, &mock.origin);
    assert_eq!(saved["transcription"]["preset"], "qwen", "saved: {saved}");
    assert!(
        engine
            .has_valid_consent("transcription", "qwen")
            .expect("consent query")
    );
    let consent_id = auto_consent_id(&engine);

    let job_id = enqueue_qwen(&engine, &meeting_id, &consent_id, false, "qa-enqueue-unknown");
    worker::run_job(&engine, &job_id).expect("worker run");
    let job = job_by_id(&engine, &meeting_id, &job_id);
    eprintln!("[cloud-mock] unknown-status job={}", serde_json::to_string(&job).unwrap());
    assert_eq!(job["stage"], "failed", "job: {job}");
    assert_eq!(
        job["error"]["message"],
        "百炼任务暂不可查询。已保留任务编号，继续时会再次查询。",
        "job error: {job}"
    );

    let cloud_dir = engine.store.meeting_dir(&meeting_id).join("Qwen原始转写");
    let files = list_dir(&cloud_dir);
    eprintln!("[cloud-mock] Qwen原始转写 files after unknown status: {files:?}");
    assert!(
        !cloud_dir.join(".lock").exists(),
        "lock must be cleaned up: {files:?}"
    );
    let receipt_path = cloud_dir.join("meeting-task.json");
    assert!(
        receipt_path.exists(),
        "an unknown task status must keep the receipt for a later poll: {files:?}"
    );
    let receipt = read_json(&receipt_path);
    let task_id = mock.task_id("meeting");
    assert_eq!(receipt["taskID"], task_id.as_str(), "receipt: {receipt}");
    assert_eq!(receipt["origin"], mock.origin.as_str(), "receipt: {receipt}");
    assert!(
        !cloud_dir.join("meeting.json").exists(),
        "unknown status must not write a result file: {files:?}"
    );

    let lines: Vec<String> = mock.requests().iter().map(RequestLog::line).collect();
    eprintln!("[cloud-mock] unknown-status requests:\n{}", lines.join("\n"));
    assert_eq!(
        lines,
        vec![
            format!("GET /api/v1/uploads?action=getPolicy&model={MODEL}"),
            "POST /".to_string(),
            "POST /api/v1/services/audio/asr/transcription".to_string(),
            format!("GET /api/v1/tasks/{task_id}"),
        ]
    );

    let detail = data(&call(
        &engine,
        "meeting.open",
        json!({"meetingId": meeting_id, "model": "qwen"}),
        "qa-open-unknown",
    ))
    .clone();
    assert!(
        detail["activeDoc"].is_null(),
        "unknown-status job must not publish a qwen doc: {detail}"
    );
}

// ---------------------------------------------------------------------------
// JOB-06: submit boundary, cloud_submit intent/journal, fresh-consent retry
// ---------------------------------------------------------------------------

fn submit_count(mock: &MockCloud) -> usize {
    mock.requests()
        .iter()
        .filter(|r| {
            r.method == "POST" && r.target == "/api/v1/services/audio/asr/transcription"
        })
        .count()
}

fn job_error_code(job: &Value) -> Option<String> {
    job.pointer("/error/code")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
}

fn journal_states(engine: &Arc<Engine>, job_id: &str) -> Vec<(String, Value)> {
    engine
        .store
        .read(|conn| {
            let mut stmt = conn
                .prepare(
                    "SELECT state,metadata_json FROM journal WHERE op='cloud_submit' ORDER BY rowid",
                )
                .map_err(|e| Fault::new("DB", e.to_string()))?;
            let rows = stmt
                .query_map([], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                    ))
                })
                .map_err(|e| Fault::new("DB", e.to_string()))?
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| Fault::new("DB", e.to_string()))?;
            Ok(rows
                .into_iter()
                .filter_map(|(state, raw)| {
                    let meta: Value = serde_json::from_str(&raw).ok()?;
                    if meta.get("jobId").and_then(|v| v.as_str()) == Some(job_id) {
                        Some((state, meta))
                    } else {
                        None
                    }
                })
                .collect::<Vec<_>>())
        })
        .unwrap()
}

#[test]
#[ignore = "starts a local mock Bailian server and exercises Qwen submit/retry boundaries"]
fn qwen_cloud_submit_5xx_requires_fresh_consent_and_old_attempt_is_blocked() {
    assert_debug_build();
    let (engine, _lab) = make_engine("cloud-qwen-submit-5xx");
    let meeting_id = import_mac_example(&engine);
    let mock = MockCloud::start(
        MockPlan::success().with_submit_failures(vec![SubmitFailure::Server500]),
    );
    let _env = EnvGuard::set(QA_ENV, &mock.origin);
    save_qwen_provider(&engine, &mock.origin);
    let consent_id = auto_consent_id(&engine);
    let job_id = enqueue_qwen(&engine, &meeting_id, &consent_id, false, "qa-submit-5xx");
    worker::run_job(&engine, &job_id).expect("worker run");
    let failed = job_by_id(&engine, &meeting_id, &job_id);
    assert_eq!(failed["stage"], "failed", "failed job: {failed}");
    assert_eq!(
        job_error_code(&failed).as_deref(),
        Some("NEEDS_CONFIRMATION"),
        "5xx on submit must be NEEDS_CONFIRMATION: {failed}"
    );
    assert_eq!(submit_count(&mock), 1, "no auto resubmit after 5xx");
    let cloud_dir = engine.store.meeting_dir(&meeting_id).join("Qwen原始转写");
    let intent_path = cloud_dir.join("meeting-submit-a1.json");
    let intent = read_json(&intent_path);
    assert_eq!(intent["state"], "unknown", "intent: {intent}");
    assert_eq!(intent["jobId"], job_id.as_str());
    assert_eq!(intent["attempt"], 1);
    assert_eq!(intent["track"], "meeting");
    assert!(intent["inputSha256"].as_str().unwrap().len() >= 32);
    assert!(!intent_path.with_file_name("meeting-task.json").exists(), "no receipt may exist for an unknown submit");
    let states = journal_states(&engine, &job_id);
    assert!(
        states.iter().any(|(s, _)| s == "unknown"),
        "cloud_submit journal must record unknown: {states:?}"
    );

    // No auto-retry: job remains failed and retry without fresh consent is blocked.
    let no_consent = call(
        &engine,
        "jobs.retry",
        json!({"jobId": job_id}),
        "qa-retry-no-consent",
    );
    assert_eq!(
        no_consent["error"]["code"], "NEEDS_CONFIRMATION",
        "retry without fresh consent: {no_consent}"
    );
    assert_eq!(submit_count(&mock), 1, "blocked retry must not resubmit");

    // An old attempt must not send a second submit request.
    let meeting = engine
        .store
        .read(|conn| shengji_engine::util::load_meeting(conn, &meeting_id))
        .unwrap()
        .unwrap();
    let tmp = engine.store.temp_dir().join("qa-stale-attempt");
    std::fs::create_dir_all(&tmp).unwrap();
    let cancel = || -> Result<(), Fault> { Ok(()) };
    let stale = shengji_engine::cloud::transcribe_qwen(
        &engine,
        &meeting,
        &tmp,
        &cancel,
        &job_id,
        99,
    )
    .unwrap_err();
    assert_eq!(stale.code, "STALE_ATTEMPT", "old attempt: {stale:?}");
    assert_eq!(submit_count(&mock), 1, "old attempt must not resubmit");

    // Fresh consent after failure lets attempt 2 submit once and complete.
    std::thread::sleep(Duration::from_millis(20));
    let fresh = engine
        .consent_issue("transcription", "qwen", "job06-submit-retry")
        .unwrap()
        .expect("fresh consent id");
    let retried = data(&call(
        &engine,
        "jobs.retry",
        json!({"jobId": job_id, "consentId": fresh}),
        "qa-retry-fresh",
    ))
    .clone();
    assert_eq!(retried["stage"], "queued", "retry with fresh consent: {retried}");
    assert_eq!(retried["attempt"], 2);
    worker::run_job(&engine, &job_id).expect("worker retry");
    let done = job_by_id(&engine, &meeting_id, &job_id);
    assert_eq!(done["stage"], "complete", "retried job: {done}");
    assert!(done["error"].is_null(), "retried job error: {done}");
    assert_eq!(
        submit_count(&mock),
        3,
        "attempt 2 submits meeting and microphone once each (attempt 1 submitted only meeting)"
    );
    assert_eq!(read_json(&cloud_dir.join("meeting-submit-a1.json"))["state"], "unknown");
    assert_eq!(read_json(&cloud_dir.join("meeting-submit-a2.json"))["state"], "accepted");
    assert!(cloud_dir.join("meeting-task.json").exists());
    let states = journal_states(&engine, &job_id);
    assert!(states.iter().any(|(s, _)| s == "accepted"), "journal: {states:?}");
    eprintln!(
        "[JOB-06 qwen submit 5xx] submit 500 -> NEEDS_CONFIRMATION; intent a1 unknown + no receipt + journal unknown; no auto resubmit; retry without fresh consent blocked; stale attempt 99 rejected before network; fresh consent -> attempt 2 one submit, intent a2 accepted, job complete"
    );
}

#[test]
#[ignore = "starts a local mock Bailian server and exercises Qwen submit/retry boundaries"]
fn qwen_cloud_submit_rejection_drop_truncate_and_missing_task_id() {
    assert_debug_build();

    // Explicit 400 is an ordinary failure; retry does not need fresh consent.
    let (engine, _lab) = make_engine("cloud-qwen-submit-400");
    let meeting_id = import_mac_example(&engine);
    let mock = MockCloud::start(
        MockPlan::success().with_submit_failures(vec![SubmitFailure::Reject400]),
    );
    let _env = EnvGuard::set(QA_ENV, &mock.origin);
    save_qwen_provider(&engine, &mock.origin);
    let consent_id = auto_consent_id(&engine);
    let job_id = enqueue_qwen(&engine, &meeting_id, &consent_id, false, "qa-submit-400");
    worker::run_job(&engine, &job_id).expect("worker run");
    let failed = job_by_id(&engine, &meeting_id, &job_id);
    assert_eq!(failed["stage"], "failed");
    assert_eq!(
        job_error_code(&failed).as_deref(),
        Some("NETWORK"),
        "400 rejection must remain ordinary: {failed}"
    );
    let cloud_dir = engine.store.meeting_dir(&meeting_id).join("Qwen原始转写");
    assert_eq!(read_json(&cloud_dir.join("meeting-submit-a1.json"))["state"], "rejected");
    assert!(!cloud_dir.join("meeting-task.json").exists());
    assert_eq!(submit_count(&mock), 1);
    let retried = data(&call(&engine, "jobs.retry", json!({"jobId": job_id}), "qa-retry-400")).clone();
    assert_eq!(retried["stage"], "queued", "ordinary retry: {retried}");
    assert_eq!(retried["attempt"], 2);
    assert_eq!(submit_count(&mock), 1, "queued retry has not sent a new submit yet");
    // EnvGuard holds a process-wide env lock; release the 400-case origin
    // before the loop creates/releases its own guards.
    drop(_env);

    // Accept-then-drop, truncated submit response and missing task_id are all
    // ambiguous (NEEDS_CONFIRMATION) and must not be auto-resubmitted.
    let previous_timeout = std::env::var("SHENGJI_QA_SUBMIT_TIMEOUT_MS").ok();
    std::env::set_var("SHENGJI_QA_SUBMIT_TIMEOUT_MS", "1500");
    for (label, failure) in [
        ("drop", SubmitFailure::Drop),
        ("truncate", SubmitFailure::Truncate),
        ("missing-task", SubmitFailure::MissingTaskId),
    ] {
        let (engine, _lab) = make_engine(&format!("cloud-qwen-submit-{label}"));
        let meeting_id = import_mac_example(&engine);
        let mock = MockCloud::start(MockPlan::success().with_submit_failures(vec![failure]));
        let _env = EnvGuard::set(QA_ENV, &mock.origin);
        save_qwen_provider(&engine, &mock.origin);
        let consent_id = auto_consent_id(&engine);
        let job_id = enqueue_qwen(&engine, &meeting_id, &consent_id, false, &format!("qa-{label}"));
        worker::run_job(&engine, &job_id).expect("worker run");
        let failed = job_by_id(&engine, &meeting_id, &job_id);
        assert_eq!(
            job_error_code(&failed).as_deref(),
            Some("NEEDS_CONFIRMATION"),
            "{label}: {failed}"
        );
        assert_eq!(submit_count(&mock), 1, "{label}: no automatic resubmit");
        let cloud_dir = engine.store.meeting_dir(&meeting_id).join("Qwen原始转写");
        assert_eq!(
            read_json(&cloud_dir.join("meeting-submit-a1.json"))["state"],
            "unknown",
            "{label} intent"
        );
        assert!(!cloud_dir.join("meeting-task.json").exists(), "{label}: no receipt");
        let no_consent = call(&engine, "jobs.retry", json!({"jobId": job_id}), &format!("qa-retry-{label}"));
        assert_eq!(
            no_consent["error"]["code"], "NEEDS_CONFIRMATION",
            "{label} retry without consent: {no_consent}"
        );
        assert_eq!(submit_count(&mock), 1, "{label}: blocked retry must not resubmit");
    }
    match previous_timeout {
        Some(value) => std::env::set_var("SHENGJI_QA_SUBMIT_TIMEOUT_MS", value),
        None => std::env::remove_var("SHENGJI_QA_SUBMIT_TIMEOUT_MS"),
    }
    eprintln!(
        "[JOB-06 qwen submit boundaries] 400 -> NETWORK/rejected intent, ordinary retry accepted without new consent; accept-then-drop, truncated 200 and missing task_id -> NEEDS_CONFIRMATION/unknown intent, no receipt, no auto or unconsented resubmit"
    );
}

#[test]
#[ignore = "starts a local mock Bailian server and exercises Qwen result checkpoint tamper recovery"]
fn qwen_cloud_result_checkpoint_tamper_queries_same_task_without_resubmit() {
    assert_debug_build();
    let (engine, _lab) = make_engine("cloud-qwen-result-tamper");
    let meeting_id = import_mac_example(&engine);
    // attempt1: meeting submit succeeds and saves its result; microphone submit
    // returns ambiguous 500 -> NEEDS_CONFIRMATION after the meeting result exists.
    let mock = MockCloud::start(
        MockPlan::success().with_submit_failures(vec![SubmitFailure::Ok, SubmitFailure::Server500]),
    );
    let _env = EnvGuard::set(QA_ENV, &mock.origin);
    save_qwen_provider(&engine, &mock.origin);
    let consent_id = auto_consent_id(&engine);
    let job_id = enqueue_qwen(&engine, &meeting_id, &consent_id, false, "qa-result-tamper");
    worker::run_job(&engine, &job_id).expect("worker run");
    let failed = job_by_id(&engine, &meeting_id, &job_id);
    assert_eq!(job_error_code(&failed).as_deref(), Some("NEEDS_CONFIRMATION"));
    assert_eq!(submit_count(&mock), 2, "meeting ok + microphone ambiguous");
    let cloud_dir = engine.store.meeting_dir(&meeting_id).join("Qwen原始转写");
    let meeting_task = mock.task_id("meeting");
    let result_path = cloud_dir.join("meeting.json");
    assert!(result_path.exists());
    assert!(cloud_dir.join("meeting-task.json").exists());
    let before_sha: String = engine
        .store
        .read(|conn| {
            conn.query_row(
                "SELECT output_sha256 FROM job_checkpoints WHERE job_id=?1 AND attempt=1 AND step='qwen_result' AND part_key='meeting' AND verified=1",
                rusqlite::params![job_id],
                |r| r.get(0),
            )
            .map_err(|e| Fault::new("DB", e.to_string()))
        })
        .unwrap();
    assert_eq!(
        shengji_engine::util::sha256_file(&result_path).unwrap(),
        before_sha
    );

    // Tamper with the cached result; a retry must not trust it and must query
    // the SAME accepted task (no new submit for the meeting track).
    std::fs::write(&result_path, b"{\"transcripts\":[]}TAMPERED").unwrap();
    std::thread::sleep(Duration::from_millis(20));
    let fresh = engine
        .consent_issue("transcription", "qwen", "job06-result-tamper-retry")
        .unwrap()
        .expect("fresh consent id");
    let retried = data(&call(
        &engine,
        "jobs.retry",
        json!({"jobId": job_id, "consentId": fresh}),
        "qa-retry-result-tamper",
    ))
    .clone();
    assert_eq!(retried["stage"], "queued");
    assert_eq!(retried["attempt"], 2);
    worker::run_job(&engine, &job_id).expect("worker retry");
    let done = job_by_id(&engine, &meeting_id, &job_id);
    assert_eq!(done["stage"], "complete", "retried job: {done}");
    // Attempt1 submitted meeting + mic; attempt2 re-queried the meeting task and
    // submitted only the still-unknown microphone track.
    assert_eq!(submit_count(&mock), 3, "no new meeting submit after tamper");
    assert_eq!(mock.task_id("meeting"), meeting_task, "same accepted task reused");
    let fixed: Value = read_json(&result_path);
    assert!(
        fixed["transcripts"].as_array().is_some(),
        "result must be re-downloaded from the same task: {fixed}"
    );
    let new_sha: String = engine
        .store
        .read(|conn| {
            conn.query_row(
                "SELECT output_sha256 FROM job_checkpoints WHERE job_id=?1 AND attempt=2 AND step='qwen_result' AND part_key='meeting' AND verified=1",
                rusqlite::params![job_id],
                |r| r.get(0),
            )
            .map_err(|e| Fault::new("DB", e.to_string()))
        })
        .unwrap();
    assert_eq!(shengji_engine::util::sha256_file(&result_path).unwrap(), new_sha);
    let old_verified: i64 = engine
        .store
        .read(|conn| {
            conn.query_row(
                "SELECT verified FROM job_checkpoints WHERE job_id=?1 AND attempt=1 AND step='qwen_result' AND part_key='meeting'",
                rusqlite::params![job_id],
                |r| r.get(0),
            )
            .map_err(|e| Fault::new("DB", e.to_string()))
        })
        .unwrap();
    assert_eq!(old_verified, 0, "tampered attempt1 result row must be invalidated");
    eprintln!(
        "[JOB-06 qwen result tamper] cached meeting.json tampered -> attempt1 checkpoint invalidated; retry re-queried same meeting task {meeting_task} (no new submit, total submits 3 not 4) and re-downloaded valid result with attempt2 verified SHA"
    );
}

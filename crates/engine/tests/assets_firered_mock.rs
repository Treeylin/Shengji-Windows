//! FireRedASR2 QA against a local HTTP mock mirror.
//!
//! The two `#[ignore]` tests use the real ~1.2 GB FireRed model files already
//! cached in `D:\tools\_dl\models\FireRed` (no internet access is needed):
//!
//! * `assets_download_firered_from_local_mirror` drives the real
//!   `assets.install` downloader through a debug-only `SHENGJI_QA_ASSET_ORIGIN`
//!   redirect, covers `.part`/`.etag` resume and cancel-then-retry, and checks
//!   final sizes, SHA-256 hashes and `assets.scan`.
//! * `firered_real_asr_after_local_mirror_download` imports `fixtures/review.wav`
//!   with FireRed selected as the default model and runs the real
//!   FireRed ASR + speaker diarization + paragraph grouping path.
//!
//! The mock server itself has a small non-ignored contract test so HEAD/GET,
//! Range/206, ETag, 404 and request recording stay covered by normal runs.

use serde_json::{json, Value};
use shengji_domain::Fault;
use shengji_engine::dispatch::dispatch;
use shengji_engine::resources::{self, ModelAssetDef};
use shengji_engine::service::{Engine, EngineConfig};
use shengji_engine::worker;
use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

const FIRE_RED_ASSET: &str = "fireRed";
const FIRE_RED_REPO_PATH: &str =
    "/csukuangfj2/sherpa-onnx-fire-red-asr2-zh_en-int8-2026-02-26/resolve/main";

/// SenseVoice transcript of `fixtures/review.wav`, recorded from the existing
/// `windows_flow::review_wav_import_real_asr_and_speakers` gold run. FireRed is
/// expected to carry the same facts, so the test compares the two after
/// stripping punctuation.
const SENSEVOICE_GOLD: &[&str] = &[
    "先看一下音箱的三款配色。",
    "中间这款看着更柔和。",
    "外壳就用这款暖白色。",
    "夜间模式下，指示灯亮度降低一半。",
    "这批样机许宁负责周五寄出。",
    "我先确认一下地址。",
    "外壳就定暖白色。",
    "大家一致同意，夜间亮度降低一半。",
];

static QA_LOCK: Mutex<()> = Mutex::new(());

fn qa_lock() -> MutexGuard<'static, ()> {
    QA_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn workspace() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn engine_resources() -> PathBuf {
    workspace().join("resources")
}

fn fixtures() -> PathBuf {
    workspace().join("fixtures")
}

fn firered_cache_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("SHENGJI_FIRERED_MOCK_DIR") {
        if !dir.trim().is_empty() {
            return PathBuf::from(dir);
        }
    }
    if let Ok(cache) = std::env::var("SHENGJI_MODEL_CACHE") {
        if !cache.trim().is_empty() {
            return PathBuf::from(cache).join("FireRed");
        }
    }
    PathBuf::from(r"D:\tools\_dl\models\FireRed")
}

fn make_engine(name: &str) -> (Arc<Engine>, PathBuf) {
    let lab = workspace().join("_qa_labs").join(name);
    let _ = std::fs::remove_dir_all(&lab);
    std::fs::create_dir_all(&lab).unwrap();
    let engine = Engine::new(EngineConfig {
        data_root: lab.clone(),
        resources_dir: Some(engine_resources()),
        exe_path: std::env::current_exe().unwrap(),
        qa: true,
        main_instance: true,
        enable_scheduler: false,
    })
    .expect("engine");
    (engine, lab)
}

fn call(engine: &Arc<Engine>, command: &str, payload: Value, tag: &str) -> Value {
    dispatch(
        engine,
        &json!({
            "apiVersion": 1,
            "command": command,
            "requestId": format!("{tag}-{}", uuid::Uuid::new_v4()),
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

fn run_job_now(engine: &Arc<Engine>, job_id: &str) {
    worker::run_job(engine, job_id).expect("worker");
}

fn latest_job(engine: &Arc<Engine>, meeting_id: &str) -> Value {
    data(&call(
        engine,
        "jobs.get",
        json!({"meetingId": meeting_id}),
        "jobs",
    ))
    .clone()
}

/// Sets an environment variable and restores the previous value (or removes it)
/// on drop, including when an assertion panics.
struct EnvGuard {
    key: &'static str,
    previous: Option<String>,
}

impl EnvGuard {
    fn set(key: &'static str, value: &str) -> Self {
        let previous = std::env::var(key).ok();
        std::env::set_var(key, value);
        Self { key, previous }
    }
}

impl Drop for EnvGuard {
    fn drop(&mut self) {
        match self.previous.take() {
            Some(previous) => std::env::set_var(self.key, previous),
            None => std::env::remove_var(self.key),
        }
    }
}

// ---------------------------------------------------------------------------
// Local HTTP mock mirror (std TCP only)
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
struct RecordedRequest {
    method: String,
    path: String,
    range: Option<String>,
}

impl RecordedRequest {
    fn basename(&self) -> &str {
        self.path.rsplit('/').next().unwrap_or("")
    }
}

#[derive(Clone, Copy)]
struct Throttle {
    chunk: usize,
    delay: Duration,
}

struct MockState {
    root: PathBuf,
    requests: Mutex<Vec<RecordedRequest>>,
    throttles: Mutex<HashMap<String, Throttle>>,
    stop: AtomicBool,
}

/// Serves files from `root` by request basename. Handles HEAD/GET,
/// `Content-Length`, `ETag`, `Accept-Ranges`, `Range: bytes=start-` (206) and
/// 404, and records every request for assertions.
struct MockMirror {
    origin: String,
    state: Arc<MockState>,
    handle: Option<JoinHandle<()>>,
}

impl MockMirror {
    fn start(root: PathBuf) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock mirror");
        listener.set_nonblocking(true).expect("nonblocking listener");
        let addr = listener.local_addr().expect("mock mirror address");
        let state = Arc::new(MockState {
            root,
            requests: Mutex::new(Vec::new()),
            throttles: Mutex::new(HashMap::new()),
            stop: AtomicBool::new(false),
        });
        let worker_state = state.clone();
        let handle = std::thread::Builder::new()
            .name("firered-mock-http".into())
            .spawn(move || {
                while !worker_state.stop.load(Ordering::SeqCst) {
                    match listener.accept() {
                        Ok((stream, _)) => {
                            // Accepted sockets are blocking on the platforms we
                            // target; requests are small and serialized.
                            let _ = stream.set_nonblocking(false);
                            let _ = stream.set_read_timeout(Some(Duration::from_secs(15)));
                            let _ = stream.set_write_timeout(Some(Duration::from_secs(120)));
                            let _ = handle_connection(stream, &worker_state);
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                            std::thread::sleep(Duration::from_millis(5));
                        }
                        Err(_) => break,
                    }
                }
            })
            .expect("spawn fire-red mock mirror");
        Self {
            origin: format!("http://{addr}"),
            state,
            handle: Some(handle),
        }
    }

    fn requests(&self) -> Vec<RecordedRequest> {
        self.state
            .requests
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// Limits the per-write chunk and adds a delay, making a mid-download
    /// cancel deterministic instead of racing a localhost transfer.
    fn set_throttle(&self, basename: &str, chunk: usize, delay_ms: u64) {
        self.state
            .throttles
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(
                basename.to_string(),
                Throttle {
                    chunk: chunk.max(1),
                    delay: Duration::from_millis(delay_ms),
                },
            );
    }

    fn clear_throttle(&self, basename: &str) {
        self.state
            .throttles
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(basename);
    }
}

impl Drop for MockMirror {
    fn drop(&mut self) {
        self.state.stop.store(true, Ordering::SeqCst);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn handle_connection(mut stream: TcpStream, state: &MockState) -> std::io::Result<()> {
    let mut request = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        let n = stream.read(&mut chunk)?;
        if n == 0 {
            return Ok(());
        }
        request.extend_from_slice(&chunk[..n]);
        if request.windows(4).any(|w| w == b"\r\n\r\n") {
            break;
        }
        if request.len() > 64 * 1024 {
            return write_simple(&mut stream, 431, "Request Header Fields Too Large", &[]);
        }
    }
    let text = String::from_utf8_lossy(&request);
    let mut lines = text.split("\r\n");
    let request_line = lines.next().unwrap_or("");
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("").to_ascii_uppercase();
    let target = parts.next().unwrap_or("");
    let path = target.split('?').next().unwrap_or("").to_string();
    let mut range = None;
    for line in lines {
        if let Some((name, value)) = line.split_once(':') {
            if name.trim().eq_ignore_ascii_case("range") {
                range = Some(value.trim().to_string());
            }
        }
    }
    state
        .requests
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .push(RecordedRequest {
            method: method.clone(),
            path: path.clone(),
            range: range.clone(),
        });

    if method != "GET" && method != "HEAD" {
        return write_simple(&mut stream, 405, "Method Not Allowed", &[("Allow", "GET, HEAD")]);
    }
    let basename = path.rsplit('/').next().unwrap_or("");
    if basename.is_empty() || basename == "." || basename == ".." || basename.contains('\\') {
        return write_simple(&mut stream, 404, "Not Found", &[]);
    }
    let file_path = state.root.join(basename);
    let metadata = match std::fs::metadata(&file_path) {
        Ok(metadata) if metadata.is_file() => metadata,
        _ => return write_simple(&mut stream, 404, "Not Found", &[]),
    };
    let len = metadata.len();
    let etag = etag_for(basename, &file_path);
    let parsed_range = match range.as_deref() {
        Some(header) => match parse_range(header, len) {
            Some(parsed) => Some(parsed),
            None => {
                let headers = vec![
                    ("Content-Type", "text/plain; charset=utf-8".to_string()),
                    ("Content-Length", "0".to_string()),
                    ("Connection", "close".to_string()),
                    ("Content-Range", format!("bytes */{len}")),
                    ("Accept-Ranges", "bytes".to_string()),
                    ("ETag", etag),
                ];
                return write_head(&mut stream, 416, "Range Not Satisfiable", &headers);
            }
        },
        None => None,
    };
    let (status, reason, start, end) = match parsed_range {
        Some((start, end)) => (206, "Partial Content", start, end),
        None => (200, "OK", 0, len.saturating_sub(1)),
    };
    let body_len = if len == 0 { 0 } else { end - start + 1 };
    let mut headers: Vec<(&str, String)> = vec![
        ("Content-Type", "application/octet-stream".into()),
        ("Content-Length", body_len.to_string()),
        ("Accept-Ranges", "bytes".into()),
        ("ETag", etag),
        ("Connection", "close".into()),
    ];
    if status == 206 {
        headers.push(("Content-Range", format!("bytes {start}-{end}/{len}")));
    }
    write_head(&mut stream, status, reason, &headers)?;
    if method == "HEAD" || body_len == 0 {
        return stream.flush();
    }

    let mut file = std::fs::File::open(&file_path)?;
    file.seek(SeekFrom::Start(start))?;
    let throttle = state
        .throttles
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(basename)
        .copied();
    let (chunk_size, delay) = match throttle {
        Some(throttle) => (throttle.chunk, throttle.delay),
        None => (512 * 1024, Duration::ZERO),
    };
    let mut buf = vec![0u8; chunk_size];
    let mut remaining = body_len;
    while remaining > 0 {
        if state.stop.load(Ordering::SeqCst) {
            break;
        }
        let want = remaining.min(chunk_size as u64) as usize;
        let n = file.read(&mut buf[..want])?;
        if n == 0 {
            break;
        }
        if stream.write_all(&buf[..n]).is_err() {
            // The downloader cancelled and closed the connection.
            return Ok(());
        }
        remaining -= n as u64;
        if !delay.is_zero() {
            std::thread::sleep(delay);
        }
    }
    let _ = stream.flush();
    Ok(())
}

fn write_head(
    stream: &mut TcpStream,
    status: u16,
    reason: &str,
    headers: &[(&str, String)],
) -> std::io::Result<()> {
    let mut out = format!("HTTP/1.1 {status} {reason}\r\n");
    for (name, value) in headers {
        out.push_str(name);
        out.push_str(": ");
        out.push_str(value);
        out.push_str("\r\n");
    }
    out.push_str("\r\n");
    stream.write_all(out.as_bytes())
}

fn write_simple(
    stream: &mut TcpStream,
    status: u16,
    reason: &str,
    extra: &[(&str, &str)],
) -> std::io::Result<()> {
    let body = format!("{status} {reason}\n");
    let mut headers: Vec<(&str, String)> = extra
        .iter()
        .map(|(name, value)| (*name, (*value).to_string()))
        .collect();
    headers.push(("Content-Type", "text/plain; charset=utf-8".into()));
    headers.push(("Content-Length", body.len().to_string()));
    headers.push(("Connection", "close".into()));
    write_head(stream, status, reason, &headers)?;
    stream.write_all(body.as_bytes())?;
    stream.flush()
}

/// Parses a single `Range: bytes=...` header. Returns `None` for malformed or
/// unsatisfiable ranges, which the caller maps to 416.
fn parse_range(header: &str, len: u64) -> Option<(u64, u64)> {
    let spec = header.trim().strip_prefix("bytes=")?;
    if spec.contains(',') || len == 0 {
        return None;
    }
    let (start_raw, end_raw) = spec.split_once('-')?;
    if start_raw.trim().is_empty() {
        let suffix: u64 = end_raw.trim().parse().ok()?;
        if suffix == 0 {
            return None;
        }
        return Some((len.saturating_sub(suffix), len - 1));
    }
    let start: u64 = start_raw.trim().parse().ok()?;
    if start >= len {
        return None;
    }
    let end = if end_raw.trim().is_empty() {
        len - 1
    } else {
        end_raw.trim().parse::<u64>().ok()?.min(len - 1)
    };
    if end < start {
        return None;
    }
    Some((start, end))
}

fn quoted_etag(sha256: &str) -> String {
    format!("\"{}\"", sha256.chars().take(16).collect::<String>())
}

fn etag_for(basename: &str, path: &Path) -> String {
    if let Some(def) = resources::asset_def(FIRE_RED_ASSET) {
        if let Some(file) = def.files.iter().find(|f| f.name == basename) {
            return quoted_etag(file.sha256);
        }
    }
    match resources::sha256_file(path) {
        Ok(hash) => quoted_etag(&hash),
        Err(_) => quoted_etag("0000000000000000"),
    }
}

fn expected_etag(def: &ModelAssetDef, basename: &str) -> String {
    let file = def
        .files
        .iter()
        .find(|f| f.name == basename)
        .unwrap_or_else(|| panic!("no model definition for {basename}"));
    quoted_etag(file.sha256)
}

fn raw_request(
    addr: &str,
    method: &str,
    path: &str,
    range: Option<&str>,
) -> (u16, HashMap<String, String>, Vec<u8>) {
    let mut stream = TcpStream::connect(addr).expect("connect mock mirror");
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    let mut request = format!("{method} {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n");
    if let Some(range) = range {
        request.push_str(&format!("Range: {range}\r\n"));
    }
    request.push_str("\r\n");
    stream.write_all(request.as_bytes()).unwrap();
    let mut response = Vec::new();
    stream.read_to_end(&mut response).expect("read mock response");
    let split = response
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .expect("response header terminator");
    let head = String::from_utf8_lossy(&response[..split]);
    let body = response[split + 4..].to_vec();
    let mut lines = head.split("\r\n");
    let status_line = lines.next().unwrap_or("");
    let status = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|value| value.parse::<u16>().ok())
        .expect("HTTP status");
    let mut headers = HashMap::new();
    for line in lines {
        if let Some((name, value)) = line.split_once(':') {
            headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_string());
        }
    }
    (status, headers, body)
}

// ---------------------------------------------------------------------------
// Asset/download helpers
// ---------------------------------------------------------------------------

fn assert_cache(cache: &Path, def: &ModelAssetDef) {
    assert!(
        cache.is_dir(),
        "FireRed cache directory not found: {}",
        cache.display()
    );
    for file in def.files {
        let path = cache.join(file.name);
        let metadata = std::fs::metadata(&path)
            .unwrap_or_else(|e| panic!("missing cached model {}: {e}", path.display()));
        assert_eq!(
            metadata.len(),
            file.size,
            "cached model size differs from resources.rs/models.json: {}",
            path.display()
        );
    }
}

fn expected_asset_paths(def: &ModelAssetDef) -> Vec<(String, String)> {
    def.files
        .iter()
        .map(|file| {
            let real = url::Url::parse(file.urls[0]).expect("canonical asset URL");
            (file.name.to_string(), real.path().to_string())
        })
        .collect()
}

fn asset_row(engine: &Arc<Engine>, asset_id: &str) -> (String, i64, Option<String>) {
    engine
        .store
        .read(|conn| {
            conn.query_row(
                "SELECT state,bytes,reason FROM assets WHERE id=?1",
                [asset_id],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, i64>(1)?,
                        row.get::<_, Option<String>>(2)?,
                    ))
                },
            )
            .map_err(|e| Fault::new("DB", e.to_string()))
        })
        .unwrap_or_else(|_| ("missing".into(), 0, None))
}

fn wait_for_asset(
    engine: &Arc<Engine>,
    asset_id: &str,
    label: &str,
    timeout: Duration,
) -> (String, i64, Option<String>) {
    let deadline = Instant::now() + timeout;
    let mut last_log = Instant::now() - Duration::from_secs(10);
    let mut last_state = String::new();
    loop {
        let row = asset_row(engine, asset_id);
        if row.0 != last_state || last_log.elapsed() >= Duration::from_secs(2) {
            eprintln!(
                "[{label}] asset state={} bytes={} reason={:?}",
                row.0, row.1, row.2
            );
            last_state = row.0.clone();
            last_log = Instant::now();
        }
        if matches!(row.0.as_str(), "installed" | "failed" | "cancelled") {
            return row;
        }
        if Instant::now() >= deadline {
            panic!("[{label}] timed out waiting for asset {asset_id}; last={row:?}");
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn assert_installed_files(dir: &Path, def: &ModelAssetDef) {
    for file in def.files {
        let path = dir.join(file.name);
        let metadata = std::fs::metadata(&path)
            .unwrap_or_else(|e| panic!("missing final model {}: {e}", path.display()));
        assert_eq!(
            metadata.len(),
            file.size,
            "final size mismatch for {}",
            path.display()
        );
        let sha = resources::sha256_file(&path).expect("hash final model");
        assert!(
            sha.eq_ignore_ascii_case(file.sha256),
            "final SHA-256 mismatch for {}: got {sha}, expected {}",
            path.display(),
            file.sha256
        );
        eprintln!(
            "[final] {} size={} sha256={}",
            file.name,
            metadata.len(),
            sha
        );
    }
}

fn assert_clean_asset_dir(dir: &Path, def: &ModelAssetDef) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap_or_else(|e| panic!("read asset dir {}: {e}", dir.display()))
        .map(|entry| entry.unwrap().file_name().to_string_lossy().to_string())
        .collect();
    names.sort();
    for name in &names {
        assert!(
            !name.ends_with(".part"),
            "leftover partial file {name} in {}",
            dir.display()
        );
        assert!(
            !name.ends_with(".etag"),
            "leftover etag file {name} in {}",
            dir.display()
        );
    }
    let mut expected: Vec<String> = def.files.iter().map(|f| f.name.to_string()).collect();
    expected.sort();
    assert_eq!(names, expected, "unexpected files in {}", dir.display());
    names
}

fn mark_asset_installed(engine: &Arc<Engine>, def: &ModelAssetDef, dir: &Path) {
    let version = resources::manifest_digest(def);
    let total = resources::asset_total(def) as i64;
    let now = shengji_domain::now_iso();
    engine
        .store
        .write(|conn| {
            conn.execute(
                "INSERT INTO assets(id,version,state,path,manifest_hash,installed_at,reason,updated_at,bytes)
                 VALUES(?1,?2,'installed',?3,?2,?4,NULL,?4,?5)
                 ON CONFLICT(id) DO UPDATE SET version=excluded.version,state='installed',path=excluded.path,
                   manifest_hash=excluded.manifest_hash,installed_at=excluded.installed_at,
                   reason=NULL,updated_at=excluded.updated_at,bytes=excluded.bytes",
                rusqlite::params![
                    def.id,
                    version,
                    dir.to_string_lossy().to_string(),
                    now,
                    total
                ],
            )
            .map_err(|e| Fault::new("DB", e.to_string()))?;
            Ok(())
        })
        .expect("mark FireRed asset installed");
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[test]
fn mock_mirror_serves_head_get_range_and_404() {
    let temp = tempfile::tempdir().expect("tempdir");
    let content = b"0123456789abcdefghijklmnopqrstuvwxyz";
    std::fs::write(temp.path().join("fixture.bin"), content).unwrap();
    let mirror = MockMirror::start(temp.path().to_path_buf());
    let addr = mirror.origin.trim_start_matches("http://").to_string();

    let (status, headers, body) = raw_request(&addr, "HEAD", "/nested/fixture.bin", None);
    assert_eq!(status, 200);
    assert_eq!(headers.get("content-length").map(String::as_str), Some("36"));
    assert_eq!(
        headers.get("accept-ranges").map(String::as_str),
        Some("bytes")
    );
    let etag = headers.get("etag").cloned().expect("etag header");
    assert_eq!(
        etag,
        quoted_etag(&resources::sha256_file(&temp.path().join("fixture.bin")).unwrap())
    );
    assert!(body.is_empty(), "HEAD must not return a body");
    assert_eq!(headers.get("connection").map(String::as_str), Some("close"));

    let (status, headers, body) = raw_request(&addr, "GET", "/nested/fixture.bin", None);
    assert_eq!(status, 200);
    assert_eq!(body, content);
    assert_eq!(headers.get("etag").map(String::as_str), Some(etag.as_str()));

    let (status, headers, body) = raw_request(&addr, "GET", "/fixture.bin", Some("bytes=10-"));
    assert_eq!(status, 206);
    assert_eq!(
        headers.get("content-range").map(String::as_str),
        Some("bytes 10-35/36")
    );
    assert_eq!(body, &content[10..]);
    assert_eq!(headers.get("etag").map(String::as_str), Some(etag.as_str()));

    let (status, _, _) = raw_request(&addr, "GET", "/missing.bin", None);
    assert_eq!(status, 404);

    let requests = mirror.requests();
    assert_eq!(requests.len(), 4, "requests: {requests:#?}");
    assert_eq!(requests[0].method, "HEAD");
    assert_eq!(requests[0].path, "/nested/fixture.bin");
    assert_eq!(requests[0].range, None);
    assert_eq!(requests[1].method, "GET");
    assert_eq!(requests[1].range, None);
    assert_eq!(requests[2].range.as_deref(), Some("bytes=10-"));
    assert_eq!(requests[3].path, "/missing.bin");
}

#[test]
#[ignore = "downloads FireRedASR2 (~1.2 GB) through the local mock mirror and exercises resume/cancel"]
fn assets_download_firered_from_local_mirror() {
    let _serial = qa_lock();
    let cache = firered_cache_dir();
    let def = resources::asset_def(FIRE_RED_ASSET).expect("fireRed asset definition");
    assert_cache(&cache, def);

    let mirror = MockMirror::start(cache.clone());
    let _origin = EnvGuard::set("SHENGJI_QA_ASSET_ORIGIN", &mirror.origin);
    eprintln!(
        "[mock] origin={} root={} (SHENGJI_QA_ASSET_ORIGIN is debug-only)",
        mirror.origin,
        cache.display()
    );

    // ------------------------------------------------------------------
    // Phase 1: a pre-seeded valid .part + .etag must be resumed with Range,
    // then the remaining files download and everything verifies.
    // ------------------------------------------------------------------
    let (engine, lab) = make_engine("assets-firered-mock");
    eprintln!("[phase1] lab={}", lab.display());
    let dir = resources::asset_dir(&engine.models_root(), def);
    std::fs::create_dir_all(&dir).unwrap();
    let tokens_file = def
        .files
        .iter()
        .find(|f| f.name == "tokens.txt")
        .expect("tokens.txt definition");
    let tokens_bytes = std::fs::read(cache.join(tokens_file.name)).expect("read cached tokens.txt");
    let prefix_len: usize = 1024;
    assert!(
        tokens_bytes.len() > prefix_len,
        "tokens.txt is too small for the resume fixture"
    );
    std::fs::write(dir.join("tokens.txt.part"), &tokens_bytes[..prefix_len]).unwrap();
    let tokens_etag = expected_etag(def, "tokens.txt");
    std::fs::write(dir.join("tokens.txt.etag"), &tokens_etag).unwrap();
    eprintln!(
        "[phase1] pre-seeded tokens.txt.part={prefix_len} bytes, tokens.txt.etag={tokens_etag}"
    );

    let started = data(&call(
        &engine,
        "assets.install",
        json!({"assetId": FIRE_RED_ASSET, "action": "download"}),
        "p1-download",
    ))
    .clone();
    assert_eq!(started["state"], "downloading", "start: {started}");
    let (state, bytes, reason) =
        wait_for_asset(&engine, FIRE_RED_ASSET, "phase1", Duration::from_secs(300));
    assert_eq!(state, "installed", "phase1 download failed: {reason:?}");
    assert_eq!(bytes, resources::asset_total(def) as i64);

    let scan = data(&call(&engine, "assets.scan", json!({}), "p1-scan")).clone();
    let fire = scan
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["id"] == FIRE_RED_ASSET)
        .expect("fireRed in assets.scan")
        .clone();
    eprintln!("[phase1] assets.scan fireRed={fire}");
    assert_eq!(fire["state"], "installed", "scan: {fire}");
    assert_eq!(fire["bytes"], fire["total"]);

    assert_installed_files(&dir, def);
    let final_names = assert_clean_asset_dir(&dir, def);
    eprintln!("[phase1] final files (no .part/.etag): {final_names:?}");

    let requests = mirror.requests();
    eprintln!("[phase1] mock received {} requests:", requests.len());
    for request in &requests {
        eprintln!(
            "[mock] {} {} range={:?}",
            request.method, request.path, request.range
        );
    }
    assert!(
        requests.len() >= 3,
        "expected at least 3 mock requests (one per file), got {}: {requests:#?}",
        requests.len()
    );
    for (name, expected_path) in expected_asset_paths(def) {
        assert!(
            requests
                .iter()
                .any(|r| r.method == "GET" && r.path == expected_path),
            "mock did not receive GET {expected_path} for {name}; requests={requests:#?}"
        );
        assert!(
            expected_path.starts_with(FIRE_RED_REPO_PATH),
            "unexpected canonical path for {name}: {expected_path}"
        );
    }
    let tokens_request = requests
        .iter()
        .find(|r| r.basename() == "tokens.txt")
        .expect("tokens.txt request");
    let expected_tokens_range = format!("bytes={prefix_len}-");
    assert_eq!(
        tokens_request.range.as_deref(),
        Some(expected_tokens_range.as_str()),
        "tokens.txt must resume from the pre-seeded .part: {tokens_request:?}"
    );

    // ------------------------------------------------------------------
    // Phase 2: cancel a throttled download mid-file, verify the cancelled
    // state and preserved .part/.etag, then retry and verify Range resume.
    // ------------------------------------------------------------------
    let (engine2, lab2) = make_engine("assets-firered-mock-cancel");
    eprintln!("[phase2] lab={}", lab2.display());
    let dir2 = resources::asset_dir(&engine2.models_root(), def);
    let decoder = def
        .files
        .iter()
        .find(|f| f.name == "decoder.int8.onnx")
        .expect("decoder definition");
    mirror.set_throttle("decoder.int8.onnx", 64 * 1024, 80);
    let before_phase2 = mirror.requests().len();
    let started2 = data(&call(
        &engine2,
        "assets.install",
        json!({"assetId": FIRE_RED_ASSET, "action": "download"}),
        "p2-download",
    ))
    .clone();
    assert_eq!(started2["state"], "downloading", "start phase2: {started2}");

    let decoder_path = expected_asset_paths(def)
        .into_iter()
        .find(|(name, _)| name == "decoder.int8.onnx")
        .expect("decoder path")
        .1;
    let wait_decoder = Instant::now() + Duration::from_secs(120);
    loop {
        if mirror.requests()[before_phase2..]
            .iter()
            .any(|r| r.path == decoder_path)
        {
            break;
        }
        if Instant::now() >= wait_decoder {
            panic!(
                "decoder request never reached the mock; requests={:#?}",
                mirror.requests()
            );
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let part = dir2.join("decoder.int8.onnx.part");
    let wait_part = Instant::now() + Duration::from_secs(30);
    loop {
        if let Ok(metadata) = std::fs::metadata(&part) {
            if metadata.len() > 0 {
                break;
            }
        }
        if Instant::now() >= wait_part {
            panic!(
                "decoder .part never grew before cancel; asset={:?}",
                asset_row(&engine2, FIRE_RED_ASSET)
            );
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    eprintln!("[phase2] decoder request in flight and .part grew; sending cancel");
    let _ = data(&call(
        &engine2,
        "assets.install",
        json!({"assetId": FIRE_RED_ASSET, "action": "cancel"}),
        "p2-cancel",
    ));
    let (state2, canceled_bytes, reason2) = wait_for_asset(
        &engine2,
        FIRE_RED_ASSET,
        "phase2-cancel",
        Duration::from_secs(60),
    );
    assert_eq!(state2, "cancelled", "cancel did not settle: {reason2:?}");
    let canceled_len = std::fs::metadata(&part)
        .expect("partial decoder after cancel")
        .len();
    assert!(
        canceled_len > 0 && canceled_len < decoder.size,
        "decoder .part after cancel must be partial: {canceled_len}/{}",
        decoder.size
    );
    assert!(
        dir2.join("decoder.int8.onnx.etag").is_file(),
        "decoder .etag must survive cancel for resume"
    );
    assert!(
        !dir2.join("decoder.int8.onnx").exists(),
        "decoder must not be finalized after cancel"
    );
    assert!(
        dir2.join("tokens.txt").is_file(),
        "tokens.txt should have finished before the decoder was cancelled"
    );
    eprintln!(
        "[phase2] cancelled: decoder .part={canceled_len} bytes, db bytes={canceled_bytes}"
    );

    mirror.clear_throttle("decoder.int8.onnx");
    let before_retry = mirror.requests().len();
    let mut retry_started = false;
    for attempt in 0..60 {
        let response = data(&call(
            &engine2,
            "assets.install",
            json!({"assetId": FIRE_RED_ASSET, "action": "retry"}),
            &format!("p2-retry-{attempt}"),
        ))
        .clone();
        if response["state"] == "downloading" {
            retry_started = true;
            break;
        }
        // The cancelled worker may still be releasing its in-memory download
        // slot after persisting `cancelled`; retry shortly.
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(retry_started, "retry did not start after cancel");
    let (state3, bytes3, reason3) =
        wait_for_asset(&engine2, FIRE_RED_ASSET, "phase2-retry", Duration::from_secs(300));
    assert_eq!(state3, "installed", "retry failed: {reason3:?}");
    assert_eq!(bytes3, resources::asset_total(def) as i64);
    let scan2 = data(&call(&engine2, "assets.scan", json!({}), "p2-scan")).clone();
    let fire2 = scan2
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["id"] == FIRE_RED_ASSET)
        .expect("fireRed in phase2 scan")
        .clone();
    eprintln!("[phase2] assets.scan fireRed={fire2}");
    assert_eq!(fire2["state"], "installed", "phase2 scan: {fire2}");
    assert_installed_files(&dir2, def);
    let retry_names = assert_clean_asset_dir(&dir2, def);
    eprintln!("[phase2] final files (no .part/.etag): {retry_names:?}");

    let retry_requests: Vec<RecordedRequest> = mirror
        .requests()
        .into_iter()
        .skip(before_retry)
        .collect();
    eprintln!("[phase2] retry mock requests ({}):", retry_requests.len());
    for request in &retry_requests {
        eprintln!(
            "[mock-retry] {} {} range={:?}",
            request.method, request.path, request.range
        );
    }
    let resume = retry_requests
        .iter()
        .find(|r| r.basename() == "decoder.int8.onnx" && r.range.is_some())
        .unwrap_or_else(|| {
            panic!("retry must resume decoder with Range; requests={retry_requests:#?}")
        });
    let expected_resume = format!("bytes={canceled_len}-");
    assert_eq!(
        resume.range.as_deref(),
        Some(expected_resume.as_str()),
        "retry resume offset must match cancelled .part: {resume:?}"
    );
    assert!(
        mirror.requests().iter().any(|r| r.range.is_some()),
        "no Range request observed in the whole run"
    );

    // The env guard restores SHENGJI_QA_ASSET_ORIGIN when this test returns.
    eprintln!("[mock] PASS: resume and cancel/retry verified against local mirror");
}

fn is_cjk(ch: char) -> bool {
    matches!(ch, '\u{4e00}'..='\u{9fff}')
}

fn normalized_chars(text: &str) -> Vec<char> {
    text.chars().filter(|ch| ch.is_alphanumeric()).collect()
}

fn lcs_len(a: &[char], b: &[char]) -> usize {
    let mut previous = vec![0usize; b.len() + 1];
    let mut current = vec![0usize; b.len() + 1];
    for ca in a {
        for (j, cb) in b.iter().enumerate() {
            current[j + 1] = if ca == cb {
                previous[j] + 1
            } else {
                current[j].max(previous[j + 1])
            };
        }
        std::mem::swap(&mut previous, &mut current);
    }
    previous[b.len()]
}

#[test]
#[ignore = "runs the real FireRedASR2 model on fixtures/review.wav"]
fn firered_real_asr_after_local_mirror_download() {
    let _serial = qa_lock();
    let cache = firered_cache_dir();
    let def = resources::asset_def(FIRE_RED_ASSET).expect("fireRed asset definition");
    assert_cache(&cache, def);

    let (engine, lab) = make_engine("assets-firered-asr");
    eprintln!("[asr] lab={}", lab.display());
    let dir = resources::asset_dir(&engine.models_root(), def);
    let source_lab = workspace().join("_qa_labs").join("assets-firered-mock");
    let source_dir = resources::asset_dir(&source_lab.join("Models"), def);
    let source_ready = def.files.iter().all(|file| {
        std::fs::metadata(source_dir.join(file.name))
            .map(|metadata| metadata.len() == file.size)
            .unwrap_or(false)
    });
    if source_ready {
        std::fs::create_dir_all(&dir).unwrap();
        for file in def.files {
            let source = source_dir.join(file.name);
            let target = dir.join(file.name);
            if target.exists() {
                let _ = std::fs::remove_file(&target);
            }
            if std::fs::hard_link(&source, &target).is_err() {
                std::fs::copy(&source, &target)
                    .unwrap_or_else(|e| panic!("copy {} -> {}: {e}", source.display(), target.display()));
            }
        }
        eprintln!(
            "[asr] hard-linked verified FireRed model from {}",
            source_dir.display()
        );
        mark_asset_installed(&engine, def, &dir);
    } else {
        eprintln!(
            "[asr] {} not ready; downloading FireRed through the local mock mirror",
            source_dir.display()
        );
        let mirror = MockMirror::start(cache.clone());
        let _origin = EnvGuard::set("SHENGJI_QA_ASSET_ORIGIN", &mirror.origin);
        let started = data(&call(
            &engine,
            "assets.install",
            json!({"assetId": FIRE_RED_ASSET, "action": "download"}),
            "asr-download",
        ))
        .clone();
        assert_eq!(started["state"], "downloading", "start: {started}");
        let (state, bytes, reason) =
            wait_for_asset(&engine, FIRE_RED_ASSET, "asr-download", Duration::from_secs(300));
        assert_eq!(state, "installed", "ASR setup download failed: {reason:?}");
        assert_eq!(bytes, resources::asset_total(def) as i64);
    }

    assert!(
        resources::fire_red_files(&engine.models_root()).is_some(),
        "asset_installed must see the FireRed model"
    );
    let scan = data(&call(&engine, "assets.scan", json!({}), "asr-scan")).clone();
    let fire = scan
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["id"] == FIRE_RED_ASSET)
        .expect("fireRed in assets.scan")
        .clone();
    eprintln!("[asr] assets.scan fireRed={fire}");
    assert_eq!(fire["state"], "installed", "scan: {fire}");
    assert_eq!(fire["bytes"], fire["total"]);

    let prefs = data(&call(
        &engine,
        "settings.models",
        json!({"model": FIRE_RED_ASSET}),
        "asr-model",
    ))
    .clone();
    assert_eq!(prefs["model"], FIRE_RED_ASSET, "preferences: {prefs}");

    let grant = engine.register_grant(&fixtures().join("review.wav"), "audio");
    let job = data(&call(
        &engine,
        "meeting.import",
        json!({"fileGrant": grant, "mode": "transcript"}),
        "asr-import",
    ))
    .clone();
    let job_id = job["id"].as_str().expect("job id").to_string();
    let meeting_id = job["meetingId"].as_str().expect("meeting id").to_string();
    assert_eq!(
        job["model"], FIRE_RED_ASSET,
        "import job must use FireRed: {job}"
    );
    eprintln!("[asr] import job_id={job_id} meeting_id={meeting_id} model={}", job["model"]);
    run_job_now(&engine, &job_id);
    let jobs = latest_job(&engine, &meeting_id);
    let done = jobs
        .as_array()
        .and_then(|rows| rows.iter().find(|j| j["id"].as_str() == Some(job_id.as_str())))
        .expect("job row");
    if done["stage"] != "complete" {
        eprintln!("[asr] job failed: {}", serde_json::to_string_pretty(done).unwrap());
    }
    assert_eq!(done["stage"], "complete", "FireRed ASR job: {done}");

    let detail = data(&call(
        &engine,
        "meeting.open",
        json!({"meetingId": meeting_id}),
        "asr-open",
    ))
    .clone();
    let version = detail["activeDoc"]["id"].as_str().unwrap_or("").to_string();
    assert!(!version.is_empty(), "no active doc: {detail}");
    assert_eq!(
        detail["activeDoc"]["model"], FIRE_RED_ASSET,
        "active doc model: {detail}"
    );
    let page = data(&call(
        &engine,
        "text.range",
        json!({"versionId": version, "offset": 0, "limit": 100}),
        "asr-range",
    ))
    .clone();
    let segs = page["items"].as_array().cloned().unwrap_or_default();
    eprintln!("[asr] FireRed segments ({}):", segs.len());
    for seg in &segs {
        eprintln!(
            "  #{} {}..{} speaker={:?} text={:?}",
            seg["ordinal"], seg["startMs"], seg["endMs"], seg["speakerId"], seg["display"]
        );
    }
    assert!(
        segs.len() >= 6,
        "expected at least 6 FireRed segments, got {}: {}",
        segs.len(),
        serde_json::to_string_pretty(&segs).unwrap()
    );

    let speakers: Vec<String> = detail["activeDoc"]["speakers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|speaker| speaker["name"].as_str().unwrap_or("").to_string())
        .collect();
    eprintln!("[asr] speakers: {speakers:?}");
    assert!(
        speakers.len() == 2,
        "expected 2 diarized speakers, got {speakers:?}"
    );

    let mut combined = String::new();
    for seg in &segs {
        let display = seg["display"].as_str().unwrap_or("");
        assert!(!display.trim().is_empty(), "empty FireRed segment: {seg}");
        assert!(
            display.chars().any(is_cjk),
            "FireRed segment has no Chinese text: {display:?}"
        );
        combined.push_str(display);
    }
    for phrase in ["音箱", "暖白色", "许宁", "周五", "寄出", "地址", "亮度降低一半"] {
        assert!(
            combined.contains(phrase),
            "FireRed transcript missing key phrase {phrase:?}: {combined}"
        );
    }

    let gold = SENSEVOICE_GOLD.join("");
    let fire_chars = normalized_chars(&combined);
    let gold_chars = normalized_chars(&gold);
    let lcs = lcs_len(&fire_chars, &gold_chars);
    let similarity = if fire_chars.is_empty() || gold_chars.is_empty() {
        0.0
    } else {
        2.0 * lcs as f64 / (fire_chars.len() + gold_chars.len()) as f64
    };
    eprintln!("[asr] FireRed transcript: {combined}");
    eprintln!("[asr] SenseVoice gold:     {gold}");
    eprintln!(
        "[asr] similarity vs SenseVoice gold: {similarity:.3} (fireRed chars={}, gold chars={}, lcs={lcs})",
        fire_chars.len(),
        gold_chars.len()
    );
    assert!(
        similarity >= 0.8,
        "FireRed transcript drifted from SenseVoice gold ({similarity:.3})\nFireRed: {combined}\nGold: {gold}"
    );

    let domain_segments: Vec<shengji_domain::Segment> =
        serde_json::from_value(Value::Array(segs.clone())).expect("deserialize transcript segments");
    let groups = shengji_engine::echo::paragraph_groups(&domain_segments);
    eprintln!("[asr] paragraph groups: {}", groups.len());
    for (index, group) in groups.iter().enumerate() {
        let text: String = group
            .iter()
            .map(|i| domain_segments[*i].display.as_str())
            .collect::<Vec<_>>()
            .join("");
        let speaker = domain_segments[group[0]]
            .speaker_id
            .clone()
            .unwrap_or_else(|| "none".into());
        eprintln!(
            "  paragraph {} speaker={} segments={:?} text={:?}",
            index + 1,
            speaker,
            group,
            text
        );
    }
    assert!(
        groups.len() >= 2,
        "expected at least 2 speaker paragraphs, got {}",
        groups.len()
    );
    eprintln!("[asr] PASS: FireRed ASR + diarization + paragraphs verified");
}

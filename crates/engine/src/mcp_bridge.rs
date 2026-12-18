//! Main-instance bridge for MCP tools that need the running desktop window
//! (spec `mcp.md` 1.5 / 4.2 / 4.3).
//!
//! The desktop process hosts a same-user local IPC endpoint (a Windows named
//! pipe). It publishes `Temp/mcp-bridge.json` with the pipe name, an
//! unguessable token, the library hash and the owning pid. MCP stdio
//! processes read that file, send one JSON line per call and receive one JSON
//! line back. The bridge only accepts the 3 L tools and (in write mode) the 18
//! M tools; everything else stays in the MCP process. No network listener is
//! opened and no path or secret is put in the bridge file beyond the library
//! hash.

use super::mcp_tools;
use super::{app_required, ToolError, ToolOutput};
use crate::service::Engine;
use parking_lot::Mutex;
use serde_json::{json, Value};
use shengji_domain::{codes, Fault};
use std::collections::HashSet;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize};
use std::sync::{mpsc, Arc, OnceLock};
use std::time::{Duration, Instant};

const BRIDGE_FILE_NAME: &str = "mcp-bridge.json";
const BRIDGE_VERSION: u32 = 1;
const MAX_REQUEST_BYTES: usize = 2_000_000;
const MAX_RESPONSE_BYTES: usize = 4_000_000;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

pub(crate) const APP_TIMEOUT_TEXT: &str = "声迹窗口超时。请在声迹确认当前状态，再重试。";
pub(crate) const APP_PROTOCOL_TEXT: &str = "声迹窗口返回了无效的 MCP 响应。";

// ---------------------------------------------------------------------------
// Shared state for the main instance (also readable by in-process L tools)
// ---------------------------------------------------------------------------

/// Main-window state that has no separate Engine field: the playback position
/// shown when no player is loaded yet. Actual playback state always comes
/// from `Engine::play_status`.
#[derive(Clone, Debug)]
pub(crate) struct UiState {
    pub pending_position_ms: i64,
}

impl Default for UiState {
    fn default() -> Self {
        Self {
            pending_position_ms: 0,
        }
    }
}

pub(crate) struct BridgeState {
    pub ui: Mutex<UiState>,
    pub testing_inputs: AtomicBool,
    pub capture_busy: AtomicBool,
    pub enroll_message: Mutex<Option<String>>,
    /// In-flight `remember_speaker_voice` / accepted voice-match learning
    /// threads; new recording/enrollment starts wait for them.
    pub voice_tasks: AtomicUsize,
}

impl Default for BridgeState {
    fn default() -> Self {
        Self {
            ui: Mutex::new(UiState::default()),
            testing_inputs: AtomicBool::new(false),
            capture_busy: AtomicBool::new(false),
            enroll_message: Mutex::new(None),
            voice_tasks: AtomicUsize::new(0),
        }
    }
}

pub(crate) fn state() -> &'static BridgeState {
    static STATE: OnceLock<BridgeState> = OnceLock::new();
    STATE.get_or_init(BridgeState::default)
}

// ---------------------------------------------------------------------------
// Identity
// ---------------------------------------------------------------------------

fn normalize_root(root: &Path) -> String {
    let absolute = if root.is_absolute() {
        root.to_path_buf()
    } else {
        std::env::current_dir().unwrap_or_default().join(root)
    };
    let canonical = std::fs::canonicalize(&absolute).unwrap_or(absolute);
    canonical
        .to_string_lossy()
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_ascii_lowercase()
}

/// Stable library identity (16 hex chars of SHA-256 over the canonical root).
pub(crate) fn library_hash(root: &Path) -> String {
    let digest = crate::util::sha256_bytes(normalize_root(root).as_bytes());
    digest[..16].to_string()
}

fn channel_name(engine: &Engine) -> &'static str {
    if engine.cfg.qa {
        "qa"
    } else {
        "release"
    }
}

#[cfg(windows)]
fn current_user_sid() -> Option<String> {
    use std::os::windows::process::CommandExt;
    let output = std::process::Command::new("whoami")
        .args(["/user", "/fo", "csv", "/nh"])
        .creation_flags(0x0800_0000)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    for token in text.split(|c: char| {
        c == '"' || c == ',' || c == ' ' || c == '\t' || c == '\r' || c == '\n'
    }) {
        let token = token.trim();
        if token.starts_with("S-") && token.len() > 4 {
            return Some(token.to_string());
        }
    }
    None
}

#[cfg(not(windows))]
fn current_user_sid() -> Option<String> {
    None
}

fn user_key() -> String {
    let raw = current_user_sid().unwrap_or_else(|| {
        format!(
            "{}\\{}",
            std::env::var("USERDOMAIN").unwrap_or_default(),
            std::env::var("USERNAME").unwrap_or_default()
        )
    });
    crate::util::sha256_bytes(raw.as_bytes())[..8].to_string()
}

fn random_hex(bytes: usize) -> String {
    let mut out = String::new();
    while out.len() < bytes * 2 {
        out.push_str(&uuid::Uuid::new_v4().simple().to_string());
    }
    out.truncate(bytes * 2);
    out
}

// ---------------------------------------------------------------------------
// Bridge file
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub(crate) struct BridgeInfo {
    pub version: u32,
    pub pipe: String,
    pub token: String,
    pub pid: u32,
    pub library: String,
    pub channel: String,
}

impl BridgeInfo {
    fn to_value(&self) -> Value {
        json!({
            "version": self.version,
            "transport": "pipe",
            "pipe": self.pipe,
            "token": self.token,
            "pid": self.pid,
            "library": self.library,
            "channel": self.channel,
        })
    }

    fn from_value(value: &Value) -> Option<Self> {
        let object = value.as_object()?;
        Some(Self {
            version: object.get("version")?.as_u64()? as u32,
            pipe: object.get("pipe")?.as_str()?.to_string(),
            token: object.get("token")?.as_str()?.to_string(),
            pid: object.get("pid")?.as_u64()? as u32,
            library: object.get("library")?.as_str()?.to_string(),
            channel: object.get("channel")?.as_str()?.to_string(),
        })
    }
}

pub(crate) fn bridge_file_path(engine: &Engine) -> PathBuf {
    engine.store.temp_dir().join(BRIDGE_FILE_NAME)
}

fn write_bridge_file(engine: &Engine, info: &BridgeInfo) -> Result<(), Fault> {
    let path = bridge_file_path(engine);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| Fault::new(codes::INTERNAL, format!("无法创建桥接目录：{e}")))?;
    }
    let tmp = path.with_extension("json.tmp");
    let bytes = serde_json::to_vec(&info.to_value())
        .map_err(|e| Fault::new(codes::INTERNAL, format!("无法序列化桥接信息：{e}")))?;
    std::fs::write(&tmp, &bytes)
        .map_err(|e| Fault::new(codes::INTERNAL, format!("无法写入桥接信息：{e}")))?;
    std::fs::rename(&tmp, &path)
        .or_else(|_| std::fs::write(&path, &bytes))
        .map_err(|e| Fault::new(codes::INTERNAL, format!("无法写入桥接信息：{e}")))?;
    restrict_bridge_file(&path);
    Ok(())
}

/// Restrict the bridge descriptor to the current user. The file lives in the
/// user library's Temp directory; the explicit DACL removes inherited ACEs
/// (so other local accounts cannot read the token).
fn restrict_bridge_file(path: &Path) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let Some(sid) = current_user_sid() else {
            return;
        };
        let grant = format!("*{sid}:F");
        let result = std::process::Command::new("icacls")
            .arg(path)
            .args(["/inheritance:r", "/grant:r"])
            .arg(&grant)
            // Keep the bridge descriptor readable by the current user only:
            // strip inherited SYSTEM / Administrators / OWNER RIGHTS ACEs.
            .args(["/remove:g", "*S-1-5-18", "*S-1-5-32-544", "*S-1-3-4"])
            .creation_flags(0x0800_0000)
            .output();
        match result {
            Ok(output) if output.status.success() => {}
            _ => {
                eprintln!("声迹 MCP 桥接：无法收紧桥接文件权限。");
            }
        }
    }
    #[cfg(not(windows))]
    {
        let _ = path;
    }
}

fn read_bridge_info(engine: &Engine) -> Result<BridgeInfo, ToolError> {
    let path = bridge_file_path(engine);
    let bytes = std::fs::read(&path).map_err(|_| app_required())?;
    let value: Value = serde_json::from_slice(&bytes).map_err(|_| app_required())?;
    let info = BridgeInfo::from_value(&value).ok_or_else(app_required)?;
    if info.version != BRIDGE_VERSION
        || info.pipe.is_empty()
        || info.pipe.len() > 120
        || !info
            .pipe
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        || info.token.len() < 32
    {
        return Err(app_required());
    }
    if info.library != library_hash(engine.root()) || info.channel != channel_name(engine) {
        return Err(app_required());
    }
    Ok(info)
}

// ---------------------------------------------------------------------------
// Start server (desktop main instance only)
// ---------------------------------------------------------------------------

fn started_libraries() -> &'static Mutex<HashSet<String>> {
    static STARTED: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    STARTED.get_or_init(|| Mutex::new(HashSet::new()))
}

/// Start the same-user local MCP bridge for the desktop main instance.
/// Safe to call more than once for the same library. A non-main engine is a
/// no-op.
pub fn start_bridge(engine: Arc<Engine>) -> Result<(), Fault> {
    if !engine.cfg.main_instance {
        return Ok(());
    }
    let lib = library_hash(engine.root());
    {
        let mut started = started_libraries().lock();
        if started.contains(&lib) {
            return Ok(());
        }
        started.insert(lib.clone());
    }
    #[cfg(windows)]
    {
        let result = start_bridge_windows(engine.clone());
        if result.is_err() {
            started_libraries().lock().remove(&lib);
        }
        return result;
    }
    #[cfg(not(windows))]
    {
        let _ = engine;
        Err(Fault::new(codes::UNSUPPORTED, "MCP 桥接仅支持 Windows。"))
    }
}

#[cfg(windows)]
fn start_bridge_windows(engine: Arc<Engine>) -> Result<(), Fault> {
    use std::sync::mpsc::channel;
    let lib = library_hash(engine.root());
    let user = user_key();
    let chan = channel_name(&engine);
    let nonce = random_hex(8);
    let pipe = format!("shengji-mcp-{user}-{}-{chan}-{nonce}", &lib[..8]);
    let token = random_hex(32);
    let pid = std::process::id();
    let info = BridgeInfo {
        version: BRIDGE_VERSION,
        pipe: pipe.clone(),
        token: token.clone(),
        pid,
        library: lib.clone(),
        channel: chan.to_string(),
    };
    let (ready_tx, ready_rx) = channel::<Result<(), String>>();
    let server_engine = engine.clone();
    let full_pipe = format!(r"\\.\pipe\{pipe}");
    std::thread::Builder::new()
        .name("sj-mcp-bridge".into())
        .spawn(move || {
            server_loop(server_engine, full_pipe, token, lib, chan.to_string(), ready_tx);
        })
        .map_err(|e| Fault::new(codes::INTERNAL, format!("无法启动 MCP 桥接线程：{e}")))?;
    match ready_rx.recv_timeout(Duration::from_secs(5)) {
        Ok(Ok(())) => {}
        Ok(Err(message)) => {
            return Err(Fault::new(
                codes::INTERNAL,
                format!("MCP 桥接命名管道创建失败：{message}"),
            ))
        }
        Err(_) => {
            return Err(Fault::new(
                codes::INTERNAL,
                "MCP 桥接启动超时。",
            ))
        }
    }
    write_bridge_file(&engine, &info)?;
    Ok(())
}

#[cfg(windows)]
fn server_loop(
    engine: Arc<Engine>,
    full_pipe: String,
    token: String,
    library: String,
    channel: String,
    ready: mpsc::Sender<Result<(), String>>,
) {
    let mut current = match winpipe::ServerPipe::create(&full_pipe) {
        Ok(pipe) => {
            let _ = ready.send(Ok(()));
            pipe
        }
        Err(message) => {
            let _ = ready.send(Err(message));
            return;
        }
    };
    loop {
        if !current.accept() {
            // Client went away before connecting; recreate the listener.
            match winpipe::ServerPipe::create(&full_pipe) {
                Ok(pipe) => current = pipe,
                Err(_) => std::thread::sleep(Duration::from_millis(50)),
            }
            continue;
        }
        // Pre-create the next instance so another client can connect while the
        // current request is being handled; requests still execute serially.
        let next = winpipe::ServerPipe::create(&full_pipe).ok();
        handle_connection(&engine, &current, &token, &library, &channel);
        current.disconnect();
        current = match next {
            Some(pipe) => pipe,
            None => match winpipe::ServerPipe::create(&full_pipe) {
                Ok(pipe) => pipe,
                Err(_) => {
                    std::thread::sleep(Duration::from_millis(50));
                    continue;
                }
            },
        };
    }
}

#[cfg(windows)]
fn handle_connection(
    engine: &Arc<Engine>,
    pipe: &winpipe::ServerPipe,
    token: &str,
    library: &str,
    channel: &str,
) {
    let request = match read_request(pipe) {
        Ok(Some(bytes)) => bytes,
        Ok(None) => return,
        Err(_) => {
            let _ = write_response(pipe, &bridge_error("INVALID_REQUEST", "Invalid request"));
            return;
        }
    };
    let response = process_request(engine, &request, token, library, channel);
    let _ = write_response(pipe, &response);
}

#[cfg(windows)]
fn read_request(pipe: &winpipe::ServerPipe) -> Result<Option<Vec<u8>>, ()> {
    let mut data: Vec<u8> = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        let read = match pipe.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => n,
            Err(_) => {
                if data.is_empty() {
                    return Ok(None);
                }
                return Err(());
            }
        };
        data.extend_from_slice(&chunk[..read]);
        if let Some(pos) = data.iter().position(|b| *b == b'\n') {
            data.truncate(pos);
            if data.last() == Some(&b'\r') {
                data.pop();
            }
            if data.len() > MAX_REQUEST_BYTES {
                return Err(());
            }
            return Ok(Some(data));
        }
        if data.len() > MAX_REQUEST_BYTES {
            return Err(());
        }
    }
    if data.is_empty() {
        return Ok(None);
    }
    if data.last() == Some(&b'\r') {
        data.pop();
    }
    if data.len() > MAX_REQUEST_BYTES {
        return Err(());
    }
    Ok(Some(data))
}

#[cfg(windows)]
fn write_response(pipe: &winpipe::ServerPipe, value: &Value) -> Result<(), String> {
    let mut line = serde_json::to_string(value).map_err(|e| e.to_string())?;
    line.push('\n');
    pipe.write_all(line.as_bytes())
}

fn bridge_error(code: &str, message: &str) -> Value {
    json!({"ok": false, "code": code, "error": message})
}

fn constant_time_eq(a: &str, b: &str) -> bool {
    let a = a.as_bytes();
    let b = b.as_bytes();
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

#[cfg(windows)]
fn process_request(
    engine: &Arc<Engine>,
    bytes: &[u8],
    expected_token: &str,
    expected_library: &str,
    expected_channel: &str,
) -> Value {
    let parsed: Result<Value, _> = serde_json::from_slice(bytes);
    let request: Value = match parsed {
        Ok(value) if value.is_object() => value,
        _ => return bridge_error("INVALID_REQUEST", "Invalid request"),
    };
    let object = request.as_object().expect("object checked");
    let token = object.get("token").and_then(|v| v.as_str()).unwrap_or("");
    if !constant_time_eq(token, expected_token) {
        return bridge_error("UNAUTHORIZED", super::APP_REQUIRED_TEXT);
    }
    let library = object
        .get("library")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let channel = object
        .get("channel")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    if library != expected_library || channel != expected_channel {
        return bridge_error("UNAUTHORIZED", super::APP_REQUIRED_TEXT);
    }
    let mode = object.get("mode").and_then(|v| v.as_str()).unwrap_or("");
    if mode != "readonly" && mode != "write" {
        return bridge_error("INVALID_REQUEST", "Invalid request");
    }
    let Some(tool) = object.get("tool").and_then(|v| v.as_str()) else {
        return bridge_error("UNKNOWN_TOOL", super::UNKNOWN_TOOL_TEXT);
    };
    let allowed = if mcp_tools::is_l_tool(tool) {
        true
    } else if mcp_tools::is_m_tool(tool) {
        mode == "write"
    } else {
        false
    };
    if !allowed {
        return bridge_error("UNKNOWN_TOOL", super::UNKNOWN_TOOL_TEXT);
    }
    let args = match object.get("arguments") {
        None => json!({}),
        Some(Value::Object(map)) => Value::Object(map.clone()),
        Some(_) => return bridge_error("INVALID_REQUEST", "Invalid request"),
    };
    let started = Instant::now();
    match mcp_tools::call_main_tool(engine, tool, &args, mode) {
        Ok(ToolOutput::Structured(value)) => json!({"ok": true, "output": value}),
        Ok(ToolOutput::Text(text)) => json!({"ok": true, "output": {"text": text}}),
        Err(error) => {
            // Diagnostics carry only the tool name and elapsed time; never
            // arguments, transcript text, paths or provider data.
            eprintln!(
                "声迹 MCP 桥接：{tool} 失败（{} ms）",
                started.elapsed().as_millis()
            );
            let code = if error.message == super::APP_REQUIRED_TEXT {
                "APP_REQUIRED"
            } else if error.message == APP_TIMEOUT_TEXT {
                "APP_TIMEOUT"
            } else {
                "TOOL_ERROR"
            };
            bridge_error(code, &error.message)
        }
    }
}

// ---------------------------------------------------------------------------
// Client (MCP stdio process)
// ---------------------------------------------------------------------------

enum ForwardFailure {
    Unavailable,
    Protocol,
}

pub(crate) fn forward(
    engine: &Arc<Engine>,
    tool: &str,
    args: &Value,
    read_only: bool,
) -> Result<Value, ToolError> {
    forward_with_timeout(engine, tool, args, read_only, CONNECT_TIMEOUT)
}

pub(crate) fn forward_with_timeout(
    engine: &Arc<Engine>,
    tool: &str,
    args: &Value,
    read_only: bool,
    timeout: Duration,
) -> Result<Value, ToolError> {
    forward_request(
        engine,
        tool,
        args,
        if read_only { "readonly" } else { "write" },
        timeout,
    )
}

pub(crate) fn forward_request(
    engine: &Arc<Engine>,
    tool: &str,
    args: &Value,
    mode: &str,
    timeout: Duration,
) -> Result<Value, ToolError> {
    let info = read_bridge_info(engine)?;
    let request = json!({
        "token": info.token,
        "tool": tool,
        "arguments": args,
        "mode": mode,
        "library": info.library,
        "channel": info.channel,
    });
    let mut line = serde_json::to_string(&request)
        .map_err(|_| ToolError::new(APP_PROTOCOL_TEXT))?;
    line.push('\n');
    let pipe = info.pipe.clone();
    let (tx, rx) = mpsc::channel::<Result<String, ForwardFailure>>();
    let spawned = std::thread::Builder::new()
        .name("sj-mcp-forward".into())
        .spawn(move || {
            let result = (|| -> Result<String, ForwardFailure> {
                let mut file = connect_pipe(&pipe).map_err(|_| ForwardFailure::Unavailable)?;
                file.write_all(line.as_bytes())
                    .map_err(|_| ForwardFailure::Unavailable)?;
                file.flush().map_err(|_| ForwardFailure::Unavailable)?;
                read_line_bounded(&mut file, MAX_RESPONSE_BYTES)
                    .map_err(|_| ForwardFailure::Protocol)
            })();
            let _ = tx.send(result);
        });
    if spawned.is_err() {
        return Err(app_required());
    }
    match rx.recv_timeout(timeout) {
        Ok(Ok(text)) => parse_bridge_response(&text),
        Ok(Err(ForwardFailure::Unavailable)) => Err(app_required()),
        Ok(Err(ForwardFailure::Protocol)) => Err(ToolError::new(APP_PROTOCOL_TEXT)),
        Err(_) => Err(ToolError::new(APP_TIMEOUT_TEXT)),
    }
}

#[cfg(windows)]
fn connect_pipe(pipe: &str) -> std::io::Result<std::fs::File> {
    let target = format!(r"\\.\pipe\{pipe}");
    let mut last: Option<std::io::Error> = None;
    for attempt in 0..6 {
        match std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&target)
        {
            Ok(file) => return Ok(file),
            Err(error) => {
                last = Some(error);
                let delay = if attempt < 3 { 15 } else { 40 };
                std::thread::sleep(Duration::from_millis(delay));
            }
        }
    }
    Err(last.unwrap_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, "pipe")))
}

#[cfg(not(windows))]
fn connect_pipe(_pipe: &str) -> std::io::Result<std::fs::File> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "named pipes are Windows-only",
    ))
}

fn read_line_bounded(file: &mut std::fs::File, limit: usize) -> std::io::Result<String> {
    let mut data: Vec<u8> = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        let read = file.read(&mut chunk)?;
        if read == 0 {
            break;
        }
        data.extend_from_slice(&chunk[..read]);
        if data.contains(&b'\n') {
            break;
        }
        if data.len() > limit {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "bridge response too large",
            ));
        }
    }
    if data.is_empty() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::UnexpectedEof,
            "empty bridge response",
        ));
    }
    if data.len() > limit {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "bridge response too large",
        ));
    }
    Ok(String::from_utf8_lossy(&data).into_owned())
}

fn parse_bridge_response(text: &str) -> Result<Value, ToolError> {
    let value: Value =
        serde_json::from_str(text.trim()).map_err(|_| ToolError::new(APP_PROTOCOL_TEXT))?;
    let Some(object) = value.as_object() else {
        return Err(ToolError::new(APP_PROTOCOL_TEXT));
    };
    let ok = object
        .get("ok")
        .and_then(|v| v.as_bool())
        .ok_or_else(|| ToolError::new(APP_PROTOCOL_TEXT))?;
    if ok {
        let output = object.get("output").cloned().unwrap_or(Value::Null);
        if !output.is_object() {
            return Err(ToolError::new(APP_PROTOCOL_TEXT));
        }
        return Ok(output);
    }
    let code = object
        .get("code")
        .and_then(|v| v.as_str())
        .unwrap_or("TOOL_ERROR");
    let message = object
        .get("error")
        .and_then(|v| v.as_str())
        .unwrap_or(APP_PROTOCOL_TEXT);
    match code {
        "UNAUTHORIZED" | "APP_REQUIRED" => Err(app_required()),
        "APP_TIMEOUT" => Err(ToolError::new(APP_TIMEOUT_TEXT)),
        "APP_PROTOCOL" => Err(ToolError::new(APP_PROTOCOL_TEXT)),
        "UNKNOWN_TOOL" => Err(ToolError::new(message)),
        _ => Err(ToolError::new(message)),
    }
}

// ---------------------------------------------------------------------------
// Windows named pipe FFI (server side only; the client uses std::fs::File)
// ---------------------------------------------------------------------------

#[cfg(windows)]
mod winpipe {
    use std::ffi::c_void;

    type Handle = *mut c_void;
    type Bool = i32;
    type Dword = u32;

    const PIPE_ACCESS_DUPLEX: u32 = 0x0000_0003;
    const PIPE_TYPE_BYTE: u32 = 0x0000_0000;
    const PIPE_READMODE_BYTE: u32 = 0x0000_0000;
    const PIPE_WAIT: u32 = 0x0000_0000;
    const PIPE_REJECT_REMOTE_CLIENTS: u32 = 0x0000_0008;
    const PIPE_UNLIMITED_INSTANCES: u32 = 255;
    const ERROR_PIPE_CONNECTED: u32 = 535;

    #[link(name = "kernel32")]
    extern "system" {
        fn CreateNamedPipeW(
            pipe_name: *const u16,
            open_mode: u32,
            pipe_mode: u32,
            max_instances: u32,
            out_buffer_size: u32,
            in_buffer_size: u32,
            default_timeout: u32,
            security_attributes: *mut c_void,
        ) -> Handle;
        fn ConnectNamedPipe(handle: Handle, overlapped: *mut c_void) -> Bool;
        fn DisconnectNamedPipe(handle: Handle) -> Bool;
        fn ReadFile(
            handle: Handle,
            buffer: *mut c_void,
            bytes_to_read: u32,
            bytes_read: *mut Dword,
            overlapped: *mut c_void,
        ) -> Bool;
        fn WriteFile(
            handle: Handle,
            buffer: *const c_void,
            bytes_to_write: u32,
            bytes_written: *mut Dword,
            overlapped: *mut c_void,
        ) -> Bool;
        fn CloseHandle(handle: Handle) -> Bool;
        fn GetLastError() -> Dword;
    }

    pub struct ServerPipe {
        handle: Handle,
    }

    impl ServerPipe {
        pub fn create(full_name: &str) -> Result<Self, String> {
            let wide: Vec<u16> = full_name
                .encode_utf16()
                .chain(std::iter::once(0))
                .collect();
            let handle = unsafe {
                CreateNamedPipeW(
                    wide.as_ptr(),
                    PIPE_ACCESS_DUPLEX,
                    PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                    PIPE_UNLIMITED_INSTANCES,
                    64 * 1024,
                    64 * 1024,
                    0,
                    std::ptr::null_mut(),
                )
            };
            if handle.is_null() || handle as isize == -1 {
                return Err(format!("错误码 {}", unsafe { GetLastError() }));
            }
            Ok(Self { handle })
        }

        pub fn accept(&self) -> bool {
            let ok = unsafe { ConnectNamedPipe(self.handle, std::ptr::null_mut()) };
            if ok != 0 {
                return true;
            }
            unsafe { GetLastError() == ERROR_PIPE_CONNECTED }
        }

        pub fn read(&self, buffer: &mut [u8]) -> Result<usize, String> {
            let mut read: Dword = 0;
            let ok = unsafe {
                ReadFile(
                    self.handle,
                    buffer.as_mut_ptr() as *mut c_void,
                    buffer.len() as u32,
                    &mut read,
                    std::ptr::null_mut(),
                )
            };
            if ok == 0 {
                return Err(format!("读取错误 {}", unsafe { GetLastError() }));
            }
            Ok(read as usize)
        }

        pub fn write_all(&self, mut data: &[u8]) -> Result<(), String> {
            while !data.is_empty() {
                let mut written: Dword = 0;
                let ok = unsafe {
                    WriteFile(
                        self.handle,
                        data.as_ptr() as *const c_void,
                        data.len() as u32,
                        &mut written,
                        std::ptr::null_mut(),
                    )
                };
                if ok == 0 {
                    return Err(format!("写入错误 {}", unsafe { GetLastError() }));
                }
                if written == 0 {
                    return Err("写入 0 字节".to_string());
                }
                data = &data[written as usize..];
            }
            Ok(())
        }

        pub fn disconnect(&self) {
            unsafe {
                let _ = DisconnectNamedPipe(self.handle);
            }
        }
    }

    impl Drop for ServerPipe {
        fn drop(&mut self) {
            unsafe {
                let _ = CloseHandle(self.handle);
            }
        }
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use crate::service::{Engine, EngineConfig};
    use serde_json::json;
    use std::path::PathBuf;
    use std::time::Duration;

    fn client_engine() -> (tempfile::TempDir, Arc<Engine>) {
        let dir = tempfile::tempdir().unwrap();
        let engine = Engine::new(EngineConfig {
            data_root: dir.path().to_path_buf(),
            resources_dir: None,
            exe_path: PathBuf::from("shengji.exe"),
            qa: true,
            main_instance: false,
            enable_scheduler: false,
        })
        .unwrap();
        (dir, engine)
    }

    fn test_pipe(prefix: &str) -> String {
        let nonce = uuid::Uuid::new_v4().simple().to_string();
        format!("shengji-mcp-test-{prefix}-{}", &nonce[..12])
    }

    fn write_test_bridge(client: &Arc<Engine>, pipe: &str) {
        let info = BridgeInfo {
            version: BRIDGE_VERSION,
            pipe: pipe.to_string(),
            token: "a".repeat(64),
            pid: std::process::id(),
            library: library_hash(client.root()),
            channel: channel_name(client).to_string(),
        };
        write_bridge_file(client, &info).unwrap();
    }

    fn spawn_dummy_server(
        pipe: &str,
        response: &'static str,
        delay: Duration,
    ) -> std::thread::JoinHandle<()> {
        let full = format!(r"\\.\pipe\{pipe}");
        let (ready_tx, ready_rx) = mpsc::channel::<()>();
        let handle = std::thread::spawn(move || {
            let listener = winpipe::ServerPipe::create(&full).expect("create dummy pipe");
            let _ = ready_tx.send(());
            if listener.accept() {
                let mut buf = [0u8; 8192];
                let _ = listener.read(&mut buf);
                std::thread::sleep(delay);
                let _ = listener.write_all(response.as_bytes());
                listener.disconnect();
            }
        });
        ready_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        handle
    }

    #[test]
    fn forwards_timeout_protocol_and_unavailable_errors() {
        let (_dir, client) = client_engine();
        // No bridge descriptor at all -> APP_REQUIRED.
        let error = forward_with_timeout(
            &client,
            "get_live_recording",
            &json!({}),
            false,
            Duration::from_millis(200),
        )
        .unwrap_err();
        assert_eq!(error.message, super::super::APP_REQUIRED_TEXT);

        // Descriptor exists but no pipe server is listening -> APP_REQUIRED.
        let missing_pipe = test_pipe("missing");
        write_test_bridge(&client, &missing_pipe);
        let error = forward_with_timeout(
            &client,
            "get_live_recording",
            &json!({}),
            false,
            Duration::from_secs(2),
        )
        .unwrap_err();
        assert_eq!(error.message, super::super::APP_REQUIRED_TEXT);

        // A slow main window -> APP_TIMEOUT, then the delayed reply is ignored.
        let slow_pipe = test_pipe("slow");
        write_test_bridge(&client, &slow_pipe);
        let server = spawn_dummy_server(
            &slow_pipe,
            "{\"ok\":true,\"output\":{\"phase\":\"idle\"}}\n",
            Duration::from_millis(450),
        );
        let error = forward_with_timeout(
            &client,
            "get_live_recording",
            &json!({}),
            false,
            Duration::from_millis(120),
        )
        .unwrap_err();
        assert_eq!(error.message, APP_TIMEOUT_TEXT);
        let _ = server.join();

        // Broken JSON from the main window -> APP_PROTOCOL.
        let broken_pipe = test_pipe("broken");
        write_test_bridge(&client, &broken_pipe);
        let server = spawn_dummy_server(&broken_pipe, "not-json\n", Duration::ZERO);
        let error = forward_with_timeout(
            &client,
            "get_live_recording",
            &json!({}),
            false,
            Duration::from_secs(2),
        )
        .unwrap_err();
        assert_eq!(error.message, APP_PROTOCOL_TEXT);
        let _ = server.join();

        // Non-object structuredContent -> APP_PROTOCOL.
        let scalar_pipe = test_pipe("scalar");
        write_test_bridge(&client, &scalar_pipe);
        let server = spawn_dummy_server(
            &scalar_pipe,
            "{\"ok\":true,\"output\":\"text\"}\n",
            Duration::ZERO,
        );
        let error = forward_with_timeout(
            &client,
            "get_live_recording",
            &json!({}),
            false,
            Duration::from_secs(2),
        )
        .unwrap_err();
        assert_eq!(error.message, APP_PROTOCOL_TEXT);
        let _ = server.join();
    }
}

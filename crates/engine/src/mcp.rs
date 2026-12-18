//! MCP stdio entry for `Shengji.exe --meeting-mcp` and `--glossary-mcp`.
//!
//! The wire contract lives in `docs/specs/mcp.md`. This module owns the
//! JSON-RPC 2.0 loop, the embedded tool schemas (the three `09-data` JSON
//! files copied verbatim into `assets/mcp`), error envelopes, and the small
//! amount of process bootstrap needed by the QA compatibility path. Tool
//! implementations live in the sibling `mcp_tools` module.
//!
//! stdout is reserved for protocol responses; diagnostics go to stderr.

use crate::service::Engine;
use serde_json::{json, Value};
use shengji_domain::Fault;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[path = "mcp_tools.rs"]
mod mcp_tools;

#[path = "mcp_bridge.rs"]
mod mcp_bridge;

pub use mcp_bridge::start_bridge;

const MEETING_TOOLS_JSON: &str = include_str!("../assets/mcp/meeting.tools.json");
const READONLY_TOOLS_JSON: &str = include_str!("../assets/mcp/readonly.tools.json");
const GLOSSARY_TOOLS_JSON: &str = include_str!("../assets/mcp/glossary.tools.json");

const MAX_LINE_BYTES: usize = 2_000_000;
const DEFAULT_PROTOCOL_VERSION: &str = "2025-11-25";
const SUPPORTED_PROTOCOL_VERSIONS: [&str; 4] = [
    "2025-11-25",
    "2025-06-18",
    "2025-03-26",
    "2024-11-05",
];
pub(crate) const UNKNOWN_TOOL_TEXT: &str = "未知的声迹工具。";
pub(crate) const APP_REQUIRED_TEXT: &str = "没有可用的声迹窗口。请打开使用这个录音库的声迹。";

/// The 21 read-only tools (same order as `readonly.tools.json`). Used for the
/// second authorization layer on `tools/call`.
const READONLY_TOOL_NAMES: [&str; 21] = [
    "list_meetings",
    "get_meeting",
    "get_meeting_transcript",
    "get_transcript_replacement_preview",
    "get_meeting_summary",
    "get_meeting_timeline",
    "get_meeting_audio",
    "get_meeting_statistics",
    "get_multi_meeting_context",
    "get_summary_settings",
    "list_summary_skills",
    "get_meeting_glossary",
    "get_live_recording",
    "list_voice_profiles",
    "get_archive_settings",
    "get_post_meeting_job",
    "get_recording_preflight",
    "get_self_voice_enrollment",
    "get_meeting_speakers",
    "get_recording_shortcut",
    "list_glossary_imports",
];

#[derive(Debug, Clone)]
pub(crate) struct ToolError {
    pub(crate) message: String,
}

impl ToolError {
    pub(crate) fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

pub(crate) enum ToolOutput {
    Structured(Value),
    /// Text-only result, used by the standalone glossary entry.
    Text(String),
}

pub(crate) type ToolResult = Result<ToolOutput, ToolError>;

// ---------------------------------------------------------------------------
// Argument helpers shared with `mcp_tools`
// ---------------------------------------------------------------------------

pub(crate) fn missing(key: &str) -> ToolError {
    ToolError::new(format!("缺少有效的 {key}。"))
}

/// Required non-empty string: missing, null, non-string or blank all produce
/// `缺少有效的 <key>。`.
pub(crate) fn req_string(args: &Value, key: &str) -> Result<String, ToolError> {
    match args.get(key) {
        Some(Value::String(s)) if !s.trim().is_empty() => Ok(s.clone()),
        _ => Err(missing(key)),
    }
}

/// Required string that may legitimately be empty (`replacement`, `title`,
/// `text`, `instructions`, `search` are validated by their own tool rules).
pub(crate) fn req_string_raw(args: &Value, key: &str) -> Result<String, ToolError> {
    match args.get(key) {
        Some(Value::String(s)) => Ok(s.clone()),
        _ => Err(missing(key)),
    }
}

pub(crate) fn opt_string(args: &Value, key: &str) -> Result<Option<String>, ToolError> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.clone())),
        Some(_) => Err(ToolError::new(format!("参数 {key} 必须是字符串。"))),
    }
}

pub(crate) fn opt_bool(args: &Value, key: &str, default: bool) -> Result<bool, ToolError> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(Value::Bool(v)) => Ok(*v),
        Some(_) => Err(ToolError::new(format!("参数 {key} 必须是布尔值。"))),
    }
}

pub(crate) fn opt_int(args: &Value, key: &str) -> Result<Option<i64>, ToolError> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Number(n)) => n
            .as_i64()
            .map(Some)
            .ok_or_else(|| ToolError::new(format!("参数 {key} 必须是整数。"))),
        Some(_) => Err(ToolError::new(format!("参数 {key} 必须是整数。"))),
    }
}

pub(crate) fn opt_str_array(args: &Value, key: &str) -> Result<Option<Vec<String>>, ToolError> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Array(items)) => {
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                match item {
                    Value::String(s) => out.push(s.clone()),
                    _ => {
                        return Err(ToolError::new(format!(
                            "参数 {key} 必须是字符串数组。"
                        )))
                    }
                }
            }
            Ok(Some(out))
        }
        Some(_) => Err(ToolError::new(format!("参数 {key} 必须是字符串数组。"))),
    }
}

/// Only a JSON boolean `true` counts as confirmation.
pub(crate) fn confirm_is_true(args: &Value, key: &str) -> bool {
    matches!(args.get(key), Some(Value::Bool(true)))
}

pub(crate) fn confirm_external(args: &Value) -> bool {
    confirm_is_true(args, "confirm_external")
}

/// `offset` / `limit` defaults. They are clamped by the tool after `total` is
/// known (`offset` to `[0,total]`, `limit` to `[1,100]`).
pub(crate) fn pagination_args(args: &Value) -> Result<(i64, i64), ToolError> {
    let offset = opt_int(args, "offset")?.unwrap_or(0);
    let limit = opt_int(args, "limit")?.unwrap_or(25);
    Ok((offset, limit))
}

pub(crate) fn clamp_page(total: usize, offset: i64, limit: i64) -> (usize, usize, usize) {
    let total_i = total as i64;
    let offset = offset.clamp(0, total_i) as usize;
    let limit = limit.clamp(1, 100) as usize;
    let end = (offset + limit).min(total);
    (offset, limit, end)
}

pub(crate) fn parse_uuid(value: &str, field: &str) -> Result<String, ToolError> {
    match uuid::Uuid::parse_str(value.trim()) {
        Ok(id) => Ok(id.to_string().to_uppercase()),
        Err(_) => Err(ToolError::new(format!("{field} 必须是有效的 UUID。"))),
    }
}

pub(crate) fn meeting_id_arg(args: &Value) -> Result<String, ToolError> {
    let raw = req_string(args, "meeting_id")?;
    parse_uuid(&raw, "meeting_id")
}

/// Default model: installed FireRed, otherwise SenseVoice. Explicit values are
/// restricted to `fireRed`/`senseVoice`/`qwen`.
pub(crate) fn model_arg(engine: &Engine, args: &Value) -> Result<shengji_domain::Model, ToolError> {
    use shengji_domain::Model;
    match args.get("model") {
        None | Some(Value::Null) => {
            if crate::resources::fire_red_files(&engine.models_root()).is_some() {
                Ok(Model::FireRed)
            } else {
                Ok(Model::SenseVoice)
            }
        }
        Some(Value::String(s)) => {
            Model::parse(s.trim()).ok_or_else(|| ToolError::new("转写模型无效。"))
        }
        Some(_) => Err(ToolError::new("转写模型无效。")),
    }
}

pub(crate) fn app_required() -> ToolError {
    ToolError::new(APP_REQUIRED_TEXT)
}

pub(crate) fn unknown_tool() -> ToolError {
    ToolError::new(UNKNOWN_TOOL_TEXT)
}

// ---------------------------------------------------------------------------
// Protocol server
// ---------------------------------------------------------------------------

struct Server {
    engine: Arc<Engine>,
    read_only: bool,
    glossary_only: bool,
    initialized: bool,
}

impl Server {
    fn new(engine: Arc<Engine>, read_only: bool, glossary_only: bool) -> Self {
        Self {
            engine,
            read_only,
            glossary_only,
            initialized: false,
        }
    }

    fn tool_defs(&self) -> Value {
        let raw = if self.glossary_only {
            GLOSSARY_TOOLS_JSON
        } else if self.read_only {
            READONLY_TOOLS_JSON
        } else {
            MEETING_TOOLS_JSON
        };
        serde_json::from_str::<Value>(raw).unwrap_or_else(|_| json!([]))
    }

    fn initialize_result(&self, params: Option<&Value>) -> Value {
        let requested = params
            .and_then(|p| p.get("protocolVersion"))
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let version = if SUPPORTED_PROTOCOL_VERSIONS.contains(&requested) {
            requested
        } else {
            DEFAULT_PROTOCOL_VERSION
        };
        let name = if self.glossary_only {
            "shengji-glossary"
        } else {
            "shengji"
        };
        json!({
            "protocolVersion": version,
            "serverInfo": {"name": name, "version": "1.0.0"},
            "capabilities": {"tools": {}}
        })
    }

    /// Handle one decoded request/notification. Returns the JSON-RPC response
    /// when one is due; notifications return `None`.
    fn handle(&mut self, method: &str, params: Option<&Value>, id: Option<Value>) -> Option<Value> {
        if method == "notifications/initialized" {
            if id.is_none() {
                self.initialized = true;
                return None;
            }
            // With an id it is treated like any other method: -32002 before
            // initialization, -32601 afterwards.
            let id = id.unwrap();
            return Some(if !self.initialized {
                rpc_error(id, -32002, "Server not initialized")
            } else {
                rpc_error(id, -32601, "Method not found")
            });
        }
        // Every other message without a valid id is a notification and is
        // silently ignored (must not execute or reply).
        let id = id?;
        match method {
            "initialize" => Some(rpc_ok(id, self.initialize_result(params))),
            "ping" => Some(rpc_ok(id, json!({}))),
            "tools/list" => {
                if !self.initialized {
                    return Some(rpc_error(id, -32002, "Server not initialized"));
                }
                Some(rpc_ok(id, json!({"tools": self.tool_defs()})))
            }
            "tools/call" => {
                if !self.initialized {
                    return Some(rpc_error(id, -32002, "Server not initialized"));
                }
                Some(self.tools_call(id, params))
            }
            _ => Some(if !self.initialized {
                rpc_error(id, -32002, "Server not initialized")
            } else {
                rpc_error(id, -32601, "Method not found")
            }),
        }
    }

    fn tools_call(&self, id: Value, params: Option<&Value>) -> Value {
        let name = params
            .and_then(|p| p.get("name"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let raw_args = params
            .and_then(|p| p.get("arguments"))
            .cloned()
            .unwrap_or_else(|| json!({}));
        let args = if raw_args.is_object() {
            raw_args
        } else {
            json!({})
        };
        let outcome = if self.glossary_only {
            if name != "import_meeting_glossary" {
                Err(unknown_tool())
            } else {
                mcp_tools::call(&self.engine, &name, &args, true)
            }
        } else if self.read_only && !READONLY_TOOL_NAMES.contains(&name.as_str()) {
            Err(unknown_tool())
        } else {
            mcp_tools::call_with_mode(&self.engine, &name, &args, false, self.read_only)
        };
        match outcome {
            Ok(ToolOutput::Structured(value)) => {
                let text = serde_json::to_string(&value).unwrap_or_else(|_| "{}".to_string());
                rpc_ok(
                    id,
                    json!({
                        "content": [{"type": "text", "text": text}],
                        "structuredContent": value
                    }),
                )
            }
            Ok(ToolOutput::Text(text)) => rpc_ok(
                id,
                json!({"content": [{"type": "text", "text": text}]}),
            ),
            Err(error) => rpc_ok(
                id,
                json!({
                    "isError": true,
                    "content": [{"type": "text", "text": error.message}]
                }),
            ),
        }
    }

    /// Parse and process one raw input line (without its trailing newline).
    fn process_line(&mut self, bytes: &[u8]) -> Option<Value> {
        if bytes.len() > MAX_LINE_BYTES {
            return Some(rpc_error(
                Value::Null,
                -32700,
                "Invalid JSON-RPC message",
            ));
        }
        let Ok(text) = std::str::from_utf8(bytes) else {
            return Some(rpc_error(
                Value::Null,
                -32700,
                "Invalid JSON-RPC message",
            ));
        };
        let value: Value = match serde_json::from_str(text) {
            Ok(value) => value,
            Err(_) => {
                return Some(rpc_error(
                    Value::Null,
                    -32700,
                    "Invalid JSON-RPC message",
                ))
            }
        };
        let Some(object) = value.as_object() else {
            return Some(rpc_error(
                Value::Null,
                -32700,
                "Invalid JSON-RPC message",
            ));
        };
        let method = object.get("method").and_then(|v| v.as_str());
        let jsonrpc_ok = object.get("jsonrpc").and_then(|v| v.as_str()) == Some("2.0");
        let Some(method) = method else {
            return Some(rpc_error(Value::Null, -32600, "Invalid request"));
        };
        if !jsonrpc_ok {
            return Some(rpc_error(Value::Null, -32600, "Invalid request"));
        }
        // Only string and number ids are echoed; null/missing/other ids mean
        // "notification".
        let id = match object.get("id") {
            Some(Value::String(_)) | Some(Value::Number(_)) => object.get("id").cloned(),
            _ => None,
        };
        self.handle(method, object.get("params"), id)
    }
}

fn rpc_ok(id: Value, result: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "result": result})
}

fn rpc_error(id: Value, code: i64, message: &str) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {"code": code, "message": message}
    })
}

fn write_response(writer: &mut impl Write, value: &Value) -> std::io::Result<()> {
    let mut line = serde_json::to_string(value).unwrap_or_else(|_| "{}".to_string());
    line.push('\n');
    writer.write_all(line.as_bytes())?;
    writer.flush()
}

// ---------------------------------------------------------------------------
// QA compatibility bootstrap
// ---------------------------------------------------------------------------

fn default_data_root() -> PathBuf {
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        PathBuf::from(local).join("Shengji")
    } else {
        PathBuf::from("Shengji")
    }
}

fn norm_path(path: &Path) -> String {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir().unwrap_or_default().join(path)
    };
    let canonical = std::fs::canonicalize(&absolute).unwrap_or(absolute);
    canonical
        .to_string_lossy()
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_ascii_lowercase()
}

/// A memory of whether a directory directly contains Mac-format meeting
/// folders (`<UUID>/meeting.json`).
fn has_mac_meeting_dirs(root: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(root) else {
        return false;
    };
    for entry in entries.filter_map(|e| e.ok()) {
        let name = entry.file_name().to_string_lossy().to_string();
        if name.len() != 36 || name.chars().filter(|c| *c == '-').count() != 4 {
            continue;
        }
        if uuid::Uuid::parse_str(&name).is_err() {
            continue;
        }
        let path = entry.path();
        if path.is_dir() && path.join("meeting.json").is_file() {
            return true;
        }
    }
    false
}

/// QA-only compatibility: when the smoke script copies a Mac library directly
/// into a disposable `--test-library` root, import it before serving. Never
/// runs against the production library, never over a library that already has
/// Windows meetings, and never for the glossary-only entry.
fn maybe_auto_import(engine: &Arc<Engine>) -> Result<(), Fault> {
    if !engine.cfg.qa {
        return Ok(());
    }
    let root = engine.root().to_path_buf();
    let root_norm = norm_path(&root);
    let default_norm = norm_path(&default_data_root());
    if root_norm == default_norm || root_norm.starts_with(&format!("{default_norm}\\")) {
        return Ok(());
    }
    let meetings: i64 = engine.store.read(|conn| {
        conn.query_row("SELECT count(*) FROM meetings", [], |r| r.get(0))
            .map_err(crate::util::db_fault)
    })?;
    if meetings > 0 {
        return Ok(());
    }
    if !has_mac_meeting_dirs(&root) {
        return Ok(());
    }
    match crate::import::run(engine.store.as_ref(), &root, false, None) {
        Ok(migration) => {
            eprintln!(
                "声迹 MCP：检测到 Mac 资料库，已自动导入 {} 场会议。",
                migration.created.len()
            );
            Ok(())
        }
        Err(fault) => Err(Fault::new(
            &fault.code.clone(),
            format!("自动导入 Mac 资料失败：{}", fault.message),
        )),
    }
}

// ---------------------------------------------------------------------------
// Entry point
// ---------------------------------------------------------------------------

pub fn serve(
    engine: Arc<Engine>,
    read_only: bool,
    glossary_only: bool,
) -> Result<(), Fault> {
    if !glossary_only {
        maybe_auto_import(&engine)?;
    }
    let mut server = Server::new(engine, read_only, glossary_only);
    let stdin = std::io::stdin();
    let mut reader = BufReader::new(stdin.lock());
    let stdout = std::io::stdout();
    let mut writer = stdout.lock();
    loop {
        let mut line: Vec<u8> = Vec::new();
        let mut too_long = false;
        let mut eof = false;
        loop {
            let available = match reader.fill_buf() {
                Ok(bytes) => bytes,
                Err(_) => {
                    eof = true;
                    break;
                }
            };
            if available.is_empty() {
                eof = true;
                break;
            }
            if let Some(pos) = available.iter().position(|b| *b == b'\n') {
                let chunk = &available[..pos];
                if line.len() + chunk.len() > MAX_LINE_BYTES {
                    too_long = true;
                    line.clear();
                } else if !too_long {
                    line.extend_from_slice(chunk);
                }
                reader.consume(pos + 1);
                break;
            }
            let len = available.len();
            if line.len() + len > MAX_LINE_BYTES {
                too_long = true;
                line.clear();
            } else if !too_long {
                line.extend_from_slice(available);
            }
            reader.consume(len);
        }
        if eof && line.is_empty() && !too_long {
            return Ok(());
        }
        let response = if too_long {
            Some(rpc_error(
                Value::Null,
                -32700,
                "Invalid JSON-RPC message",
            ))
        } else {
            if line.last() == Some(&b'\r') {
                line.pop();
            }
            server.process_line(&line)
        };
        if let Some(response) = response {
            // A closed pipe is a normal client shutdown; exit quietly.
            if write_response(&mut writer, &response).is_err() {
                return Ok(());
            }
        }
        if eof {
            return Ok(());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::EngineConfig;
    use crate::util::db_fault;
    use rusqlite::params;
    use shengji_domain::Provider;
    use serde_json::json;
    use std::fs;
    use std::net::TcpListener;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Mutex;

    fn fixture_dir() -> PathBuf {
        let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        for candidate in [
            manifest.join("../../15-fixtures/Mac-Example"),
            manifest.join("../../fixtures/Mac-Example"),
        ] {
            if candidate.is_dir() {
                return candidate;
            }
        }
        panic!("Mac-Example fixture directory not found");
    }

    fn copy_dir_all(src: &std::path::Path, dst: &std::path::Path) {
        fs::create_dir_all(dst).unwrap();
        for entry in fs::read_dir(src).unwrap() {
            let entry = entry.unwrap();
            let ty = entry.file_type().unwrap();
            let target = dst.join(entry.file_name());
            if ty.is_dir() {
                copy_dir_all(&entry.path(), &target);
            } else {
                fs::copy(entry.path(), target).unwrap();
            }
        }
    }

    fn test_engine(root: &std::path::Path) -> Arc<Engine> {
        Engine::new(EngineConfig {
            data_root: root.to_path_buf(),
            resources_dir: None,
            exe_path: PathBuf::from("shengji.exe"),
            qa: true,
            main_instance: false,
            enable_scheduler: false,
        })
        .unwrap()
    }

    fn tool(engine: &Arc<Engine>, name: &str, args: Value) -> Value {
        match mcp_tools::call(engine, name, &args, false).unwrap_or_else(|e| {
            panic!("tool {name} failed unexpectedly: {}", e.message)
        }) {
            ToolOutput::Structured(value) => value,
            ToolOutput::Text(text) => json!({"text": text}),
        }
    }

    fn tool_err(engine: &Arc<Engine>, name: &str, args: Value) -> String {
        match mcp_tools::call(engine, name, &args, false) {
            Err(error) => error.message,
            Ok(_) => panic!("tool {name} unexpectedly succeeded"),
        }
    }

    fn main_engine(root: &std::path::Path) -> Arc<Engine> {
        Engine::new(EngineConfig {
            data_root: root.to_path_buf(),
            resources_dir: None,
            exe_path: PathBuf::from("shengji.exe"),
            qa: true,
            main_instance: true,
            enable_scheduler: false,
        })
        .unwrap()
    }

    fn main_tool(engine: &Arc<Engine>, name: &str, args: Value) -> Value {
        match mcp_tools::call_main_tool(engine, name, &args, "write").unwrap_or_else(|e| {
            panic!("main tool {name} failed unexpectedly: {}", e.message)
        }) {
            ToolOutput::Structured(value) => value,
            ToolOutput::Text(text) => json!({"text": text}),
        }
    }

    fn main_tool_err(engine: &Arc<Engine>, name: &str, args: Value) -> String {
        match mcp_tools::call_main_tool(engine, name, &args, "write") {
            Err(error) => error.message,
            Ok(_) => panic!("main tool {name} unexpectedly succeeded"),
        }
    }

    #[test]
    fn protocol_handshake_and_guards() {
        let dir = tempfile::tempdir().unwrap();
        let engine = test_engine(dir.path());
        let mut server = Server::new(engine.clone(), false, false);
        // Malformed JSON / top-level array / missing jsonrpc.
        let r = server.process_line(b"{").unwrap();
        assert_eq!(r["error"]["code"], -32700);
        assert!(r["id"].is_null());
        let r = server.process_line(b"[]").unwrap();
        assert_eq!(r["error"]["code"], -32700);
        let r = server.process_line(b"{\"id\":1,\"method\":\"ping\"}").unwrap();
        assert_eq!(r["error"]["code"], -32600);
        assert!(r["id"].is_null());
        // Ping works before initialize and echoes ids of both types.
        let r = server
            .process_line(b"{\"jsonrpc\":\"2.0\",\"id\":\"p1\",\"method\":\"ping\"}")
            .unwrap();
        assert_eq!(r["id"], "p1");
        assert_eq!(r["result"], json!({}));
        let r = server
            .process_line(b"{\"jsonrpc\":\"2.0\",\"id\":0,\"method\":\"ping\"}")
            .unwrap();
        assert_eq!(r["id"], 0);
        // tools/list before notifications/initialized.
        let r = server
            .process_line(b"{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/list\"}")
            .unwrap();
        assert_eq!(r["error"]["code"], -32002);
        // initialize negotiation.
        let r = server
            .process_line(
                br#"{"jsonrpc":"2.0","id":3,"method":"initialize","params":{"protocolVersion":"2025-03-26","capabilities":{},"clientInfo":{"name":"t","version":"1"}}}"#,
            )
            .unwrap();
        assert_eq!(r["result"]["protocolVersion"], "2025-03-26");
        assert_eq!(r["result"]["serverInfo"]["name"], "shengji");
        assert_eq!(r["result"]["serverInfo"]["version"], "1.0.0");
        assert_eq!(r["result"]["capabilities"], json!({"tools": {}}));
        assert!(r["result"].get("instructions").is_none());
        // initialize alone does not mark the session initialized.
        let r = server
            .process_line(b"{\"jsonrpc\":\"2.0\",\"id\":4,\"method\":\"tools/list\"}")
            .unwrap();
        assert_eq!(r["error"]["code"], -32002);
        assert!(server
            .process_line(br#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#)
            .is_none());
        let r = server
            .process_line(b"{\"jsonrpc\":\"2.0\",\"id\":5,\"method\":\"tools/list\"}")
            .unwrap();
        let tools = r["result"]["tools"].as_array().unwrap();
        assert_eq!(tools.len(), 68);
        let reference: Value = serde_json::from_str(MEETING_TOOLS_JSON).unwrap();
        let expected: std::collections::HashMap<String, Value> = reference
            .as_array()
            .unwrap()
            .iter()
            .map(|t| {
                (
                    t["name"].as_str().unwrap().to_string(),
                    t["inputSchema"].clone(),
                )
            })
            .collect();
        for t in tools {
            let name = t["name"].as_str().unwrap();
            assert_eq!(&t["inputSchema"], expected.get(name).unwrap(), "schema {name}");
            assert!(t["description"].is_string());
            assert!(t["annotations"]["readOnlyHint"].is_boolean());
        }
        // Unknown method / unknown tool / notification edge cases.
        let r = server
            .process_line(b"{\"jsonrpc\":\"2.0\",\"id\":6,\"method\":\"nope\"}")
            .unwrap();
        assert_eq!(r["error"]["code"], -32601);
        let r = server
            .process_line(b"{\"jsonrpc\":\"2.0\",\"id\":7,\"method\":\"notifications/initialized\"}")
            .unwrap();
        assert_eq!(r["error"]["code"], -32601);
        let r = server
            .process_line(
                br#"{"jsonrpc":"2.0","id":8,"method":"tools/call","params":{"name":"nope","arguments":{}}}"#,
            )
            .unwrap();
        assert_eq!(r["result"]["isError"], true);
        assert_eq!(r["result"]["content"][0]["text"], "未知的声迹工具。");
        assert!(r["result"].get("structuredContent").is_none());
        assert!(server
            .process_line(br#"{"jsonrpc":"2.0","method":"unknown/notification"}"#)
            .is_none());
        assert!(server
            .process_line(br#"{"jsonrpc":"2.0","id":null,"method":"ping"}"#)
            .is_none());
        // Version negotiation fallback and oversized line handling.
        let mut other = Server::new(engine.clone(), false, false);
        let r = other
            .process_line(
                br#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"1999-01-01"}}"#,
            )
            .unwrap();
        assert_eq!(r["result"]["protocolVersion"], "2025-11-25");
        let r = other
            .process_line(br#"{"jsonrpc":"2.0","id":2,"method":"initialize"}"#)
            .unwrap();
        assert_eq!(r["result"]["protocolVersion"], "2025-11-25");
        let oversize = vec![b'a'; 2_000_001];
        let r = other.process_line(&oversize).unwrap();
        assert_eq!(r["error"]["code"], -32700);
        assert!(r["id"].is_null());
        // Read-only entry: 21 tools and write calls treated as unknown.
        let mut ro = Server::new(engine.clone(), true, false);
        ro.process_line(br#"{"jsonrpc":"2.0","id":1,"method":"initialize"}"#);
        ro.process_line(br#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#);
        let r = ro
            .process_line(b"{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/list\"}")
            .unwrap();
        let ro_tools = r["result"]["tools"].as_array().unwrap();
        assert_eq!(ro_tools.len(), 21);
        let ro_ref: Value = serde_json::from_str(READONLY_TOOLS_JSON).unwrap();
        assert_eq!(
            ro_tools
                .iter()
                .map(|t| t["name"].as_str().unwrap().to_string())
                .collect::<Vec<_>>(),
            ro_ref
                .as_array()
                .unwrap()
                .iter()
                .map(|t| t["name"].as_str().unwrap().to_string())
                .collect::<Vec<_>>()
        );
        let r = ro
            .process_line(
                br#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"rename_meeting","arguments":{"meeting_id":"05F3AD37-55B5-483B-ABD9-233DEE026541","title":"x"}}}"#,
            )
            .unwrap();
        assert_eq!(r["result"]["isError"], true);
        assert_eq!(r["result"]["content"][0]["text"], "未知的声迹工具。");
        // Glossary entry: single tool, text-only success, no meeting tools.
        let mut gl = Server::new(engine.clone(), false, true);
        gl.process_line(
            br#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25"}}"#,
        );
        gl.process_line(br#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#);
        let r = gl
            .process_line(b"{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/list\"}")
            .unwrap();
        let gl_tools = r["result"]["tools"].as_array().unwrap();
        assert_eq!(gl_tools.len(), 1);
        assert_eq!(gl_tools[0]["name"], "import_meeting_glossary");
        let gl_ref: Value = serde_json::from_str(GLOSSARY_TOOLS_JSON).unwrap();
        assert_eq!(gl_tools[0]["inputSchema"], gl_ref[0]["inputSchema"]);
        let r = gl
            .process_line(
                r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"import_meeting_glossary","arguments":{"entries":[{"standard":"声迹"}]}}}"#
                    .as_bytes(),
            )
            .unwrap();
        assert!(r["result"].get("structuredContent").is_none());
        let text = r["result"]["content"][0]["text"].as_str().unwrap();
        assert!(text.starts_with("已提交 1 条术语，待在声迹确认。批次 "));
        let r = gl
            .process_line(
                br#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"import_meeting_glossary","arguments":{"entries":[]}}}"#,
            )
            .unwrap();
        assert_eq!(r["result"]["isError"], true);
        assert_eq!(r["result"]["content"][0]["text"], "每批请导入 1–1000 条术语。");
        let r = gl
            .process_line(
                br#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"list_meetings","arguments":{}}}"#,
            )
            .unwrap();
        assert_eq!(r["result"]["isError"], true);
        assert_eq!(r["result"]["content"][0]["text"], "未知的声迹工具。");
    }

    #[test]
    fn fixture_reads_and_writes() {
        let dir = tempfile::tempdir().unwrap();
        copy_dir_all(&fixture_dir(), dir.path());
        let engine = test_engine(dir.path());
        // Auto-import must only fire for QA test libraries containing a Mac
        // layout and zero Windows meetings.
        maybe_auto_import(&engine).unwrap();
        let fixture_id = "05F3AD37-55B5-483B-ABD9-233DEE026541";

        // list_meetings
        let listed = tool(
            &engine,
            "list_meetings",
            json!({"query": "新品设计评审"}),
        );
        assert_eq!(listed["total"], 1);
        assert_eq!(listed["next_offset"], Value::Null);
        let meeting = &listed["meetings"][0];
        assert_eq!(meeting["id"], fixture_id);
        assert_eq!(meeting["title"], "新品设计评审");
        assert_eq!(meeting["started_at"], "2026-12-15T02:14:35Z");
        assert!((meeting["duration_seconds"].as_f64().unwrap() - 28.0).abs() < 0.05);
        assert_eq!(meeting["source"], "feishu");
        assert_eq!(meeting["status"], "complete");
        assert_eq!(meeting["tracks"], json!(["microphone", "meeting"]));
        // Pagination clamps past the end.
        let page = tool(
            &engine,
            "list_meetings",
            json!({"offset": 5, "limit": 0}),
        );
        assert_eq!(page["total"], 1);
        assert_eq!(page["meetings"].as_array().unwrap().len(), 0);
        assert_eq!(page["next_offset"], Value::Null);
        // Date filters (local Asia/Shanghai in QA) and range errors.
        let by_day = tool(
            &engine,
            "list_meetings",
            json!({"from": "2026-12-15", "until": "2026-12-16"}),
        );
        assert_eq!(by_day["total"], 1);
        let out_day = tool(
            &engine,
            "list_meetings",
            json!({"from": "2026-12-16", "until": "2026-12-17"}),
        );
        assert_eq!(out_day["total"], 0);
        assert_eq!(
            tool_err(
                &engine,
                "list_meetings",
                json!({"from": "2026-12-16", "until": "2026-12-15"})
            ),
            "from 必须早于 until。"
        );
        assert_eq!(
            tool_err(&engine, "list_meetings", json!({"from": "2026-2-3"})),
            "from 必须是 YYYY-MM-DD 或 ISO 8601 日期。"
        );
        let iso = tool(
            &engine,
            "list_meetings",
            json!({"from": "2026-12-15T10:00:00+08:00", "until": "2026-12-15T10:20:00+08:00"}),
        );
        assert_eq!(iso["total"], 1);
        let empty_source = tool(&engine, "list_meetings", json!({"source": "room"}));
        assert_eq!(empty_source["total"], 0);
        // get_meeting
        let got = tool(
            &engine,
            "get_meeting",
            json!({"meeting_id": fixture_id.to_lowercase()}),
        );
        assert_eq!(got["id"], fixture_id);
        assert_eq!(
            tool_err(&engine, "get_meeting", json!({"meeting_id": "nope"})),
            "meeting_id 必须是有效的 UUID。"
        );
        assert_eq!(
            tool_err(&engine, "get_meeting", json!({})),
            "缺少有效的 meeting_id。"
        );
        // get_meeting_transcript
        let transcript = tool(
            &engine,
            "get_meeting_transcript",
            json!({"meeting_id": fixture_id, "model": "senseVoice", "offset": 4, "limit": 1}),
        );
        assert_eq!(transcript["total"], 8);
        assert_eq!(transcript["next_offset"], 5);
        assert_eq!(transcript["meeting_id"], fixture_id);
        assert_eq!(transcript["model"], "senseVoice");
        let rows = transcript["segments"].as_array().unwrap();
        assert_eq!(rows.len(), 1);
        let row = &rows[0];
        assert_eq!(row["index"], 4);
        assert_eq!(row["reference"], "[00:12 T5]");
        assert_eq!(row["speaker"], "林晨");
        assert_eq!(row["speaker_id"], "a");
        assert_eq!(row["track"], "meeting");
        assert!((row["seconds"].as_f64().unwrap() - 12.0).abs() < 0.001);
        assert!((row["end_seconds"].as_f64().unwrap() - 14.9).abs() < 0.001);
        assert!(row["text"].as_str().unwrap().contains("许宁"));
        assert_eq!(row["possible_echo"], false);
        let raw = tool(
            &engine,
            "get_meeting_transcript",
            json!({"meeting_id": fixture_id, "model": "senseVoice", "raw": true}),
        );
        assert_eq!(raw["total"], 8);
        let none = tool_err(
            &engine,
            "get_meeting_transcript",
            json!({"meeting_id": fixture_id, "model": "qwen"}),
        );
        assert_eq!(none, "这场会议还没有该模型的逐字稿。");
        assert_eq!(
            tool_err(
                &engine,
                "get_meeting_transcript",
                json!({"meeting_id": fixture_id, "model": "bad"})
            ),
            "转写模型无效。"
        );
        // get_meeting_summary
        let summary = tool(
            &engine,
            "get_meeting_summary",
            json!({"meeting_id": fixture_id, "model": "senseVoice"}),
        );
        assert_eq!(summary["current"], false);
        assert_eq!(summary["generated_at"], "2026-12-15T03:53:45Z");
        assert!(summary["markdown"].as_str().unwrap().contains("会议目标"));
        assert_eq!(
            tool_err(
                &engine,
                "get_meeting_summary",
                json!({"meeting_id": fixture_id, "model": "qwen"})
            ),
            "这场会议还没有纪要。"
        );
        // get_meeting_timeline (extra model key must be ignored)
        let timeline = tool(
            &engine,
            "get_meeting_timeline",
            json!({"meeting_id": fixture_id, "model": "senseVoice"}),
        );
        assert_eq!(timeline["total"], 3);
        assert_eq!(timeline["next_offset"], Value::Null);
        let entries = timeline["entries"].as_array().unwrap();
        assert_eq!(entries.len(), 3);
        assert_eq!(entries[0]["kind"], "screenshot");
        assert_eq!(entries[0]["seconds"], 5.0);
        assert!(entries[0].get("text").is_none());
        let image_path = entries[0]["image_path"].as_str().unwrap();
        assert!(std::path::Path::new(image_path).is_file());
        assert_eq!(entries[1]["kind"], "note");
        assert_eq!(entries[1]["seconds"], 8.0);
        assert_eq!(entries[1]["text"], "夜间亮度降低 50%");
        assert!(entries[1].get("image_path").is_none());
        assert_eq!(entries[2]["kind"], "highlight");
        assert_eq!(entries[2]["seconds"], 12.0);
        assert_eq!(entries[2]["text"], "重点标记");
        // get_meeting_audio
        let audio = tool(
            &engine,
            "get_meeting_audio",
            json!({"meeting_id": fixture_id}),
        );
        let tracks = audio["tracks"].as_array().unwrap();
        assert_eq!(tracks.len(), 2);
        assert_eq!(tracks[0]["track"], "microphone");
        assert_eq!(tracks[1]["track"], "meeting");
        for track in tracks {
            assert!((track["seconds"].as_f64().unwrap() - 28.0).abs() < 0.05);
            assert_eq!(track["format"], "s16le");
            assert_eq!(track["sample_rate"], 48000);
            assert_eq!(track["channels"], 1);
            assert!(std::path::Path::new(track["path"].as_str().unwrap()).is_file());
        }
        // get_meeting_statistics
        let stats = tool(&engine, "get_meeting_statistics", json!({}));
        assert_eq!(stats["totals"]["meetings"], 1);
        assert!((stats["totals"]["duration_seconds"].as_f64().unwrap() - 28.0).abs() < 0.05);
        assert_eq!(stats["totals"]["with_transcript"], 1);
        assert_eq!(stats["totals"]["with_summary"], 1);
        assert!((stats["by_source"]["feishu"]["duration_seconds"].as_f64().unwrap() - 28.0).abs() < 0.05);
        assert_eq!(stats["by_source"]["feishu"]["meetings"], 1);
        assert_eq!(stats["by_date"].as_object().unwrap().len(), 1);
        assert!(!stats["timezone"].as_str().unwrap().is_empty());
        assert_ne!(stats["timezone"], "UTC+8");
        // get_multi_meeting_context
        let ctx_t = tool(
            &engine,
            "get_multi_meeting_context",
            json!({"meeting_ids": [fixture_id], "content": "transcript"}),
        );
        assert_eq!(ctx_t["meetings"][0]["content_type"], "transcript");
        assert_eq!(ctx_t["meetings"][0]["model"], "senseVoice");
        assert_eq!(ctx_t["meetings"][0]["truncated"], false);
        assert!(ctx_t["meetings"][0]["content"]
            .as_str()
            .unwrap()
            .contains("[00:12 T5] 林晨："));
        assert!(ctx_t["meetings"][0].get("current").is_none());
        assert_eq!(ctx_t["guidance"], mcp_tools::GUIDANCE);
        let ctx_s = tool(
            &engine,
            "get_multi_meeting_context",
            json!({"meeting_ids": [fixture_id], "content": "summary"}),
        );
        assert_eq!(ctx_s["meetings"][0]["content_type"], "summary");
        assert_eq!(ctx_s["meetings"][0]["current"], false);
        let ctx_a = tool(
            &engine,
            "get_multi_meeting_context",
            json!({"meeting_ids": [fixture_id]}),
        );
        assert_eq!(ctx_a["meetings"][0]["content_type"], "transcript");
        let ctx_small = tool(
            &engine,
            "get_multi_meeting_context",
            json!({"meeting_ids": [fixture_id], "content": "transcript", "characters_per_meeting": 10}),
        );
        assert_eq!(ctx_small["meetings"][0]["truncated"], true);
        assert_eq!(
            ctx_small["meetings"][0]["content"]
                .as_str()
                .unwrap()
                .chars()
                .count(),
            200
        );
        assert_eq!(
            tool_err(
                &engine,
                "get_multi_meeting_context",
                json!({"meeting_ids": [fixture_id, fixture_id]})
            ),
            "请选择 1–30 场不同的会议。"
        );
        assert_eq!(
            tool_err(
                &engine,
                "get_multi_meeting_context",
                json!({"meeting_ids": ["nope"]})
            ),
            "无效的会议 ID。"
        );
        assert_eq!(
            tool_err(
                &engine,
                "get_multi_meeting_context",
                json!({"meeting_ids": [fixture_id], "content": "bad"})
            ),
            "纪要来源无效。"
        );
        assert_eq!(
            tool_err(
                &engine,
                "generate_multi_meeting_summary",
                json!({"meeting_ids": [fixture_id]})
            ),
            "跨会议纪要需要选择 2–30 场会议。"
        );
        assert_eq!(
            tool_err(
                &engine,
                "generate_multi_meeting_summary",
                json!({"meeting_ids": [fixture_id, fixture_id]})
            ),
            "请选择 1–30 场不同的会议。"
        );
        // get_meeting_speakers
        let speakers = tool(
            &engine,
            "get_meeting_speakers",
            json!({"meeting_id": fixture_id, "model": "senseVoice"}),
        );
        let speaker_rows = speakers["speakers"].as_array().unwrap();
        assert_eq!(speaker_rows.len(), 2);
        assert_eq!(speaker_rows[0]["id"], "a");
        assert_eq!(speaker_rows[0]["name"], "林晨");
        assert_eq!(speaker_rows[0]["segments"], 6);
        assert_eq!(speaker_rows[0]["confirmedByUser"], true);
        assert_eq!(speaker_rows[1]["id"], "b");
        assert_eq!(speaker_rows[1]["name"], "许宁");
        assert_eq!(speaker_rows[1]["segments"], 2);
        // get_post_meeting_job (imported job)
        let job = tool(
            &engine,
            "get_post_meeting_job",
            json!({"meeting_id": fixture_id}),
        );
        assert_eq!(job["job"]["model"], "senseVoice");
        assert_eq!(job["job"]["mode"], "transcriptAndSummary");
        assert_eq!(job["job"]["stage"], "complete");
        // get_archive_settings / get_summary_settings / skills / glossary / voice
        let archive = tool(&engine, "get_archive_settings", json!({}));
        assert_eq!(archive["directory"], Value::Null);
        assert_eq!(archive["post_meeting_mode"], "transcript");
        assert_eq!(archive["automatic_transcription_model"], "senseVoice");
        let settings = tool(&engine, "get_summary_settings", json!({}));
        assert_eq!(settings["connection"]["remote"], false);
        assert_eq!(settings["connection"]["endpoint"], "https://api.deepseek.com");
        assert_eq!(settings["connection"]["model"], "deepseek-flash");
        assert_eq!(settings["connection"]["sendsImages"], false);
        assert!(settings["connection"].get("preset").is_none());
        assert_eq!(settings["selected_preset"], "local");
        assert_eq!(settings["active_skill"]["id"], shengji_domain::SKILL_GENERAL_ID);
        assert_eq!(settings["active_skill"]["name"], "通用");
        assert_eq!(settings["model_presets"].as_array().unwrap().len(), 6);
        assert_eq!(settings["model_presets"][0]["id"], "local");
        let skills = tool(&engine, "list_summary_skills", json!({}));
        assert_eq!(skills["active"], shengji_domain::SKILL_GENERAL_ID);
        assert_eq!(skills["skills"].as_array().unwrap().len(), 3);
        let glossary_list = tool(&engine, "get_meeting_glossary", json!({}));
        assert_eq!(glossary_list["total"], 0);
        assert_eq!(
            glossary_list["categories"],
            json!(["人名", "行业专业术语", "常见语"])
        );
        let voice = tool(&engine, "list_voice_profiles", json!({}));
        assert_eq!(voice["profiles"], json!([]));
        let imports = tool(&engine, "list_glossary_imports", json!({}));
        assert_eq!(imports["imports"], json!([]));
        let shortcut = tool(&engine, "get_recording_shortcut", json!({}));
        assert_eq!(shortcut["key_code"], 14);
        assert_eq!(shortcut["modifiers"], 0x1200);
        assert_eq!(shortcut["label"], "⌃⇧E");

        // Replacement preview / apply / undo.
        let preview = tool(
            &engine,
            "get_transcript_replacement_preview",
            json!({"meeting_id": fixture_id, "model": "senseVoice", "search": "许宁", "replacement": "张三"}),
        );
        assert_eq!(preview["count"], 1);
        assert_eq!(preview["segments"], 1);
        let revision = preview["revision"].as_str().unwrap().to_string();
        assert_eq!(preview["preview"][0]["index"], 4);
        assert_eq!(preview["preview"][0]["seconds"], 12.0);
        assert!(preview["preview"][0]["before"].as_str().unwrap().contains("许宁"));
        assert!(preview["preview"][0]["after"].as_str().unwrap().contains("张三"));
        assert_eq!(preview["preview"][0]["count"], 1);
        let noop = tool(
            &engine,
            "get_transcript_replacement_preview",
            json!({"meeting_id": fixture_id, "model": "senseVoice", "search": "许宁", "replacement": "许宁"}),
        );
        assert_eq!(noop["count"], 0);
        assert_eq!(noop["segments"], 0);
        assert_eq!(noop["preview"], json!([]));
        assert_eq!(
            tool_err(
                &engine,
                "get_transcript_replacement_preview",
                json!({"meeting_id": fixture_id, "search": "", "replacement": "x"})
            ),
            "缺少有效的 search。"
        );
        assert_eq!(
            tool_err(
                &engine,
                "get_transcript_replacement_preview",
                json!({"meeting_id": fixture_id, "search": "许宁", "replacement": "x", "segment_index": 99})
            ),
            "逐字稿段落索引无效。"
        );
        assert_eq!(
            tool_err(
                &engine,
                "replace_meeting_transcript_text",
                json!({"meeting_id": fixture_id, "search": "许宁", "replacement": "张三", "revision": revision, "confirm": false})
            ),
            "请明确确认批量替换。"
        );
        let replaced = tool(
            &engine,
            "replace_meeting_transcript_text",
            json!({"meeting_id": fixture_id, "model": "senseVoice", "search": "许宁", "replacement": "张三", "revision": revision, "confirm": true}),
        );
        assert_eq!(replaced["meeting_id"], fixture_id);
        assert_eq!(replaced["count"], 1);
        assert_eq!(replaced["segments"], 1);
        let after = tool(
            &engine,
            "get_meeting_transcript",
            json!({"meeting_id": fixture_id, "model": "senseVoice", "offset": 4, "limit": 1}),
        );
        assert!(after["segments"][0]["text"].as_str().unwrap().contains("张三"));
        let raw_after = tool(
            &engine,
            "get_meeting_transcript",
            json!({"meeting_id": fixture_id, "model": "senseVoice", "offset": 4, "limit": 1, "raw": true}),
        );
        assert!(raw_after["segments"][0]["text"].as_str().unwrap().contains("许宁"));
        // Reusing the old revision must fail.
        assert_eq!(
            tool_err(
                &engine,
                "replace_meeting_transcript_text",
                json!({"meeting_id": fixture_id, "model": "senseVoice", "search": "许宁", "replacement": "张三", "revision": revision, "confirm": true})
            ),
            "逐字稿或替换条件已变化，请重新预览。"
        );
        assert_eq!(
            tool_err(
                &engine,
                "undo_meeting_transcript_replacement",
                json!({"meeting_id": fixture_id, "model": "senseVoice", "confirm": false})
            ),
            "请明确确认撤销。"
        );
        let undone = tool(
            &engine,
            "undo_meeting_transcript_replacement",
            json!({"meeting_id": fixture_id, "model": "senseVoice", "confirm": true}),
        );
        assert_eq!(undone["updated"], true);
        let restored = tool(
            &engine,
            "get_meeting_transcript",
            json!({"meeting_id": fixture_id, "model": "senseVoice", "offset": 4, "limit": 1}),
        );
        assert!(restored["segments"][0]["text"].as_str().unwrap().contains("许宁"));
        assert_eq!(
            tool_err(
                &engine,
                "undo_meeting_transcript_replacement",
                json!({"meeting_id": fixture_id, "model": "senseVoice", "confirm": true})
            ),
            "没有可撤销的批量替换。"
        );
        // Two successive replacements: only one undo level is kept.
        let preview1 = tool(
            &engine,
            "get_transcript_replacement_preview",
            json!({"meeting_id": fixture_id, "model": "senseVoice", "search": "许宁", "replacement": "张三"}),
        );
        tool(
            &engine,
            "replace_meeting_transcript_text",
            json!({"meeting_id": fixture_id, "model": "senseVoice", "search": "许宁", "replacement": "张三", "revision": preview1["revision"], "confirm": true}),
        );
        let preview2 = tool(
            &engine,
            "get_transcript_replacement_preview",
            json!({"meeting_id": fixture_id, "model": "senseVoice", "search": "张三", "replacement": "李四"}),
        );
        tool(
            &engine,
            "replace_meeting_transcript_text",
            json!({"meeting_id": fixture_id, "model": "senseVoice", "search": "张三", "replacement": "李四", "revision": preview2["revision"], "confirm": true}),
        );
        let twice = tool(
            &engine,
            "get_meeting_transcript",
            json!({"meeting_id": fixture_id, "model": "senseVoice", "offset": 4, "limit": 1}),
        );
        assert!(twice["segments"][0]["text"].as_str().unwrap().contains("李四"));
        tool(
            &engine,
            "undo_meeting_transcript_replacement",
            json!({"meeting_id": fixture_id, "model": "senseVoice", "confirm": true}),
        );
        let once = tool(
            &engine,
            "get_meeting_transcript",
            json!({"meeting_id": fixture_id, "model": "senseVoice", "offset": 4, "limit": 1}),
        );
        assert!(once["segments"][0]["text"].as_str().unwrap().contains("张三"));
        assert_eq!(
            tool_err(
                &engine,
                "undo_meeting_transcript_replacement",
                json!({"meeting_id": fixture_id, "model": "senseVoice", "confirm": true})
            ),
            "没有可撤销的批量替换。"
        );

        // Notes, highlights and timeline growth.
        let note = tool(
            &engine,
            "add_meeting_note",
            json!({"meeting_id": fixture_id, "seconds": 10, "text": "  补充一条  "}),
        );
        assert_eq!(note["kind"], "note");
        assert_eq!(note["seconds"], 10.0);
        assert_eq!(note["text"], "补充一条");
        assert_eq!(note["id"].as_str().unwrap().len(), 36);
        let highlight = tool(
            &engine,
            "add_meeting_highlight",
            json!({"meeting_id": fixture_id, "seconds": 11.5}),
        );
        assert_eq!(highlight["kind"], "highlight");
        assert_eq!(highlight["seconds"], 11.5);
        assert_eq!(highlight["text"], "重点标记");
        assert_eq!(
            tool_err(
                &engine,
                "add_meeting_note",
                json!({"meeting_id": fixture_id, "seconds": 100, "text": "x"})
            ),
            "时间点必须在会议录音范围内。"
        );
        assert_eq!(
            tool_err(
                &engine,
                "add_meeting_note",
                json!({"meeting_id": fixture_id, "seconds": 1, "text": "   "})
            ),
            "请输入笔记内容"
        );
        let timeline_after = tool(
            &engine,
            "get_meeting_timeline",
            json!({"meeting_id": fixture_id}),
        );
        assert_eq!(timeline_after["total"], 5);

        // Speaker rename / assign.
        assert_eq!(
            tool_err(
                &engine,
                "rename_meeting_speaker",
                json!({"meeting_id": fixture_id, "speaker_id": "a", "name": "许宁", "model": "senseVoice"})
            ),
            "这个名字已存在，请在声迹里确认是否合并。"
        );
        assert_eq!(
            tool_err(
                &engine,
                "rename_meeting_speaker",
                json!({"meeting_id": fixture_id, "speaker_id": "missing", "name": "新人", "model": "senseVoice"})
            ),
            "说话人或新名称无效。"
        );
        let renamed = tool(
            &engine,
            "rename_meeting_speaker",
            json!({"meeting_id": fixture_id, "speaker_id": "a", "name": "王五", "model": "senseVoice"}),
        );
        assert_eq!(renamed["updated"], true);
        let assigned = tool(
            &engine,
            "assign_meeting_speaker",
            json!({"meeting_id": fixture_id, "segment_index": 0, "speaker_id": "b", "model": "senseVoice"}),
        );
        assert_eq!(assigned["updated"], true);
        assert_eq!(
            tool_err(
                &engine,
                "assign_meeting_speaker",
                json!({"meeting_id": fixture_id, "segment_index": 99, "speaker_id": "b", "model": "senseVoice"})
            ),
            "逐字稿段落索引或说话人 ID 无效。"
        );
        let transcript_after = tool(
            &engine,
            "get_meeting_transcript",
            json!({"meeting_id": fixture_id, "model": "senseVoice", "offset": 0, "limit": 1}),
        );
        assert_eq!(transcript_after["segments"][0]["speaker"], "许宁");
        assert_eq!(transcript_after["segments"][0]["speaker_id"], "b");
        let speakers_after = tool(
            &engine,
            "get_meeting_speakers",
            json!({"meeting_id": fixture_id, "model": "senseVoice"}),
        );
        let rows = speakers_after["speakers"].as_array().unwrap();
        let wang = rows.iter().find(|row| row["id"] == "a").unwrap();
        assert_eq!(wang["name"], "王五");
        assert_eq!(wang["segments"], 5);
        let xu = rows.iter().find(|row| row["id"] == "b").unwrap();
        assert_eq!(xu["segments"], 3);

        // rename_meeting validation.
        assert_eq!(
            tool_err(
                &engine,
                "rename_meeting",
                json!({"meeting_id": fixture_id, "title": "   "})
            ),
            "会议名称不能为空。"
        );
        assert_eq!(
            tool_err(
                &engine,
                "rename_meeting",
                json!({"meeting_id": fixture_id, "title": "第一行\n第二行"})
            ),
            "会议名称只能使用一行文字。"
        );
        assert_eq!(
            tool_err(
                &engine,
                "rename_meeting",
                json!({"meeting_id": fixture_id, "title": "长".repeat(81)})
            ),
            "会议名称最多 80 个字。"
        );
        let renamed_meeting = tool(
            &engine,
            "rename_meeting",
            json!({"meeting_id": fixture_id, "title": "新品设计评审（改名）"}),
        );
        assert_eq!(renamed_meeting["title"], "新品设计评审（改名）");

        // Glossary create/save/query/remove/category.
        assert_eq!(
            tool(
                &engine,
                "create_glossary_category",
                json!({"name": " 项目 "})
            )["category"],
            "项目"
        );
        assert_eq!(
            tool_err(
                &engine,
                "create_glossary_category",
                json!({"name": "项目"})
            ),
            "已有同名分类。"
        );
        assert_eq!(
            tool_err(
                &engine,
                "save_glossary_entry",
                json!({"standard": "AURA 音箱", "category": "项目", "policy": "bad"})
            ),
            "术语校对策略无效。"
        );
        assert_eq!(
            tool_err(
                &engine,
                "save_glossary_entry",
                json!({"standard": "AURA 音箱", "category": "不存在"})
            ),
            "请先新增「不存在」分类，再导入其中的术语。"
        );
        let saved = tool(
            &engine,
            "save_glossary_entry",
            json!({
                "standard": " AURA 音箱 ",
                "category": "项目",
                "variants": ["AURA", "奥拉"],
                "note": "产品名",
                "policy": "automatic"
            }),
        );
        assert_eq!(saved["saved"], true);
        let term_id = saved["id"].as_str().unwrap().to_string();
        assert_eq!(term_id.len(), 36);
        assert_eq!(
            tool_err(
                &engine,
                "save_glossary_entry",
                json!({"standard": "AURA 音箱"})
            ),
            "术语库里已有同名术语，请编辑已有条目。"
        );
        let found = tool(
            &engine,
            "get_meeting_glossary",
            json!({"query": "奥拉"}),
        );
        assert_eq!(found["total"], 1);
        assert_eq!(found["entries"][0]["id"], term_id);
        assert_eq!(found["entries"][0]["standard"], "AURA 音箱");
        assert_eq!(found["entries"][0]["category"], "项目");
        assert_eq!(found["entries"][0]["variants"], json!(["AURA", "奥拉"]));
        assert_eq!(found["entries"][0]["note"], "产品名");
        assert_eq!(found["entries"][0]["policy"], "automatic");
        assert!(found["entries"][0].get("aliases").is_none());
        let by_category = tool(
            &engine,
            "get_meeting_glossary",
            json!({"category": "项目"}),
        );
        assert_eq!(by_category["total"], 1);
        assert_eq!(by_category["categories"].as_array().unwrap().len(), 4);
        let edited = tool(
            &engine,
            "save_glossary_entry",
            json!({"id": term_id, "standard": "AURA 音箱", "note": "更新说明"}),
        );
        assert_eq!(edited["id"], term_id);
        let after_edit = tool(
            &engine,
            "get_meeting_glossary",
            json!({"query": "AURA"}),
        );
        assert_eq!(after_edit["entries"][0]["note"], "更新说明");
        assert_eq!(after_edit["entries"][0]["variants"], json!(["AURA", "奥拉"]));
        assert_eq!(
            tool_err(
                &engine,
                "remove_glossary_entry",
                json!({"id": term_id, "confirm": false})
            ),
            "请明确确认删除。"
        );
        assert_eq!(
            tool(
                &engine,
                "remove_glossary_entry",
                json!({"id": term_id, "confirm": true})
            )["deleted"],
            true
        );
        assert_eq!(
            tool_err(
                &engine,
                "delete_glossary_category",
                json!({"name": "项目", "confirm": false})
            ),
            "请明确确认删除。"
        );
        assert_eq!(
            tool(
                &engine,
                "delete_glossary_category",
                json!({"name": "项目", "confirm": true})
            )["deleted"],
            true
        );
        assert_eq!(
            tool_err(
                &engine,
                "delete_glossary_category",
                json!({"name": "人名", "confirm": true})
            ),
            "默认分类可以继续使用。"
        );
        // Glossary import (main entry).
        assert_eq!(
            tool_err(
                &engine,
                "import_meeting_glossary",
                json!({"entries": []})
            ),
            "请提供 1–1000 个术语。"
        );
        assert_eq!(
            tool_err(&engine, "import_meeting_glossary", json!({})),
            "请用 import_meeting_glossary 提交 entries 数组。"
        );
        let imported = tool(
            &engine,
            "import_meeting_glossary",
            json!({"entries": [{"standard": "声迹", "variants": ["shengji"], "category": "不存在"}]}),
        );
        assert_eq!(imported["pending_review"], 1);
        let batch_id = imported["batch_id"].as_str().unwrap();
        assert_eq!(batch_id.len(), 36);
        let imports = tool(&engine, "list_glossary_imports", json!({}));
        let list = imports["imports"].as_array().unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0]["id"], batch_id);
        assert_eq!(list[0]["entries"][0]["standard"], "声迹");
        assert_eq!(list[0]["entries"][0]["category"], "不存在");
        assert_eq!(list[0]["entries"][0]["id"].as_str().unwrap().len(), 36);
        assert!(list[0]["createdAt"].as_str().unwrap().ends_with('Z'));
        // Pending batches never appear in the vocabulary.
        assert_eq!(tool(&engine, "get_meeting_glossary", json!({}))["total"], 0);

        // Summary settings conditions and persistence.
        assert_eq!(
            tool_err(
                &engine,
                "set_summary_settings",
                json!({"remote": true})
            ),
            "启用外部纪要 API 须显式传 confirm_external=true。"
        );
        assert_eq!(
            tool_err(
                &engine,
                "set_summary_settings",
                json!({"preset": "bailianFlash", "endpoint": "https://x"})
            ),
            "手动填写接口或模型，请选择「其他」。"
        );
        assert_eq!(
            tool_err(
                &engine,
                "set_summary_settings",
                json!({"preset": "bailianFlash", "remote": false})
            ),
            "纪要模型预设与 remote 设置冲突。"
        );
        assert_eq!(
            tool_err(
                &engine,
                "set_summary_settings",
                json!({"preset": "deepSeekPro", "sends_images": true, "confirm_external": true})
            ),
            "这个纪要模型预设使用本机提取的截图文字。"
        );
        let remote_setting = tool(
            &engine,
            "set_summary_settings",
            json!({"preset": "deepSeekFlash", "confirm_external": true}),
        );
        assert_eq!(remote_setting["connection"]["remote"], true);
        assert_eq!(remote_setting["connection"]["preset"], "deepSeekFlash");
        assert_eq!(remote_setting["selected_preset"], "deepSeekFlash");
        assert_eq!(remote_setting["connection"]["endpoint"], "https://api.deepseek.com");
        assert_eq!(remote_setting["connection"]["model"], "deepseek-flash");
        assert_eq!(
            tool_err(
                &engine,
                "set_summary_settings",
                json!({"preset": "other", "endpoint": "http://example.com", "model": "m", "confirm_external": true})
            ),
            "请填写有效的 HTTPS API 地址，或本机 HTTP 地址。"
        );
        let local_setting = tool(
            &engine,
            "set_summary_settings",
            json!({"preset": "local", "api_key": "sk-should-not-leak"}),
        );
        assert_eq!(local_setting["connection"]["remote"], false);
        assert_eq!(local_setting["selected_preset"], "local");
        assert!(!local_setting.to_string().contains("sk-should-not-leak"));

        // Skills: save activates immediately, active cannot be deleted.
        let saved_skill = tool(
            &engine,
            "save_summary_skill",
            json!({"name": "测试 Skill", "instructions": "## 测试\n内容"}),
        );
        let new_skill_id = saved_skill["active_skill"]["id"].as_str().unwrap().to_string();
        assert_ne!(new_skill_id, shengji_domain::SKILL_GENERAL_ID);
        assert_eq!(saved_skill["active_skill"]["name"], "测试 Skill");
        assert_eq!(
            tool_err(
                &engine,
                "save_summary_skill",
                json!({"name": "x", "instructions": "y", "id": "00000000-0000-0000-0000-000000000099"})
            ),
            "找不到要编辑的 Skill。"
        );
        assert_eq!(
            tool_err(
                &engine,
                "save_summary_skill",
                json!({"name": "长".repeat(61), "instructions": "y"})
            ),
            "请输入 1–60 字的 Skill 名称和不超过 18 KB 的 Markdown 正文。"
        );
        assert_eq!(
            tool_err(
                &engine,
                "delete_summary_skill",
                json!({"id": new_skill_id})
            ),
            "请先把其他 Skill 设为当前，再删除此项。"
        );
        let activated = tool(
            &engine,
            "activate_summary_skill",
            json!({"id": shengji_domain::SKILL_GENERAL_ID}),
        );
        assert_eq!(activated["active_skill"]["id"], shengji_domain::SKILL_GENERAL_ID);
        assert_eq!(
            tool(
                &engine,
                "delete_summary_skill",
                json!({"id": new_skill_id})
            )["active_skill"]["id"],
            shengji_domain::SKILL_GENERAL_ID
        );
        assert_eq!(
            tool(&engine, "list_summary_skills", json!({}))["skills"]
                .as_array()
                .unwrap()
                .len(),
            3
        );

        // Post-meeting mode.
        assert_eq!(
            tool_err(
                &engine,
                "set_post_meeting_mode",
                json!({"mode": "bad"})
            ),
            "会后整理方式无效。"
        );
        assert_eq!(
            tool_err(
                &engine,
                "set_post_meeting_mode",
                json!({"mode": "transcript", "transcription_model": "qwen"})
            ),
            "Qwen 自动转写将发送录音至阿里云百炼，请明确传 confirm_external=true。"
        );
        assert_eq!(
            tool_err(
                &engine,
                "set_post_meeting_mode",
                json!({"mode": "transcript", "transcription_model": "qwen", "confirm_external": true})
            ),
            "缺少本机授权：请在声迹中确认后再试。"
        );
        let manual_mode = tool(
            &engine,
            "set_post_meeting_mode",
            json!({"mode": "manual", "transcription_model": "qwen"}),
        );
        assert_eq!(manual_mode["mode"], "manual");
        assert_eq!(manual_mode["transcription_model"], "qwen");
        let archive_after_mode = tool(&engine, "get_archive_settings", json!({}));
        assert_eq!(archive_after_mode["post_meeting_mode"], "manual");
        assert_eq!(archive_after_mode["automatic_transcription_model"], "qwen");
        tool(
            &engine,
            "set_post_meeting_mode",
            json!({"mode": "transcript", "transcription_model": "senseVoice"}),
        );

        // Archive directory.
        let archive_dir = dir.path().join("ArchiveOut");
        fs::create_dir_all(&archive_dir).unwrap();
        let set_dir = tool(
            &engine,
            "set_archive_directory",
            json!({"path": archive_dir.to_string_lossy()}),
        );
        assert!(std::path::Path::new(set_dir["directory"].as_str().unwrap()).is_dir());
        let archive_settings = tool(&engine, "get_archive_settings", json!({}));
        assert_eq!(
            archive_settings["directory"],
            set_dir["directory"]
        );
        assert_eq!(
            tool_err(
                &engine,
                "set_archive_directory",
                json!({"path": "relative/path"})
            ),
            "请选择本机归档文件夹的绝对路径。"
        );

        // Audio import (sync offline path).
        let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let wav = [
            manifest.join("../../15-fixtures/echo-mic.wav"),
            manifest.join("../../fixtures/echo-mic.wav"),
        ]
        .into_iter()
        .find(|p| p.is_file());
        if let Some(wav) = wav {
            let imported_audio = tool(
                &engine,
                "import_meeting_audio",
                json!({"path": wav.to_string_lossy()}),
            );
            assert_eq!(imported_audio["source"], "imported");
            assert_eq!(imported_audio["status"], "complete");
            assert_eq!(imported_audio["tracks"], json!(["microphone"]));
            assert_eq!(imported_audio["title"], "echo-mic");
            assert!(imported_audio["duration_seconds"].as_f64().unwrap() > 0.0);
            let after_audio = tool(&engine, "list_meetings", json!({}));
            assert_eq!(after_audio["total"], 2);
        }
        assert_eq!(
            tool_err(
                &engine,
                "import_meeting_audio",
                json!({"path": "relative.wav"})
            ),
            "请选择本机音频文件的绝对路径。"
        );

        // Delete meeting (confirm + trashed -> NOT_FOUND).
        assert_eq!(
            tool_err(
                &engine,
                "delete_meeting",
                json!({"meeting_id": fixture_id, "confirm": false})
            ),
            "请确认要移到废纸篓的会议。"
        );
        let deleted = tool(
            &engine,
            "delete_meeting",
            json!({"meeting_id": fixture_id, "confirm": true}),
        );
        assert_eq!(deleted["trashed"], true);
        assert_eq!(deleted["meeting_id"], fixture_id);
        assert_eq!(
            tool_err(
                &engine,
                "get_meeting",
                json!({"meeting_id": fixture_id})
            ),
            "找不到这场会议。"
        );
        let remaining = tool(
            &engine,
            "list_meetings",
            json!({"query": "新品设计评审"}),
        );
        assert_eq!(remaining["total"], 0);
    }

    #[test]
    fn readonly_and_main_instance_guards() {
        let dir = tempfile::tempdir().unwrap();
        let engine = test_engine(dir.path());
        assert_eq!(tool_err(&engine, "get_live_recording", json!({})), APP_REQUIRED_TEXT);
        assert_eq!(tool_err(&engine, "get_recording_preflight", json!({})), APP_REQUIRED_TEXT);
        assert_eq!(tool_err(&engine, "get_self_voice_enrollment", json!({})), APP_REQUIRED_TEXT);
        for name in [
            "start_recording",
            "stop_recording",
            "reconnect_recording",
            "mark_live_highlight",
            "capture_live_screenshot",
            "add_live_note",
            "play_meeting_audio",
            "pause_meeting_audio",
            "retry_post_meeting",
            "test_recording_inputs",
            "remember_speaker_voice",
            "start_self_voice_enrollment",
            "cancel_self_voice_enrollment",
            "add_meeting_speaker",
            "merge_meeting_speakers",
            "review_speaker_voice_match",
            "seek_meeting_playback",
            "set_recording_shortcut",
        ] {
            assert_eq!(
                tool_err(&engine, name, json!({})),
                APP_REQUIRED_TEXT,
                "{name}"
            );
        }
    }

    #[test]
    fn every_schema_tool_is_routed() {
        let dir = tempfile::tempdir().unwrap();
        let engine = test_engine(dir.path());
        let meeting: Value = serde_json::from_str(MEETING_TOOLS_JSON).unwrap();
        for tool_def in meeting.as_array().unwrap() {
            let name = tool_def["name"].as_str().unwrap();
            let result = mcp_tools::call(&engine, name, &json!({}), false);
            if let Err(error) = result {
                assert_ne!(
                    error.message, "未知的声迹工具。",
                    "tool {name} is listed in meeting.tools.json but not routed"
                );
                continue;
            }
        }
        // The standalone glossary tool is only callable from the glossary entry.
        assert_eq!(
            tool_err(&engine, "import_meeting_glossary", json!({})),
            "请用 import_meeting_glossary 提交 entries 数组。"
        );
        let glossary: Value = serde_json::from_str(GLOSSARY_TOOLS_JSON).unwrap();
        assert_eq!(
            glossary[0]["name"],
            "import_meeting_glossary"
        );
    }

    #[test]
    fn bridge_roundtrip_and_security() {
        use std::time::Duration;
        let dir = tempfile::tempdir().unwrap();
        copy_dir_all(&fixture_dir(), dir.path());
        let main = main_engine(dir.path());
        maybe_auto_import(&main).unwrap();
        let client = test_engine(dir.path());
        // Without a main instance, L/M stay APP_REQUIRED.
        assert_eq!(
            tool_err(&client, "get_live_recording", json!({})),
            APP_REQUIRED_TEXT
        );
        start_bridge(main.clone()).unwrap();
        let bridge_path = mcp_bridge::bridge_file_path(&client);
        let info: Value = serde_json::from_slice(&fs::read(&bridge_path).unwrap()).unwrap();
        assert_eq!(info["version"], 1);
        assert_eq!(info["transport"], "pipe");
        assert_eq!(info["library"], mcp_bridge::library_hash(client.root()));
        assert_eq!(info["pid"], std::process::id());
        assert!(info["token"].as_str().unwrap().len() >= 32);
        assert!(info["pipe"].as_str().unwrap().starts_with("shengji-mcp-"));
        assert!(info.get("root").is_none());
        assert!(!info.to_string().contains("Shengji-QA"));
        // Real L tools forwarded from the MCP-side engine over the bridge.
        let live = tool(&client, "get_live_recording", json!({}));
        assert_eq!(live["phase"], "idle");
        assert_eq!(live["meeting_id"], Value::Null);
        assert_eq!(live["annotations"], json!([]));
        assert_eq!(live["feedback"], Value::Null);
        assert_eq!(live["is_playing"], false);
        assert_eq!(live["playing_track"], "microphone");
        let preflight = tool(&client, "get_recording_preflight", json!({}));
        assert!(preflight["microphone"].is_string());
        assert!(preflight["meeting_audio"].is_string());
        assert_eq!(preflight["checking"], false);
        let voice = tool(&client, "get_self_voice_enrollment", json!({}));
        assert_eq!(voice["active"], false);
        assert_eq!(voice["seconds"], 0.0);
        // Read-only mode allows L tools and the bridge rejects M tools.
        let readonly = mcp_tools::call_with_mode(
            &client,
            "get_recording_preflight",
            &json!({}),
            false,
            true,
        )
        .unwrap();
        match readonly {
            ToolOutput::Structured(value) => assert!(value["microphone"].is_string()),
            ToolOutput::Text(_) => panic!("expected structured output"),
        }
        let denied = mcp_bridge::forward_request(
            &client,
            "start_recording",
            &json!({}),
            "readonly",
            Duration::from_secs(5),
        )
        .unwrap_err();
        assert_eq!(denied.message, "未知的声迹工具。");
        // F/O tools are never bridged.
        let denied = mcp_bridge::forward_request(
            &client,
            "list_meetings",
            &json!({}),
            "write",
            Duration::from_secs(5),
        )
        .unwrap_err();
        assert_eq!(denied.message, "未知的声迹工具。");
        // Wrong token and wrong library are rejected like a missing window.
        let original = fs::read(&bridge_path).unwrap();
        let mut tampered: Value = serde_json::from_slice(&original).unwrap();
        tampered["token"] = json!("0".repeat(64));
        fs::write(&bridge_path, serde_json::to_vec(&tampered).unwrap()).unwrap();
        assert_eq!(
            tool_err(&client, "get_live_recording", json!({})),
            APP_REQUIRED_TEXT
        );
        let mut tampered: Value = serde_json::from_slice(&original).unwrap();
        tampered["library"] = json!("0000000000000000");
        fs::write(&bridge_path, serde_json::to_vec(&tampered).unwrap()).unwrap();
        assert_eq!(
            tool_err(&client, "get_live_recording", json!({})),
            APP_REQUIRED_TEXT
        );
        fs::write(&bridge_path, &original).unwrap();
        // Descriptor is readable only by the current user.
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            let output = std::process::Command::new("icacls")
                .arg(&bridge_path)
                .creation_flags(0x0800_0000)
                .output()
                .unwrap();
            let text = String::from_utf8_lossy(&output.stdout);
            let aces: Vec<&str> = text.lines().filter(|line| line.contains(":(")).collect();
            assert_eq!(aces.len(), 1, "unexpected bridge ACL: {text}");
        }
    }

    #[test]
    fn main_instance_read_playback_and_speakers() {
        let dir = tempfile::tempdir().unwrap();
        copy_dir_all(&fixture_dir(), dir.path());
        let engine = main_engine(dir.path());
        maybe_auto_import(&engine).unwrap();
        let fixture_id = "05F3AD37-55B5-483B-ABD9-233DEE026541";
        // Idle L tools.
        let live = main_tool(&engine, "get_live_recording", json!({}));
        assert_eq!(live["phase"], "idle");
        assert_eq!(live["seconds"], 0.0);
        assert_eq!(live["meeting_id"], Value::Null);
        assert_eq!(live["annotations"], json!([]));
        assert_eq!(live["selected_id"], Value::Null);
        assert_eq!(live["is_playing"], false);
        assert_eq!(live["playback_position"], 0.0);
        assert_eq!(live["playing_track"], "microphone");
        let preflight = main_tool(&engine, "get_recording_preflight", json!({}));
        assert!(preflight["microphone"].as_str().unwrap().contains("麦克风"));
        assert!(preflight["meeting_audio"].is_string());
        assert_eq!(preflight["checking"], false);
        // No session errors for recording-only tools.
        assert_eq!(
            main_tool_err(&engine, "stop_recording", json!({})),
            "当前没有正在录制的会议。"
        );
        assert_eq!(
            main_tool_err(&engine, "add_live_note", json!({"text": "x"})),
            "请先开始录音。"
        );
        assert_eq!(
            main_tool_err(&engine, "capture_live_screenshot", json!({})),
            "请先开始录音。"
        );
        assert_eq!(
            main_tool_err(&engine, "mark_live_highlight", json!({})),
            "请先开始录音。"
        );
        assert_eq!(
            main_tool_err(&engine, "reconnect_recording", json!({})),
            "当前没有正在录制的会议。"
        );
        // Real PlaybackEngine: play / live status / pause / seek / toggle.
        let played = main_tool(
            &engine,
            "play_meeting_audio",
            json!({"meeting_id": fixture_id, "track": "microphone"}),
        );
        assert_eq!(played["accepted"], true);
        let live = main_tool(&engine, "get_live_recording", json!({}));
        assert_eq!(live["is_playing"], true);
        assert_eq!(live["playing_track"], "microphone");
        assert_eq!(live["selected_id"], fixture_id);
        assert_eq!(
            main_tool_err(
                &engine,
                "play_meeting_audio",
                json!({"meeting_id": fixture_id, "track": "bad"})
            ),
            "当前音轨不可播放。"
        );
        assert_eq!(
            main_tool_err(
                &engine,
                "play_meeting_audio",
                json!({"meeting_id": fixture_id, "track": "microphone", "seconds": -1})
            ),
            "回听时间无效。"
        );
        assert_eq!(
            main_tool(
                &engine,
                "pause_meeting_audio",
                json!({})
            )["accepted"],
            true
        );
        let live = main_tool(&engine, "get_live_recording", json!({}));
        assert_eq!(live["is_playing"], false);
        let seeked = main_tool(&engine, "seek_meeting_playback", json!({"seconds": 5}));
        assert_eq!(seeked["accepted"], true);
        let live = main_tool(&engine, "get_live_recording", json!({}));
        assert!(
            (live["playback_position"].as_f64().unwrap() - 5.0).abs() < 0.5,
            "position after seek: {}",
            live["playback_position"]
        );
        assert_eq!(live["is_playing"], false);
        // Same track without seconds toggles the paused player back on.
        main_tool(
            &engine,
            "play_meeting_audio",
            json!({"meeting_id": fixture_id, "track": "microphone"}),
        );
        let live = main_tool(&engine, "get_live_recording", json!({}));
        assert_eq!(live["is_playing"], true);
        // Explicit seconds seeks and starts the other track.
        main_tool(
            &engine,
            "play_meeting_audio",
            json!({"meeting_id": fixture_id, "track": "meeting", "seconds": 3}),
        );
        let live = main_tool(&engine, "get_live_recording", json!({}));
        assert_eq!(live["playing_track"], "meeting");
        assert_eq!(live["is_playing"], true);
        assert!(
            (live["playback_position"].as_f64().unwrap() - 3.0).abs() < 0.6,
            "position after play(seconds): {}",
            live["playback_position"]
        );
        main_tool(&engine, "pause_meeting_audio", json!({}));
        assert_eq!(
            main_tool_err(&engine, "seek_meeting_playback", json!({"seconds": -1})),
            "回听时间无效。"
        );
        // Speaker add / merge / review negative.
        let added = main_tool(
            &engine,
            "add_meeting_speaker",
            json!({"meeting_id": fixture_id, "model": "senseVoice"}),
        );
        assert_eq!(added["updated"], true);
        let speakers = tool(
            &engine,
            "get_meeting_speakers",
            json!({"meeting_id": fixture_id, "model": "senseVoice"}),
        );
        let rows = speakers["speakers"].as_array().unwrap();
        assert_eq!(rows.len(), 3);
        let new_speaker = rows
            .iter()
            .find(|row| row["name"] == "说话人 1")
            .expect("added speaker");
        assert!(new_speaker.get("confirmedByUser").is_none());
        let new_id = new_speaker["id"].as_str().unwrap().to_string();
        let merged = main_tool(
            &engine,
            "merge_meeting_speakers",
            json!({"meeting_id": fixture_id, "model": "senseVoice", "speaker_id": new_id, "target_id": "b"}),
        );
        assert_eq!(merged["updated"], true);
        let speakers = tool(
            &engine,
            "get_meeting_speakers",
            json!({"meeting_id": fixture_id, "model": "senseVoice"}),
        );
        assert_eq!(speakers["speakers"].as_array().unwrap().len(), 2);
        assert_eq!(
            main_tool_err(
                &engine,
                "merge_meeting_speakers",
                json!({"meeting_id": fixture_id, "model": "senseVoice", "speaker_id": "a", "target_id": "a"})
            ),
            "请提供两个不同的现有说话人。"
        );
        assert_eq!(
            main_tool_err(
                &engine,
                "review_speaker_voice_match",
                json!({"meeting_id": fixture_id, "model": "senseVoice", "speaker_id": "a", "accept": false})
            ),
            "这个说话人没有可审核的声纹匹配。"
        );
    }

    #[test]
    fn main_instance_jobs_voice_and_shortcut() {
        let dir = tempfile::tempdir().unwrap();
        copy_dir_all(&fixture_dir(), dir.path());
        let engine = main_engine(dir.path());
        maybe_auto_import(&engine).unwrap();
        let fixture_id = "05F3AD37-55B5-483B-ABD9-233DEE026541";
        // retry_post_meeting: imported job is complete -> not retryable.
        assert_eq!(
            main_tool_err(
                &engine,
                "retry_post_meeting",
                json!({"meeting_id": fixture_id})
            ),
            "该会议没有可重试的会后任务。"
        );
        // Insert a failed post-meeting job and retry it.
        let now = shengji_domain::now_iso();
        engine
            .store
            .write(|conn| {
                conn.execute(
                    "INSERT INTO jobs(id,meeting_id,kind,mode,model,stage,attempt,base_rev,params_json,cancel_requested,updated_at,created_at,can_cancel)
                     VALUES('mcp-retry-job',?1,'post_meeting','transcript','senseVoice','failed',1,1,'{}',0,?2,?2,0)",
                    rusqlite::params![fixture_id, &now],
                )
                .map_err(crate::util::db_fault)?;
                Ok(())
            })
            .unwrap();
        let retried = main_tool(
            &engine,
            "retry_post_meeting",
            json!({"meeting_id": fixture_id}),
        );
        assert_eq!(retried["accepted"], true);
        let stage: String = engine
            .store
            .read(|conn| {
                conn.query_row(
                    "SELECT stage FROM jobs WHERE id='mcp-retry-job'",
                    [],
                    |r| r.get(0),
                )
                .map_err(crate::util::db_fault)
            })
            .unwrap();
        assert_eq!(stage, "queued");
        // The scheduler is disabled in this unit test; mark the job terminal
        // again so later speaker tools see an idle meeting.
        engine
            .store
            .write(|conn| {
                conn.execute(
                    "UPDATE jobs SET stage='failed' WHERE id='mcp-retry-job'",
                    [],
                )
                .map_err(crate::util::db_fault)?;
                Ok(())
            })
            .unwrap();

        // Voice: confirmations and local consent are required.
        assert_eq!(
            main_tool_err(
                &engine,
                "remember_speaker_voice",
                json!({"meeting_id": fixture_id, "model": "senseVoice", "speaker_id": "a", "confirm": false})
            ),
            "请确认允许声迹记住这位说话人的声音。"
        );
        assert_eq!(
            main_tool_err(
                &engine,
                "remember_speaker_voice",
                json!({"meeting_id": fixture_id, "model": "senseVoice", "speaker_id": "a", "confirm": true})
            ),
            "缺少本机授权：请在声迹中确认后再试。"
        );
        assert_eq!(
            main_tool_err(
                &engine,
                "start_self_voice_enrollment",
                json!({"name": "我", "confirm": false})
            ),
            "请明确确认本人声纹采样。"
        );
        assert_eq!(
            main_tool_err(
                &engine,
                "start_self_voice_enrollment",
                json!({"name": "我", "confirm": true})
            ),
            "缺少本机授权：请在声迹中确认后再试。"
        );
        assert_eq!(
            main_tool(
                &engine,
                "cancel_self_voice_enrollment",
                json!({})
            )["accepted"],
            true
        );
        let status = main_tool(&engine, "get_self_voice_enrollment", json!({}));
        assert_eq!(status["active"], false);
        assert_eq!(status["message"], "已取消声纹录制。");

        // Voice match review: automatic rejection restores a generic name.
        let profile_id = "11111111-2222-3333-4444-555555555555";
        let consent_id = "mcp-voice-consent";
        engine
            .store
            .write(|conn| {
                conn.execute(
                    "INSERT INTO profiles(id,name,model_version,verified,consent_at) VALUES(?1,'声纹甲','test',0,?2)",
                    rusqlite::params![profile_id, &now],
                )
                .map_err(crate::util::db_fault)?;
                conn.execute(
                    "INSERT INTO consents(id,purpose,target,scope,at,expires_at,revoked_at) VALUES(?1,'voice','voiceprint','mcp-test',?2,NULL,NULL)",
                    rusqlite::params![consent_id, &now],
                )
                .map_err(crate::util::db_fault)?;
                conn.execute(
                    "UPDATE speakers SET match_state='automatic', profile_id=?1 WHERE doc_id=(SELECT id FROM docs WHERE meeting_id=?2 AND model='senseVoice' AND active=1) AND id='a'",
                    rusqlite::params![profile_id, fixture_id],
                )
                .map_err(crate::util::db_fault)?;
                Ok(())
            })
            .unwrap();
        let rejected = main_tool(
            &engine,
            "review_speaker_voice_match",
            json!({"meeting_id": fixture_id, "model": "senseVoice", "speaker_id": "a", "accept": false}),
        );
        assert_eq!(rejected["updated"], true);
        let speakers = tool(
            &engine,
            "get_meeting_speakers",
            json!({"meeting_id": fixture_id, "model": "senseVoice"}),
        );
        let a = speakers["speakers"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["id"] == "a")
            .unwrap();
        assert_eq!(a["name"], "说话人 1");
        assert_eq!(a["voiceMatchDeclined"], true);
        assert!(a.get("confirmedByUser").is_none());
        // Accepting a voice match renames the speaker to the profile name and
        // confirms it.
        engine
            .store
            .write(|conn| {
                conn.execute(
                    "UPDATE speakers SET match_state='automatic', profile_id=?1 WHERE doc_id=(SELECT id FROM docs WHERE meeting_id=?2 AND model='senseVoice' AND active=1) AND id='b'",
                    rusqlite::params![profile_id, fixture_id],
                )
                .map_err(crate::util::db_fault)?;
                Ok(())
            })
            .unwrap();
        let accepted = main_tool(
            &engine,
            "review_speaker_voice_match",
            json!({"meeting_id": fixture_id, "model": "senseVoice", "speaker_id": "b", "accept": true}),
        );
        assert_eq!(accepted["updated"], true);
        let speakers = tool(
            &engine,
            "get_meeting_speakers",
            json!({"meeting_id": fixture_id, "model": "senseVoice"}),
        );
        let b = speakers["speakers"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["id"] == "b")
            .unwrap();
        assert_eq!(b["name"], "声纹甲");
        assert_eq!(b["confirmedByUser"], true);
        assert!(b.get("voiceMatch").is_none());

        // Shortcut validation and round-trip through preferences.
        assert_eq!(
            main_tool_err(
                &engine,
                "set_recording_shortcut",
                json!({"key_code": 999, "modifiers": 0x1200})
            ),
            "录音快捷键无效。"
        );
        assert_eq!(
            main_tool_err(
                &engine,
                "set_recording_shortcut",
                json!({"key_code": 14, "modifiers": 0x0200})
            ),
            "录音快捷键无效。"
        );
        assert_eq!(
            main_tool_err(
                &engine,
                "set_recording_shortcut",
                json!({"key_code": -1, "modifiers": 0x1200})
            ),
            "请提供有效的快捷键键码。"
        );
        assert_eq!(
            main_tool_err(
                &engine,
                "set_recording_shortcut",
                json!({"modifiers": 0x1200})
            ),
            "缺少有效的 key_code。"
        );
        let set = main_tool(
            &engine,
            "set_recording_shortcut",
            json!({"key_code": 15, "modifiers": 0x1A00}),
        );
        assert_eq!(set["label"], "⌃⌥⇧R");
        let current = tool(&engine, "get_recording_shortcut", json!({}));
        assert_eq!(current["key_code"], 15);
        assert_eq!(current["modifiers"], 0x1A00);
        assert_eq!(current["label"], "⌃⌥⇧R");
        let second = main_tool(
            &engine,
            "set_recording_shortcut",
            json!({"key_code": 1, "modifiers": 0x1A00}),
        );
        assert_eq!(second["label"], "⌃⌥⇧S");
        let current = tool(&engine, "get_recording_shortcut", json!({}));
        assert_eq!(current["key_code"], 1);
        assert_eq!(current["modifiers"], 0x1A00);
        assert_eq!(current["label"], "⌃⌥⇧S");
    }

    #[test]
    fn main_instance_recording_flow() {
        let dir = tempfile::tempdir().unwrap();
        copy_dir_all(&fixture_dir(), dir.path());
        let engine = main_engine(dir.path());
        maybe_auto_import(&engine).unwrap();
        // Keep the post-meeting queue manual so the second recording can start
        // immediately after the first one stops.
        tool(
            &engine,
            "set_post_meeting_mode",
            json!({"mode": "manual", "transcription_model": "senseVoice"}),
        );
        // Start a real recording. If the CI host has no capture device the
        // test still exercises the no-session guard paths below.
        let started = mcp_tools::call_main_tool(
            &engine,
            "start_recording",
            &json!({"title": "桥接录音测试"}),
            "write",
        );
        if let Err(error) = &started {
            eprintln!("skipping live recording assertions: {}", error.message);
            return;
        }
        let live = main_tool(&engine, "get_live_recording", json!({}));
        assert_eq!(live["phase"], "recording");
        let meeting_id = live["meeting_id"].as_str().unwrap().to_string();
        // Notes, highlight and screenshot land in the live annotations.
        assert_eq!(
            main_tool(
                &engine,
                "add_live_note",
                json!({"text": "桥接测试笔记"})
            )["accepted"],
            true
        );
        assert_eq!(
            main_tool(&engine, "mark_live_highlight", json!({}))["accepted"],
            true
        );
        let shot = main_tool(&engine, "capture_live_screenshot", json!({}));
        assert_eq!(shot["accepted"], true);
        assert_eq!(
            main_tool(&engine, "reconnect_recording", json!({}))["accepted"],
            true
        );
        let live = main_tool(&engine, "get_live_recording", json!({}));
        let annotations = live["annotations"].as_array().unwrap();
        assert!(annotations
            .iter()
            .any(|item| item["kind"] == "note" && item["text"] == "桥接测试笔记"));
        assert!(annotations
            .iter()
            .any(|item| item["kind"] == "highlight"));
        let screenshot = annotations
            .iter()
            .find(|item| item["kind"] == "screenshot")
            .expect("live screenshot annotation");
        assert!(std::path::Path::new(screenshot["image_path"].as_str().unwrap()).is_file());
        assert_eq!(
            main_tool_err(&engine, "add_live_note", json!({"text": "  "})),
            "缺少有效的 text。"
        );
        // Stop saves the meeting together with the annotations.
        let stopped = main_tool(&engine, "stop_recording", json!({}));
        assert_eq!(stopped["accepted"], true);
        let live = main_tool(&engine, "get_live_recording", json!({}));
        assert_eq!(live["phase"], "idle");
        assert_eq!(live["meeting_id"], Value::Null);
        let meeting = tool(
            &engine,
            "get_meeting",
            json!({"meeting_id": meeting_id}),
        );
        assert_eq!(meeting["title"], "桥接录音测试");
        let timeline = tool(
            &engine,
            "get_meeting_timeline",
            json!({"meeting_id": meeting_id}),
        );
        assert!(timeline["total"].as_u64().unwrap() >= 3);
        // A second start while the post-meeting job runs (or after stop) is
        // allowed only when the engine is idle again; here no job runs because
        // the scheduler is off, so a new recording may start and stop.
        let second = mcp_tools::call_main_tool(
            &engine,
            "start_recording",
            &json!({}),
            "write",
        )
        .unwrap();
        match second {
            ToolOutput::Structured(value) => assert_eq!(value["accepted"], true),
            ToolOutput::Text(_) => panic!("expected structured output"),
        }
        let live = main_tool(&engine, "get_live_recording", json!({}));
        assert_eq!(live["phase"], "recording");
        // Unnamed recordings use the source contract title.
        let default_id = live["meeting_id"].as_str().unwrap().to_string();
        let default_meeting = tool(
            &engine,
            "get_meeting",
            json!({"meeting_id": default_id}),
        );
        assert_eq!(default_meeting["title"], "会议录音");
        main_tool(&engine, "stop_recording", json!({}));
    }

    // -----------------------------------------------------------------------
    // AI-12: cross-meeting MCP tools (context reader + synchronous summary)
    // -----------------------------------------------------------------------

    const MULTI_A: &str = "AAAAAAAA-AAAA-4AAA-8AAA-AAAAAAAAAAAA";
    const MULTI_B: &str = "BBBBBBBB-BBBB-4BBB-8BBB-BBBBBBBBBBBB";
    const MULTI_C: &str = "CCCCCCCC-CCCC-4CCC-8CCC-CCCCCCCCCCCC";

    struct SummaryMock {
        port: u16,
        requests: Arc<AtomicUsize>,
        bodies: Arc<Mutex<Vec<Value>>>,
    }

    impl SummaryMock {
        fn start(replies: Vec<String>) -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").expect("bind summary mock");
            let port = listener.local_addr().unwrap().port();
            let requests = Arc::new(AtomicUsize::new(0));
            let bodies = Arc::new(Mutex::new(Vec::new()));
            let req = requests.clone();
            let bod = bodies.clone();
            std::thread::Builder::new()
                .name(format!("mcp-summary-mock-{port}"))
                .spawn(move || {
                    for stream in listener.incoming() {
                        let Ok(mut stream) = stream else { continue };
                        let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(10)));
                        let mut raw = Vec::new();
                        let mut buf = [0u8; 8192];
                        let mut content_length = 0usize;
                        let mut body_start = None;
                        loop {
                            let n = match std::io::Read::read(&mut stream, &mut buf) {
                                Ok(n) => n,
                                Err(_) => break,
                            };
                            if n == 0 {
                                break;
                            }
                            raw.extend_from_slice(&buf[..n]);
                            if body_start.is_none() {
                                if let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                                    body_start = Some(pos + 4);
                                    let head = String::from_utf8_lossy(&raw[..pos]).to_lowercase();
                                    for line in head.lines() {
                                        if let Some(v) = line.strip_prefix("content-length:") {
                                            content_length = v.trim().parse().unwrap_or(0);
                                        }
                                    }
                                }
                            }
                            if let Some(start) = body_start {
                                if raw.len() >= start + content_length {
                                    break;
                                }
                            }
                        }
                        let start = body_start.unwrap_or(raw.len());
                        let body_text =
                            String::from_utf8_lossy(&raw[start.min(raw.len())..]).to_string();
                        let parsed: Value =
                            serde_json::from_str(&body_text).unwrap_or_else(|_| json!({}));
                        let index = req.fetch_add(1, Ordering::SeqCst);
                        bod.lock().unwrap().push(parsed);
                        let content = replies
                            .get(index)
                            .or_else(|| replies.last())
                            .cloned()
                            .unwrap_or_default();
                        let payload = json!({
                            "id": "mock-summary",
                            "object": "chat.completion",
                            "choices": [{
                                "index": 0,
                                "message": {"role": "assistant", "content": content},
                                "finish_reason": "stop"
                            }],
                            "usage": {"prompt_tokens": 10, "completion_tokens": 20, "total_tokens": 30}
                        })
                        .to_string();
                        let response = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            payload.len(),
                            payload
                        );
                        let _ = std::io::Write::write_all(&mut stream, response.as_bytes());
                        let _ = std::io::Write::flush(&mut stream);
                    }
                })
                .expect("spawn summary mock");
            SummaryMock {
                port,
                requests,
                bodies,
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

    fn insert_multi_meeting(
        engine: &Arc<Engine>,
        id: &str,
        title: &str,
        segments: Vec<(&'static str, String, bool)>,
        with_doc: bool,
    ) {
        let now = shengji_domain::now_iso();
        let doc_id = uuid::Uuid::new_v4().to_string();
        let duration = 2000 * segments.len() as i64;
        engine
            .store
            .tx(|tx| {
                tx.execute(
                    "INSERT INTO meetings(id,title,manual_title,source,started_at,duration_ms,status,revision,extra_json) VALUES(?1,?2,1,'imported','2026-12-15T01:00:00Z',?3,'complete',1,'{}')",
                    params![id, title, duration],
                )
                .map_err(db_fault)?;
                if !with_doc {
                    return Ok(());
                }
                tx.execute(
                    "INSERT INTO docs(id,meeting_id,model,revision,created_at,parent_id,active,input_hash) VALUES(?1,?2,'senseVoice',1,?3,NULL,1,?4)",
                    params![doc_id, id, now, format!("input-{doc_id}")],
                )
                .map_err(db_fault)?;
                for (speaker_id, name) in [("sp-1", "许宁"), ("sp-2", "林晨")] {
                    tx.execute(
                        "INSERT INTO speakers(doc_id,id,name,confirmed,match_state,profile_id) VALUES(?1,?2,?3,1,NULL,NULL)",
                        params![doc_id, speaker_id, name],
                    )
                    .map_err(db_fault)?;
                }
                for (index, (name, text, hidden)) in segments.iter().enumerate() {
                    let ordinal = (index + 1) as i64;
                    let start = 2000 * index as i64;
                    let speaker_id = if *name == "许宁" { "sp-1" } else { "sp-2" };
                    tx.execute(
                        "INSERT INTO segments(doc_id,id,ordinal,track,start_ms,end_ms,raw,speaker_id,glossary_text,amount_text,manual_text,speaker_override,needs_review,possible_echo,duplicate,restored,details_json)
                         VALUES(?1,?2,?3,?4,?5,?6,?7,?8,NULL,NULL,NULL,0,0,0,?9,0,'{}')",
                        params![
                            doc_id,
                            format!("seg-{ordinal}"),
                            ordinal,
                            if ordinal % 2 == 1 { "meeting" } else { "microphone" },
                            start,
                            start + 1800,
                            text,
                            speaker_id,
                            *hidden as i64,
                        ],
                    )
                    .map_err(db_fault)?;
                }
                Ok(())
            })
            .expect("seed multi meeting");
    }

    fn seed_multi_lab() -> (tempfile::TempDir, Arc<Engine>) {
        let dir = tempfile::tempdir().unwrap();
        let engine = test_engine(dir.path());
        insert_multi_meeting(
            &engine,
            MULTI_A,
            "跨会-A",
            vec![
                ("许宁", "跨会A决定：外壳定为暖白色。".into(), false),
                ("林晨", "跨会A待办：周五寄出样机。".into(), false),
            ],
            true,
        );
        let filler = "跨会B：夜间亮度降低一半，外壳保持暖白色，样机周五寄出，请确认地址。".repeat(8);
        let mut b_segments: Vec<(&'static str, String, bool)> = vec![
            ("许宁", "跨会B决定：夜间亮度降低一半。".into(), false),
            ("林晨", "跨会B回声：夜间亮度降低一半。".into(), true),
        ];
        for i in 0..60 {
            b_segments.push(("许宁", format!("跨会B材料段落{i:02}：{filler}"), false));
        }
        insert_multi_meeting(&engine, MULTI_B, "跨会-B", b_segments, true);
        insert_multi_meeting(&engine, MULTI_C, "跨会-无稿", Vec::new(), false);
        (dir, engine)
    }

    fn configure_multi_provider(engine: &Arc<Engine>, base_url: &str) {
        engine
            .provider_save(
                Provider {
                    preset: "other".into(),
                    base_url: base_url.to_string(),
                    model: "mock-summary".into(),
                    sends_images: false,
                },
                "replace",
                Some("sk-multi-read-mock"),
                None,
                None,
            )
            .expect("save mock summary provider");
    }

    fn table_counts(engine: &Arc<Engine>, tables: &[&str]) -> Vec<i64> {
        tables
            .iter()
            .map(|table| {
                engine
                    .store
                    .read(|conn| {
                        conn.query_row(
                            &format!("SELECT count(*) FROM {table}"),
                            [],
                            |r| r.get::<_, i64>(0),
                        )
                        .map_err(db_fault)
                    })
                    .unwrap()
            })
            .collect()
    }

    fn docs_snapshot(engine: &Arc<Engine>) -> Vec<(String, i64)> {
        engine
            .store
            .read(|conn| {
                let mut stmt = conn
                    .prepare("SELECT id,active FROM docs ORDER BY id")
                    .map_err(db_fault)?;
                let rows = stmt
                    .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))
                    .map_err(db_fault)?;
                rows.collect::<Result<Vec<_>, _>>().map_err(db_fault)
            })
            .unwrap()
    }

    fn user_content(body: &Value) -> String {
        body.get("messages")
            .and_then(|v| v.as_array())
            .and_then(|messages| {
                messages
                    .iter()
                    .find(|message| message.get("role").and_then(|v| v.as_str()) == Some("user"))
            })
            .and_then(|message| message.get("content").and_then(|v| v.as_str()))
            .unwrap_or("")
            .to_string()
    }

    #[test]
    fn multi_meeting_context_behavior_and_budget() {
        let (_dir, engine) = seed_multi_lab();
        let tables = [
            "meetings",
            "docs",
            "segments",
            "minutes",
            "jobs",
            "job_results",
            "outbox",
            "requests",
        ];
        let before = table_counts(&engine, &tables);
        let docs_before = docs_snapshot(&engine);

        let ctx = tool(
            &engine,
            "get_multi_meeting_context",
            json!({"meeting_ids": [MULTI_A, MULTI_B, MULTI_C]}),
        );
        let rows = ctx["meetings"].as_array().unwrap();
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0]["id"], MULTI_A);
        assert_eq!(rows[1]["id"], MULTI_B);
        assert_eq!(rows[2]["id"], MULTI_C);
        assert_eq!(rows[0]["title"], "跨会-A");
        assert_eq!(rows[1]["title"], "跨会-B");
        assert_eq!(rows[2]["title"], "跨会-无稿");
        assert_eq!(rows[0]["content_type"], "transcript");
        assert_eq!(rows[0]["model"], "senseVoice");
        assert_eq!(rows[0]["truncated"], false);
        assert!(rows[0].get("current").is_none());
        let a_content = rows[0]["content"].as_str().unwrap();
        assert!(a_content.contains("跨会A决定"));
        assert!(a_content.contains("T1"));
        assert!(!a_content.contains("跨会B"), "A must not contain B material");
        assert_eq!(rows[1]["content_type"], "transcript");
        assert_eq!(rows[1]["truncated"], true, "B exceeds the default per-meeting budget");
        let b_content = rows[1]["content"].as_str().unwrap();
        assert!(b_content.contains("跨会B决定"));
        assert!(
            b_content.contains("回声") && b_content.contains("T2"),
            "hidden echo segments stay in get_multi_meeting_context with their original T ordinal"
        );
        assert!(!b_content.contains("跨会A"), "B must not contain A material");
        assert_eq!(rows[2]["content_type"], "unavailable");
        assert_eq!(rows[2]["content"], "");
        assert_eq!(rows[2]["truncated"], false);
        assert!(rows[2].get("model").is_none());
        assert_eq!(ctx["guidance"], mcp_tools::GUIDANCE);

        // characters_per_meeting is clamped to >=200 and applied per meeting.
        let small = tool(
            &engine,
            "get_multi_meeting_context",
            json!({"meeting_ids": [MULTI_A, MULTI_B, MULTI_C], "characters_per_meeting": 250}),
        );
        let small_rows = small["meetings"].as_array().unwrap();
        assert_eq!(small_rows[0]["truncated"], false);
        let small_b = small_rows[1]["content"].as_str().unwrap();
        assert_eq!(small_b.chars().count(), 250);
        assert!(small_b.contains("跨会B决定"));
        assert!(small_b.contains("回声"));
        assert_eq!(small_rows[1]["truncated"], true);
        assert!(!small_b.contains("跨会A"));
        assert_eq!(small_rows[2]["content_type"], "unavailable");

        // Case-insensitive IDs map to the right meeting and keep input order.
        let lower = tool(
            &engine,
            "get_multi_meeting_context",
            json!({"meeting_ids": [MULTI_B.to_lowercase(), MULTI_A.to_lowercase(), MULTI_C.to_lowercase()]}),
        );
        let lower_rows = lower["meetings"].as_array().unwrap();
        assert_eq!(lower_rows[0]["id"], MULTI_B);
        assert_eq!(lower_rows[1]["id"], MULTI_A);
        assert_eq!(lower_rows[2]["id"], MULTI_C);
        assert_eq!(lower_rows[0]["title"], "跨会-B");
        assert!(lower_rows[0]["content"].as_str().unwrap().contains("跨会B决定"));
        assert!(lower_rows[1]["content"].as_str().unwrap().contains("跨会A决定"));

        // Per mcp.md §2.2, context accepts 1–30 meetings (summary requires 2+).
        let one = tool(
            &engine,
            "get_multi_meeting_context",
            json!({"meeting_ids": [MULTI_A]}),
        );
        assert_eq!(one["meetings"].as_array().unwrap().len(), 1);
        assert_eq!(one["meetings"][0]["id"], MULTI_A);
        assert!(!one["meetings"][0]["content"].as_str().unwrap().is_empty());

        assert_eq!(
            tool_err(
                &engine,
                "get_multi_meeting_context",
                json!({"meeting_ids": []})
            ),
            "请选择 1–30 场不同的会议。"
        );
        let many: Vec<String> = (0..31).map(|_| uuid::Uuid::new_v4().to_string()).collect();
        assert_eq!(
            tool_err(
                &engine,
                "get_multi_meeting_context",
                json!({"meeting_ids": many})
            ),
            "请选择 1–30 场不同的会议。"
        );
        assert_eq!(
            tool_err(
                &engine,
                "get_multi_meeting_context",
                json!({"meeting_ids": [MULTI_A, MULTI_A.to_lowercase()]})
            ),
            "请选择 1–30 场不同的会议。"
        );
        let missing = tool_err(
            &engine,
            "get_multi_meeting_context",
            json!({"meeting_ids": [MULTI_A, "DDDDDDDD-DDDD-4DDD-8DDD-DDDDDDDDDDDD"]}),
        );
        assert!(missing.contains("找不到"), "missing meeting error: {missing}");
        assert_eq!(
            tool_err(
                &engine,
                "get_multi_meeting_context",
                json!({"meeting_ids": ["nope"]})
            ),
            "无效的会议 ID。"
        );
        assert_eq!(
            tool_err(
                &engine,
                "get_multi_meeting_context",
                json!({"meeting_ids": [MULTI_A], "content": "bad"})
            ),
            "纪要来源无效。"
        );

        assert_eq!(table_counts(&engine, &tables), before, "context reads must not write");
        assert_eq!(docs_snapshot(&engine), docs_before);
        eprintln!(
            "[AI-12 MCP context] 3 meetings: A transcript, B truncated, C unavailable; order/case mapping preserved; hidden echo T2 kept; cpm=250 truncates B to 250 chars; 1–30 accepted per spec; 0/31/duplicate/missing/invalid UUID/bad content rejected; 0 DB writes"
        );
    }

    #[test]
    fn multi_meeting_summary_remote_gates_sources_and_fallback() {
        let (_dir, engine) = seed_multi_lab();
        // Evidence labels follow meeting order and segment order: A has two
        // segments (S1/S2), so B's first segment is S3.
        let full = "## 各会议要点\n- 外壳定为暖白色 [S1]\n- 夜间亮度降低一半 [S3]";
        let partial_reply = "## 各会议要点\n- 外壳定为暖白色 [S1]";
        let mock = SummaryMock::start(vec![full.to_string(), partial_reply.to_string()]);

        // Default connection is local: no confirm_external gate; without local
        // models it fails at model availability, never at the external gate.
        let local_err = tool_err(
            &engine,
            "generate_multi_meeting_summary",
            json!({"meeting_ids": [MULTI_A, MULTI_B, MULTI_C]}),
        );
        assert!(
            local_err.contains("模型"),
            "local provider should pass the external gate and fail on model availability: {local_err}"
        );
        assert!(!local_err.contains("confirm_external"), "local provider must not ask confirm_external: {local_err}");
        assert_eq!(mock.requests(), 0);

        configure_multi_provider(&engine, &mock.base_url());
        let tables = [
            "meetings",
            "docs",
            "segments",
            "minutes",
            "jobs",
            "job_results",
            "outbox",
            "requests",
        ];
        let before = table_counts(&engine, &tables);
        let docs_before = docs_snapshot(&engine);

        assert_eq!(
            tool_err(
                &engine,
                "generate_multi_meeting_summary",
                json!({"meeting_ids": [MULTI_A, MULTI_B, MULTI_C]})
            ),
            "跨会议外部纪要请求须显式传 confirm_external=true。"
        );
        assert_eq!(mock.requests(), 0);

        // Revoked summary consent blocks remote generation even with confirm_external.
        engine
            .store
            .write(|conn| {
                conn.execute(
                    "UPDATE consents SET revoked_at=?1 WHERE purpose='summary' AND revoked_at IS NULL",
                    params![shengji_domain::now_iso()],
                )
                .map_err(db_fault)?;
                Ok(())
            })
            .unwrap();
        let no_consent = tool_err(
            &engine,
            "generate_multi_meeting_summary",
            json!({"meeting_ids": [MULTI_A, MULTI_B, MULTI_C], "confirm_external": true}),
        );
        assert!(
            no_consent.contains("外部模型会收到会议资料"),
            "consent gate: {no_consent}"
        );
        assert_eq!(mock.requests(), 0);

        assert!(engine
            .consent_issue("summary", "127.0.0.1", "multi-read-qa")
            .unwrap()
            .is_some());

        let result = tool(
            &engine,
            "generate_multi_meeting_summary",
            json!({"meeting_ids": [MULTI_A, MULTI_B, MULTI_C], "confirm_external": true}),
        );
        assert_eq!(mock.requests(), 1);
        let missing_line = format!("- 跨会-无稿（会议 ID：{MULTI_C}，暂无可定位的逐字稿）");
        assert_eq!(
            result["markdown"],
            format!("{full}\n{missing_line}\n"),
            "covered A/B plus a titled fallback for unavailable C"
        );
        assert_eq!(result["meeting_ids"], json!([MULTI_A, MULTI_B]));
        assert_eq!(result["partial_meeting_ids"], json!([MULTI_B, MULTI_C]));
        let refs = result["references"].as_array().unwrap();
        assert_eq!(refs.len(), 2);
        assert_eq!(refs[0]["meeting_id"], MULTI_A);
        assert_eq!(refs[0]["model"], "senseVoice");
        assert_eq!(refs[0]["segment_index"], 0);
        assert_eq!(refs[0]["seconds"], 0.0);
        assert_eq!(refs[0]["track"], "meeting");
        assert_eq!(refs[0]["reference"], "[00:00 T1]");
        assert!(refs[0].get("S").is_none());
        assert_eq!(refs[1]["meeting_id"], MULTI_B);
        assert_eq!(refs[1]["model"], "senseVoice");
        assert_eq!(refs[1]["segment_index"], 0);
        assert_eq!(refs[1]["track"], "meeting");
        assert_eq!(refs[1]["reference"], "[00:00 T1]");

        let prompt = user_content(&mock.bodies()[0]);
        assert!(prompt.contains("会议：跨会-A（ID：AAAAAAAA-AAAA-4AAA-8AAA-AAAAAAAAAAAA）"), "prompt missing A: {prompt}");
        assert!(prompt.contains("跨会A决定：外壳定为暖白色。"));
        assert!(prompt.contains("会议：跨会-B（ID：BBBBBBBB-BBBB-4BBB-8BBB-BBBBBBBBBBBB）"), "prompt missing B: {prompt}");
        assert!(prompt.contains("跨会B决定：夜间亮度降低一半。"));
        assert!(
            !prompt.contains("跨会-无稿") && !prompt.contains(MULTI_C),
            "unavailable meeting must not be sent as material: {prompt}"
        );
        assert!(prompt.contains("[S1]"), "evidence labels missing: {prompt}");

        // Synchronous summary: no minutes/job/job_results/outbox writes and no
        // change to single-meeting active docs.
        assert_eq!(table_counts(&engine, &tables), before, "summary must not persist");
        assert_eq!(docs_snapshot(&engine), docs_before);

        // If the model omits a meeting that had material, render appends the
        // deterministic fallback bullet (with a usable reference).
        let fallback = tool(
            &engine,
            "generate_multi_meeting_summary",
            json!({"meeting_ids": [MULTI_A, MULTI_B, MULTI_C], "confirm_external": true}),
        );
        assert_eq!(mock.requests(), 2);
        let md = fallback["markdown"].as_str().unwrap();
        assert!(md.starts_with("## 各会议要点"), "fallback markdown: {md}");
        assert!(md.contains("- 外壳定为暖白色 [S1]"));
        let expected_b = format!(
            "- 发言摘录：跨会B决定：夜间亮度降低一半。（会议 ID：{MULTI_B} [00:00 T1]）"
        );
        assert!(md.contains(&expected_b), "missing B fallback bullet: {md}");
        assert!(md.contains(&missing_line), "missing C titled line: {md}");
        assert_eq!(md.matches("跨会-无稿").count(), 1, "C appears once as the titled fallback: {md}");
        let fallback_refs = fallback["references"].as_array().unwrap();
        assert_eq!(fallback_refs.len(), 2);
        assert_eq!(fallback_refs[0]["meeting_id"], MULTI_A);
        assert_eq!(fallback_refs[1]["meeting_id"], MULTI_B);
        assert_eq!(fallback_refs[1]["reference"], "[00:00 T1]");
        assert_eq!(table_counts(&engine, &tables), before, "fallback summary must not persist");
        assert_eq!(docs_snapshot(&engine), docs_before);

        // Validation errors (all before any provider call).
        assert_eq!(
            tool_err(
                &engine,
                "generate_multi_meeting_summary",
                json!({"meeting_ids": [MULTI_A], "confirm_external": true})
            ),
            "跨会议纪要需要选择 2–30 场会议。"
        );
        assert_eq!(
            tool_err(
                &engine,
                "generate_multi_meeting_summary",
                json!({"meeting_ids": [MULTI_A, MULTI_A.to_lowercase()], "confirm_external": true})
            ),
            "请选择 1–30 场不同的会议。"
        );
        let many: Vec<String> = (0..31).map(|_| uuid::Uuid::new_v4().to_string()).collect();
        assert_eq!(
            tool_err(
                &engine,
                "generate_multi_meeting_summary",
                json!({"meeting_ids": many, "confirm_external": true})
            ),
            "跨会议纪要需要选择 2–30 场会议。"
        );
        let missing = tool_err(
            &engine,
            "generate_multi_meeting_summary",
            json!({"meeting_ids": [MULTI_A, "DDDDDDDD-DDDD-4DDD-8DDD-DDDDDDDDDDDD"], "confirm_external": true}),
        );
        assert!(missing.contains("找不到"), "missing meeting: {missing}");
        assert_eq!(
            tool_err(
                &engine,
                "generate_multi_meeting_summary",
                json!({"meeting_ids": [MULTI_A, "nope"], "confirm_external": true})
            ),
            "无效的会议 ID。"
        );
        assert_eq!(
            tool_err(
                &engine,
                "generate_multi_meeting_summary",
                json!({"meeting_ids": [MULTI_A, MULTI_C], "confirm_external": true})
            ),
            "至少要有两场会议已经转写或生成纪要。"
        );
        assert_eq!(mock.requests(), 2, "validation errors must not call the provider");
        eprintln!(
            "[AI-12 MCP summary] local provider passes external gate (fails on model availability only); remote requires confirm_external + valid consent; 3 meetings -> meeting_ids [A,B], partial [B,C], references for evidence [S1]/[S3] with expected fields, prompt excludes C and mixes no meeting material; uncovered B got deterministic 发言摘录 fallback + reference; unavailable C got a titled fallback line in markdown; summary is synchronous and writes 0 rows (no job_results/minutes/active-doc change); 1/duplicate/31/missing/invalid/only-one-material errors before provider call"
        );
    }

    fn install_multi_local_models(engine: &Arc<Engine>) {
        let cache = PathBuf::from(
            std::env::var("SHENGJI_MODEL_CACHE").unwrap_or_else(|_| r"D:\tools\_dl\models".into()),
        );
        let models = engine.models_root();
        for (id, file) in [
            ("text", "Qwen3VL-2B-Instruct-Q4_K_M.gguf"),
            ("vision", "mmproj-Qwen3VL-2B-Instruct-Q8_0.gguf"),
        ] {
            let def = crate::resources::asset_def(id).unwrap();
            let dir = crate::resources::asset_dir(&models, def);
            std::fs::create_dir_all(&dir).unwrap();
            let target = dir.join(file);
            if !target.exists() {
                let source = cache.join(file);
                if std::fs::hard_link(&source, &target).is_err() {
                    std::fs::copy(&source, &target).unwrap();
                }
            }
            assert!(target.exists(), "missing local model {}", target.display());
        }
    }

    #[test]
    #[ignore = "runs the real local Qwen3-VL model for generate_multi_meeting_summary"]
    fn multi_meeting_summary_local_provider_real_model() {
        let dir = tempfile::tempdir().unwrap();
        let engine = test_engine(dir.path());
        insert_multi_meeting(
            &engine,
            MULTI_A,
            "跨会-A",
            vec![
                ("许宁", "跨会A决定：外壳定为暖白色。".into(), false),
                ("林晨", "跨会A待办：周五寄出样机。".into(), false),
            ],
            true,
        );
        insert_multi_meeting(
            &engine,
            MULTI_B,
            "跨会-B",
            vec![
                ("许宁", "跨会B决定：夜间亮度降低一半。".into(), false),
                ("林晨", "跨会B待办：准备夜间模式样机。".into(), false),
            ],
            true,
        );
        install_multi_local_models(&engine);
        engine
            .provider_save(
                Provider {
                    preset: "local".into(),
                    base_url: String::new(),
                    model: String::new(),
                    sends_images: false,
                },
                "retain",
                None,
                None,
                None,
            )
            .expect("switch summary provider to local");
        let result = tool(
            &engine,
            "generate_multi_meeting_summary",
            json!({"meeting_ids": [MULTI_A, MULTI_B]}),
        );
        let md = result["markdown"].as_str().unwrap();
        assert!(md.starts_with("## 各会议要点"), "local markdown: {md}");
        assert!(!md.trim().is_empty());
        assert_eq!(result["meeting_ids"], json!([MULTI_A, MULTI_B]));
        assert!(result["partial_meeting_ids"].as_array().unwrap().is_empty());
        assert!(
            !result["references"].as_array().unwrap().is_empty(),
            "local summary should cite at least one transcript excerpt: {result}"
        );
        eprintln!(
            "[AI-12 MCP local] real local Qwen3-VL summary without confirm_external succeeded; markdown starts with 各会议要点; meeting_ids [A,B]; references non-empty; markdown={}",
            md.chars().take(160).collect::<String>()
        );
    }

    #[test]
    fn transcript_raw_includes_hidden_echo_rows_74() {
        let dir = tempfile::tempdir().unwrap();
        copy_dir_all(&fixture_dir(), dir.path());
        let engine = test_engine(dir.path());
        maybe_auto_import(&engine).unwrap();
        let fixture_id = "05F3AD37-55B5-483B-ABD9-233DEE026541";
        engine
            .store
            .write(|conn| {
                let doc: String = conn.query_row(
                    "SELECT id FROM docs WHERE meeting_id=?1 AND model='senseVoice' AND active=1",
                    params![fixture_id],
                    |r| r.get(0),
                )
                .map_err(db_fault)?;
                conn.execute(
                    "UPDATE segments SET duplicate=1, possible_echo=1 WHERE doc_id=?1 AND ordinal=2",
                    params![doc],
                )
                .map_err(db_fault)?;
                Ok(())
            })
            .unwrap();
        let filtered = tool(
            &engine,
            "get_meeting_transcript",
            json!({"meeting_id": fixture_id, "model": "senseVoice", "limit": 100}),
        );
        assert_eq!(filtered["total"], 7, "raw=false hides echoDuplicate rows");
        assert!(
            !filtered["segments"]
                .as_array()
                .unwrap()
                .iter()
                .any(|r| r["reference"] == "[00:02 T2]"),
            "hidden echo row must not appear in default transcript"
        );
        let raw = tool(
            &engine,
            "get_meeting_transcript",
            json!({"meeting_id": fixture_id, "model": "senseVoice", "raw": true, "limit": 100}),
        );
        assert_eq!(raw["total"], 8, "raw=true keeps hidden echo rows for audit");
        assert!(
            raw["segments"]
                .as_array()
                .unwrap()
                .iter()
                .any(|r| r["reference"] == "[00:02 T2]"),
            "raw transcript includes the hidden echo row"
        );
    }
}

//! Mac 资料导入（Windows）。
//!
//! 设计依据：`docs/specs/import.md`、`09-data/README.md` 与 `15-fixtures/Mac-Example`。
//! 本模块只读用户选择的源目录，不联网、不修改源文件、不继承 Mac 归档/密钥，
//! 也不把历史会后任务重新排入队列。
//!
//! 对外入口：
//! - [`preview_and_import`]：`preview=true` 只扫描并登记预检；`preview=false` 直接导入可导入项。
//! - [`preview_source`]：预检并返回完整报告（供前端展示与后续确认使用同一个 `token`）。
//! - [`import_with_token`]：用预检 `token` 确认导入；源目录或令牌变化会返回 `STALE_REVISION`。
//! - [`run`]：`migration.run {folderGrant, preview, token?}` 的 Rust 侧适配。
//! - [`preview_report`]：读取已登记的预检报告。
//!
//! 兼容注意：本模块不依赖新增 crate；SQL 参数全部使用元组，单条 INSERT 不超过
//! rusqlite 的 16 参数上限。

use crate::util::{db_fault, io_fault, sha256_bytes};
use chrono::{DateTime, TimeZone, Utc};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use shengji_domain::{
    codes, Fault, Migration, SKILL_FULL_ID, SKILL_GENERAL_ID, SKILL_SIMPLE_ID,
};
use shengji_store::Store;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

const SWIFT_EPOCH_OFFSET: f64 = 978_307_200.0;
const SAMPLE_RATE: u64 = 48_000;
const KNOWN_MODELS: [&str; 3] = ["senseVoice", "fireRed", "qwen"];
const PREVIEW_TTL_SECS: i64 = 30 * 60;
const MAX_WIN_PATH: usize = 259;

const KNOWN_MODES: [&str; 3] = ["room", "feishu", "tencent"];
const KNOWN_STATUSES: [&str; 3] = ["recording", "complete", "recovered"];
const KNOWN_TRACKS: [&str; 2] = ["microphone", "meeting"];
const KNOWN_KINDS: [&str; 3] = ["screenshot", "note", "highlight"];
const KNOWN_JOB_STAGES: [&str; 8] = [
    "queued",
    "transcribing",
    "localSpeakers",
    "normalizing",
    "naming",
    "analyzing",
    "complete",
    "failed",
];
const KNOWN_JOB_MODES: [&str; 3] = ["manual", "transcript", "transcriptAndSummary"];
const KNOWN_STYLES: [&str; 3] = ["simple", "general", "full"];

// ---------------------------------------------------------------------------
// Public API
// ---------------------------------------------------------------------------

/// 预检结果：令牌、完整报告与 `Migration` 摘要。
#[derive(Clone, Debug)]
pub struct Preflight {
    pub token: String,
    pub report: Value,
    pub migration: Migration,
}

/// 库级导入选项（`migration.run` 可选字段）。
///
/// 默认与 spec 一致：导入术语库、不导入 Inbox 待审批次、不导入声纹。
/// `voice_model_version` / `voice_dimension` 由 `Engine` 根据 Windows 当前
/// 声纹模型填充；直接调用本模块时可由调用方传入（测试用）。
#[derive(Clone, Debug)]
pub struct ImportOptions {
    pub include_glossary: bool,
    pub include_inbox: bool,
    pub include_voiceprints: bool,
    pub voice_consent: bool,
    pub voice_model_version: Option<String>,
    pub voice_dimension: Option<usize>,
}

impl Default for ImportOptions {
    fn default() -> Self {
        Self {
            include_glossary: true,
            include_inbox: false,
            include_voiceprints: false,
            voice_consent: false,
            voice_model_version: None,
            voice_dimension: None,
        }
    }
}

impl ImportOptions {
    /// 绑定到预检 token 的选择项（voiceConsent 是确认时的同意动作，不参与绑定）。
    pub fn selection_json(&self) -> Value {
        json!({
            "includeGlossary": self.include_glossary,
            "includeInbox": self.include_inbox,
            "includeVoiceprints": self.include_voiceprints,
        })
    }

    pub fn full_json(&self) -> Value {
        json!({
            "includeGlossary": self.include_glossary,
            "includeInbox": self.include_inbox,
            "includeVoiceprints": self.include_voiceprints,
            "voiceConsent": self.voice_consent,
        })
    }

    fn selection_matches(&self, saved: &ImportOptions) -> bool {
        self.include_glossary == saved.include_glossary
            && self.include_inbox == saved.include_inbox
            && self.include_voiceprints == saved.include_voiceprints
    }
}

/// 保持占位入口签名：`preview=true` 只扫描，`preview=false` 直接导入。
///
/// 预检不会写会议、音轨、文稿等正式数据，只登记 `import_previews`。
/// 确认时如需复用预检令牌，请调用 [`preview_source`] 后使用 [`import_with_token`]。
pub fn preview_and_import(
    store: &Store,
    source_dir: &Path,
    preview: bool,
) -> Result<Migration, Fault> {
    preview_and_import_with_options(store, source_dir, preview, &ImportOptions::default())
}

pub fn preview_and_import_with_options(
    store: &Store,
    source_dir: &Path,
    preview: bool,
    options: &ImportOptions,
) -> Result<Migration, Fault> {
    let _importing = store.import_guard();
    if preview {
        let preflight = preview_source_with_options(store, source_dir, options)?;
        Ok(preflight.migration)
    } else {
        import_fresh(store, source_dir, options)
    }
}

/// 只做预检并登记令牌，返回完整报告。不写任何会议数据。
pub fn preview_source(store: &Store, source_dir: &Path) -> Result<Preflight, Fault> {
    preview_source_with_options(store, source_dir, &ImportOptions::default())
}

pub fn preview_source_with_options(
    store: &Store,
    source_dir: &Path,
    options: &ImportOptions,
) -> Result<Preflight, Fault> {
    let _importing = store.import_guard();
    let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let scan = scan_source(store, source_dir, &now, options)?;
    let token = uuid::Uuid::new_v4().to_string();
    let (created, skipped, conflicts) = migration_lists(&scan.meetings, None);
    let library_summary = scan.library.clone();
    let migration = Migration {
        token: token.clone(),
        created,
        skipped,
        conflicts,
        library: Some(library_summary),
    };
    let report = build_preview_report(&scan, &token, &now, options);
    let report_text = report.to_string();
    store.write(|conn| {
        conn.execute(
            "INSERT OR REPLACE INTO import_previews(token,source_dir,created_at,report_json) VALUES(?1,?2,?3,?4)",
            (token.as_str(), scan.canonical_source.to_string_lossy().as_ref(), now.as_str(), report_text.as_str()),
        )
        .map_err(db_fault)?;
        Ok(())
    })?;
    Ok(Preflight {
        token,
        report,
        migration,
    })
}

/// 用预检令牌确认导入。令牌被消费（成功后删除），源目录变化返回 `STALE_REVISION`。
pub fn import_with_token(store: &Store, source_dir: &Path, token: &str) -> Result<Migration, Fault> {
    import_with_token_with_options(store, source_dir, token, &ImportOptions::default())
}

pub fn import_with_token_with_options(
    store: &Store,
    source_dir: &Path,
    token: &str,
    options: &ImportOptions,
) -> Result<Migration, Fault> {
    let _importing = store.import_guard();
    let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let saved = load_preview(store, token)?;
    if !options.selection_matches(&saved.options) {
        return Err(Fault::new(
            codes::STALE_REVISION,
            "库级导入选项（术语库/Inbox/声纹）与预检不一致，请重新预检后再确认。",
        ));
    }
    if options.include_voiceprints && !options.voice_consent {
        return Err(Fault::new(
            codes::NO_CONSENT,
            "导入 Mac 声纹需要用户明确勾选并同意；请确认同意后重新提交。",
        ));
    }
    let scan = scan_source(store, source_dir, &now, options)?;
    if saved.source_dir != scan.canonical_source.to_string_lossy() {
        return Err(Fault::new(
            codes::WRONG_SCOPE,
            "预检令牌对应的源目录与本次确认的目录不一致。",
        ));
    }
    if saved.source_fingerprint != scan.source_fingerprint {
        return Err(Fault::new(
            codes::STALE_REVISION,
            "源目录内容在预检后发生变化，请重新预检后再确认导入。",
        ));
    }
    let plan = plan_confirmation(&scan, &saved.item_states);
    execute_import(store, &scan, &token, &now, plan, true, options)
}

/// 适配 `migration.run {folderGrant, preview, token?}`。
pub fn run(
    store: &Store,
    source_dir: &Path,
    preview: bool,
    token: Option<&str>,
) -> Result<Migration, Fault> {
    run_with_options(store, source_dir, preview, token, &ImportOptions::default())
}

pub fn run_with_options(
    store: &Store,
    source_dir: &Path,
    preview: bool,
    token: Option<&str>,
    options: &ImportOptions,
) -> Result<Migration, Fault> {
    let _importing = store.import_guard();
    match (preview, token) {
        (true, _) => preview_and_import_with_options(store, source_dir, true, options),
        (false, Some(token)) => import_with_token_with_options(store, source_dir, token, options),
        (false, None) => preview_and_import_with_options(store, source_dir, false, options),
    }
}

/// `service::Engine::migration_run` 使用的入口，等价于 [`run`]。
pub fn run_migration(
    store: &Store,
    source_dir: &Path,
    preview: bool,
    token: Option<&str>,
) -> Result<Migration, Fault> {
    run(store, source_dir, preview, token)
}

/// 读取预检报告（不含敏感信息）。
pub fn preview_report(store: &Store, token: &str) -> Result<Value, Fault> {
    let text = store.read(|conn| {
        let mut stmt = conn
            .prepare("SELECT report_json FROM import_previews WHERE token=?1")
            .map_err(db_fault)?;
        let mut rows = stmt
            .query_map([token], |r| r.get::<_, String>(0))
            .map_err(db_fault)?;
        match rows.next() {
            Some(Ok(v)) => Ok(v),
            Some(Err(e)) => Err(db_fault(e)),
            None => Err(Fault::new(
                codes::NOT_FOUND,
                "找不到预检记录，可能已过期或已确认导入。",
            )),
        }
    })?;
    serde_json::from_str(&text)
        .map_err(|e| Fault::new(codes::INTERNAL, format!("预检报告损坏：{e}")))
}

fn import_fresh(
    store: &Store,
    source_dir: &Path,
    options: &ImportOptions,
) -> Result<Migration, Fault> {
    if options.include_voiceprints && !options.voice_consent {
        return Err(Fault::new(
            codes::NO_CONSENT,
            "导入 Mac 声纹需要用户明确勾选并同意；请确认同意后重新提交。",
        ));
    }
    let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let scan = scan_source(store, source_dir, &now, options)?;
    let token = uuid::Uuid::new_v4().to_string();
    let plan = plan_fresh(&scan);
    execute_import(store, &scan, &token, &now, plan, false, options)
}

struct SavedPreview {
    source_dir: String,
    item_states: BTreeMap<String, String>,
    source_fingerprint: String,
    options: ImportOptions,
}

fn load_preview(store: &Store, token: &str) -> Result<SavedPreview, Fault> {
    let (source_dir, created_at, report_text) = store.read(|conn| {
        let mut stmt = conn
            .prepare("SELECT source_dir,created_at,report_json FROM import_previews WHERE token=?1")
            .map_err(db_fault)?;
        let mut rows = stmt
            .query_map([token], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?))
            })
            .map_err(db_fault)?;
        match rows.next() {
            Some(Ok(v)) => Ok(v),
            Some(Err(e)) => Err(db_fault(e)),
            None => Err(Fault::new(
                codes::NOT_FOUND,
                "找不到预检令牌，可能已过期或已确认导入，请重新预检。",
            )),
        }
    })?;
    if preview_expired(&created_at) {
        return Err(Fault::new(
            codes::STALE_REVISION,
            "预检已超过 30 分钟，请重新预检后再确认导入。",
        ));
    }
    let report: Value = serde_json::from_str(&report_text)
        .map_err(|e| Fault::new(codes::INTERNAL, format!("预检报告损坏：{e}")))?;
    let source_fingerprint = report
        .get("sourceFingerprint")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let mut item_states = BTreeMap::new();
    if let Some(items) = report.get("items").and_then(Value::as_array) {
        for item in items {
            if let (Some(id), Some(state)) = (
                item.get("id").and_then(Value::as_str),
                item.get("state").and_then(Value::as_str),
            ) {
                item_states.insert(id.to_string(), state.to_string());
            }
        }
    }
    let options_value = report.get("options");
    let saved_options = ImportOptions {
        include_glossary: options_value
            .and_then(|o| o.get("includeGlossary"))
            .and_then(Value::as_bool)
            .unwrap_or(true),
        include_inbox: options_value
            .and_then(|o| o.get("includeInbox"))
            .and_then(Value::as_bool)
            .unwrap_or(false),
        include_voiceprints: options_value
            .and_then(|o| o.get("includeVoiceprints"))
            .and_then(Value::as_bool)
            .unwrap_or(false),
        voice_consent: false,
        voice_model_version: None,
        voice_dimension: None,
    };
    Ok(SavedPreview {
        source_dir,
        item_states,
        source_fingerprint,
        options: saved_options,
    })
}

fn preview_expired(created_at: &str) -> bool {
    match DateTime::parse_from_rfc3339(created_at) {
        Ok(dt) => (Utc::now() - dt.with_timezone(&Utc)).num_seconds() > PREVIEW_TTL_SECS,
        Err(_) => false,
    }
}

// ---------------------------------------------------------------------------
// Basic helpers: issues, JSON, dates, UUIDs, hashes, filesystem
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
struct Issue {
    code: &'static str,
    severity: &'static str,
    path: Option<String>,
    message: String,
}

impl Issue {
    fn error(code: &'static str, path: impl Into<Option<String>>, message: impl Into<String>) -> Self {
        Self {
            code,
            severity: "error",
            path: path.into(),
            message: message.into(),
        }
    }
    fn warning(code: &'static str, path: impl Into<Option<String>>, message: impl Into<String>) -> Self {
        Self {
            code,
            severity: "warning",
            path: path.into(),
            message: message.into(),
        }
    }
    fn to_json(&self) -> Value {
        json!({
            "code": self.code,
            "severity": self.severity,
            "path": self.path,
            "message": self.message,
        })
    }
}

fn push_issue(issues: &mut Vec<Issue>, issue: Issue) {
    // 同一 code+path+message 不重复堆积。
    if !issues.iter().any(|i| {
        i.code == issue.code && i.path == issue.path && i.message == issue.message
    }) {
        issues.push(issue);
    }
}

#[derive(Debug)]
struct ParseErr {
    code: &'static str,
    message: String,
}

impl ParseErr {
    fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

type PResult<T> = Result<T, ParseErr>;

fn as_object<'a>(v: &'a Value, what: &str) -> PResult<&'a Map<String, Value>> {
    v.as_object()
        .ok_or_else(|| ParseErr::new("corrupt_json", format!("{what} 不是 JSON 对象")))
}

fn req_str(m: &Map<String, Value>, key: &str) -> PResult<String> {
    match m.get(key) {
        Some(Value::String(s)) => Ok(s.clone()),
        Some(Value::Null) | None => Err(ParseErr::new("corrupt_json", format!("缺少必填字段 {key}"))),
        Some(_) => Err(ParseErr::new("corrupt_json", format!("字段 {key} 不是字符串"))),
    }
}

fn opt_str(m: &Map<String, Value>, key: &str) -> PResult<Option<String>> {
    match m.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.clone())),
        Some(_) => Err(ParseErr::new("corrupt_json", format!("字段 {key} 不是字符串"))),
    }
}

fn req_f64(m: &Map<String, Value>, key: &str) -> PResult<f64> {
    match m.get(key) {
        Some(Value::Number(n)) => match n.as_f64() {
            Some(v) if v.is_finite() => Ok(v),
            _ => Err(ParseErr::new("corrupt_json", format!("字段 {key} 不是有限数值"))),
        },
        Some(Value::Null) | None => Err(ParseErr::new("corrupt_json", format!("缺少必填字段 {key}"))),
        Some(_) => Err(ParseErr::new("corrupt_json", format!("字段 {key} 不是数值"))),
    }
}

fn opt_f64(m: &Map<String, Value>, key: &str) -> PResult<Option<f64>> {
    match m.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Number(n)) => match n.as_f64() {
            Some(v) if v.is_finite() => Ok(Some(v)),
            _ => Err(ParseErr::new("corrupt_json", format!("字段 {key} 不是有限数值"))),
        },
        Some(_) => Err(ParseErr::new("corrupt_json", format!("字段 {key} 不是数值"))),
    }
}

fn req_i64(m: &Map<String, Value>, key: &str) -> PResult<i64> {
    match m.get(key) {
        Some(Value::Number(n)) => n
            .as_i64()
            .ok_or_else(|| ParseErr::new("corrupt_json", format!("字段 {key} 不是整数"))),
        Some(Value::Null) | None => Err(ParseErr::new("corrupt_json", format!("缺少必填字段 {key}"))),
        Some(_) => Err(ParseErr::new("corrupt_json", format!("字段 {key} 不是整数"))),
    }
}

fn opt_i64(m: &Map<String, Value>, key: &str) -> PResult<Option<i64>> {
    match m.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Number(n)) => n
            .as_i64()
            .map(Some)
            .ok_or_else(|| ParseErr::new("corrupt_json", format!("字段 {key} 不是整数"))),
        Some(_) => Err(ParseErr::new("corrupt_json", format!("字段 {key} 不是整数"))),
    }
}

fn req_bool(m: &Map<String, Value>, key: &str) -> PResult<bool> {
    match m.get(key) {
        Some(Value::Bool(b)) => Ok(*b),
        Some(Value::Null) | None => Err(ParseErr::new("corrupt_json", format!("缺少必填字段 {key}"))),
        Some(_) => Err(ParseErr::new("corrupt_json", format!("字段 {key} 不是布尔值"))),
    }
}

fn opt_bool(m: &Map<String, Value>, key: &str) -> PResult<Option<bool>> {
    match m.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Bool(b)) => Ok(Some(*b)),
        Some(_) => Err(ParseErr::new("corrupt_json", format!("字段 {key} 不是布尔值"))),
    }
}

fn req_arr<'a>(m: &'a Map<String, Value>, key: &str) -> PResult<&'a Vec<Value>> {
    match m.get(key) {
        Some(Value::Array(a)) => Ok(a),
        Some(Value::Null) | None => Err(ParseErr::new("corrupt_json", format!("缺少必填字段 {key}"))),
        Some(_) => Err(ParseErr::new("corrupt_json", format!("字段 {key} 不是数组"))),
    }
}

fn opt_arr<'a>(m: &'a Map<String, Value>, key: &str) -> PResult<Option<&'a Vec<Value>>> {
    match m.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Array(a)) => Ok(Some(a)),
        Some(_) => Err(ParseErr::new("corrupt_json", format!("字段 {key} 不是数组"))),
    }
}

fn opt_obj<'a>(m: &'a Map<String, Value>, key: &str) -> PResult<Option<&'a Map<String, Value>>> {
    match m.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Object(o)) => Ok(Some(o)),
        Some(_) => Err(ParseErr::new("corrupt_json", format!("字段 {key} 不是对象"))),
    }
}

fn req_uuid(m: &Map<String, Value>, key: &str) -> PResult<String> {
    let raw = req_str(m, key)?;
    norm_uuid(&raw)
        .ok_or_else(|| ParseErr::new("corrupt_json", format!("字段 {key} 不是合法 UUID")))
}

fn opt_uuid(m: &Map<String, Value>, key: &str) -> PResult<Option<String>> {
    match opt_str(m, key)? {
        None => Ok(None),
        Some(raw) => norm_uuid(&raw)
            .map(Some)
            .ok_or_else(|| ParseErr::new("corrupt_json", format!("字段 {key} 不是合法 UUID"))),
    }
}

fn norm_uuid(s: &str) -> Option<String> {
    uuid::Uuid::parse_str(s.trim())
        .ok()
        .map(|u| u.to_string().to_uppercase())
}

fn unknown_keys(m: &Map<String, Value>, known: &[&str]) -> Map<String, Value> {
    let mut out = Map::new();
    for (k, v) in m {
        if !known.contains(&k.as_str()) {
            out.insert(k.clone(), v.clone());
        }
    }
    out
}

fn swift_date_to_unix(v: &Value) -> Result<f64, String> {
    match v {
        Value::Number(n) => {
            let f = n.as_f64().ok_or_else(|| "日期数值无效".to_string())?;
            if !f.is_finite() {
                return Err("日期数值不是有限数".into());
            }
            Ok(f + SWIFT_EPOCH_OFFSET)
        }
        Value::String(s) => parse_iso_to_unix(s),
        _ => Err("日期字段类型错误".into()),
    }
}

fn parse_iso_to_unix(s: &str) -> Result<f64, String> {
    let dt = DateTime::parse_from_rfc3339(s.trim())
        .map_err(|_| format!("无法解析 ISO 日期 {s}"))?;
    Ok(dt.timestamp() as f64 + dt.timestamp_subsec_nanos() as f64 / 1_000_000_000.0)
}

fn date_field(m: &Map<String, Value>, key: &str) -> PResult<f64> {
    match m.get(key) {
        None | Some(Value::Null) => Err(ParseErr::new("corrupt_json", format!("缺少必填字段 {key}"))),
        Some(v) => swift_date_to_unix(v).map_err(|e| ParseErr::new("corrupt_json", e)),
    }
}

fn unix_to_iso(unix: f64) -> String {
    if !unix.is_finite() {
        return "1970-01-01T00:00:00Z".to_string();
    }
    let total_micros = (unix * 1_000_000.0).round() as i64;
    let secs = total_micros.div_euclid(1_000_000);
    let micros = total_micros.rem_euclid(1_000_000) as u32;
    match Utc.timestamp_opt(secs, micros * 1000).single() {
        Some(dt) => {
            if micros == 0 {
                dt.to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
            } else {
                dt.to_rfc3339_opts(chrono::SecondsFormat::Micros, true)
            }
        }
        None => "1970-01-01T00:00:00Z".to_string(),
    }
}

fn unix_now_iso() -> String {
    Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

fn file_mtime_iso(path: &Path, fallback: &str) -> String {
    match fs::metadata(path).and_then(|m| m.modified()) {
        Ok(t) => match t.duration_since(UNIX_EPOCH) {
            Ok(d) => unix_to_iso(d.as_secs_f64()),
            Err(_) => fallback.to_string(),
        },
        Err(_) => fallback.to_string(),
    }
}

fn sec_to_ms(sec: f64) -> i64 {
    (sec * 1000.0).round() as i64
}

fn looks_like_auto_title(title: &str) -> bool {
    let mut chars = title.chars();
    for _ in 0..6 {
        match chars.next() {
            Some(c) if c.is_ascii_digit() => {}
            _ => return false,
        }
    }
    chars.next() == Some('-')
}

fn is_placeholder_speaker_name(name: &str) -> bool {
    let Some(rest) = name.strip_prefix("说话人") else {
        return false;
    };
    let mut has_digit = false;
    for c in rest.chars() {
        if c.is_whitespace() {
            continue;
        }
        if c.is_numeric() {
            has_digit = true;
        } else {
            return false;
        }
    }
    has_digit
}

fn is_confirmed_name(
    name: &str,
    confirmed_by_user: Option<bool>,
    has_voice_match: bool,
    voice_match_declined: Option<bool>,
) -> bool {
    if name == "待确认" || is_placeholder_speaker_name(name) {
        return false;
    }
    confirmed_by_user.unwrap_or(!has_voice_match && voice_match_declined != Some(true))
}

fn is_derived_file(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    name == ".DS_Store"
        || name.eq_ignore_ascii_case("Thumbs.db")
        || name == ".archive.lock"
        || name == ".shengji.lock"
        || lower.ends_with(".wav")
        || lower.ends_with(".part")
        || lower.ends_with(".lock")
}

#[cfg(windows)]
fn meta_is_reparse(meta: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    meta.file_attributes() & 0x400 != 0
}

#[cfg(not(windows))]
fn meta_is_reparse(meta: &fs::Metadata) -> bool {
    meta.file_type().is_symlink()
}

fn path_is_link_like(path: &Path) -> bool {
    match fs::symlink_metadata(path) {
        Ok(m) => m.file_type().is_symlink() || meta_is_reparse(&m),
        Err(_) => false,
    }
}

fn path_too_long(path: &Path) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        path.as_os_str().encode_wide().count() > MAX_WIN_PATH
    }
    #[cfg(not(windows))]
    {
        path.as_os_str().len() > 4096
    }
}

fn validate_png_header(path: &Path) -> Result<(u32, u32), String> {
    let mut file = fs::File::open(path).map_err(|e| format!("无法读取截图：{e}"))?;
    let mut buf = [0u8; 33];
    let mut read = 0usize;
    while read < buf.len() {
        let n = file.read(&mut buf[read..]).map_err(|e| format!("无法读取截图：{e}"))?;
        if n == 0 {
            break;
        }
        read += n;
    }
    if read < 33 {
        return Err("截图不是有效的 PNG 图片".into());
    }
    const SIG: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    if buf[0..8] != SIG {
        return Err("截图不是有效的 PNG 图片".into());
    }
    if &buf[12..16] != b"IHDR" {
        return Err("截图缺少 PNG IHDR 块".into());
    }
    let width = u32::from_be_bytes([buf[16], buf[17], buf[18], buf[19]]);
    let height = u32::from_be_bytes([buf[20], buf[21], buf[22], buf[23]]);
    if width == 0 || height == 0 {
        return Err("截图尺寸无效".into());
    }
    Ok((width, height))
}

fn hash_file_stream(path: &Path) -> Result<(u64, String), Fault> {
    let mut file = fs::File::open(path)
        .map_err(|e| Fault::new(codes::SOURCE_UNAVAILABLE, format!("无法读取 {}：{e}", path.display())))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    let mut total: u64 = 0;
    loop {
        let n = file
            .read(&mut buf)
            .map_err(|e| io_fault(e))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        total += n as u64;
    }
    Ok((total, hex::encode(hasher.finalize())))
}

fn copy_file_hashed(src: &Path, dst: &Path) -> Result<(u64, String), Fault> {
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent).map_err(io_fault)?;
    }
    let mut input = fs::File::open(src)
        .map_err(|e| Fault::new(codes::SOURCE_UNAVAILABLE, format!("无法读取源文件 {}：{e}", src.display())))?;
    let mut output = fs::File::create(dst)
        .map_err(|e| Fault::new(codes::INTERNAL, format!("无法写入 {}：{e}", dst.display())))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    let mut total: u64 = 0;
    loop {
        let n = input.read(&mut buf).map_err(io_fault)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        output.write_all(&buf[..n]).map_err(io_fault)?;
        total += n as u64;
    }
    let _ = output.sync_all();
    Ok((total, hex::encode(hasher.finalize())))
}

fn read_json_file(path: &Path) -> PResult<(Vec<u8>, Value)> {
    let data = fs::read(path).map_err(|e| {
        ParseErr::new("unreadable", format!("无法读取 {}：{e}", path.display()))
    })?;
    let text = std::str::from_utf8(&data)
        .map_err(|_| ParseErr::new("corrupt_json", format!("{} 不是有效的 UTF-8", path.display())))?;
    let text = text.trim_start_matches('\u{feff}');
    let value: Value = serde_json::from_str(text)
        .map_err(|e| ParseErr::new("corrupt_json", format!("{} 不是有效的 JSON：{e}", path.display())))?;
    Ok((data, value))
}

fn write_json_file(path: &Path, value: &Value) -> Result<(), Fault> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(io_fault)?;
    }
    let bytes = serde_json::to_vec(value)
        .map_err(|e| Fault::new(codes::INTERNAL, format!("无法序列化 {}：{e}", path.display())))?;
    fs::write(path, bytes).map_err(io_fault)?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Inventory & content hash
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
struct FileFacts {
    size: u64,
    sha256: String,
}

#[derive(Clone, Debug, Default)]
struct Inventory {
    /// 相对会议目录、使用 `/` 分隔的全部非派生文件。
    files: BTreeMap<String, FileFacts>,
}

impl Inventory {
    fn get(&self, rel: &str) -> Option<&FileFacts> {
        self.files.get(rel)
    }
}

fn build_inventory(dir: &Path) -> (Inventory, Vec<Issue>) {
    let mut inv = Inventory::default();
    let mut issues = Vec::new();
    walk_inventory(dir, dir, &mut inv, &mut issues);
    (inv, issues)
}

fn walk_inventory(root: &Path, dir: &Path, inv: &mut Inventory, issues: &mut Vec<Issue>) {
    let entries = match fs::read_dir(dir) {
        Ok(rd) => rd,
        Err(e) => {
            push_issue(
                issues,
                Issue::error(
                    "unreadable",
                    rel_string(root, dir),
                    format!("无法读取目录 {}：{e}", dir.display()),
                ),
            );
            return;
        }
    };
    let mut items: Vec<_> = entries.filter_map(|e| e.ok()).collect();
    items.sort_by_key(|e| e.file_name());
    for entry in items {
        let name = entry.file_name().to_string_lossy().to_string();
        if is_derived_file(&name) {
            continue;
        }
        let path = entry.path();
        let rel = rel_string(root, &path);
        let meta = match fs::symlink_metadata(&path) {
            Ok(m) => m,
            Err(e) => {
                push_issue(
                    issues,
                    Issue::error("unreadable", Some(rel.clone()), format!("无法读取 {rel}：{e}")),
                );
                continue;
            }
        };
        if meta.file_type().is_symlink() || meta_is_reparse(&meta) {
            push_issue(
                issues,
                Issue::error(
                    "reparse_point",
                    Some(rel.clone()),
                    format!("{rel} 是符号链接或重解析点，拒绝导入。"),
                ),
            );
            continue;
        }
        if meta.is_dir() {
            walk_inventory(root, &path, inv, issues);
        } else if meta.is_file() {
            match hash_file_stream(&path) {
                Ok((size, sha)) => {
                    inv.files.insert(rel, FileFacts { size, sha256: sha });
                }
                Err(e) => push_issue(
                    issues,
                    Issue::error("unreadable", Some(rel.clone()), format!("无法读取 {rel}：{}", e.message)),
                ),
            }
        } else {
            push_issue(
                issues,
                Issue::error(
                    "invalid_file",
                    Some(rel.clone()),
                    format!("{rel} 不是普通文件或目录。"),
                ),
            );
        }
    }
}

fn rel_string(root: &Path, path: &Path) -> String {
    match path.strip_prefix(root) {
        Ok(rel) => rel
            .components()
            .map(|c| c.as_os_str().to_string_lossy().to_string())
            .collect::<Vec<_>>()
            .join("/"),
        Err(_) => path.to_string_lossy().replace('\\', "/"),
    }
}

fn compute_source_hash(inv: &Inventory) -> String {
    let mut hasher = Sha256::new();
    for (rel, facts) in &inv.files {
        if rel == "archive-status.json" {
            continue;
        }
        hasher.update(rel.as_bytes());
        hasher.update([0u8]);
        hasher.update(facts.size.to_string().as_bytes());
        hasher.update([0u8]);
        hasher.update(facts.sha256.as_bytes());
        hasher.update(b"\n");
    }
    hex::encode(hasher.finalize())
}

fn compute_fingerprint(items: &[(String, String)]) -> String {
    let mut sorted = items.to_vec();
    sorted.sort();
    let mut hasher = Sha256::new();
    hasher.update(b"mac-import-v1\n");
    for (id, hash) in sorted {
        hasher.update(id.as_bytes());
        hasher.update([0u8]);
        hasher.update(hash.as_bytes());
        hasher.update(b"\n");
    }
    hex::encode(hasher.finalize())
}

// ---------------------------------------------------------------------------
// Mac source model (records, timeline, transcript, analysis, job)
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
struct ScreenshotFacts {
    bytes: u64,
    sha256: String,
    width: u32,
    height: u32,
}

#[derive(Clone, Debug)]
struct TrackPlan {
    track: String,
    bytes: u64,
    frames: u64,
    seconds: f64,
    sha256: String,
    odd_tail: bool,
}

#[derive(Clone, Debug)]
struct IncidentPlan {
    id: String,
    track: String,
    start_ms: i64,
    end_ms: Option<i64>,
    reason: String,
}

#[derive(Clone, Debug)]
struct EntryPlan {
    id: String,
    seconds: f64,
    time_ms: i64,
    kind: String,
    body: Option<String>,
    ord: i64,
    screenshot: Option<ScreenshotFacts>,
    target_json: Value,
}

#[derive(Clone, Debug)]
struct ReviewPlan {
    kind: &'static str,
    original: String,
    candidate: String,
    payload: Value,
}

#[derive(Clone, Debug)]
struct SegmentPlan {
    id: String,
    ordinal: i64,
    track: String,
    start_ms: i64,
    end_ms: i64,
    raw: String,
    speaker_id: Option<String>,
    glossary_text: Option<String>,
    amount_text: Option<String>,
    manual_text: Option<String>,
    speaker_override: bool,
    needs_review: bool,
    possible_echo: bool,
    duplicate: bool,
    display_text: String,
    hidden_echo: bool,
    details: Value,
    reviews: Vec<ReviewPlan>,
}

#[derive(Clone, Debug)]
struct SpeakerPlan {
    id: String,
    name: String,
    confirmed: bool,
    match_state: Option<String>,
    profile_id: Option<String>,
}

#[derive(Clone, Debug)]
struct TranscriptDocPlan {
    model: String,
    raw_file: String,
    input_hash: String,
    created_at: String,
    segments: Vec<SegmentPlan>,
    speakers: Vec<SpeakerPlan>,
    /// 上一版（`transcript-<model>-previous.json`）：非活动版本，无人工层。
    previous: Option<Box<TranscriptDocPlan>>,
}

#[derive(Clone, Debug)]
struct TaskPlan {
    db_id: String,
    raw_id: i64,
    body: String,
    original: String,
    source_owner: String,
    speaker_id: Option<String>,
    role: Option<String>,
    reason: String,
    refs: Vec<i64>,
    support: Vec<i64>,
    candidate: bool,
    explicitly_unknown: bool,
    ai_relation: Option<String>,
    ai_evidence: Option<i64>,
    human: Option<Vec<String>>,
    owners: Vec<String>,
    owner_state: String,
    due_text: Option<String>,
    valid_refs: Vec<i64>,
    invalid_refs: Vec<i64>,
    manual_json: Value,
}

#[derive(Clone, Debug)]
struct AnalysisPlan {
    model: String,
    file: String,
    raw_sha256: String,
    markdown: String,
    created_at: String,
    created_unix: f64,
    revision: i64,
    active: bool,
    is_current: bool,
    transcript_segments: i64,
    screenshots: i64,
    notes: i64,
    input_revision: String,
    assignment_revision: Option<String>,
    profile_revision: Option<String>,
    task_body: Option<String>,
    owner_edit: Option<String>,
    summary_style: Option<String>,
    skill_version: Option<i64>,
    tasks: Vec<TaskPlan>,
    unknown: Map<String, Value>,
    invalid_refs: Vec<Value>,
}

#[derive(Clone, Debug)]
struct JobPlan {
    id: String,
    model: String,
    mode: String,
    source_stage: String,
    stage: String,
    error_code: Option<String>,
    error: Option<Fault>,
    params: Value,
    created_at: String,
    updated_at: String,
    progress: Option<f64>,
}

#[derive(Clone, Debug)]
struct MeetingPlan {
    id: String,
    dir_name: String,
    source_dir: PathBuf,
    source_rel: String,
    title: String,
    manual_title: bool,
    source: String,
    mode: String,
    source_status: String,
    status: String,
    started_at: String,
    duration_ms: i64,
    playback_ms: i64,
    extra: Value,
    markers: Value,
    incidents: Vec<IncidentPlan>,
    tracks: Vec<TrackPlan>,
    missing_tracks: Vec<String>,
    entries: Vec<EntryPlan>,
    skipped_entries: Vec<String>,
    unmatched_manual_layer: Vec<String>,
    transcripts: Vec<TranscriptDocPlan>,
    analyses: Vec<AnalysisPlan>,
    job: Option<JobPlan>,
    issues: Vec<Issue>,
    unknown_files: Vec<String>,
    ignored_extra_tracks: Vec<String>,
    source_hash: String,
    inventory: Inventory,
    archive_status_ignored: bool,
    qwen_intermediate: Vec<String>,
    missing_docs: Vec<String>,
    missing_minutes: Vec<String>,
}

impl MeetingPlan {
    fn current_transcript(&self, model: &str) -> Option<&TranscriptDocPlan> {
        self.transcripts.iter().find(|t| t.model == model)
    }
    fn current_analysis(&self, model: &str) -> Option<&AnalysisPlan> {
        self.analyses.iter().find(|a| a.is_current && a.model == model)
    }
}

#[derive(Clone, Debug)]
struct ReviewRaw {
    original: String,
    candidates: Vec<String>,
    unknown: Map<String, Value>,
}

#[derive(Clone, Debug)]
struct Correction {
    corrected_text: String,
    replacements: i64,
    reviews: Vec<ReviewRaw>,
}

#[derive(Clone, Debug)]
struct RawVoiceMatch {
    profile_id: String,
    name: String,
    confidence: String,
}

#[derive(Clone, Debug)]
struct RawSpeaker {
    id: String,
    name: String,
    confirmed_by_user: Option<bool>,
    voice_match: Option<RawVoiceMatch>,
    voice_match_declined: Option<bool>,
}

#[derive(Clone, Debug)]
struct RawSegment {
    track: String,
    start: f64,
    end: f64,
    text: String,
    speaker_id: Option<String>,
    possible_echo: Option<bool>,
    echo_duplicate: Option<bool>,
    prior_edits_need_review: Option<bool>,
    speaker_override: Option<bool>,
    manual_text: Option<String>,
    glossary: Option<Correction>,
    amount: Option<Correction>,
    glossary_raw: Value,
    amount_raw: Value,
    unknown: Map<String, Value>,
}

#[derive(Clone, Debug)]
struct RawTranscript {
    segments: Vec<RawSegment>,
    speakers: Vec<RawSpeaker>,
    legacy_array: bool,
    unknown: Map<String, Value>,
}

fn parse_correction(v: &Value) -> PResult<Correction> {
    let m = as_object(v, "correction")?;
    let corrected_text = req_str(m, "correctedText")?;
    let replacements = req_i64(m, "replacements")?;
    let review_values = req_arr(m, "reviews")?;
    let mut reviews = Vec::new();
    for rv in review_values {
        let rm = as_object(rv, "review")?;
        let original = req_str(rm, "original")?;
        let candidate_values = req_arr(rm, "candidates")?;
        let mut candidates = Vec::new();
        for c in candidate_values {
            match c {
                Value::String(s) => candidates.push(s.clone()),
                _ => {
                    return Err(ParseErr::new(
                        "corrupt_json",
                        "review.candidates 含非字符串".to_string(),
                    ))
                }
            }
        }
        reviews.push(ReviewRaw {
            original,
            candidates,
            unknown: unknown_keys(rm, &["original", "candidates"]),
        });
    }
    Ok(Correction {
        corrected_text,
        replacements,
        reviews,
    })
}

fn parse_voice_match(v: &Value) -> PResult<RawVoiceMatch> {
    let m = as_object(v, "voiceMatch")?;
    let profile_id = req_uuid(m, "profileID")?;
    let name = req_str(m, "name")?;
    let confidence = req_str(m, "confidence")?;
    if !["automatic", "suggested"].contains(&confidence.as_str()) {
        return Err(ParseErr::new(
            "unknown_version",
            format!("未知的声纹匹配置信度 {confidence}"),
        ));
    }
    Ok(RawVoiceMatch {
        profile_id,
        name,
        confidence,
    })
}

fn parse_speakers(values: &[Value]) -> PResult<Vec<RawSpeaker>> {
    let mut out = Vec::new();
    for sv in values {
        let m = as_object(sv, "speaker")?;
        let id = req_str(m, "id")?;
        let name = req_str(m, "name")?;
        let confirmed_by_user = opt_bool(m, "confirmedByUser")?;
        let voice_match = match opt_obj(m, "voiceMatch")? {
            Some(vm) => Some(parse_voice_match(&Value::Object(vm.clone()))?),
            None => None,
        };
        let voice_match_declined = opt_bool(m, "voiceMatchDeclined")?;
        out.push(RawSpeaker {
            id,
            name,
            confirmed_by_user,
            voice_match,
            voice_match_declined,
        });
    }
    Ok(out)
}

fn parse_raw_segment(v: &Value) -> PResult<RawSegment> {
    let m = as_object(v, "segment")?;
    let track = req_str(m, "track")?;
    if !KNOWN_TRACKS.contains(&track.as_str()) {
        return Err(ParseErr::new(
            "unknown_version",
            format!("未知的音轨 {track}"),
        ));
    }
    let start = req_f64(m, "start")?;
    let end = req_f64(m, "end")?;
    if start < 0.0 || end <= start {
        return Err(ParseErr::new(
            "corrupt_json",
            format!("segment 时间无效：start={start}, end={end}"),
        ));
    }
    let text = req_str(m, "text")?;
    let speaker_id = opt_str(m, "speakerID")?;
    let possible_echo = opt_bool(m, "possibleEcho")?;
    let echo_duplicate = opt_bool(m, "echoDuplicate")?;
    let prior_edits_need_review = opt_bool(m, "priorEditsNeedReview")?;
    let speaker_override = opt_bool(m, "speakerOverride")?;
    let manual_text = opt_str(m, "manualText")?;
    let glossary = match m.get("glossaryCorrection") {
        None | Some(Value::Null) => None,
        Some(v @ Value::Object(_)) => Some(parse_correction(v)?),
        Some(_) => {
            return Err(ParseErr::new(
                "corrupt_json",
                "glossaryCorrection 不是对象".to_string(),
            ))
        }
    };
    let amount = match m.get("amountCorrection") {
        None | Some(Value::Null) => None,
        Some(v @ Value::Object(_)) => Some(parse_correction(v)?),
        Some(_) => {
            return Err(ParseErr::new(
                "corrupt_json",
                "amountCorrection 不是对象".to_string(),
            ))
        }
    };
    let glossary_raw = m.get("glossaryCorrection").cloned().unwrap_or(Value::Null);
    let amount_raw = m.get("amountCorrection").cloned().unwrap_or(Value::Null);
    let unknown = unknown_keys(
        m,
        &[
            "track",
            "start",
            "end",
            "text",
            "speakerID",
            "possibleEcho",
            "echoDuplicate",
            "priorEditsNeedReview",
            "speakerOverride",
            "manualText",
            "glossaryCorrection",
            "amountCorrection",
        ],
    );
    Ok(RawSegment {
        track,
        start,
        end,
        text,
        speaker_id,
        possible_echo,
        echo_duplicate,
        prior_edits_need_review,
        speaker_override,
        manual_text,
        glossary,
        amount,
        glossary_raw,
        amount_raw,
        unknown,
    })
}

fn parse_raw_transcript(value: &Value) -> PResult<RawTranscript> {
    match value {
        Value::Array(items) => {
            let mut segments = Vec::new();
            for item in items {
                segments.push(parse_raw_segment(item)?);
            }
            // 旧格式没有 speakers：按首次出现顺序合成（Mac TranscriptDocument(segments:)）。
            let mut speakers = Vec::new();
            let mut seen = BTreeSet::new();
            for seg in &segments {
                if let Some(id) = &seg.speaker_id {
                    if seen.insert(id.clone()) {
                        speakers.push(RawSpeaker {
                            id: id.clone(),
                            name: format!("说话人 {}", speakers.len() + 1),
                            confirmed_by_user: None,
                            voice_match: None,
                            voice_match_declined: None,
                        });
                    }
                }
            }
            Ok(RawTranscript {
                segments,
                speakers,
                legacy_array: true,
                unknown: Map::new(),
            })
        }
        Value::Object(m) => {
            let seg_values = req_arr(m, "segments")?;
            let mut segments = Vec::new();
            for item in seg_values {
                segments.push(parse_raw_segment(item)?);
            }
            let speaker_values = req_arr(m, "speakers")?;
            let speakers = parse_speakers(speaker_values)?;
            Ok(RawTranscript {
                segments,
                speakers,
                legacy_array: false,
                unknown: unknown_keys(m, &["segments", "speakers"]),
            })
        }
        _ => Err(ParseErr::new(
            "corrupt_json",
            "逐字稿顶层不是对象或数组".to_string(),
        )),
    }
}

// ---------------------------------------------------------------------------
// Swift-compatible text-edits revision
// ---------------------------------------------------------------------------

fn swift_number(v: f64) -> String {
    if !v.is_finite() {
        return "0".to_string();
    }
    if v == 0.0 {
        return "0".to_string();
    }
    if v.fract() == 0.0 && v.abs() < 1e15 {
        return format!("{}", v as i64);
    }
    // Rust 的 Display 对 f64 使用最短往返表示，与 Swift 常见输出一致。
    format!("{v}")
}

fn swift_json_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '/' => out.push_str("\\/"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{0008}' => out.push_str("\\b"),
            '\u{000c}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// 对应 Swift `JSONEncoder`（`.sortedKeys`）编码
/// `segments.map { TextSource(track,start,end,text) }` 后的 SHA-256。
fn swift_text_edits_revision(segments: &[RawSegment]) -> String {
    let mut out = String::from("[");
    for (i, seg) in segments.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        // 键按字母序：end,start,text,track；JSONEncoder 默认把 `/` 转义为 `\/`。
        out.push_str("{\"end\":");
        out.push_str(&swift_number(seg.end));
        out.push_str(",\"start\":");
        out.push_str(&swift_number(seg.start));
        out.push_str(",\"text\":");
        out.push_str(&swift_json_string(&seg.text));
        out.push_str(",\"track\":");
        out.push_str(&swift_json_string(&seg.track));
        out.push('}');
    }
    out.push(']');
    sha256_bytes(out.as_bytes())
}

// ---------------------------------------------------------------------------
// meeting.json / incidents / tracks / Timeline
// ---------------------------------------------------------------------------

struct MeetingBase {
    id: String,
    title: String,
    manual_title: bool,
    source: String,
    mode: String,
    source_status: String,
    status: String,
    started_at: String,
    duration_sec: f64,
    duration_ms: i64,
    incidents: Vec<IncidentPlan>,
    imported: Option<bool>,
    needs_automatic_title: Option<bool>,
    title_revision: Option<String>,
    unknown: Map<String, Value>,
    issues: Vec<Issue>,
}

fn parse_meeting_base(value: &Value) -> PResult<MeetingBase> {
    let m = as_object(value, "meeting.json")?;
    let id = req_uuid(m, "id")?;
    let mode = req_str(m, "mode")?;
    if !KNOWN_MODES.contains(&mode.as_str()) {
        return Err(ParseErr::new(
            "unknown_version",
            format!("未知的录音模式 {mode}，拒绝猜测映射。"),
        ));
    }
    let source_status = req_str(m, "status")?;
    if !KNOWN_STATUSES.contains(&source_status.as_str()) {
        return Err(ParseErr::new(
            "unknown_version",
            format!("未知的会议状态 {source_status}，拒绝猜测映射。"),
        ));
    }
    let started_unix = date_field(m, "startedAt")?;
    let started_at = unix_to_iso(started_unix);
    let duration_sec = req_f64(m, "duration")?;
    if duration_sec < 0.0 {
        return Err(ParseErr::new(
            "corrupt_json",
            "meeting.duration 不能为负数".to_string(),
        ));
    }
    let duration_ms = sec_to_ms(duration_sec);
    let title_raw = req_str(m, "title")?;
    let mut issues = Vec::new();
    let title = if title_raw.trim().is_empty() {
        push_issue(
            &mut issues,
            Issue::warning("empty_title", Some("meeting.json".to_string()), "会议标题为空，已回退为“未命名会议”。"),
        );
        "未命名会议".to_string()
    } else {
        title_raw.clone()
    };
    let imported = opt_bool(m, "imported")?;
    let needs_automatic_title = opt_bool(m, "needsAutomaticTitle")?;
    let title_revision = opt_uuid(m, "titleRevision")?;
    let manual_title = needs_automatic_title != Some(true)
        && !title_raw.trim().is_empty()
        && !looks_like_auto_title(&title_raw);
    let source = if imported == Some(true) {
        "imported".to_string()
    } else {
        mode.clone()
    };
    let status = match source_status.as_str() {
        "complete" => "complete".to_string(),
        "recovered" => {
            push_issue(
                &mut issues,
                Issue::warning(
                    "status_recovered",
                    Some("meeting.json".to_string()),
                    "Mac 端状态为 recovered，导入为 interrupted 并保留原状态。",
                ),
            );
            "interrupted".to_string()
        }
        _ => {
            push_issue(
                &mut issues,
                Issue::warning(
                    "recording_incomplete",
                    Some("meeting.json".to_string()),
                    "Mac 端未完成保存（status=recording），导入为 interrupted，不会自动续跑。",
                ),
            );
            "interrupted".to_string()
        }
    };
    let incident_values = req_arr(m, "incidents")?;
    let mut incidents = Vec::new();
    for (index, iv) in incident_values.iter().enumerate() {
        match parse_incident(iv) {
            Ok(incident) => incidents.push(incident),
            Err(e) => push_issue(
                &mut issues,
                Issue::warning(
                    e.code,
                    Some(format!("meeting.json#incidents[{index}]")),
                    e.message,
                ),
            ),
        }
    }
    let unknown = unknown_keys(
        m,
        &[
            "id",
            "title",
            "mode",
            "startedAt",
            "duration",
            "status",
            "incidents",
            "imported",
            "needsAutomaticTitle",
            "titleRevision",
        ],
    );
    Ok(MeetingBase {
        id,
        title,
        manual_title,
        source,
        mode,
        source_status,
        status,
        started_at,
        duration_sec,
        duration_ms,
        incidents,
        imported,
        needs_automatic_title,
        title_revision,
        unknown,
        issues,
    })
}

fn parse_incident(v: &Value) -> PResult<IncidentPlan> {
    let m = as_object(v, "incident")?;
    let id = req_uuid(m, "id")?;
    let track = req_str(m, "track")?;
    if !KNOWN_TRACKS.contains(&track.as_str()) {
        return Err(ParseErr::new(
            "unknown_version",
            format!("未知的音轨 {track}"),
        ));
    }
    let start = req_f64(m, "start")?;
    if !start.is_finite() || start < 0.0 {
        return Err(ParseErr::new(
            "corrupt_json",
            "incident.start 必须为有限非负数".to_string(),
        ));
    }
    let end = opt_f64(m, "end")?;
    if let Some(e) = end {
        if !e.is_finite() || e < 0.0 || e < start {
            return Err(ParseErr::new(
                "corrupt_json",
                format!("incident.end 无效：start={start}, end={e}"),
            ));
        }
    }
    let detail = req_str(m, "detail")?;
    Ok(IncidentPlan {
        id,
        track,
        start_ms: sec_to_ms(start),
        end_ms: end.map(sec_to_ms),
        reason: detail,
    })
}

fn parse_tracks(
    dir: &Path,
    base: &MeetingBase,
    inventory: &Inventory,
    issues: &mut Vec<Issue>,
) -> PResult<(Vec<TrackPlan>, Vec<String>, Vec<String>, Vec<String>)> {
    let expected: &[&str] = if base.mode == "room" {
        &["microphone"]
    } else {
        &["microphone", "meeting"]
    };
    let mut tracks = Vec::new();
    let mut missing = Vec::new();
    let mut duration_mismatch = Vec::new();
    for track in expected {
        let file = format!("{track}.pcm");
        let path = dir.join(&file);
        match fs::symlink_metadata(&path) {
            Ok(meta) => {
                if meta.file_type().is_symlink() || meta_is_reparse(&meta) {
                    return Err(ParseErr::new(
                        "reparse_point",
                        format!("{file} 是符号链接或重解析点，拒绝导入。"),
                    ));
                }
                if !meta.is_file() {
                    return Err(ParseErr::new(
                        "invalid_track_file",
                        format!("{file} 不是普通文件。"),
                    ));
                }
                if meta.len() == 0 {
                    push_issue(
                        issues,
                        Issue::warning("empty_track", Some(file.clone()), format!("{file} 为 0 字节，不写入音轨并标记 missingTracks。")),
                    );
                    missing.push((*track).to_string());
                    continue;
                }
                let facts = match inventory.get(&file) {
                    Some(f) => f.clone(),
                    None => {
                        return Err(ParseErr::new(
                            "unreadable",
                            format!("无法校验 {file} 的长度与哈希。"),
                        ))
                    }
                };
                let odd_tail = facts.size % 2 != 0;
                if odd_tail {
                    push_issue(
                        issues,
                        Issue::warning(
                            "odd_pcm_length",
                            Some(file.clone()),
                            format!(
                                "{file} 末尾有 1 个不完整样本字节，按 2 字节向下取整计帧并原样保留。"
                            ),
                        ),
                    );
                }
                let frames = facts.size / 2;
                let seconds = frames as f64 / SAMPLE_RATE as f64;
                if (seconds - base.duration_sec).abs() > 0.5 {
                    duration_mismatch.push((*track).to_string());
                    push_issue(
                        issues,
                        Issue::warning(
                            "duration_mismatch",
                            Some(file.clone()),
                            format!(
                                "{file} 实际时长 {seconds:.3} 秒，与 meeting.duration {:.3} 秒相差超过 0.5 秒；以实际帧数为回听长度，不裁剪。",
                                base.duration_sec
                            ),
                        ),
                    );
                }
                tracks.push(TrackPlan {
                    track: (*track).to_string(),
                    bytes: facts.size,
                    frames,
                    seconds,
                    sha256: facts.sha256,
                    odd_tail,
                });
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                push_issue(
                    issues,
                    Issue::warning("missing_track", Some(file.clone()), format!("缺少音轨文件 {file}，标记 missingTracks。")),
                );
                missing.push((*track).to_string());
            }
            Err(e) => {
                return Err(ParseErr::new(
                    "unreadable",
                    format!("无法读取 {file}：{e}"),
                ))
            }
        }
    }
    let mut extra_ignored = Vec::new();
    for rel in inventory.files.keys() {
        if rel.contains('/') || !rel.ends_with(".pcm") {
            continue;
        }
        if !expected.iter().any(|t| *t == rel.trim_end_matches(".pcm")) {
            extra_ignored.push(rel.clone());
            push_issue(
                issues,
                Issue::warning(
                    "extra_track_ignored",
                    Some(rel.clone()),
                    format!("{rel} 不属于当前录音模式的音轨，忽略并仅保留在 raw 快照。"),
                ),
            );
        }
    }
    Ok((tracks, missing, duration_mismatch, extra_ignored))
}

fn parse_entry_dir(
    dir: &Path,
    timeline_dir: &Path,
    dir_name: &str,
    entry_id: &str,
    inventory: &Inventory,
    playback_seconds: f64,
) -> PResult<EntryPlan> {
    let entry_dir = timeline_dir.join(dir_name);
    let entry_json = entry_dir.join("entry.json");
    if !entry_json.is_file() {
        return Err(ParseErr::new(
            "corrupt_json",
            format!("Timeline/{dir_name} 缺少 entry.json，跳过该事件。"),
        ));
    }
    let (_bytes, value) = read_json_file(&entry_json)?;
    let m = as_object(&value, "entry.json")?;
    let id = req_uuid(m, "id")?;
    if id != entry_id {
        return Err(ParseErr::new(
            "uuid_mismatch",
            format!("entry.id {id} 与目录名 {dir_name} 不一致，跳过该事件。"),
        ));
    }
    let seconds = req_f64(m, "seconds")?;
    if !seconds.is_finite() || seconds < 0.0 {
        return Err(ParseErr::new(
            "corrupt_json",
            format!("entry.seconds 无效：{seconds}，跳过该事件。"),
        ));
    }
    let kind = req_str(m, "kind")?;
    if !KNOWN_KINDS.contains(&kind.as_str()) {
        return Err(ParseErr::new(
            "unknown_version",
            format!("未知的事件类型 {kind}，跳过该事件。"),
        ));
    }
    let text = opt_str(m, "text")?;
    if seconds > playback_seconds + 0.5 {
        return Err(ParseErr::new(
            "entry_out_of_range",
            format!(
                "事件时间 {seconds} 秒超出回放时长 {playback_seconds:.3} 秒 0.5 秒以上，跳过该事件。"
            ),
        ));
    }
    let mut screenshot = None;
    let mut body = text.clone();
    match kind.as_str() {
        "screenshot" => {
            let png = entry_dir.join("screenshot.png");
            let meta = match fs::symlink_metadata(&png) {
                Ok(m) => m,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    return Err(ParseErr::new(
                        "missing_screenshot",
                        format!("Timeline/{dir_name} 缺少 screenshot.png，跳过该事件。"),
                    ))
                }
                Err(e) => {
                    return Err(ParseErr::new(
                        "unreadable",
                        format!("无法读取 Timeline/{dir_name}/screenshot.png：{e}"),
                    ))
                }
            };
            if meta.file_type().is_symlink() || meta_is_reparse(&meta) {
                return Err(ParseErr::new(
                    "reparse_point",
                    format!("Timeline/{dir_name}/screenshot.png 是符号链接或重解析点，拒绝导入。"),
                ));
            }
            if !meta.is_file() || meta.len() == 0 {
                return Err(ParseErr::new(
                    "corrupt_image",
                    format!("Timeline/{dir_name}/screenshot.png 不是有效文件，跳过该事件。"),
                ));
            }
            let (width, height) = validate_png_header(&png)
                .map_err(|e| ParseErr::new("corrupt_image", format!("Timeline/{dir_name}/screenshot.png：{e}")))?;
            let rel = format!("Timeline/{dir_name}/screenshot.png");
            let facts = inventory
                .get(&rel)
                .cloned()
                .ok_or_else(|| ParseErr::new("unreadable", format!("无法校验 {rel} 的哈希。")))?;
            if facts.size == 0 {
                return Err(ParseErr::new(
                    "corrupt_image",
                    format!("Timeline/{dir_name}/screenshot.png 为空文件，跳过该事件。"),
                ));
            }
            screenshot = Some(ScreenshotFacts {
                bytes: facts.size,
                sha256: facts.sha256,
                width,
                height,
            });
        }
        "note" => {
            match &text {
                Some(t) if !t.trim().is_empty() => body = Some(t.clone()),
                _ => {
                    return Err(ParseErr::new(
                        "note_empty",
                        format!("Timeline/{dir_name} 的笔记没有文字，跳过该事件。"),
                    ))
                }
            }
        }
        _ => {
            // highlight：Mac 默认“重点标记”，text 可缺省。
            let value = match &text {
                Some(t) if !t.trim().is_empty() => t.clone(),
                _ => "重点标记".to_string(),
            };
            body = Some(value);
        }
    }
    // 目标 entry.json：保留未知键，归一化已知键（id 大写）。
    let mut target = m.clone();
    target.insert("id".to_string(), Value::String(id.clone()));
    if let Some(body) = &body {
        if kind != "screenshot" || target.get("text").map(|v| v.is_null()).unwrap_or(true) {
            target.insert("text".to_string(), Value::String(body.clone()));
        }
    }
    let _ = dir;
    Ok(EntryPlan {
        id,
        seconds,
        time_ms: sec_to_ms(seconds),
        kind,
        body,
        ord: 0,
        screenshot,
        target_json: Value::Object(target),
    })
}

fn parse_timeline(
    dir: &Path,
    inventory: &Inventory,
    playback_seconds: f64,
    issues: &mut Vec<Issue>,
) -> PResult<(Vec<EntryPlan>, Vec<String>)> {
    let timeline_dir = dir.join("Timeline");
    let meta = match fs::symlink_metadata(&timeline_dir) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok((Vec::new(), Vec::new())),
        Err(e) => {
            return Err(ParseErr::new(
                "unreadable",
                format!("无法读取 Timeline 目录：{e}"),
            ))
        }
    };
    if meta.file_type().is_symlink() || meta_is_reparse(&meta) {
        return Err(ParseErr::new(
            "reparse_point",
            "Timeline 是符号链接或重解析点，拒绝导入。".to_string(),
        ));
    }
    if !meta.is_dir() {
        push_issue(
            issues,
            Issue::warning("invalid_timeline_dir", Some("Timeline".to_string()), "Timeline 不是目录，已忽略。"),
        );
        return Ok((Vec::new(), Vec::new()));
    }
    let entries = fs::read_dir(&timeline_dir).map_err(|e| {
        ParseErr::new("unreadable", format!("无法读取 Timeline 目录：{e}"))
    })?;
    let mut names: Vec<String> = entries
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().to_string())
        .collect();
    names.sort();
    let mut parsed = Vec::new();
    let mut skipped = Vec::new();
    for name in names {
        if is_derived_file(&name) {
            continue;
        }
        let child = timeline_dir.join(&name);
        let child_meta = match fs::symlink_metadata(&child) {
            Ok(m) => m,
            Err(_) => continue,
        };
        if child_meta.file_type().is_symlink() || meta_is_reparse(&child_meta) {
            return Err(ParseErr::new(
                "reparse_point",
                format!("Timeline/{name} 是符号链接或重解析点，拒绝导入。"),
            ));
        }
        if !child_meta.is_dir() {
            push_issue(
                issues,
                Issue::warning(
                    "ignored_timeline_file",
                    Some(format!("Timeline/{name}")),
                    format!("Timeline/{name} 不是事件目录，已忽略。"),
                ),
            );
            continue;
        }
        let entry_id = match norm_uuid(&name) {
            Some(id) => id,
            None => {
                push_issue(
                    issues,
                    Issue::warning(
                        "ignored_timeline_entry",
                        Some(format!("Timeline/{name}")),
                        format!("Timeline/{name} 不是 UUID 目录，按 Mac 行为忽略。"),
                    ),
                );
                continue;
            }
        };
        match parse_entry_dir(dir, &timeline_dir, &name, &entry_id, inventory, playback_seconds) {
            Ok(entry) => parsed.push(entry),
            Err(e) => {
                push_issue(
                    issues,
                    Issue::warning(
                        e.code,
                        Some(format!("Timeline/{name}")),
                        e.message,
                    ),
                );
                skipped.push(name);
            }
        }
    }
    parsed.sort_by(|a, b| {
        a.seconds
            .partial_cmp(&b.seconds)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.id.cmp(&b.id))
    });
    for (i, entry) in parsed.iter_mut().enumerate() {
        entry.ord = i as i64;
    }
    Ok((parsed, skipped))
}

// ---------------------------------------------------------------------------
// Transcripts, speakers, glossary and text-edits manual layers
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
struct SegState {
    track: String,
    start: f64,
    end: f64,
    text: String,
    speaker_id: Option<String>,
    possible_echo: bool,
    echo_duplicate: bool,
    prior_edits_need_review: bool,
    speaker_override: bool,
    manual_text: Option<String>,
    glossary: Option<Correction>,
    amount: Option<Correction>,
    glossary_raw: Value,
    amount_raw: Value,
    raw_manual_text: Option<String>,
    raw_possible_echo: Option<bool>,
    raw_echo_duplicate: Option<bool>,
    raw_prior: Option<bool>,
    raw_override: Option<bool>,
    unknown: Map<String, Value>,
}

impl SegState {
    fn from_raw(seg: &RawSegment) -> Self {
        Self {
            track: seg.track.clone(),
            start: seg.start,
            end: seg.end,
            text: seg.text.clone(),
            speaker_id: seg.speaker_id.clone(),
            possible_echo: seg.possible_echo.unwrap_or(false),
            echo_duplicate: seg.echo_duplicate.unwrap_or(false),
            prior_edits_need_review: seg.prior_edits_need_review.unwrap_or(false),
            speaker_override: seg.speaker_override.unwrap_or(false),
            manual_text: seg.manual_text.clone(),
            glossary: seg.glossary.clone(),
            amount: seg.amount.clone(),
            glossary_raw: seg.glossary_raw.clone(),
            amount_raw: seg.amount_raw.clone(),
            raw_manual_text: seg.manual_text.clone(),
            raw_possible_echo: seg.possible_echo,
            raw_echo_duplicate: seg.echo_duplicate,
            raw_prior: seg.prior_edits_need_review,
            raw_override: seg.speaker_override,
            unknown: seg.unknown.clone(),
        }
    }
}

fn seg_display(seg: &SegState) -> String {
    if let Some(m) = &seg.manual_text {
        m.clone()
    } else if let Some(a) = &seg.amount {
        a.corrected_text.clone()
    } else if let Some(g) = &seg.glossary {
        g.corrected_text.clone()
    } else {
        seg.text.clone()
    }
}

fn normalize_term(s: &str) -> String {
    s.trim().to_lowercase()
}

/// 大小写不敏感的纯文本替换，返回（替换后文本，替换次数）。
fn replace_ci(text: &str, needle: &str, replacement: &str) -> (String, usize) {
    if needle.is_empty() {
        return (text.to_string(), 0);
    }
    let hay_lower = text.to_lowercase();
    let needle_lower = needle.to_lowercase();
    if hay_lower.len() != text.len() || needle_lower.len() != needle.len() {
        // 归一化改变字节长度时退回精确匹配，避免破坏 UTF-8 边界。
        let count = text.matches(needle).count();
        return (text.replace(needle, replacement), count);
    }
    let mut out = String::with_capacity(text.len());
    let mut last = 0usize;
    let mut count = 0usize;
    let mut from = 0usize;
    while let Some(rel) = hay_lower[from..].find(&needle_lower) {
        let start = from + rel;
        let end = start + needle.len();
        if !text.is_char_boundary(start) || !text.is_char_boundary(end) {
            break;
        }
        out.push_str(&text[last..start]);
        out.push_str(replacement);
        last = end;
        from = end;
        count += 1;
    }
    out.push_str(&text[last..]);
    (out, count)
}

fn apply_confirmed_terms(segs: &mut [SegState], terms: &BTreeMap<String, String>) {
    if terms.is_empty() {
        return;
    }
    let keys: BTreeSet<String> = terms.keys().cloned().collect();
    for seg in segs.iter_mut() {
        let before = seg_display(seg);
        let mut resolved = before.clone();
        for (key, standard) in terms {
            if key.is_empty() {
                continue;
            }
            let (next, count) = replace_ci(&resolved, key, standard);
            if count > 0 {
                resolved = next;
            }
        }
        if let Some(g) = seg.glossary.as_mut() {
            g.reviews
                .retain(|r| !keys.contains(&normalize_term(&r.original)));
        }
        if resolved != before {
            if seg.manual_text.is_some() {
                seg.manual_text = Some(resolved);
            } else if let Some(a) = seg.amount.as_mut() {
                a.corrected_text = resolved;
            } else if let Some(g) = seg.glossary.as_mut() {
                g.corrected_text = resolved;
            } else {
                seg.glossary = Some(Correction {
                    corrected_text: resolved,
                    replacements: 0,
                    reviews: Vec::new(),
                });
            }
        }
    }
}

fn speaker_plans(raw: &[RawSpeaker]) -> Vec<SpeakerPlan> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for s in raw {
        if !seen.insert(s.id.clone()) {
            continue;
        }
        let confirmed = is_confirmed_name(
            &s.name,
            s.confirmed_by_user,
            s.voice_match.is_some(),
            s.voice_match_declined,
        );
        let match_state = if s.confirmed_by_user == Some(true) {
            Some("manual".to_string())
        } else if s.voice_match_declined == Some(true) {
            Some("rejected".to_string())
        } else if let Some(vm) = &s.voice_match {
            Some(if vm.confidence == "automatic" {
                "automatic".to_string()
            } else {
                "candidate".to_string()
            })
        } else {
            None
        };
        out.push(SpeakerPlan {
            id: s.id.clone(),
            name: s.name.clone(),
            confirmed,
            match_state,
            profile_id: s.voice_match.as_ref().map(|v| v.profile_id.clone()),
        });
    }
    out
}

fn apply_speaker_annotations(
    dir: &Path,
    model: &str,
    transcript_sha: &str,
    segs: &mut [SegState],
    speakers: &mut Vec<RawSpeaker>,
    layer: &mut Map<String, Value>,
    issues: &mut Vec<Issue>,
    unmatched: &mut Vec<String>,
) {
    let rel = format!("speakers-{model}.json");
    let path = dir.join(&rel);
    if !path.is_file() {
        return;
    }
    let parsed = (|| -> PResult<(String, Vec<RawSpeaker>, Vec<AssignmentRaw>)> {
        let (_b, value) = read_json_file(&path)?;
        let m = as_object(&value, "speakers 注解")?;
        let revision = req_str(m, "revision")?;
        let speaker_values = req_arr(m, "speakers")?;
        let new_speakers = parse_speakers(speaker_values)?;
        let assignment_values = req_arr(m, "assignments")?;
        let mut assignments = Vec::new();
        for av in assignment_values {
            let am = as_object(av, "assignment")?;
            assignments.push(AssignmentRaw {
                speaker_id: opt_str(am, "speakerID")?,
                override_flag: opt_bool(am, "override")?,
                possible_echo: opt_bool(am, "possibleEcho")?,
                echo_duplicate: opt_bool(am, "echoDuplicate")?,
            });
        }
        Ok((revision, new_speakers, assignments))
    })();
    let (revision, new_speakers, assignments) = match parsed {
        Ok(v) => v,
        Err(e) => {
            layer.insert("speakers".into(), Value::String("corrupt".into()));
            push_issue(
                issues,
                Issue::warning(e.code, Some(rel.clone()), format!("{rel} 无法解析，已忽略：{}", e.message)),
            );
            return;
        }
    };
    if revision != transcript_sha || assignments.len() != segs.len() {
        layer.insert("speakers".into(), Value::String("unmatched".into()));
        unmatched.push(rel.clone());
        push_issue(
            issues,
            Issue::warning(
                "unmatched_manual_layer",
                Some(rel.clone()),
                format!("{rel} 的 revision 或 assignments 长度与逐字稿不符，按 Mac 规则忽略。"),
            ),
        );
        return;
    }
    *speakers = new_speakers;
    for (i, assignment) in assignments.iter().enumerate() {
        let seg = &mut segs[i];
        seg.speaker_id = assignment.speaker_id.clone();
        seg.speaker_override = assignment.override_flag.unwrap_or(false);
        seg.possible_echo = assignment.possible_echo.unwrap_or(false);
        if let Some(dup) = assignment.echo_duplicate {
            seg.echo_duplicate = dup;
        }
    }
    layer.insert("speakers".into(), Value::String("applied".into()));
}

struct AssignmentRaw {
    speaker_id: Option<String>,
    override_flag: Option<bool>,
    possible_echo: Option<bool>,
    echo_duplicate: Option<bool>,
}

fn apply_glossary_annotations(
    dir: &Path,
    model: &str,
    transcript_sha: &str,
    segs: &mut [SegState],
    layer: &mut Map<String, Value>,
    issues: &mut Vec<Issue>,
    unmatched: &mut Vec<String>,
) {
    let rel = format!("glossary-{model}.json");
    let path = dir.join(&rel);
    if !path.is_file() {
        return;
    }
    let parsed = (|| -> PResult<(String, Vec<Option<Correction>>, Option<Vec<Option<Correction>>>)> {
        let (_b, value) = read_json_file(&path)?;
        let m = as_object(&value, "glossary 注解")?;
        let revision = req_str(m, "revision")?;
        let correction_values = req_arr(m, "corrections")?;
        let mut corrections = Vec::new();
        for cv in correction_values {
            corrections.push(match cv {
                Value::Null => None,
                other => Some(parse_correction(other)?),
            });
        }
        let amounts = match opt_arr(m, "amounts")? {
            None => None,
            Some(values) => {
                let mut out = Vec::new();
                for av in values {
                    out.push(match av {
                        Value::Null => None,
                        other => Some(parse_correction(other)?),
                    });
                }
                Some(out)
            }
        };
        Ok((revision, corrections, amounts))
    })();
    let (revision, corrections, amounts) = match parsed {
        Ok(v) => v,
        Err(e) => {
            layer.insert("glossary".into(), Value::String("corrupt".into()));
            push_issue(
                issues,
                Issue::warning(e.code, Some(rel.clone()), format!("{rel} 无法解析，已忽略：{}", e.message)),
            );
            return;
        }
    };
    if revision != transcript_sha || corrections.len() != segs.len() {
        layer.insert("glossary".into(), Value::String("unmatched".into()));
        unmatched.push(rel.clone());
        push_issue(
            issues,
            Issue::warning(
                "unmatched_manual_layer",
                Some(rel.clone()),
                format!("{rel} 的 revision 或 corrections 长度与逐字稿不符，按 Mac 规则忽略。"),
            ),
        );
        return;
    }
    for (i, correction) in corrections.into_iter().enumerate() {
        segs[i].glossary = correction;
    }
    match amounts {
        Some(values) if values.len() == segs.len() => {
            for (i, amount) in values.into_iter().enumerate() {
                segs[i].amount = amount;
            }
            layer.insert("glossary".into(), Value::String("applied".into()));
        }
        Some(_) => {
            layer.insert("glossary".into(), Value::String("partial".into()));
            unmatched.push(format!("{rel}#amounts"));
            push_issue(
                issues,
                Issue::warning(
                    "unmatched_manual_layer",
                    Some(rel.clone()),
                    format!("{rel} 的 amounts 长度与逐段不符，按 Mac 规则仅应用 corrections。"),
                ),
            );
        }
        None => {
            layer.insert("glossary".into(), Value::String("applied".into()));
        }
    }
}

fn apply_text_edits(
    dir: &Path,
    model: &str,
    candidates: &[(String, String)],
    expected_revision: &str,
    segs: &mut [SegState],
    layer: &mut Map<String, Value>,
    issues: &mut Vec<Issue>,
    unmatched: &mut Vec<String>,
) {
    if candidates.is_empty() {
        return;
    }
    let exact = candidates
        .iter()
        .find(|(rev, _)| rev.eq_ignore_ascii_case(expected_revision));
    let (chosen, state) = if let Some(c) = exact {
        (c, "applied")
    } else if candidates.len() == 1 {
        (&candidates[0], "revision_unverified")
    } else {
        layer.insert("textEdits".into(), Value::String("unmatched".into()));
        for (_, rel) in candidates {
            unmatched.push(rel.clone());
        }
        let names: Vec<String> = candidates.iter().map(|(_, r)| r.clone()).collect();
        push_issue(
            issues,
            Issue::warning(
                "unmatched_manual_layer",
                Some(format!("text-edits-{model}-*.json")),
                format!(
                    "存在多个 text-edits 候选且 revision 均不匹配，未应用：{}",
                    names.join("、")
                ),
            ),
        );
        return;
    };
    let (rev, rel) = chosen;
    let path = dir.join(rel);
    let parsed = (|| -> PResult<(Vec<(usize, String)>, BTreeMap<String, String>)> {
        let (_b, value) = read_json_file(&path)?;
        let m = as_object(&value, "text-edits")?;
        let current_map = opt_obj(m, "current")?
            .ok_or_else(|| ParseErr::new("corrupt_json", "text-edits 缺少 current".to_string()))?;
        let mut current = Vec::new();
        let mut seen = BTreeSet::new();
        for (k, v) in current_map {
            let index: usize = k
                .parse()
                .map_err(|_| ParseErr::new("corrupt_json", format!("text-edits 索引 {k} 不是整数")))?;
            if index >= segs.len() {
                return Err(ParseErr::new(
                    "corrupt_json",
                    format!("text-edits 索引 {index} 越界（共 {} 段）", segs.len()),
                ));
            }
            if !seen.insert(index) {
                return Err(ParseErr::new(
                    "corrupt_json",
                    format!("text-edits 索引 {index} 重复"),
                ));
            }
            let text = match v {
                Value::String(s) => s.clone(),
                _ => {
                    return Err(ParseErr::new(
                        "corrupt_json",
                        format!("text-edits 索引 {index} 的改写不是字符串"),
                    ))
                }
            };
            current.push((index, text));
        }
        let mut confirmed = BTreeMap::new();
        if let Some(terms) = opt_obj(m, "confirmedTerms")? {
            for (k, v) in terms {
                let standard = match v {
                    Value::String(s) => s.clone(),
                    _ => {
                        return Err(ParseErr::new(
                            "corrupt_json",
                            format!("confirmedTerms[{k}] 不是字符串"),
                        ))
                    }
                };
                confirmed.insert(k.clone(), standard);
            }
        }
        Ok((current, confirmed))
    })();
    let (current, confirmed) = match parsed {
        Ok(v) => v,
        Err(e) => {
            layer.insert("textEdits".into(), Value::String("corrupt".into()));
            push_issue(
                issues,
                Issue::warning(e.code, Some(rel.clone()), format!("{rel} 无法解析，未应用：{}", e.message)),
            );
            return;
        }
    };
    if state == "revision_unverified" {
        push_issue(
            issues,
            Issue::warning(
                "revision_unverified",
                Some(rel.clone()),
                format!(
                    "{rel} 的 revision 与计算值 {expected_revision} 不一致；只有一个候选且结构合法，按 revision_unverified 应用。"
                ),
            ),
        );
    }
    for (index, text) in current {
        segs[index].manual_text = Some(text);
    }
    apply_confirmed_terms(segs, &confirmed);
    layer.insert("textEdits".into(), Value::String(state.to_string()));
    layer.insert("textEditsFile".into(), Value::String(rel.clone()));
    layer.insert(
        "textEditsRevision".into(),
        Value::String(rev.clone()),
    );
}

fn term_reviews_visible(reviews: &[ReviewRaw], manual: Option<&str>) -> Vec<ReviewRaw> {
    let Some(manual) = manual else {
        return reviews.to_vec();
    };
    reviews
        .iter()
        .filter(|r| {
            let mut unconfirmed = manual.to_string();
            for cand in &r.candidates {
                if cand != &r.original && cand.contains(&r.original) {
                    unconfirmed = unconfirmed.replace(cand.as_str(), " ");
                }
            }
            unconfirmed.contains(&r.original)
        })
        .cloned()
        .collect()
}

fn amount_reviews_visible(reviews: &[ReviewRaw], manual: Option<&str>) -> Vec<ReviewRaw> {
    match manual {
        None => reviews.to_vec(),
        Some(m) => reviews
            .iter()
            .filter(|r| m.contains(&r.original))
            .cloned()
            .collect(),
    }
}

fn build_segment_plans(
    segs: &[SegState],
    speakers: &[SpeakerPlan],
    layer: &Map<String, Value>,
    issues: &mut Vec<Issue>,
) -> Vec<SegmentPlan> {
    let speaker_ids: BTreeSet<&str> = speakers.iter().map(|s| s.id.as_str()).collect();
    let mut out = Vec::new();
    for (index, seg) in segs.iter().enumerate() {
        let ordinal = (index + 1) as i64;
        let id = format!("seg-{ordinal}");
        let start_ms = sec_to_ms(seg.start);
        let mut end_ms = sec_to_ms(seg.end);
        if end_ms <= start_ms {
            end_ms = start_ms + 1;
            push_issue(
                issues,
                Issue::warning(
                    "segment_too_short",
                    Some(id.clone()),
                    format!("第 {ordinal} 段四舍五入后时长不足 1ms，已按 1ms 保留。"),
                ),
            );
        }
        let speaker_id = match &seg.speaker_id {
            None => None,
            Some(sid) if speaker_ids.contains(sid.as_str()) => Some(sid.clone()),
            Some(sid) => {
                push_issue(
                    issues,
                    Issue::warning(
                        "dangling_speaker",
                        Some(id.clone()),
                        format!("第 {ordinal} 段引用了不存在的说话人 {sid}，按待确认处理。"),
                    ),
                );
                None
            }
        };
        let manual_text = seg.manual_text.clone();
        let glossary_text = seg.glossary.as_ref().map(|c| c.corrected_text.clone());
        let amount_text = seg.amount.as_ref().map(|c| c.corrected_text.clone());
        let display_text = manual_text
            .clone()
            .or_else(|| amount_text.clone())
            .or_else(|| glossary_text.clone())
            .unwrap_or_else(|| seg.text.clone());
        let duplicate = seg.echo_duplicate;
        let hidden_echo = duplicate && manual_text.is_none() && !seg.speaker_override;
        let needs_review = if duplicate {
            false
        } else {
            seg.prior_edits_need_review
        };
        let mut reviews = Vec::new();
        if let Some(g) = &seg.glossary {
            for review in term_reviews_visible(&g.reviews, manual_text.as_deref()) {
                let candidate = review
                    .candidates
                    .first()
                    .cloned()
                    .unwrap_or_else(|| review.original.clone());
                reviews.push(ReviewPlan {
                    kind: "term",
                    original: review.original.clone(),
                    candidate,
                    payload: json!({
                        "candidates": review.candidates,
                        "unknown": review.unknown,
                    }),
                });
            }
        }
        if let Some(a) = &seg.amount {
            for review in amount_reviews_visible(&a.reviews, manual_text.as_deref()) {
                let candidate = review
                    .candidates
                    .first()
                    .cloned()
                    .unwrap_or_else(|| review.original.clone());
                reviews.push(ReviewPlan {
                    kind: "amount",
                    original: review.original.clone(),
                    candidate,
                    payload: json!({
                        "candidates": review.candidates,
                        "unknown": review.unknown,
                    }),
                });
            }
        }
        let details = json!({
            "priorEditsNeedReview": seg.raw_prior,
            "original": {
                "glossaryCorrection": seg.glossary_raw,
                "amountCorrection": seg.amount_raw,
                "manualText": seg.raw_manual_text,
                "speakerOverride": seg.raw_override,
                "possibleEcho": seg.raw_possible_echo,
                "echoDuplicate": seg.raw_echo_duplicate,
            },
            "unknown": seg.unknown,
            "manualLayer": Value::Object(layer.clone()),
        });
        out.push(SegmentPlan {
            id,
            ordinal,
            track: seg.track.clone(),
            start_ms,
            end_ms,
            raw: seg.text.clone(),
            speaker_id,
            glossary_text,
            amount_text,
            manual_text,
            speaker_override: seg.speaker_override,
            needs_review,
            possible_echo: seg.possible_echo,
            duplicate,
            display_text,
            hidden_echo,
            details,
            reviews,
        });
    }
    out
}

fn parse_transcript_into_plan(
    _dir: &Path,
    model: &str,
    rel: &str,
    _raw: &RawTranscript,
    raw_sha: &str,
    created_at: &str,
    segs: &[SegState],
    speakers: &[RawSpeaker],
    layer: &Map<String, Value>,
    issues: &mut Vec<Issue>,
) -> TranscriptDocPlan {
    let speaker_plans = speaker_plans(speakers);
    let segments = build_segment_plans(segs, &speaker_plans, layer, issues);
    TranscriptDocPlan {
        model: model.to_string(),
        raw_file: rel.to_string(),
        input_hash: raw_sha.to_string(),
        created_at: created_at.to_string(),
        segments,
        speakers: speaker_plans,
        previous: None,
    }
}

fn load_raw_transcript_file(
    dir: &Path,
    rel: &str,
    issues: &mut Vec<Issue>,
    error_code: &'static str,
) -> Option<RawTranscript> {
    let path = dir.join(rel);
    let (_bytes, value) = match read_json_file(&path) {
        Ok(v) => v,
        Err(e) => {
            push_issue(
                issues,
                Issue::warning(e.code, Some(rel.to_string()), format!("{rel} 无法解析，已跳过：{}", e.message)),
            );
            return None;
        }
    };
    match parse_raw_transcript(&value) {
        Ok(raw) => Some(raw),
        Err(e) => {
            push_issue(
                issues,
                Issue::warning(error_code, Some(rel.to_string()), format!("{rel} 字段不合法，已跳过：{}", e.message)),
            );
            None
        }
    }
}

/// 解析并合成一个模型的有效逐字稿（raw → speakers → glossary → text-edits）。
fn parse_current_transcript(
    dir: &Path,
    model: &str,
    rel: &str,
    raw_sha: &str,
    created_at: &str,
    speaker_annotation: bool,
    glossary_annotation: bool,
    text_edit_candidates: &[(String, String)],
    inventory: &Inventory,
    issues: &mut Vec<Issue>,
    unmatched: &mut Vec<String>,
) -> Option<TranscriptDocPlan> {
    let raw = load_raw_transcript_file(dir, rel, issues, "corrupt_transcript")?;
    let _ = inventory;
    if raw.legacy_array {
        push_issue(
            issues,
            Issue::warning(
                "legacy_array",
                Some(rel.to_string()),
                "逐字稿顶层为旧格式数组，已按首次出现顺序合成说话人。",
            ),
        );
    }
    let mut segs: Vec<SegState> = raw.segments.iter().map(SegState::from_raw).collect();
    let mut speakers = raw.speakers.clone();
    let mut layer = Map::new();
    layer.insert("previous".into(), Value::Bool(false));
    if speaker_annotation {
        apply_speaker_annotations(
            dir,
            model,
            raw_sha,
            &mut segs,
            &mut speakers,
            &mut layer,
            issues,
            unmatched,
        );
    }
    if glossary_annotation {
        apply_glossary_annotations(
            dir,
            model,
            raw_sha,
            &mut segs,
            &mut layer,
            issues,
            unmatched,
        );
    }
    if !text_edit_candidates.is_empty() {
        let expected = swift_text_edits_revision(&raw.segments);
        apply_text_edits(
            dir,
            model,
            text_edit_candidates,
            &expected,
            &mut segs,
            &mut layer,
            issues,
            unmatched,
        );
    }
    Some(parse_transcript_into_plan(
        dir, model, rel, &raw, raw_sha, created_at, &segs, &speakers, &layer, issues,
    ))
}

/// 上一版逐字稿：非活动版本，不应用人工层，只按文件内容落库。
fn parse_previous_transcript(
    dir: &Path,
    model: &str,
    rel: &str,
    raw_sha: &str,
    created_at: &str,
    issues: &mut Vec<Issue>,
) -> Option<TranscriptDocPlan> {
    let raw = load_raw_transcript_file(dir, rel, issues, "corrupt_previous_transcript")?;
    if raw.legacy_array {
        push_issue(
            issues,
            Issue::warning(
                "legacy_array",
                Some(rel.to_string()),
                "上一版逐字稿为旧格式数组，已按首次出现顺序合成说话人。",
            ),
        );
    }
    let segs: Vec<SegState> = raw.segments.iter().map(SegState::from_raw).collect();
    let mut layer = Map::new();
    layer.insert("previous".into(), Value::Bool(true));
    Some(parse_transcript_into_plan(
        dir,
        model,
        rel,
        &raw,
        raw_sha,
        created_at,
        &segs,
        &raw.speakers,
        &layer,
        issues,
    ))
}

// ---------------------------------------------------------------------------
// Analysis, tasks and post-meeting job
// ---------------------------------------------------------------------------

fn sanitize_owner_name(name: &str) -> String {
    name.chars()
        .map(|c| {
            if matches!(c, '|' | '，' | ',' | '；' | ';' | '。' | '\n' | '\r' | '[' | ']') {
                ' '
            } else {
                c
            }
        })
        .collect()
}

fn extract_due_text(original: &str) -> Option<String> {
    let marker = "，截止：";
    let start = match original.rfind(marker) {
        Some(i) => i + marker.len(),
        None => match original.rfind("截止：") {
            Some(i) => i + "截止：".len(),
            None => return None,
        },
    };
    let tail = &original[start..];
    let end = tail.find('[').unwrap_or(tail.len());
    let due = tail[..end]
        .trim()
        .trim_end_matches(|c| matches!(c, ' ' | '，' | ',' | '；' | ';'));
    if due.is_empty() {
        None
    } else {
        Some(due.to_string())
    }
}

fn parse_task_value(
    v: &Value,
    index: usize,
    transcript: &TranscriptDocPlan,
    issues: &mut Vec<Issue>,
    invalid_refs: &mut Vec<Value>,
) -> PResult<TaskPlan> {
    let m = as_object(v, "task")?;
    let raw_id = req_i64(m, "id")?;
    let original = req_str(m, "original")?;
    let body = req_str(m, "task")?;
    let source_owner = req_str(m, "sourceOwner")?;
    let reason = req_str(m, "reason")?;
    let refs_values = req_arr(m, "refs")?;
    let mut refs = Vec::new();
    for rv in refs_values {
        refs.push(
            rv.as_i64()
                .ok_or_else(|| ParseErr::new("corrupt_json", "task.refs 含非整数".to_string()))?,
        );
    }
    let support_values = req_arr(m, "support")?;
    let mut support = Vec::new();
    for sv in support_values {
        support.push(
            sv.as_i64()
                .ok_or_else(|| ParseErr::new("corrupt_json", "task.support 含非整数".to_string()))?,
        );
    }
    let candidate = req_bool(m, "candidate")?;
    let explicitly_unknown = req_bool(m, "explicitlyUnknown")?;
    let speaker_id = opt_str(m, "speakerID")?;
    let role = opt_str(m, "role")?;
    let ai_relation = opt_str(m, "aiRelation")?;
    if let Some(rel) = &ai_relation {
        if !["SELF", "OTHER", "GROUP", "UNKNOWN"].contains(&rel.as_str()) {
            push_issue(
                issues,
                Issue::warning(
                    "unknown_version",
                    Some(format!("analysis#tasks[{index}].aiRelation")),
                    format!("未知的 aiRelation {rel}，原值保留在 manual_json。"),
                ),
            );
        }
    }
    let ai_evidence = opt_i64(m, "aiEvidence")?;
    let human = match m.get("human") {
        None | Some(Value::Null) => None,
        Some(Value::Array(items)) => {
            let mut out = Vec::new();
            for item in items {
                match item {
                    Value::String(s) => out.push(s.clone()),
                    _ => {
                        return Err(ParseErr::new(
                            "corrupt_json",
                            "task.human 含非字符串".to_string(),
                        ))
                    }
                }
            }
            if out.is_empty() {
                None
            } else {
                Some(out)
            }
        }
        Some(_) => {
            return Err(ParseErr::new(
                "corrupt_json",
                "task.human 不是数组".to_string(),
            ))
        }
    };
    let db_id = format!("task-{}", index);
    if raw_id != index as i64 {
        push_issue(
            issues,
            Issue::warning(
                "task_id_mismatch",
                Some(format!("analysis#tasks[{index}].id")),
                format!("task.id={raw_id} 与数组下标 {index} 不一致，落库使用 task-{index}。"),
            ),
        );
    }
    // 负责人解析（对齐 Mac TaskResponsibility.owner(_:)）。
    let speaker_by_id: HashMap<&str, &SpeakerPlan> =
        transcript.speakers.iter().map(|s| (s.id.as_str(), s)).collect();
    let mut owners = Vec::new();
    let owner_state;
    if let Some(ids) = human.as_ref().filter(|h| !h.is_empty()) {
        for id in ids {
            let (name, confirmed) = match speaker_by_id.get(id.as_str()) {
                Some(sp) => (sp.name.clone(), sp.confirmed),
                None => ("待确认".to_string(), false),
            };
            let mut label = sanitize_owner_name(&name);
            if !confirmed {
                label.push_str("（姓名待确认）");
            }
            owners.push(label);
        }
        owner_state = "manual";
    } else if explicitly_unknown {
        owner_state = "unknown";
    } else {
        owner_state = if candidate { "candidate" } else { "explicit" };
        if let Some(sid) = speaker_id.as_deref() {
            if let Some(sp) = speaker_by_id.get(sid) {
                let clean = sanitize_owner_name(&sp.name);
                if candidate || (!sp.confirmed && !sp.name.starts_with("说话人 ")) {
                    owners.push(format!("候选 · {clean}"));
                } else if sp.confirmed {
                    owners.push(clean);
                } else {
                    owners.push(format!("{clean}（姓名待确认）"));
                }
            }
        }
        if owners.is_empty() {
            if let Some(role) = &role {
                owners.push(format!("分工线索 · {role}"));
            } else {
                owners.push(source_owner.clone());
            }
        }
    }
    // 引用校验：1 基下标，指向有效段且不是隐藏回声。
    let mut valid_refs = Vec::new();
    let mut task_invalid = Vec::new();
    for n in &refs {
        let ok = *n >= 1
            && (*n as usize) <= transcript.segments.len()
            && !transcript.segments[(*n - 1) as usize].hidden_echo;
        if ok {
            if !valid_refs.contains(n) {
                valid_refs.push(*n);
            }
        } else {
            task_invalid.push(*n);
            let reason = if *n < 1 || (*n as usize) > transcript.segments.len() {
                "引用超出逐字稿段数"
            } else {
                "引用指向隐藏回声段"
            };
            let record = json!({
                "task": db_id,
                "ref": n,
                "reason": reason,
                "original": original,
            });
            invalid_refs.push(record);
            push_issue(
                issues,
                Issue::warning(
                    "invalid_evidence_ref",
                    Some(format!("analysis#tasks[{index}].refs")),
                    format!("任务 {db_id} 的引用 T{n} 无法解析（{reason}），未写入 evidence。"),
                ),
            );
        }
    }
    let due_text = extract_due_text(&original);
    let unknown = unknown_keys(
        m,
        &[
            "id",
            "original",
            "task",
            "refs",
            "sourceOwner",
            "speakerID",
            "role",
            "reason",
            "support",
            "candidate",
            "aiRelation",
            "aiEvidence",
            "human",
            "explicitlyUnknown",
        ],
    );
    let manual_json = json!({
        "id": raw_id,
        "original": original,
        "task": body,
        "refs": refs,
        "sourceOwner": source_owner,
        "speakerID": speaker_id,
        "role": role,
        "reason": reason,
        "support": support,
        "candidate": candidate,
        "aiRelation": ai_relation,
        "aiEvidence": ai_evidence,
        "explicitlyUnknown": explicitly_unknown,
        "human": human,
        "unknown": unknown,
    });
    Ok(TaskPlan {
        db_id,
        raw_id,
        body,
        original,
        source_owner,
        speaker_id,
        role,
        reason,
        refs,
        support,
        candidate,
        explicitly_unknown,
        ai_relation,
        ai_evidence,
        human,
        owners,
        owner_state: owner_state.to_string(),
        due_text,
        valid_refs,
        invalid_refs: task_invalid,
        manual_json,
    })
}

fn parse_analysis_value(
    model: &str,
    file: &str,
    raw_sha256: &str,
    value: &Value,
    transcript: &TranscriptDocPlan,
    entries: &[EntryPlan],
    current: bool,
    issues: &mut Vec<Issue>,
) -> Option<AnalysisPlan> {
    let parsed = (|| -> PResult<AnalysisPlan> {
        let m = as_object(value, "analysis")?;
        let markdown = req_str(m, "markdown")?;
        let created_unix = date_field(m, "createdAt")?;
        let created_at = unix_to_iso(created_unix);
        let transcript_segments = req_i64(m, "transcriptSegments")?;
        let screenshots = req_i64(m, "screenshots")?;
        let notes = req_i64(m, "notes")?;
        let input_revision = req_str(m, "inputRevision")?;
        let task_body = opt_str(m, "taskBody")?;
        let assignment_revision = opt_str(m, "assignmentRevision")?;
        let profile_revision = opt_str(m, "profileRevision")?;
        let owner_edit = opt_uuid(m, "ownerEdit")?;
        let summary_style_raw = opt_str(m, "summaryStyle")?;
        let summary_style = match summary_style_raw {
            None => None,
            Some(s) if KNOWN_STYLES.contains(&s.as_str()) => Some(s),
            Some(s) => {
                push_issue(
                    issues,
                    Issue::warning(
                        "unknown_version",
                        Some(file.to_string()),
                        format!("未知的 summaryStyle {s}，按未提供处理并保留原文。"),
                    ),
                );
                None
            }
        };
        let skill_version = opt_i64(m, "skillVersion")?;
        if let Some(v) = skill_version {
            if v > 6 {
                push_issue(
                    issues,
                    Issue::warning(
                        "unknown_version",
                        Some(file.to_string()),
                        format!("skillVersion={v} 高于当前支持的 6，Markdown 作为历史纪要原样保留，不重新生成。"),
                    ),
                );
            }
        }
        let mut tasks = Vec::new();
        let mut invalid_refs = Vec::new();
        if let Some(task_values) = opt_arr(m, "tasks")? {
            for (index, tv) in task_values.iter().enumerate() {
                tasks.push(parse_task_value(tv, index, transcript, issues, &mut invalid_refs)?);
            }
        }
        let unknown = unknown_keys(
            m,
            &[
                "markdown",
                "createdAt",
                "transcriptSegments",
                "screenshots",
                "notes",
                "inputRevision",
                "tasks",
                "taskBody",
                "assignmentRevision",
                "ownerEdit",
                "summaryStyle",
                "skillVersion",
                "profileRevision",
            ],
        );
        let actual_segments = transcript.segments.len() as i64;
        if transcript_segments != actual_segments {
            push_issue(
                issues,
                Issue::warning(
                    "count_mismatch",
                    Some(file.to_string()),
                    format!(
                        "analysis.transcriptSegments={transcript_segments} 与实际 {actual_segments} 段不一致，按原文保留。"
                    ),
                ),
            );
        }
        let actual_screenshots = entries.iter().filter(|e| e.kind == "screenshot").count() as i64;
        let actual_notes = entries.iter().filter(|e| e.kind == "note").count() as i64;
        if screenshots != actual_screenshots || notes != actual_notes {
            push_issue(
                issues,
                Issue::warning(
                    "count_mismatch",
                    Some(file.to_string()),
                    format!(
                        "analysis 记 screenshots={screenshots}/notes={notes}，导入实际 {actual_screenshots}/{actual_notes}，按实际资料建纪要与证据。"
                    ),
                ),
            );
        }
        Ok(AnalysisPlan {
            model: model.to_string(),
            file: file.to_string(),
            raw_sha256: raw_sha256.to_string(),
            markdown,
            created_at,
            created_unix,
            revision: 0,
            active: false,
            is_current: current,
            transcript_segments,
            screenshots,
            notes,
            input_revision,
            assignment_revision,
            profile_revision,
            task_body,
            owner_edit,
            summary_style,
            skill_version,
            tasks,
            unknown,
            invalid_refs,
        })
    })();
    match parsed {
        Ok(plan) => Some(plan),
        Err(e) => {
            push_issue(
                issues,
                Issue::warning(
                    e.code,
                    Some(file.to_string()),
                    format!("{file} 无法解析，未导入为纪要：{}", e.message),
                ),
            );
            None
        }
    }
}

fn parse_job_value(
    value: &Value,
    file: &str,
    meeting_id: &str,
    created_at: &str,
    updated_at: &str,
    has_doc: &dyn Fn(&str) -> bool,
    has_minutes: &dyn Fn(&str) -> bool,
    missing_docs: &mut BTreeSet<String>,
    missing_minutes: &mut BTreeSet<String>,
    issues: &mut Vec<Issue>,
) -> Option<JobPlan> {
    let parsed = (|| -> PResult<JobPlan> {
        let m = as_object(value, "post-meeting-job")?;
        let id = req_uuid(m, "id")?;
        let model = req_str(m, "model")?;
        let mode = req_str(m, "mode")?;
        let source_stage = req_str(m, "stage")?;
        let original_error = opt_str(m, "error")?;
        let refresh_cloud = opt_bool(m, "refreshCloudDraft")?;
        if !KNOWN_MODELS.contains(&model.as_str()) {
            return Err(ParseErr::new(
                "model_incompatible",
                format!("未知的逐字稿模型 {model}，不创建会后任务。"),
            ));
        }
        if !KNOWN_JOB_MODES.contains(&mode.as_str()) {
            return Err(ParseErr::new(
                "unknown_version",
                format!("未知的会后整理模式 {mode}，不创建会后任务。"),
            ));
        }
        if !KNOWN_JOB_STAGES.contains(&source_stage.as_str()) {
            return Err(ParseErr::new(
                "unknown_version",
                format!("未知的会后任务阶段 {source_stage}，不创建会后任务。"),
            ));
        }
        if id != meeting_id {
            return Err(ParseErr::new(
                "uuid_mismatch",
                format!("post-meeting-job.id {id} 与会议 ID {meeting_id} 不一致，跳过。"),
            ));
        }
        let unknown = unknown_keys(
            m,
            &[
                "id",
                "model",
                "mode",
                "stage",
                "error",
                "refreshCloudDraft",
            ],
        );
        let (stage, error_code, error_message, progress) = if source_stage == "complete" {
            let output_ok = match mode.as_str() {
                "manual" => true,
                "transcript" => has_doc(&model),
                _ => has_doc(&model) && has_minutes(&model),
            };
            if output_ok {
                ("complete".to_string(), None, None, Some(1.0))
            } else {
                if !has_doc(&model) {
                    missing_docs.insert(model.clone());
                }
                if mode == "transcriptAndSummary" && !has_minutes(&model) {
                    missing_minutes.insert(model.clone());
                }
                (
                    "failed".to_string(),
                    Some("IMPORT_OUTPUT_MISSING".to_string()),
                    Some("Mac 端任务标记完成，但缺少对应的输出稿。".to_string()),
                    Some(0.0),
                )
            }
        } else if source_stage == "failed" {
            (
                "failed".to_string(),
                Some("MAC_JOB_FAILED".to_string()),
                Some(
                    original_error
                        .clone()
                        .unwrap_or_else(|| "Mac 端会后整理失败。".to_string()),
                ),
                Some(0.0),
            )
        } else {
            (
                "cancelled".to_string(),
                Some("IMPORTED_INCOMPLETE".to_string()),
                Some("Mac 端任务未完成，导入为静态历史，不会续跑。".to_string()),
                Some(0.0),
            )
        };
        if stage == "cancelled" {
            push_issue(
                issues,
                Issue::warning(
                    "job_incomplete",
                    Some(file.to_string()),
                    format!("会后任务 stage={source_stage} 未完成，导入为 cancelled（IMPORTED_INCOMPLETE），不续跑。"),
                ),
            );
        } else if error_code.as_deref() == Some("IMPORT_OUTPUT_MISSING") {
            push_issue(
                issues,
                Issue::warning(
                    "import_output_missing",
                    Some(file.to_string()),
                    "会后任务标记 complete 但缺少对应输出稿，导入为 failed（IMPORT_OUTPUT_MISSING）。",
                ),
            );
        } else if source_stage == "failed" {
            push_issue(
                issues,
                Issue::warning(
                    "job_failed",
                    Some(file.to_string()),
                    "会后任务在 Mac 端已失败，导入为静态 failed 记录，不续跑。",
                ),
            );
        }
        let params = json!({
            "imported": true,
            "sourceStage": source_stage,
            "sourceMode": mode,
            "sourceModel": model,
            "error": original_error,
            "refreshCloudDraft": refresh_cloud,
            "sourceFile": file,
            "unknown": unknown,
        });
        let error = match (&error_code, &error_message) {
            (Some(code), Some(message)) => {
                let mut fault = Fault::new(code, message.clone());
                fault.action = Some("导入的会后任务仅作静态历史，不会自动续跑；如需处理请在 Windows 手动发起。".to_string());
                Some(fault)
            }
            _ => None,
        };
        Ok(JobPlan {
            id,
            model,
            mode,
            source_stage,
            stage,
            error_code,
            error,
            params,
            created_at: created_at.to_string(),
            updated_at: updated_at.to_string(),
            progress,
        })
    })();
    match parsed {
        Ok(job) => Some(job),
        Err(e) => {
            push_issue(
                issues,
                Issue::warning(
                    e.code,
                    Some(file.to_string()),
                    format!("{file} 未导入为会后任务：{}", e.message),
                ),
            );
            None
        }
    }
}

// ---------------------------------------------------------------------------
// File discovery inside one meeting directory
// ---------------------------------------------------------------------------

#[derive(Default)]
struct RootLayout {
    transcripts: BTreeMap<String, String>,
    previous: BTreeMap<String, String>,
    speaker_annotations: BTreeMap<String, String>,
    glossary_annotations: BTreeMap<String, String>,
    text_edits: BTreeMap<String, Vec<(String, String)>>,
    analyses: BTreeMap<String, String>,
    history: Vec<(String, String)>,
    job: Option<String>,
    archive_status: Option<String>,
    unknown: Vec<String>,
    qwen: Vec<String>,
}

fn discover_layout(inventory: &Inventory, issues: &mut Vec<Issue>) -> RootLayout {
    let mut layout = RootLayout::default();
    for rel in inventory.files.keys() {
        if rel.starts_with("Timeline/") {
            continue;
        }
        if let Some(rest) = rel.strip_prefix("SummaryHistory/") {
            if !rest.contains('/') && rest.ends_with(".json") {
                let mut matched = false;
                for model in KNOWN_MODELS {
                    let prefix = format!("{model}-");
                    if let Some(uuid_part) = rest.strip_prefix(&prefix) {
                        let uuid_part = &uuid_part[..uuid_part.len() - 5];
                        if norm_uuid(uuid_part).is_some() {
                            layout.history.push((model.to_string(), rel.clone()));
                        } else {
                            push_issue(
                                issues,
                                Issue::warning(
                                    "invalid_history_file",
                                    Some(rel.clone()),
                                    "SummaryHistory 文件名不是 <model>-<UUID>.json，已忽略。",
                                ),
                            );
                        }
                        matched = true;
                        break;
                    }
                }
                if !matched {
                    push_issue(
                        issues,
                        Issue::warning(
                            "model_incompatible",
                            Some(rel.clone()),
                            "SummaryHistory 含未知模型，已保留原文件但不导入。",
                        ),
                    );
                }
            } else {
                layout.unknown.push(rel.clone());
            }
            continue;
        }
        if rel.starts_with("Qwen原始转写/") {
            layout.qwen.push(rel.clone());
            continue;
        }
        if rel.contains('/') {
            layout.unknown.push(rel.clone());
            continue;
        }
        let name = rel.as_str();
        if name == "meeting.json" || name.ends_with(".pcm") {
            continue;
        }
        if name == "post-meeting-job.json" {
            layout.job = Some(rel.clone());
            continue;
        }
        if name == "archive-status.json" {
            layout.archive_status = Some(rel.clone());
            continue;
        }
        if let Some(inner) = name.strip_prefix("transcript-") {
            if let Some(model) = inner.strip_suffix("-previous.json") {
                if KNOWN_MODELS.contains(&model) {
                    layout.previous.insert(model.to_string(), rel.clone());
                } else {
                    push_issue(
                        issues,
                        Issue::warning(
                            "model_incompatible",
                            Some(rel.clone()),
                            format!("未知的逐字稿模型 {model}，已保留原文件但不导入。"),
                        ),
                    );
                }
            } else if let Some(model) = inner.strip_suffix(".json") {
                if KNOWN_MODELS.contains(&model) {
                    layout.transcripts.insert(model.to_string(), rel.clone());
                } else {
                    push_issue(
                        issues,
                        Issue::warning(
                            "model_incompatible",
                            Some(rel.clone()),
                            format!("未知的逐字稿模型 {model}，已保留原文件但不导入。"),
                        ),
                    );
                }
            } else {
                layout.unknown.push(rel.clone());
            }
            continue;
        }
        if name.starts_with("speakers-") && name.ends_with(".json") {
            let model = &name["speakers-".len()..name.len() - 5];
            if KNOWN_MODELS.contains(&model) {
                layout.speaker_annotations.insert(model.to_string(), rel.clone());
            } else {
                push_issue(
                    issues,
                    Issue::warning(
                        "model_incompatible",
                        Some(rel.clone()),
                        format!("speakers 注解含未知模型 {model}，已保留原文件但不应用。"),
                    ),
                );
            }
            continue;
        }
        if name.starts_with("glossary-") && name.ends_with(".json") {
            let model = &name["glossary-".len()..name.len() - 5];
            if KNOWN_MODELS.contains(&model) {
                layout.glossary_annotations.insert(model.to_string(), rel.clone());
            } else {
                push_issue(
                    issues,
                    Issue::warning(
                        "model_incompatible",
                        Some(rel.clone()),
                        format!("glossary 注解含未知模型 {model}，已保留原文件但不应用。"),
                    ),
                );
            }
            continue;
        }
        if let Some(rest) = name.strip_prefix("text-edits-") {
            let mut matched = false;
            if let Some(inner) = rest.strip_suffix(".json") {
                for model in KNOWN_MODELS {
                    let prefix = format!("{model}-");
                    if let Some(rev) = inner.strip_prefix(&prefix) {
                        if !rev.is_empty() {
                            layout
                                .text_edits
                                .entry(model.to_string())
                                .or_default()
                                .push((rev.to_string(), rel.clone()));
                        } else {
                            layout.unknown.push(rel.clone());
                        }
                        matched = true;
                        break;
                    }
                }
            }
            if !matched {
                push_issue(
                    issues,
                    Issue::warning(
                        "model_incompatible",
                        Some(rel.clone()),
                        "text-edits 文件名不属于已知模型，已保留原文件但不应用。",
                    ),
                );
            }
            continue;
        }
        if let Some(inner) = name.strip_prefix("analysis-") {
            if let Some(model) = inner.strip_suffix(".json") {
                if KNOWN_MODELS.contains(&model) {
                    layout.analyses.insert(model.to_string(), rel.clone());
                } else {
                    push_issue(
                        issues,
                        Issue::warning(
                            "model_incompatible",
                            Some(rel.clone()),
                            format!("未知的纪要模型 {model}，已保留原文件但不导入。"),
                        ),
                    );
                }
            } else {
                layout.unknown.push(rel.clone());
            }
            continue;
        }
        layout.unknown.push(rel.clone());
    }
    layout
}

fn plan_sha(inventory: &Inventory, rel: &str) -> Option<String> {
    inventory.get(rel).map(|f| f.sha256.clone())
}

fn build_meeting_plan(
    dir_name: &str,
    dir: &Path,
    inventory: &Inventory,
    store_root: &Path,
    now: &str,
    mut issues: Vec<Issue>,
) -> (Option<MeetingPlan>, Vec<Issue>) {
    if issues.iter().any(|i| i.severity == "error") {
        return (None, issues);
    }
    let meeting_rel = "meeting.json";
    if inventory.get(meeting_rel).is_none() || !dir.join(meeting_rel).is_file() {
        push_issue(
            &mut issues,
            Issue::error(
                "missing_meeting_manifest",
                Some(meeting_rel.to_string()),
                "缺少 meeting.json，无法建立会议（missing_meeting_manifest）。",
            ),
        );
        return (None, issues);
    }
    let (_bytes, meeting_value) = match read_json_file(&dir.join(meeting_rel)) {
        Ok(v) => v,
        Err(e) => {
            push_issue(
                &mut issues,
                Issue::error(e.code, Some(meeting_rel.to_string()), e.message),
            );
            return (None, issues);
        }
    };
    let base = match parse_meeting_base(&meeting_value) {
        Ok(b) => b,
        Err(e) => {
            push_issue(
                &mut issues,
                Issue::error(e.code, Some(meeting_rel.to_string()), e.message),
            );
            return (None, issues);
        }
    };
    for issue in &base.issues {
        push_issue(&mut issues, issue.clone());
    }
    let dir_uuid = match norm_uuid(dir_name) {
        Some(id) => id,
        None => {
            push_issue(
                &mut issues,
                Issue::error(
                    "invalid_meeting_dir",
                    Some(dir_name.to_string()),
                    format!("会议目录名 {dir_name} 不是 UUID。"),
                ),
            );
            return (None, issues);
        }
    };
    if dir_uuid != base.id {
        push_issue(
            &mut issues,
            Issue::error(
                "uuid_mismatch",
                Some(meeting_rel.to_string()),
                format!("目录名 {dir_name} 与 meeting.id {} 不一致，拒绝导入。", base.id),
            ),
        );
        return (None, issues);
    }
    // Windows 目标路径长度预检。
    let target_base = store_root.join("Meetings").join(&base.id);
    let mut target_paths = vec![
        target_base.clone(),
        target_base.join("microphone.pcm"),
        target_base.join("meeting.pcm"),
        target_base.join("Timeline"),
    ];
    if let Some(bad) = target_paths.iter().find(|p| path_too_long(p)) {
        push_issue(
            &mut issues,
            Issue::error(
                "path_too_long",
                Some(bad.to_string_lossy().to_string()),
                "Windows 目标路径过长，请缩短资料库路径后重试。",
            ),
        );
        return (None, issues);
    }

    let (tracks, missing_tracks, duration_mismatch, extra_ignored) =
        match parse_tracks(dir, &base, inventory, &mut issues) {
            Ok(v) => v,
            Err(e) => {
                push_issue(&mut issues, Issue::error(e.code, Some("meeting.json".to_string()), e.message));
                return (None, issues);
            }
        };
    let max_track_ms = tracks
        .iter()
        .map(|t| sec_to_ms(t.seconds))
        .max()
        .unwrap_or(0);
    let duration_ms = if base.duration_ms <= 0 && max_track_ms > 0 {
        max_track_ms
    } else {
        base.duration_ms
    };
    let playback_ms = if max_track_ms > 0 { max_track_ms } else { duration_ms };
    let playback_seconds = playback_ms as f64 / 1000.0;
    let (entries, skipped_entries) =
        match parse_timeline(dir, inventory, playback_seconds, &mut issues) {
            Ok(v) => v,
            Err(e) => {
                push_issue(&mut issues, Issue::error(e.code, Some("Timeline".to_string()), e.message));
                return (None, issues);
            }
        };
    for entry in &entries {
        let entry_base = target_base.join("Timeline").join(&entry.id);
        target_paths.push(entry_base.join("entry.json"));
        target_paths.push(entry_base.join("screenshot.png"));
    }
    if let Some(bad) = target_paths.iter().find(|p| path_too_long(p)) {
        push_issue(
            &mut issues,
            Issue::error(
                "path_too_long",
                Some(bad.to_string_lossy().to_string()),
                "Windows 目标路径过长，请缩短资料库路径后重试。",
            ),
        );
        return (None, issues);
    }

    let layout = discover_layout(inventory, &mut issues);
    let mut unmatched: Vec<String> = Vec::new();
    let mut missing_docs: BTreeSet<String> = BTreeSet::new();
    let mut missing_minutes: BTreeSet<String> = BTreeSet::new();
    let mut transcripts: Vec<TranscriptDocPlan> = Vec::new();
    for model in KNOWN_MODELS {
        let current_rel = layout.transcripts.get(model).cloned();
        let previous_rel = layout.previous.get(model).cloned();
        let speaker_layer = layout.speaker_annotations.get(model).cloned();
        let glossary_layer = layout.glossary_annotations.get(model).cloned();
        let mut candidates = layout.text_edits.get(model).cloned().unwrap_or_default();
        candidates.sort_by(|a, b| a.1.cmp(&b.1));
        if let Some(rel) = current_rel {
            let sha = match plan_sha(inventory, &rel) {
                Some(s) => s,
                None => {
                    push_issue(
                        &mut issues,
                        Issue::warning(
                            "unreadable",
                            Some(rel.clone()),
                            format!("无法校验 {rel} 的哈希，未导入该逐字稿。"),
                        ),
                    );
                    missing_docs.insert(model.to_string());
                    continue;
                }
            };
            let created_at = file_mtime_iso(&dir.join(&rel), now);
            let mut doc = parse_current_transcript(
                dir,
                model,
                &rel,
                &sha,
                &created_at,
                speaker_layer.is_some(),
                glossary_layer.is_some(),
                &candidates,
                inventory,
                &mut issues,
                &mut unmatched,
            );
            if let Some(doc) = doc.as_mut() {
                if let Some(prel) = previous_rel.as_ref() {
                    if let Some(psha) = plan_sha(inventory, prel) {
                        let pcreated = file_mtime_iso(&dir.join(prel), now);
                        if let Some(prev) =
                            parse_previous_transcript(dir, model, prel, &psha, &pcreated, &mut issues)
                        {
                            doc.previous = Some(Box::new(prev));
                        }
                    }
                }
                transcripts.push(doc.clone());
            } else {
                missing_docs.insert(model.to_string());
                // 稿件损坏时人工层也不能应用，保留原文件并报告。
                for layer in [speaker_layer, glossary_layer].into_iter().flatten() {
                    if !unmatched.contains(&layer) {
                        unmatched.push(layer.clone());
                    }
                }
                for (_, rel) in &candidates {
                    if !unmatched.contains(rel) {
                        unmatched.push(rel.clone());
                    }
                }
                if !candidates.is_empty() || layout.speaker_annotations.contains_key(model) || layout.glossary_annotations.contains_key(model) {
                    push_issue(
                        &mut issues,
                        Issue::warning(
                            "unmatched_manual_layer",
                            Some(format!("transcript-{model}.json")),
                            "当前逐字稿无法导入，相关人工层文件未应用并保留在 raw 快照。",
                        ),
                    );
                }
            }
        } else {
            // 只有人工层、没有当前稿：按 Mac 无效注解处理，保留原文件。
            let mut layer_files = Vec::new();
            if let Some(f) = speaker_layer {
                layer_files.push(f);
            }
            if let Some(f) = glossary_layer {
                layer_files.push(f);
            }
            for (_, rel) in &candidates {
                layer_files.push(rel.clone());
            }
            if !layer_files.is_empty() {
                for rel in layer_files {
                    if !unmatched.contains(&rel) {
                        unmatched.push(rel.clone());
                    }
                    push_issue(
                        &mut issues,
                        Issue::warning(
                            "unmatched_manual_layer",
                            Some(rel),
                            format!("没有 transcript-{model}.json，人工层文件无法应用，已保留原文件。"),
                        ),
                    );
                }
            }
            if previous_rel.is_some() {
                missing_docs.insert(model.to_string());
            }
        }
    }

    // 纪要：当前 analysis 与 SummaryHistory 旧版。
    let mut analyses: Vec<AnalysisPlan> = Vec::new();
    let mut current_models: BTreeSet<String> = BTreeSet::new();
    for (model, rel) in &layout.analyses {
        let transcript = transcripts.iter().find(|t| t.model == *model);
        let Some(transcript) = transcript else {
            missing_docs.insert(model.clone());
            missing_minutes.insert(model.clone());
            push_issue(
                &mut issues,
                Issue::warning(
                    "missing_docs",
                    Some(rel.clone()),
                    format!("{rel} 缺少对应逐字稿，Markdown 不建 minutes，原文件保留在 raw 快照。"),
                ),
            );
            continue;
        };
        let sha = match plan_sha(inventory, rel) {
            Some(s) => s,
            None => continue,
        };
        let (_bytes, value) = match read_json_file(&dir.join(rel)) {
            Ok(v) => v,
            Err(e) => {
                push_issue(
                    &mut issues,
                    Issue::warning(e.code, Some(rel.clone()), e.message),
                );
                missing_minutes.insert(model.clone());
                continue;
            }
        };
        match parse_analysis_value(model, rel, &sha, &value, transcript, &entries, true, &mut issues) {
            Some(plan) => {
                current_models.insert(model.clone());
                analyses.push(plan);
            }
            None => {
                missing_minutes.insert(model.clone());
            }
        }
    }
    for (model, rel) in &layout.history {
        let transcript = transcripts.iter().find(|t| t.model == *model);
        let Some(transcript) = transcript else {
            missing_docs.insert(model.clone());
            push_issue(
                &mut issues,
                Issue::warning(
                    "missing_docs",
                    Some(rel.clone()),
                    format!("{rel} 缺少对应逐字稿，旧版纪要未导入。"),
                ),
            );
            continue;
        };
        let sha = match plan_sha(inventory, rel) {
            Some(s) => s,
            None => continue,
        };
        let (_bytes, value) = match read_json_file(&dir.join(rel)) {
            Ok(v) => v,
            Err(e) => {
                push_issue(
                    &mut issues,
                    Issue::warning(e.code, Some(rel.clone()), e.message),
                );
                continue;
            }
        };
        if let Some(plan) =
            parse_analysis_value(model, rel, &sha, &value, transcript, &entries, false, &mut issues)
        {
            analyses.push(plan);
        }
    }
    {
        let mut order: Vec<usize> = (0..analyses.len()).collect();
        order.sort_by(|a, b| {
            analyses[*a]
                .created_unix
                .partial_cmp(&analyses[*b].created_unix)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| analyses[*a].file.cmp(&analyses[*b].file))
        });
        for (i, idx) in order.into_iter().enumerate() {
            analyses[idx].revision = (i + 1) as i64;
            analyses[idx].active = analyses[idx].is_current;
        }
    }
    // 同一模型只保留当前 analysis 的 active=1（文件只有一个，这里做防御）。
    let mut active_seen: BTreeSet<String> = BTreeSet::new();
    for a in analyses.iter_mut() {
        if a.active && !active_seen.insert(a.model.clone()) {
            a.active = false;
        }
    }

    // 会后任务。
    let mut job: Option<JobPlan> = None;
    if let Some(rel) = layout.job.as_ref() {
        let created = file_mtime_iso(&dir.join(rel), now);
        match read_json_file(&dir.join(rel)) {
            Ok((_bytes, value)) => {
                let has_doc = |model: &str| transcripts.iter().any(|t| t.model == model);
                let has_minutes =
                    |model: &str| analyses.iter().any(|a| a.is_current && a.model == model);
                job = parse_job_value(
                    &value,
                    rel,
                    &base.id,
                    &created,
                    &created,
                    &has_doc,
                    &has_minutes,
                    &mut missing_docs,
                    &mut missing_minutes,
                    &mut issues,
                );
            }
            Err(e) => push_issue(
                &mut issues,
                Issue::warning(e.code, Some(rel.clone()), e.message),
            ),
        }
    }
    let _ = &current_models;

    let archive_status_ignored = layout.archive_status.is_some();
    if archive_status_ignored {
        push_issue(
            &mut issues,
            Issue::warning(
                "archive_status_ignored",
                Some("archive-status.json".to_string()),
                "Mac 本机归档绑定状态不继承：不写 archives、不重用旧归档路径，请重新绑定。",
            ),
        );
    }
    let unknown_files = layout.unknown.clone();
    let qwen_intermediate = layout.qwen.clone();

    let mut unmatched_sorted = unmatched;
    unmatched_sorted.sort();
    unmatched_sorted.dedup();
    let missing_docs_vec: Vec<String> = missing_docs.into_iter().collect();
    let missing_minutes_vec: Vec<String> = missing_minutes.into_iter().collect();

    let job_incomplete = job
        .as_ref()
        .map(|j| j.stage == "cancelled")
        .unwrap_or(false);
    let markers = json!({
        "missingTracks": missing_tracks,
        "missingDocs": missing_docs_vec,
        "missingMinutes": missing_minutes_vec,
        "skippedEntries": skipped_entries,
        "unmatchedManualLayer": unmatched_sorted,
        "sourceStatus": base.source_status,
        "durationMismatch": duration_mismatch,
        "extraTracksIgnored": extra_ignored,
        "unknownFiles": unknown_files,
        "qwenIntermediate": qwen_intermediate,
        "archiveStatusIgnored": archive_status_ignored,
        "jobIncomplete": job_incomplete,
    });
    let mut extra_map: Map<String, Value> = base.unknown.clone();
    extra_map.insert("imported".to_string(), json!(base.imported));
    extra_map.insert(
        "needsAutomaticTitle".to_string(),
        json!(base.needs_automatic_title),
    );
    extra_map.insert("titleRevision".to_string(), json!(base.title_revision));
    extra_map.insert("sourceMode".to_string(), Value::String(base.mode.clone()));
    extra_map.insert(
        "sourceStatus".to_string(),
        Value::String(base.source_status.clone()),
    );
    extra_map.insert(
        "sourceHash".to_string(),
        Value::String(compute_source_hash(inventory)),
    );
    extra_map.insert("sourceDirName".to_string(), Value::String(dir_name.to_string()));
    extra_map.insert("importedAt".to_string(), Value::String(now.to_string()));
    if base.imported == Some(true) {
        extra_map.insert("sourceTitle".to_string(), Value::String("导入录音".into()));
        extra_map.insert("trackTitle".to_string(), Value::String("源录音".into()));
    }
    extra_map.insert("importMarkers".to_string(), markers.clone());
    let extra = Value::Object(extra_map);
    let source_hash = compute_source_hash(inventory);

    if issues.iter().any(|i| i.severity == "error") {
        return (None, issues);
    }
    let plan = MeetingPlan {
        id: base.id.clone(),
        dir_name: dir_name.to_string(),
        source_dir: dir.to_path_buf(),
        source_rel: dir_name.to_string(),
        title: base.title,
        manual_title: base.manual_title,
        source: base.source,
        mode: base.mode,
        source_status: base.source_status,
        status: base.status,
        started_at: base.started_at,
        duration_ms,
        playback_ms,
        extra,
        markers,
        incidents: base.incidents,
        tracks,
        missing_tracks,
        entries,
        skipped_entries,
        unmatched_manual_layer: unmatched_sorted,
        transcripts,
        analyses,
        job,
        issues: issues.clone(),
        unknown_files,
        ignored_extra_tracks: extra_ignored,
        source_hash,
        inventory: inventory.clone(),
        archive_status_ignored,
        qwen_intermediate,
        missing_docs: missing_docs_vec,
        missing_minutes: missing_minutes_vec,
    };
    (Some(plan), issues)
}

// ---------------------------------------------------------------------------
// Source scan, library items, existing/conflict classification
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ItemState {
    Importable,
    Existing,
    Conflict,
    Blocked,
    ExistingTrashed,
}

impl ItemState {
    fn as_str(self) -> &'static str {
        match self {
            ItemState::Importable => "importable",
            ItemState::Existing => "existing",
            ItemState::Conflict => "conflict",
            ItemState::Blocked => "blocked",
            ItemState::ExistingTrashed => "existing_trashed",
        }
    }
}

struct ScannedMeeting {
    id: String,
    dir_name: String,
    dir: PathBuf,
    state: ItemState,
    reason: Option<String>,
    plan: Option<MeetingPlan>,
    issues: Vec<Issue>,
    source_hash: String,
    semantic_existing: bool,
    import_row_matches: bool,
}

struct ScanResult {
    requested_source: PathBuf,
    canonical_source: PathBuf,
    source_fingerprint: String,
    meetings: Vec<ScannedMeeting>,
    ignored: Vec<Value>,
    library: Value,
    library_source: LibrarySource,
    settings_plan: SummarySettingsPlan,
}

fn scan_source(
    store: &Store,
    source_dir: &Path,
    now: &str,
    options: &ImportOptions,
) -> Result<ScanResult, Fault> {
    let meta = fs::symlink_metadata(source_dir).map_err(|e| {
        Fault::new(
            codes::SOURCE_UNAVAILABLE,
            format!("无法访问源目录 {}：{e}", source_dir.display()),
        )
    })?;
    if meta.file_type().is_symlink() || meta_is_reparse(&meta) {
        return Err(Fault::new(
            codes::SOURCE_UNAVAILABLE,
            "源目录是符号链接或重解析点，请选择实际目录。",
        ));
    }
    if !meta.is_dir() {
        return Err(Fault::new(
            codes::SOURCE_UNAVAILABLE,
            "所选路径不是目录。",
        ));
    }
    let canonical = fs::canonicalize(source_dir).map_err(|e| {
        Fault::new(
            codes::SOURCE_UNAVAILABLE,
            format!("无法解析源目录 {}：{e}", source_dir.display()),
        )
    })?;
    let mut candidates: Vec<(PathBuf, String, Option<Vec<Issue>>)> = Vec::new();
    let mut ignored: Vec<Value> = Vec::new();
    let self_manifest = canonical.join("meeting.json");
    let self_is_meeting = fs::metadata(&self_manifest).map(|m| m.is_file()).unwrap_or(false);
    if self_is_meeting {
        let dir_name = canonical
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        if dir_name.is_empty() {
            return Err(Fault::new(
                codes::INVALID_REQUEST,
                "无法取得所选会议目录名。",
            ));
        }
        candidates.push((canonical.clone(), dir_name, None));
    } else {
        let rd = fs::read_dir(&canonical).map_err(|e| {
            Fault::new(
                codes::SOURCE_UNAVAILABLE,
                format!("无法读取源目录 {}：{e}", canonical.display()),
            )
        })?;
        let mut entries: Vec<_> = rd.filter_map(|e| e.ok()).collect();
        entries.sort_by_key(|e| e.file_name());
        for entry in entries {
            let name = entry.file_name().to_string_lossy().to_string();
            let path = entry.path();
            let child_meta = match fs::symlink_metadata(&path) {
                Ok(m) => m,
                Err(_) => continue,
            };
            let link_like = child_meta.file_type().is_symlink() || meta_is_reparse(&child_meta);
            if child_meta.is_dir() && !link_like {
                if norm_uuid(&name).is_some() {
                    candidates.push((path, name, None));
                } else if name == "Glossary" || name == "Voiceprints" {
                    ignored.push(json!({"path": name, "reason": "library_item"}));
                } else {
                    ignored.push(json!({"path": name, "reason": "not_meeting_uuid"}));
                }
            } else if link_like {
                if let Some(id) = norm_uuid(&name) {
                    let issues = vec![Issue::error(
                        "reparse_point",
                        Some(name.clone()),
                        "会议目录是符号链接或重解析点，拒绝导入。",
                    )];
                    let _ = id;
                    candidates.push((path, name, Some(issues)));
                } else {
                    ignored.push(json!({"path": name, "reason": "reparse_point"}));
                }
            } else if name == "summary-settings.json" {
                ignored.push(json!({"path": name, "reason": "library_item"}));
            } else if name == "meeting.json" {
                // 根目录有 meeting.json 时已在上面按自身会议处理。
            } else {
                ignored.push(json!({"path": name, "reason": "root_file"}));
            }
        }
    }

    let mut meetings: Vec<ScannedMeeting> = Vec::new();
    for (path, dir_name, pre_issues) in candidates {
        if let Some(issues) = pre_issues {
            let id = norm_uuid(&dir_name).unwrap_or_else(|| dir_name.clone());
            let empty_inv = Inventory::default();
            let source_hash = compute_source_hash(&empty_inv);
            meetings.push(ScannedMeeting {
                id,
                dir_name,
                dir: path,
                state: ItemState::Blocked,
                reason: Some("会议目录是符号链接或重解析点".into()),
                plan: None,
                issues,
                source_hash,
                semantic_existing: false,
                import_row_matches: false,
            });
            continue;
        }
        let (inventory, inventory_issues) = build_inventory(&path);
        let (plan, issues) =
            build_meeting_plan(&dir_name, &path, &inventory, store.root(), now, inventory_issues);
        let id = plan
            .as_ref()
            .map(|p| p.id.clone())
            .or_else(|| norm_uuid(&dir_name))
            .unwrap_or_else(|| dir_name.clone());
        let source_hash = plan
            .as_ref()
            .map(|p| p.source_hash.clone())
            .unwrap_or_else(|| compute_source_hash(&inventory));
        let (state, reason, semantic_existing, import_row_matches) = match &plan {
            Some(p) => match classify_existing(store, p) {
                Ok(v) => v,
                Err(e) => return Err(e),
            },
            None => (
                ItemState::Blocked,
                issues
                    .iter()
                    .find(|i| i.severity == "error")
                    .map(|i| i.message.clone())
                    .or_else(|| Some("会议无法解析".into())),
                false,
                false,
            ),
        };
        meetings.push(ScannedMeeting {
            id,
            dir_name,
            dir: path,
            state,
            reason,
            plan,
            issues,
            source_hash,
            semantic_existing,
            import_row_matches,
        });
    }
    meetings.sort_by(|a, b| a.id.cmp(&b.id));
    let mut fingerprint_items: Vec<(String, String)> = meetings
        .iter()
        .map(|m| (m.id.clone(), m.source_hash.clone()))
        .collect();
    let library_source = parse_library_source(&canonical);
    if !library_source.files.is_empty() {
        fingerprint_items.push((
            "@library".to_string(),
            library_files_hash(&library_source.files),
        ));
    }
    let source_fingerprint = compute_fingerprint(&fingerprint_items);
    let settings_plan = load_summary_settings(&canonical);
    let importable_plans: Vec<MeetingPlan> = meetings
        .iter()
        .filter(|m| m.state == ItemState::Importable)
        .filter_map(|m| m.plan.clone())
        .collect();
    let db_state = load_library_db_state(store)?;
    let library_plan = compute_library_plan(
        &library_source,
        options,
        &db_state,
        &importable_plans,
        now,
    );
    let library = build_library_report(
        &library_source,
        &library_plan,
        options,
        &settings_plan,
        "preview",
    );
    Ok(ScanResult {
        requested_source: source_dir.to_path_buf(),
        canonical_source: canonical,
        source_fingerprint,
        meetings,
        ignored,
        library,
        library_source,
        settings_plan,
    })
}

fn load_existing_probe(
    store: &Store,
    id: &str,
) -> Result<(Option<(String, i64)>, Vec<(String, String)>), Fault> {
    store.read(|conn| {
        let mut row_out = None;
        let mut stmt = conn
            .prepare("SELECT status,manual_title FROM meetings WHERE id=?1")
            .map_err(db_fault)?;
        let mut rows = stmt
            .query_map([id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))
            .map_err(db_fault)?;
        if let Some(row) = rows.next() {
            row_out = Some(row.map_err(db_fault)?);
        }
        let mut imports = Vec::new();
        let mut stmt = conn
            .prepare("SELECT source_hash, coalesce(meeting_id,'') FROM imports WHERE source_id=?1")
            .map_err(db_fault)?;
        let rows = stmt
            .query_map([id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
            .map_err(db_fault)?;
        for row in rows {
            imports.push(row.map_err(db_fault)?);
        }
        Ok((row_out, imports))
    })
}

fn classify_existing(
    store: &Store,
    plan: &MeetingPlan,
) -> Result<(ItemState, Option<String>, bool, bool), Fault> {
    let target_exists = store.meeting_dir(&plan.id).exists();
    let (row, imports) = load_existing_probe(store, &plan.id)?;
    match row {
        None => {
            if target_exists {
                Ok((
                    ItemState::Conflict,
                    Some("目标会议目录已存在但数据库没有对应记录".to_string()),
                    false,
                    false,
                ))
            } else {
                Ok((ItemState::Importable, None, false, false))
            }
        }
        Some((status, _)) => {
            if status == "trashed" {
                return Ok((
                    ItemState::ExistingTrashed,
                    Some("同 UUID 会议在回收站，请恢复或清除后重新导入。".to_string()),
                    false,
                    false,
                ));
            }
            if !target_exists {
                return Ok((
                    ItemState::Conflict,
                    Some("数据库已有同 UUID 会议但会议目录缺失，拒绝覆盖".to_string()),
                    false,
                    false,
                ));
            }
            let import_match = imports
                .iter()
                .any(|(hash, mid)| hash == &plan.source_hash && (mid.is_empty() || mid == &plan.id));
            if import_match {
                return Ok((ItemState::Existing, None, false, true));
            }
            if !imports.is_empty() {
                return Ok((
                    ItemState::Conflict,
                    Some("同 UUID 已存在且内容不同（导入记录的内容哈希不同）".to_string()),
                    false,
                    false,
                ));
            }
            if semantic_matches(store, plan)? {
                Ok((ItemState::Existing, None, true, false))
            } else {
                Ok((
                    ItemState::Conflict,
                    Some("同 UUID 已存在且内容不同".to_string()),
                    false,
                    false,
                ))
            }
        }
    }
}

fn semantic_matches(store: &Store, plan: &MeetingPlan) -> Result<bool, Fault> {
    store.read(|conn| {
        let mut stmt = conn
            .prepare("SELECT title,manual_title,source,started_at,duration_ms,status FROM meetings WHERE id=?1")
            .map_err(db_fault)?;
        let mut rows = stmt
            .query_map([plan.id.as_str()], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, i64>(4)?,
                    r.get::<_, String>(5)?,
                ))
            })
            .map_err(db_fault)?;
        let Some(row) = rows.next() else {
            return Ok(false);
        };
        let (title, manual_title, source, started_at, duration_ms, status) =
            row.map_err(db_fault)?;
        if title != plan.title
            || (manual_title != 0) != plan.manual_title
            || source != plan.source
            || started_at != plan.started_at
            || duration_ms != plan.duration_ms
            || status != plan.status
        {
            return Ok(false);
        }
        // tracks
        let mut stmt = conn
            .prepare("SELECT track,frames,coalesce(sha256,'') FROM tracks WHERE meeting_id=?1")
            .map_err(db_fault)?;
        let rows = stmt
            .query_map([plan.id.as_str()], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })
            .map_err(db_fault)?;
        let mut db_tracks: BTreeMap<String, (i64, String)> = BTreeMap::new();
        for row in rows {
            let (track, frames, sha) = row.map_err(db_fault)?;
            db_tracks.insert(track, (frames, sha));
        }
        let plan_tracks: BTreeMap<String, (i64, String)> = plan
            .tracks
            .iter()
            .map(|t| (t.track.clone(), (t.frames as i64, t.sha256.clone())))
            .collect();
        if db_tracks != plan_tracks {
            return Ok(false);
        }
        // entries + attachments
        let mut stmt = conn
            .prepare(
                "SELECT e.id,e.time_ms,e.kind,coalesce(e.body,''),coalesce(e.removed_at,''),coalesce(a.sha256,''),coalesce(a.bytes,0)
                 FROM entries e LEFT JOIN attachments a ON a.id=e.attachment_id WHERE e.meeting_id=?1",
            )
            .map_err(db_fault)?;
        let rows = stmt
            .query_map([plan.id.as_str()], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, String>(5)?,
                    r.get::<_, i64>(6)?,
                ))
            })
            .map_err(db_fault)?;
        let mut db_entries: BTreeMap<String, (i64, String, String, String, String, i64)> =
            BTreeMap::new();
        for row in rows {
            let (id, time_ms, kind, body, removed, sha, bytes) = row.map_err(db_fault)?;
            db_entries.insert(id, (time_ms, kind, body, removed, sha, bytes));
        }
        let plan_entries: BTreeMap<String, (i64, String, String, String, String, i64)> = plan
            .entries
            .iter()
            .map(|e| {
                (
                    e.id.clone(),
                    (
                        e.time_ms,
                        e.kind.clone(),
                        e.body.clone().unwrap_or_default(),
                        String::new(),
                        e.screenshot
                            .as_ref()
                            .map(|s| s.sha256.clone())
                            .unwrap_or_default(),
                        e.screenshot
                            .as_ref()
                            .map(|s| s.bytes as i64)
                            .unwrap_or(0),
                    ),
                )
            })
            .collect();
        if db_entries != plan_entries {
            return Ok(false);
        }
        // docs (active)
        let mut stmt = conn
            .prepare("SELECT model,input_hash FROM docs WHERE meeting_id=?1 AND active=1")
            .map_err(db_fault)?;
        let rows = stmt
            .query_map([plan.id.as_str()], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })
            .map_err(db_fault)?;
        let mut db_docs: BTreeMap<String, String> = BTreeMap::new();
        for row in rows {
            let (model, hash) = row.map_err(db_fault)?;
            db_docs.insert(model, hash);
        }
        let plan_docs: BTreeMap<String, String> = plan
            .transcripts
            .iter()
            .map(|t| (t.model.clone(), t.input_hash.clone()))
            .collect();
        if db_docs != plan_docs {
            return Ok(false);
        }
        // minutes (active)
        let mut stmt = conn
            .prepare(
                "SELECT d.model,coalesce(m.source_hash,'') FROM minutes m JOIN docs d ON d.id=m.doc_id
                 WHERE m.meeting_id=?1 AND m.active=1",
            )
            .map_err(db_fault)?;
        let rows = stmt
            .query_map([plan.id.as_str()], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })
            .map_err(db_fault)?;
        let mut db_minutes: BTreeMap<String, String> = BTreeMap::new();
        for row in rows {
            let (model, hash) = row.map_err(db_fault)?;
            db_minutes.insert(model, hash);
        }
        let plan_minutes: BTreeMap<String, String> = plan
            .analyses
            .iter()
            .filter(|a| a.is_current)
            .map(|a| (a.model.clone(), a.raw_sha256.clone()))
            .collect();
        if db_minutes != plan_minutes {
            return Ok(false);
        }
        // jobs
        let mut stmt = conn
            .prepare("SELECT id,stage,model,mode FROM jobs WHERE meeting_id=?1 AND kind='post_meeting'")
            .map_err(db_fault)?;
        let rows = stmt
            .query_map([plan.id.as_str()], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                ))
            })
            .map_err(db_fault)?;
        let mut db_jobs: BTreeMap<String, (String, String, String)> = BTreeMap::new();
        for row in rows {
            let (id, stage, model, mode) = row.map_err(db_fault)?;
            db_jobs.insert(id, (stage, model, mode));
        }
        let mut plan_jobs: BTreeMap<String, (String, String, String)> = BTreeMap::new();
        if let Some(job) = &plan.job {
            plan_jobs.insert(
                job.id.clone(),
                (job.stage.clone(), job.model.clone(), job.mode.clone()),
            );
        }
        if db_jobs != plan_jobs {
            return Ok(false);
        }
        Ok(true)
    })
}

#[derive(Clone, Debug)]
struct PlannedSkill {
    id: String,
    name: String,
    body: String,
    builtin_identical: bool,
}

#[derive(Clone, Debug, Default)]
struct SummarySettingsPlan {
    present: bool,
    valid: bool,
    custom_count: usize,
    skills: Vec<PlannedSkill>,
    active: Option<String>,
    has_connection: bool,
    issues: Vec<Issue>,
}

/// 解析 summary-settings.json 中的模板定义；只读取模板字段，不保留 connection 内容。
fn load_summary_settings(source: &Path) -> SummarySettingsPlan {
    let path = source.join("summary-settings.json");
    let mut plan = SummarySettingsPlan::default();
    if !path.is_file() || path_is_link_like(&path) {
        return plan;
    }
    plan.present = true;
    let parsed = (|| -> PResult<(Vec<PlannedSkill>, String, bool)> {
        let (_bytes, value) = read_json_file(&path)?;
        let m = as_object(&value, "summary-settings")?;
        let connection = m
            .get("connection")
            .ok_or_else(|| ParseErr::new("corrupt_json", "缺少 connection".to_string()))?;
        if !connection.is_object() {
            return Err(ParseErr::new("corrupt_json", "connection 不是对象".to_string()));
        }
        let active = req_uuid(m, "active")?;
        let custom_values = req_arr(m, "custom")?;
        let builtin = shengji_domain::builtin_skills();
        let mut skills = Vec::new();
        for cv in custom_values {
            let cm = as_object(cv, "custom skill")?;
            let id = req_uuid(cm, "id")?;
            let name = req_str(cm, "name")?;
            let body = req_str(cm, "instructions")?;
            let builtin_identical = builtin
                .iter()
                .any(|(_, bn, bb, _)| *bn == name.as_str() && *bb == body.as_str());
            skills.push(PlannedSkill {
                id,
                name,
                body,
                builtin_identical,
            });
        }
        Ok((skills, active, true))
    })();
    match parsed {
        Ok((skills, active, has_connection)) => {
            plan.valid = true;
            plan.custom_count = skills.len();
            plan.skills = skills;
            plan.active = Some(active);
            plan.has_connection = has_connection;
        }
        Err(e) => {
            plan.issues.push(Issue::warning(
                e.code,
                Some("summary-settings.json".to_string()),
                format!("summary-settings.json 无法解析，模板/Skill 未导入：{}", e.message),
            ));
        }
    }
    plan
}


// ---------------------------------------------------------------------------
// Library-level import: Glossary / Inbox / Voiceprints
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
struct LibraryFileFact {
    rel: String,
    size: u64,
    sha256: String,
}

#[derive(Clone, Debug)]
struct SourceGlossaryEntry {
    id: String,
    standard: String,
    variants: Vec<String>,
    note: String,
    policy: String,
    category: Option<String>,
    aliases: Vec<String>,
    confirmed_aliases: Vec<String>,
    confirmed_standard: Option<bool>,
}

#[derive(Clone, Debug)]
struct SourceProposal {
    id: String,
    created_at: String,
    created_unix: f64,
    entries: Vec<SourceGlossaryEntry>,
    unknown: Map<String, Value>,
}

#[derive(Clone, Debug)]
struct SourceSampleSource {
    meeting_id: String,
    model: String,
    speaker_id: String,
    confirmed_name: String,
}

#[derive(Clone, Debug)]
struct SourceVoiceSample {
    meeting_id: String,
    track: String,
    start_frame: i64,
    end_frame: i64,
    vector: Vec<f32>,
    source: Option<SourceSampleSource>,
}

#[derive(Clone, Debug)]
struct SourceVoiceProfile {
    id: String,
    name: String,
    samples: Vec<SourceVoiceSample>,
    is_owner: bool,
}

#[derive(Clone, Debug)]
struct SourceVoiceprints {
    version: i64,
    profiles: Vec<SourceVoiceProfile>,
}

#[derive(Clone, Debug, Default)]
struct LibrarySource {
    files: Vec<LibraryFileFact>,
    glossary_present: bool,
    entries: Vec<SourceGlossaryEntry>,
    entry_errors: Vec<String>,
    categories_source: Vec<String>,
    category_errors: Vec<String>,
    proposals: Vec<SourceProposal>,
    proposal_errors: Vec<String>,
    voiceprints_present: bool,
    voiceprints: Option<SourceVoiceprints>,
    voiceprint_error: Option<String>,
    summary_settings_present: bool,
    issues: Vec<Issue>,
}

#[derive(Clone, Debug, Default)]
struct LibraryDbState {
    categories: Vec<(String, String, i64)>,
    terms: Vec<TermRow>,
    batches: Vec<(String, String, String)>,
    profiles: Vec<(String, String, String, i64)>,
    sample_keys: BTreeSet<(String, String, String, i64, i64)>,
}

#[derive(Clone, Debug)]
struct TermRow {
    id: String,
    category_id: Option<String>,
    standard: String,
    policy: String,
    variants: Vec<String>,
    aliases: Vec<String>,
    confirmed: Vec<String>,
    note: String,
}

#[derive(Clone, Debug, Default)]
struct LibraryPlan {
    glossary: GlossaryPlan,
    voiceprints: VoiceprintPlan,
}

#[derive(Clone, Debug, Default)]
struct GlossaryPlan {
    included: bool,
    include_inbox: bool,
    importable_entries: usize,
    skipped_entries: usize,
    skipped_categories: usize,
    importable_batches: usize,
    skipped_batches: usize,
    categories_create: Vec<NewCategory>,
    terms_create: Vec<NewTerm>,
    terms_update: Vec<UpdatedTerm>,
    batches_create: Vec<NewBatch>,
    conflicts: Vec<String>,
    confirmed_standards: Vec<Value>,
}

#[derive(Clone, Debug)]
struct NewCategory {
    id: String,
    name: String,
}

#[derive(Clone, Debug)]
struct NewTerm {
    id: String,
    category_id: String,
    standard: String,
    policy: String,
    variants: Vec<String>,
    aliases: Vec<String>,
    confirmed: Vec<String>,
    note: String,
}

#[derive(Clone, Debug)]
struct UpdatedTerm {
    id: String,
    category_id: String,
    variants: Vec<String>,
    aliases: Vec<String>,
    confirmed: Vec<String>,
    note: String,
}

#[derive(Clone, Debug)]
struct NewBatch {
    id: String,
    created_at: String,
    payload: Value,
}

#[derive(Clone, Debug, Default)]
struct VoiceprintPlan {
    included: bool,
    consent: bool,
    present: bool,
    compatible: Option<bool>,
    source_profiles: usize,
    source_samples: usize,
    model_version: Option<String>,
    expected_dimension: Option<usize>,
    source_dimensions: Vec<usize>,
    profiles_create: Vec<NewProfile>,
    samples_create: Vec<NewSample>,
    consents_create: Vec<NewConsent>,
    skipped_profiles: usize,
    skipped_samples: usize,
    verified_profiles: usize,
    owner_profiles: Vec<Value>,
    dropped_samples: Vec<Value>,
    conflicts: Vec<String>,
}

#[derive(Clone, Debug)]
struct NewProfile {
    id: String,
    name: String,
    model_version: String,
    verified: bool,
    consent_at: String,
}

#[derive(Clone, Debug)]
struct NewSample {
    id: String,
    profile_id: String,
    origin_id: String,
    track: String,
    start_frame: i64,
    end_frame: i64,
    vector: Vec<f32>,
}

#[derive(Clone, Debug)]
struct NewConsent {
    id: String,
    target: String,
}

fn req_string_array(values: &[Value], what: &str) -> PResult<Vec<String>> {
    let mut out = Vec::new();
    for v in values {
        match v {
            Value::String(s) => out.push(s.clone()),
            _ => return Err(ParseErr::new("corrupt_json", format!("{what} 含非字符串"))),
        }
    }
    Ok(out)
}

fn parse_source_glossary_entry(v: &Value) -> PResult<SourceGlossaryEntry> {
    let m = as_object(v, "glossary entry")?;
    let id = req_uuid(m, "id")?;
    let standard = req_str(m, "standard")?;
    let variants = req_string_array(req_arr(m, "variants")?, "variants")?;
    let note = req_str(m, "note")?;
    let policy = req_str(m, "policy")?;
    if !["review", "automatic", "conservative"].contains(&policy.as_str()) {
        return Err(ParseErr::new(
            "unknown_version",
            format!("未知的术语校对策略 {policy}"),
        ));
    }
    let category = match opt_str(m, "category")? {
        Some(s) => {
            let trimmed = s.trim().to_string();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed)
            }
        }
        None => None,
    };
    let aliases = match m.get("aliases") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(a)) => req_string_array(a, "aliases")?,
        Some(_) => {
            return Err(ParseErr::new(
                "corrupt_json",
                "aliases 不是数组".to_string(),
            ))
        }
    };
    let confirmed_aliases = match m.get("confirmedAliases") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(a)) => req_string_array(a, "confirmedAliases")?,
        Some(_) => {
            return Err(ParseErr::new(
                "corrupt_json",
                "confirmedAliases 不是数组".to_string(),
            ))
        }
    };
    let confirmed_standard = opt_bool(m, "confirmedStandard")?;
    Ok(SourceGlossaryEntry {
        id,
        standard,
        variants,
        note,
        policy,
        category,
        aliases,
        confirmed_aliases,
        confirmed_standard,
    })
}

fn parse_source_proposal(v: &Value) -> PResult<SourceProposal> {
    let m = as_object(v, "glossary proposal")?;
    let id = req_uuid(m, "id")?;
    let created_unix = date_field(m, "createdAt")?;
    let entry_values = req_arr(m, "entries")?;
    let mut entries = Vec::new();
    for ev in entry_values {
        entries.push(parse_source_glossary_entry(ev)?);
    }
    Ok(SourceProposal {
        id,
        created_at: unix_to_iso(created_unix),
        created_unix,
        entries,
        unknown: unknown_keys(m, &["id", "entries", "createdAt"]),
    })
}

fn parse_sample_source(m: &Map<String, Value>) -> PResult<SourceSampleSource> {
    Ok(SourceSampleSource {
        meeting_id: req_uuid(m, "meetingID")?,
        model: req_str(m, "model")?,
        speaker_id: req_str(m, "speakerID")?,
        confirmed_name: req_str(m, "confirmedName")?,
    })
}

fn parse_source_voiceprints(v: &Value) -> PResult<SourceVoiceprints> {
    let m = as_object(v, "voiceprints")?;
    let version = req_i64(m, "version")?;
    let profile_values = req_arr(m, "profiles")?;
    let mut profiles = Vec::new();
    for pv in profile_values {
        let pm = as_object(pv, "voiceprint profile")?;
        let id = req_uuid(pm, "id")?;
        let name = req_str(pm, "name")?;
        let is_owner = opt_bool(pm, "isOwner")?.unwrap_or(false);
        let sample_values = req_arr(pm, "samples")?;
        let mut samples = Vec::new();
        for sv in sample_values {
            let sm = as_object(sv, "voiceprint sample")?;
            let meeting_id = req_uuid(sm, "meetingID")?;
            let track = req_str(sm, "track")?;
            if !KNOWN_TRACKS.contains(&track.as_str()) {
                return Err(ParseErr::new(
                    "unknown_version",
                    format!("未知的声纹样本音轨 {track}"),
                ));
            }
            let start_frame = req_i64(sm, "startFrame")?;
            let end_frame = req_i64(sm, "endFrame")?;
            let vector_values = req_arr(sm, "vector")?;
            let mut vector = Vec::with_capacity(vector_values.len());
            for x in vector_values {
                let f = x
                    .as_f64()
                    .filter(|f| f.is_finite())
                    .ok_or_else(|| ParseErr::new("corrupt_json", "vector 含非有限数值".to_string()))?;
                vector.push(f as f32);
            }
            let source = match opt_obj(sm, "source")? {
                Some(src) => Some(parse_sample_source(src)?),
                None => None,
            };
            samples.push(SourceVoiceSample {
                meeting_id,
                track,
                start_frame,
                end_frame,
                vector,
                source,
            });
        }
        profiles.push(SourceVoiceProfile {
            id,
            name,
            samples,
            is_owner,
        });
    }
    Ok(SourceVoiceprints { version, profiles })
}

fn collect_library_files(source: &Path, issues: &mut Vec<Issue>) -> Vec<LibraryFileFact> {
    let mut out = Vec::new();
    for name in ["Glossary", "Voiceprints"] {
        let dir = source.join(name);
        match fs::symlink_metadata(&dir) {
            Ok(m) => {
                if m.file_type().is_symlink() || meta_is_reparse(&m) {
                    push_issue(
                        issues,
                        Issue::error(
                            "reparse_point",
                            Some(name.to_string()),
                            format!("{name} 是符号链接或重解析点，拒绝导入。"),
                        ),
                    );
                } else if m.is_dir() {
                    walk_library_dir(source, &dir, name, &mut out, issues);
                } else {
                    push_issue(
                        issues,
                        Issue::warning(
                            "corrupt_library_file",
                            Some(name.to_string()),
                            format!("{name} 不是目录，已忽略。"),
                        ),
                    );
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => push_issue(
                issues,
                Issue::warning(
                    "unreadable",
                    Some(name.to_string()),
                    format!("无法读取 {name}：{e}"),
                ),
            ),
        }
    }
    let settings = source.join("summary-settings.json");
    if settings.is_file() {
        if path_is_link_like(&settings) {
            push_issue(
                issues,
                Issue::error(
                    "reparse_point",
                    Some("summary-settings.json".to_string()),
                    "summary-settings.json 是符号链接或重解析点，已忽略。",
                ),
            );
        } else {
            match hash_file_stream(&settings) {
                Ok((size, sha256)) => out.push(LibraryFileFact {
                    rel: "summary-settings.json".to_string(),
                    size,
                    sha256,
                }),
                Err(e) => push_issue(
                    issues,
                    Issue::warning(
                        "unreadable",
                        Some("summary-settings.json".to_string()),
                        e.message,
                    ),
                ),
            }
        }
    }
    out.sort_by(|a, b| a.rel.cmp(&b.rel));
    out
}

fn walk_library_dir(
    root: &Path,
    dir: &Path,
    rel: &str,
    out: &mut Vec<LibraryFileFact>,
    issues: &mut Vec<Issue>,
) {
    let rd = match fs::read_dir(dir) {
        Ok(rd) => rd,
        Err(e) => {
            push_issue(
                issues,
                Issue::warning(
                    "unreadable",
                    Some(rel.to_string()),
                    format!("无法读取 {rel}：{e}"),
                ),
            );
            return;
        }
    };
    let mut entries: Vec<_> = rd.filter_map(|e| e.ok()).collect();
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let name = entry.file_name().to_string_lossy().to_string();
        if is_derived_file(&name) {
            continue;
        }
        let path = entry.path();
        let child_rel = format!("{rel}/{name}");
        let meta = match fs::symlink_metadata(&path) {
            Ok(m) => m,
            Err(_) => continue,
        };
        if meta.file_type().is_symlink() || meta_is_reparse(&meta) {
            push_issue(
                issues,
                Issue::error(
                    "reparse_point",
                    Some(child_rel),
                    "库级目录内含符号链接或重解析点，拒绝导入。",
                ),
            );
        } else if meta.is_dir() {
            walk_library_dir(root, &path, &child_rel, out, issues);
        } else if meta.is_file() {
            match hash_file_stream(&path) {
                Ok((size, sha256)) => out.push(LibraryFileFact {
                    rel: child_rel,
                    size,
                    sha256,
                }),
                Err(e) => push_issue(
                    issues,
                    Issue::warning("unreadable", Some(child_rel), e.message),
                ),
            }
        }
    }
    let _ = root;
}

fn library_files_hash(files: &[LibraryFileFact]) -> String {
    let mut hasher = Sha256::new();
    for f in files {
        hasher.update(f.rel.as_bytes());
        hasher.update([0u8]);
        hasher.update(f.size.to_string().as_bytes());
        hasher.update([0u8]);
        hasher.update(f.sha256.as_bytes());
        hasher.update(b"\n");
    }
    hex::encode(hasher.finalize())
}

fn parse_library_source(source: &Path) -> LibrarySource {
    let mut src = LibrarySource::default();
    let mut issues = Vec::new();
    let files = collect_library_files(source, &mut issues);
    src.files = files;
    src.glossary_present = src.files.iter().any(|f| f.rel.starts_with("Glossary/"));
    src.voiceprints_present = src
        .files
        .iter()
        .any(|f| f.rel == "Voiceprints/profiles.json");
    src.summary_settings_present = src
        .files
        .iter()
        .any(|f| f.rel == "summary-settings.json");

    let entries_rel = src
        .files
        .iter()
        .find(|f| f.rel == "Glossary/entries.json")
        .map(|f| f.rel.clone());
    if let Some(rel) = entries_rel {
        match read_json_file(&source.join(&rel)) {
            Ok((_, Value::Array(items))) => {
                for (i, item) in items.iter().enumerate() {
                    match parse_source_glossary_entry(item) {
                        Ok(e) => src.entries.push(e),
                        Err(e) => {
                            let msg = format!("entries[{i}]：{}", e.message);
                            src.entry_errors.push(msg.clone());
                            push_issue(
                                &mut issues,
                                Issue::warning(e.code, Some(format!("{rel}#{i}")), msg),
                            );
                        }
                    }
                }
            }
            Ok((_, _)) => {
                let msg = "Glossary/entries.json 不是 JSON 数组，未导入术语。".to_string();
                src.entry_errors.push(msg.clone());
                push_issue(
                    &mut issues,
                    Issue::warning("corrupt_library_file", Some(rel), msg),
                );
            }
            Err(e) => {
                let msg = format!("Glossary/entries.json 无法解析：{}", e.message);
                src.entry_errors.push(msg.clone());
                push_issue(
                    &mut issues,
                    Issue::warning(e.code, Some("Glossary/entries.json".to_string()), msg),
                );
            }
        }
    }

    let categories_rel = src
        .files
        .iter()
        .find(|f| f.rel == "Glossary/categories.json")
        .map(|f| f.rel.clone());
    if let Some(rel) = categories_rel {
        match read_json_file(&source.join(&rel)) {
            Ok((_, Value::Array(items))) => {
                let mut seen = BTreeSet::new();
                for (i, item) in items.iter().enumerate() {
                    match item {
                        Value::String(raw) => match crate::glossary::validate_category_name(raw) {
                            Ok(name) => {
                                if seen.insert(crate::glossary::normalized(&name)) {
                                    src.categories_source.push(name);
                                } else {
                                    let msg = format!("categories[{i}] 分类「{raw}」重复，已跳过。");
                                    src.category_errors.push(msg.clone());
                                    push_issue(
                                        &mut issues,
                                        Issue::warning(
                                            "duplicate_category",
                                            Some(format!("{rel}#{i}")),
                                            msg,
                                        ),
                                    );
                                }
                            }
                            Err(e) => {
                                let msg = format!("categories[{i}] 分类名无效：{}", e.message);
                                src.category_errors.push(msg.clone());
                                push_issue(
                                    &mut issues,
                                    Issue::warning(
                                        "corrupt_library_file",
                                        Some(format!("{rel}#{i}")),
                                        msg,
                                    ),
                                );
                            }
                        },
                        _ => {
                            let msg = format!("categories[{i}] 不是字符串。");
                            src.category_errors.push(msg.clone());
                            push_issue(
                                &mut issues,
                                Issue::warning(
                                    "corrupt_library_file",
                                    Some(format!("{rel}#{i}")),
                                    msg,
                                ),
                            );
                        }
                    }
                }
            }
            Ok((_, _)) => {
                let msg = "Glossary/categories.json 不是 JSON 数组，已忽略自定义分类。".to_string();
                src.category_errors.push(msg.clone());
                push_issue(
                    &mut issues,
                    Issue::warning("corrupt_library_file", Some(rel), msg),
                );
            }
            Err(e) => {
                let msg = format!("Glossary/categories.json 无法解析：{}", e.message);
                src.category_errors.push(msg.clone());
                push_issue(
                    &mut issues,
                    Issue::warning(e.code, Some("Glossary/categories.json".to_string()), msg),
                );
            }
        }
    }

    let mut inbox_rels: Vec<String> = src
        .files
        .iter()
        .filter(|f| {
            f.rel.starts_with("Glossary/Inbox/")
                && !f.rel["Glossary/Inbox/".len()..].contains('/')
                && f.rel.ends_with(".json")
        })
        .map(|f| f.rel.clone())
        .collect();
    inbox_rels.sort();
    for rel in inbox_rels {
        let file_name = rel.rsplit('/').next().unwrap_or("");
        let stem = file_name.trim_end_matches(".json");
        match read_json_file(&source.join(&rel)) {
            Ok((_, value)) => match parse_source_proposal(&value) {
                Ok(proposal) => {
                    if norm_uuid(stem) != Some(proposal.id.clone()) {
                        let msg = format!("{rel} 文件名与 Proposal.id 不一致，已跳过。");
                        src.proposal_errors.push(msg.clone());
                        push_issue(
                            &mut issues,
                            Issue::warning("uuid_mismatch", Some(rel), msg),
                        );
                    } else if proposal.entries.is_empty() {
                        let msg = format!("{rel} 没有术语条目，已跳过。");
                        src.proposal_errors.push(msg.clone());
                        push_issue(
                            &mut issues,
                            Issue::warning("corrupt_library_file", Some(rel), msg),
                        );
                    } else {
                        src.proposals.push(proposal);
                    }
                }
                Err(e) => {
                    let msg = format!("{rel} 无法解析，已跳过：{}", e.message);
                    src.proposal_errors.push(msg.clone());
                    push_issue(&mut issues, Issue::warning(e.code, Some(rel), msg));
                }
            },
            Err(e) => {
                let msg = format!("{rel} 无法读取，已跳过：{}", e.message);
                src.proposal_errors.push(msg.clone());
                push_issue(&mut issues, Issue::warning(e.code, Some(rel), msg));
            }
        }
    }
    src.proposals.sort_by(|a, b| {
        a.created_unix
            .partial_cmp(&b.created_unix)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.id.cmp(&b.id))
    });

    if src.voiceprints_present {
        let rel = "Voiceprints/profiles.json";
        match read_json_file(&source.join(rel)) {
            Ok((_, value)) => match parse_source_voiceprints(&value) {
                Ok(vp) => src.voiceprints = Some(vp),
                Err(e) => {
                    let msg = format!("Voiceprints/profiles.json 无法解析，声纹库整库不导入：{}", e.message);
                    src.voiceprint_error = Some(msg.clone());
                    push_issue(&mut issues, Issue::warning(e.code, Some(rel.to_string()), msg));
                }
            },
            Err(e) => {
                let msg = format!("Voiceprints/profiles.json 无法读取，声纹库整库不导入：{}", e.message);
                src.voiceprint_error = Some(msg.clone());
                push_issue(&mut issues, Issue::warning(e.code, Some(rel.to_string()), msg));
            }
        }
    }
    src.issues = issues;
    src
}

fn load_library_db_state(store: &Store) -> Result<LibraryDbState, Fault> {
    store.read(|conn| {
        let mut state = LibraryDbState::default();
        {
            let mut stmt = conn
                .prepare("SELECT id,name,builtin FROM categories ORDER BY builtin DESC, rowid")
                .map_err(db_fault)?;
            let rows = stmt
                .query_map([], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, i64>(2)?,
                    ))
                })
                .map_err(db_fault)?;
            for row in rows {
                state.categories.push(row.map_err(db_fault)?);
            }
        }
        {
            let mut stmt = conn
                .prepare("SELECT id,category_id,standard,policy,variants_json,aliases_json,confirmed_json,note FROM terms ORDER BY rowid")
                .map_err(db_fault)?;
            let rows = stmt
                .query_map([], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, Option<String>>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                        r.get::<_, String>(4)?,
                        r.get::<_, String>(5)?,
                        r.get::<_, String>(6)?,
                        r.get::<_, Option<String>>(7)?,
                    ))
                })
                .map_err(db_fault)?;
            for row in rows {
                let (id, category_id, standard, policy, variants, aliases, confirmed, note) =
                    row.map_err(db_fault)?;
                state.terms.push(TermRow {
                    id,
                    category_id,
                    standard,
                    policy,
                    variants: serde_json::from_str(&variants).unwrap_or_default(),
                    aliases: serde_json::from_str(&aliases).unwrap_or_default(),
                    confirmed: serde_json::from_str(&confirmed).unwrap_or_default(),
                    note: note.unwrap_or_default(),
                });
            }
        }
        {
            let mut stmt = conn
                .prepare("SELECT id,state,payload_json FROM term_batches ORDER BY created_at,id")
                .map_err(db_fault)?;
            let rows = stmt
                .query_map([], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                    ))
                })
                .map_err(db_fault)?;
            for row in rows {
                state.batches.push(row.map_err(db_fault)?);
            }
        }
        {
            let mut stmt = conn
                .prepare("SELECT id,name,model_version,verified FROM profiles ORDER BY rowid")
                .map_err(db_fault)?;
            let rows = stmt
                .query_map([], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, i64>(3)?,
                    ))
                })
                .map_err(db_fault)?;
            for row in rows {
                state.profiles.push(row.map_err(db_fault)?);
            }
        }
        {
            let mut stmt = conn
                .prepare("SELECT profile_id,origin_id,coalesce(track,''),coalesce(start_frame,0),coalesce(end_frame,0) FROM samples")
                .map_err(db_fault)?;
            let rows = stmt
                .query_map([], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, i64>(3)?,
                        r.get::<_, i64>(4)?,
                    ))
                })
                .map_err(db_fault)?;
            for row in rows {
                state.sample_keys.insert(row.map_err(db_fault)?);
            }
        }
        Ok(state)
    })
}

fn summary_settings_report(plan: &SummarySettingsPlan) -> Value {
    if !plan.present {
        return json!({"present": false});
    }
    if !plan.valid {
        return json!({"present": true, "imported": false});
    }
    json!({
        "present": true,
        "customSkills": plan.custom_count,
        "active": plan.active,
        "hasConnection": plan.has_connection,
        "imported": false,
        "createdSkills": [],
        "plannedSkills": plan
            .skills
            .iter()
            .map(|s| json!({
                "id": s.id,
                "name": s.name,
                "action": if s.builtin_identical { "skip_builtin" } else { "import" },
            }))
            .collect::<Vec<_>>(),
        "reason": "自定义模板/Skill 默认导入为未激活项；active 只作映射报告，不自动改写当前模板。连接配置与 Mac 密钥绝不导入。",
    })
}

fn compute_library_plan(
    source: &LibrarySource,
    options: &ImportOptions,
    db: &LibraryDbState,
    selected: &[MeetingPlan],
    now: &str,
) -> LibraryPlan {
    LibraryPlan {
        glossary: compute_glossary_plan(source, options, db),
        voiceprints: compute_voiceprints_plan(source, options, db, selected, now),
    }
}

fn compute_glossary_plan(
    source: &LibrarySource,
    options: &ImportOptions,
    db: &LibraryDbState,
) -> GlossaryPlan {
    let mut plan = GlossaryPlan {
        included: options.include_glossary,
        include_inbox: options.include_inbox,
        ..Default::default()
    };
    for e in &source.entry_errors {
        plan.conflicts.push(format!("entries.json：{e}"));
    }
    for e in &source.category_errors {
        plan.conflicts.push(format!("categories.json：{e}"));
    }
    for e in &source.proposal_errors {
        plan.conflicts.push(format!("Inbox：{e}"));
    }
    for e in &source.entries {
        if let Some(v) = e.confirmed_standard {
            plan.confirmed_standards.push(json!({
                "id": e.id,
                "standard": e.standard,
                "confirmedStandard": v,
            }));
        }
    }
    let mut cat_by_norm: BTreeMap<String, (String, String)> = BTreeMap::new();
    let mut cat_by_id: BTreeMap<String, String> = BTreeMap::new();
    let mut total_categories = 0usize;
    for (id, name, _builtin) in &db.categories {
        cat_by_norm.insert(
            crate::glossary::normalized(name),
            (id.clone(), name.clone()),
        );
        cat_by_id.insert(id.clone(), name.clone());
        total_categories += 1;
    }
    if options.include_glossary {
        for name in &source.categories_source {
            let norm = crate::glossary::normalized(name);
            if cat_by_norm.contains_key(&norm) {
                plan.skipped_categories += 1;
                continue;
            }
            if total_categories >= 6 {
                plan.skipped_categories += 1;
                plan.conflicts.push(format!(
                    "分类总数已达上限 6，未导入自定义分类「{name}」。"
                ));
                continue;
            }
            let id = uuid::Uuid::new_v4().to_string();
            cat_by_norm.insert(norm, (id.clone(), name.clone()));
            cat_by_id.insert(id.clone(), name.clone());
            plan.categories_create.push(NewCategory {
                id,
                name: name.clone(),
            });
            total_categories += 1;
        }
    }

    let mut terms_by_norm: BTreeMap<String, TermRow> = db
        .terms
        .iter()
        .map(|t| (crate::glossary::normalized(&t.standard), t.clone()))
        .collect();
    let mut used_ids: BTreeSet<String> = db.terms.iter().map(|t| t.id.clone()).collect();
    let mut importable = 0usize;
    if options.include_glossary {
        for entry in &source.entries {
            let category_name = entry
                .category
                .clone()
                .unwrap_or_else(|| "行业专业术语".to_string());
            if let Err(e) = crate::glossary::validate_category_name(&category_name) {
                plan.conflicts.push(format!(
                    "术语「{}」的分类「{}」无效：{}，跳过。",
                    entry.standard, category_name, e.message
                ));
                plan.skipped_entries += 1;
                continue;
            }
            let cat_norm = crate::glossary::normalized(&category_name);
            let Some((category_id, _)) = cat_by_norm.get(&cat_norm) else {
                plan.conflicts.push(format!(
                    "术语「{}」引用了不存在的分类「{}」，跳过。",
                    entry.standard, category_name
                ));
                plan.skipped_entries += 1;
                continue;
            };
            let term = shengji_domain::Term {
                id: Some(entry.id.clone()),
                category: category_name.clone(),
                standard: entry.standard.clone(),
                variants: entry.variants.clone(),
                aliases: entry.aliases.clone(),
                confirmed_aliases: entry.confirmed_aliases.clone(),
                policy: entry.policy.clone(),
                note: entry.note.clone(),
            };
            let cleaned = match crate::glossary::clean_term(term) {
                Ok(t) => t,
                Err(e) => {
                    plan.conflicts.push(format!(
                        "术语「{}」无效：{}，跳过。",
                        entry.standard, e.message
                    ));
                    plan.skipped_entries += 1;
                    continue;
                }
            };
            let key = crate::glossary::normalized(&cleaned.standard);
            if let Some(existing) = terms_by_norm.get(&key).cloned() {
                let mut merged_variants = existing.variants.clone();
                for v in &cleaned.variants {
                    if !merged_variants
                        .iter()
                        .any(|x| crate::glossary::normalized(x) == crate::glossary::normalized(v))
                    {
                        merged_variants.push(v.clone());
                    }
                }
                let mut merged_confirmed = existing.confirmed.clone();
                for v in &cleaned.confirmed_aliases {
                    if !merged_confirmed
                        .iter()
                        .any(|x| crate::glossary::normalized(x) == crate::glossary::normalized(v))
                    {
                        merged_confirmed.push(v.clone());
                    }
                }
                merged_confirmed.retain(|v| crate::glossary::normalized(v) != key);
                let mut merged_aliases = existing.aliases.clone();
                for v in &cleaned.aliases {
                    let vn = crate::glossary::normalized(v);
                    if vn == key
                        || merged_confirmed
                            .iter()
                            .any(|x| crate::glossary::normalized(x) == vn)
                    {
                        continue;
                    }
                    if !merged_aliases
                        .iter()
                        .any(|x| crate::glossary::normalized(x) == vn)
                    {
                        merged_aliases.push(v.clone());
                    }
                }
                merged_aliases.retain(|v| {
                    let vn = crate::glossary::normalized(v);
                    vn != key
                        && !merged_confirmed
                            .iter()
                            .any(|x| crate::glossary::normalized(x) == vn)
                });
                let merged_note = if existing.note.trim().is_empty() {
                    cleaned.note.clone()
                } else {
                    existing.note.clone()
                };
                if existing.policy != cleaned.policy {
                    plan.conflicts.push(format!(
                        "术语「{}」校对策略冲突：已有 {}，源 {}，保留已有策略。",
                        existing.standard, existing.policy, cleaned.policy
                    ));
                }
                if let Some(existing_cat_id) = &existing.category_id {
                    if existing_cat_id != category_id {
                        let existing_cat_name = cat_by_id
                            .get(existing_cat_id)
                            .cloned()
                            .unwrap_or_default();
                        if crate::glossary::normalized(&existing_cat_name) != cat_norm {
                            plan.conflicts.push(format!(
                                "术语「{}」分类冲突：已有「{}」，源「{}」，保留已有分类。",
                                existing.standard, existing_cat_name, category_name
                            ));
                        }
                    }
                }
                let final_cat_id = existing
                    .category_id
                    .clone()
                    .unwrap_or_else(|| category_id.clone());
                let changed = existing.category_id.is_none()
                    || merged_variants != existing.variants
                    || merged_aliases != existing.aliases
                    || merged_confirmed != existing.confirmed
                    || merged_note != existing.note;
                if !changed {
                    plan.skipped_entries += 1;
                    continue;
                }
                let check = shengji_domain::Term {
                    id: Some(existing.id.clone()),
                    category: String::new(),
                    standard: existing.standard.clone(),
                    variants: merged_variants,
                    aliases: merged_aliases,
                    confirmed_aliases: merged_confirmed,
                    policy: existing.policy.clone(),
                    note: merged_note,
                };
                match crate::glossary::clean_term(check) {
                    Ok(clean) => {
                        let variants = clean.variants.clone();
                        let aliases = clean.aliases.clone();
                        let confirmed = clean.confirmed_aliases.clone();
                        let note = clean.note.clone();
                        plan.terms_update.push(UpdatedTerm {
                            id: existing.id.clone(),
                            category_id: final_cat_id.clone(),
                            variants: variants.clone(),
                            aliases: aliases.clone(),
                            confirmed: confirmed.clone(),
                            note: note.clone(),
                        });
                        terms_by_norm.insert(
                            key,
                            TermRow {
                                id: existing.id.clone(),
                                category_id: Some(final_cat_id),
                                standard: existing.standard.clone(),
                                policy: existing.policy.clone(),
                                variants,
                                aliases,
                                confirmed,
                                note,
                            },
                        );
                        importable += 1;
                    }
                    Err(e) => {
                        plan.conflicts.push(format!(
                            "术语「{}」合并后超出限制：{}，跳过更新。",
                            existing.standard, e.message
                        ));
                        plan.skipped_entries += 1;
                    }
                }
            } else {
                let mut new_id = entry.id.clone();
                if used_ids.contains(&new_id) {
                    new_id = uuid::Uuid::new_v4().to_string();
                    plan.conflicts.push(format!(
                        "术语「{}」的 id {} 已被其他术语占用，改用新 id {}。",
                        cleaned.standard, entry.id, new_id
                    ));
                }
                used_ids.insert(new_id.clone());
                let variants = cleaned.variants.clone();
                let aliases = cleaned.aliases.clone();
                let confirmed = cleaned.confirmed_aliases.clone();
                let note = cleaned.note.clone();
                plan.terms_create.push(NewTerm {
                    id: new_id.clone(),
                    category_id: category_id.clone(),
                    standard: cleaned.standard.clone(),
                    policy: cleaned.policy.clone(),
                    variants: variants.clone(),
                    aliases: aliases.clone(),
                    confirmed: confirmed.clone(),
                    note: note.clone(),
                });
                terms_by_norm.insert(
                    key,
                    TermRow {
                        id: new_id,
                        category_id: Some(category_id.clone()),
                        standard: cleaned.standard,
                        policy: cleaned.policy,
                        variants,
                        aliases,
                        confirmed,
                        note,
                    },
                );
                importable += 1;
            }
        }
    }
    plan.importable_entries = importable;
    if !options.include_glossary {
        plan.skipped_entries = 0;
    }

    // Inbox 待审批次：仅 includeInbox 时建 pending 批次，不自动应用。
    let mut existing_batches: BTreeMap<String, String> = db
        .batches
        .iter()
        .map(|(id, _state, payload)| (id.clone(), payload.clone()))
        .collect();
    if options.include_inbox {
        for proposal in &source.proposals {
            let mut terms: Vec<shengji_domain::Term> = Vec::new();
            let mut entry_conflicts: Vec<String> = Vec::new();
            for entry in &proposal.entries {
                let term = shengji_domain::Term {
                    id: Some(entry.id.clone()),
                    category: entry.category.clone().unwrap_or_default(),
                    standard: entry.standard.clone(),
                    variants: entry.variants.clone(),
                    aliases: entry.aliases.clone(),
                    confirmed_aliases: entry.confirmed_aliases.clone(),
                    policy: entry.policy.clone(),
                    note: entry.note.clone(),
                };
                match crate::glossary::clean_term(term) {
                    Ok(t) => terms.push(t),
                    Err(e) => {
                        let msg = format!(
                            "Inbox 批次 {} 条目「{}」无效：{}，未写入待审批次。",
                            proposal.id, entry.standard, e.message
                        );
                        entry_conflicts.push(msg.clone());
                        plan.conflicts.push(msg);
                    }
                }
            }
            if terms.is_empty() {
                plan.skipped_batches += 1;
                continue;
            }
            let entries_value = serde_json::to_value(&terms).unwrap_or(Value::Null);
            if let Some(existing_payload) = existing_batches.get(&proposal.id) {
                let same = serde_json::from_str::<Value>(existing_payload)
                    .ok()
                    .and_then(|v| v.get("entries").cloned())
                    .map(|v| v == entries_value)
                    .unwrap_or(false);
                if !same {
                    plan.conflicts.push(format!(
                        "Inbox 批次 {} 已存在且内容不同，保留已有批次。",
                        proposal.id
                    ));
                }
                plan.skipped_batches += 1;
                continue;
            }
            let payload = json!({
                "entries": entries_value,
                "conflicts": entry_conflicts,
                "source": "mac-inbox",
                "proposalId": proposal.id,
                "createdAt": proposal.created_at,
                "unknown": proposal.unknown,
            });
            plan.batches_create.push(NewBatch {
                id: proposal.id.clone(),
                created_at: proposal.created_at.clone(),
                payload,
            });
            existing_batches.insert(proposal.id.clone(), "{}".to_string());
            plan.importable_batches += 1;
        }
    } else {
        plan.importable_batches = 0;
    }
    plan
}

fn voice_similarity(a: &SourceVoiceSample, b: &SourceVoiceSample) -> f64 {
    if a.vector.len() != b.vector.len() || a.vector.is_empty() {
        return -1.0;
    }
    crate::voice_embed::cosine(&a.vector, &b.vector) as f64
}

fn voice_score(a: &SourceVoiceSample, b: &SourceVoiceSample) -> f64 {
    voice_similarity(a, b) - if a.track == b.track { 0.0 } else { 0.05 }
}

fn voice_overlaps(a: &SourceVoiceSample, b: &SourceVoiceSample) -> bool {
    a.meeting_id == b.meeting_id
        && a.track == b.track
        && a.start_frame < b.end_frame
        && b.start_frame < a.end_frame
}

/// Mac `VoiceprintRecognition.verifiedSamples` 的跨会验证规则。
fn voiceprint_samples_verified(samples: &[&SourceVoiceSample]) -> bool {
    let mut pairs: Vec<(usize, usize)> = Vec::new();
    for first in 0..samples.len() {
        for second in (first + 1)..samples.len() {
            let a = samples[first];
            let b = samples[second];
            if a.meeting_id == b.meeting_id
                && a.track == b.track
                && !voice_overlaps(a, b)
                && voice_similarity(a, b) >= 0.68
            {
                pairs.push((first, second));
            }
        }
    }
    let mut verified: BTreeSet<usize> = BTreeSet::new();
    for (left_index, left) in pairs.iter().enumerate() {
        let (la, lb) = *left;
        for right in pairs.iter().skip(left_index + 1) {
            let (rc, rd) = *right;
            if samples[la].meeting_id == samples[rc].meeting_id {
                continue;
            }
            let a = samples[la];
            let b = samples[lb];
            let c = samples[rc];
            let d = samples[rd];
            let straight = voice_score(a, c) >= 0.76 && voice_score(b, d) >= 0.76;
            let crossed = voice_score(a, d) >= 0.76 && voice_score(b, c) >= 0.76;
            if straight || crossed {
                verified.insert(la);
                verified.insert(lb);
                verified.insert(rc);
                verified.insert(rd);
            }
        }
    }
    !verified.is_empty()
}

fn validate_voiceprint_sample(
    sample: &SourceVoiceSample,
    selected: &[MeetingPlan],
) -> Result<(), (&'static str, String)> {
    let Some(plan) = selected.iter().find(|m| m.id == sample.meeting_id) else {
        return Err((
            "source_not_imported",
            format!("来源会议 {} 不在本次新导入的会议中", sample.meeting_id),
        ));
    };
    let Some(track) = plan.tracks.iter().find(|t| t.track == sample.track) else {
        return Err((
            "missing_track",
            format!("来源会议 {} 没有导入音轨 {}", sample.meeting_id, sample.track),
        ));
    };
    if sample.start_frame < 0
        || sample.end_frame <= sample.start_frame
        || sample.end_frame as u64 > track.frames
    {
        return Err((
            "frame_out_of_range",
            format!(
                "帧区间 [{}, {}) 超出音轨 {}（{} 帧）",
                sample.start_frame, sample.end_frame, sample.track, track.frames
            ),
        ));
    }
    if sample.vector.is_empty() {
        return Err(("vector_invalid", "声纹向量为空".to_string()));
    }
    let Some(source) = &sample.source else {
        return Err((
            "missing_source",
            "样本缺少来源信息，无法核对已确认说话人与非回声".to_string(),
        ));
    };
    if source.meeting_id != sample.meeting_id {
        return Err((
            "source_meeting_mismatch",
            "样本来源会议与样本 meetingID 不一致".to_string(),
        ));
    }
    let Some(doc) = plan.current_transcript(&source.model) else {
        return Err((
            "source_model_not_imported",
            format!("来源逐字稿模型 {} 未导入", source.model),
        ));
    };
    let Some(speaker) = doc.speakers.iter().find(|s| s.id == source.speaker_id) else {
        return Err((
            "speaker_not_confirmed",
            format!("说话人 {} 不存在于逐字稿", source.speaker_id),
        ));
    };
    if speaker.name != source.confirmed_name {
        return Err((
            "speaker_name_mismatch",
            format!(
                "说话人姓名已变化（当前「{}」，来源「{}」）",
                speaker.name, source.confirmed_name
            ),
        ));
    }
    if !speaker.confirmed {
        return Err((
            "speaker_not_confirmed",
            format!("说话人「{}」未确认", speaker.name),
        ));
    }
    let rate = 48_000.0_f64;
    let s_start = sample.start_frame as f64 / rate;
    let s_end = sample.end_frame as f64 / rate;
    let in_range = |seg: &SegmentPlan| {
        seg.speaker_id.as_deref() == Some(source.speaker_id.as_str())
            && seg.track == sample.track
            && (seg.start_ms as f64 / 1000.0) <= s_start
            && (seg.end_ms as f64 / 1000.0) >= s_end
    };
    let candidates: Vec<&SegmentPlan> =
        doc.segments.iter().filter(|seg| in_range(seg)).collect();
    if candidates.is_empty() {
        return Err((
            "no_matching_segment",
            "没有覆盖该帧区间的同说话人发言".to_string(),
        ));
    }
    if !candidates
        .iter()
        .any(|seg| !seg.possible_echo && !seg.duplicate)
    {
        return Err((
            "echo_segment",
            "覆盖该帧区间的发言被标记为回声".to_string(),
        ));
    }
    Ok(())
}

fn compute_voiceprints_plan(
    source: &LibrarySource,
    options: &ImportOptions,
    db: &LibraryDbState,
    selected: &[MeetingPlan],
    now: &str,
) -> VoiceprintPlan {
    let mut plan = VoiceprintPlan {
        included: options.include_voiceprints,
        consent: options.voice_consent,
        present: source.voiceprints_present,
        model_version: options.voice_model_version.clone(),
        expected_dimension: options.voice_dimension,
        ..Default::default()
    };
    let Some(vp) = source.voiceprints.as_ref() else {
        if source.voiceprints_present {
            plan.compatible = Some(false);
            plan.conflicts.push(
                source
                    .voiceprint_error
                    .clone()
                    .unwrap_or_else(|| "Voiceprints/profiles.json 无法解析，声纹库整库隔离不导入。".to_string()),
            );
        }
        return plan;
    };
    plan.source_profiles = vp.profiles.len();
    plan.source_samples = vp.profiles.iter().map(|p| p.samples.len()).sum();
    let mut dims: BTreeSet<usize> = BTreeSet::new();
    for profile in &vp.profiles {
        for sample in &profile.samples {
            dims.insert(sample.vector.len());
        }
    }
    plan.source_dimensions = dims.iter().cloned().collect();
    let version_ok = vp.version == 1;
    let file_dims_ok = dims.len() <= 1 && !dims.contains(&0);
    if !version_ok {
        plan.conflicts.push(format!(
            "声纹库 version={} 与当前兼容版本 1 不一致，整库隔离不导入。",
            vp.version
        ));
    }
    if !file_dims_ok {
        plan.conflicts.push(
            "声纹向量维度为空或彼此不一致，整库隔离不导入。".to_string(),
        );
    }
    if !version_ok || !file_dims_ok {
        plan.compatible = Some(false);
    } else {
        let expected = options.voice_dimension.filter(|d| *d > 0);
        let model_version = options
            .voice_model_version
            .as_deref()
            .filter(|s| !s.is_empty());
        match (expected, model_version) {
            (Some(dim), Some(_)) => {
                if dims.iter().any(|d| *d != dim) {
                    plan.compatible = Some(false);
                    plan.conflicts.push(format!(
                        "声纹向量维度 {:?} 与 Windows 当前模型维度 {} 不一致，整库隔离不导入。",
                        dims, dim
                    ));
                } else {
                    plan.compatible = Some(true);
                }
            }
            _ => {
                if options.include_voiceprints {
                    plan.compatible = Some(false);
                    plan.conflicts.push(
                        "无法确定 Windows 当前声纹模型版本/维度，声纹库整库隔离不导入。"
                            .to_string(),
                    );
                } else {
                    plan.compatible = None;
                }
            }
        }
    }
    if !options.include_voiceprints || plan.compatible != Some(true) {
        return plan;
    }

    let model_version = options.voice_model_version.clone().unwrap_or_default();
    let mut existing_profiles: BTreeMap<String, (String, String, i64)> = db
        .profiles
        .iter()
        .map(|(id, name, version, verified)| {
            (id.clone(), (name.clone(), version.clone(), *verified))
        })
        .collect();
    let mut existing_keys = db.sample_keys.clone();
    let mut planned_keys: BTreeSet<(String, String, String, i64, i64)> = BTreeSet::new();
    for profile in &vp.profiles {
        if profile.is_owner {
            plan.owner_profiles.push(json!({
                "id": profile.id,
                "name": profile.name,
                "note": "Mac 本机本人身份不沿用，已作为普通档案导入；建议在 Windows 重新登记本机声纹。",
            }));
        }
        let existing = existing_profiles.get(&profile.id).cloned();
        let mut allow_add = true;
        if let Some((name, version, _verified)) = &existing {
            plan.skipped_profiles += 1;
            if version != &model_version {
                allow_add = false;
                plan.conflicts.push(format!(
                    "声纹档案 {} 已存在且模型版本不同，保留已有档案，不导入其样本。",
                    profile.id
                ));
            } else if name != &profile.name {
                allow_add = false;
                plan.conflicts.push(format!(
                    "声纹档案 {} 已存在且名称不同，保留已有名称，不导入其样本。",
                    profile.id
                ));
            }
        }
        let mut new_samples: Vec<&SourceVoiceSample> = Vec::new();
        for sample in &profile.samples {
            if let Err((reason, message)) = validate_voiceprint_sample(sample, selected) {
                plan.dropped_samples.push(json!({
                    "profileId": profile.id,
                    "profileName": profile.name,
                    "meetingID": sample.meeting_id,
                    "track": sample.track,
                    "startFrame": sample.start_frame,
                    "endFrame": sample.end_frame,
                    "reason": reason,
                    "message": message,
                }));
                continue;
            }
            let key = (
                profile.id.clone(),
                sample.meeting_id.clone(),
                sample.track.clone(),
                sample.start_frame,
                sample.end_frame,
            );
            if existing_keys.contains(&key) || planned_keys.contains(&key) {
                plan.skipped_samples += 1;
                continue;
            }
            if !allow_add {
                plan.skipped_samples += 1;
                continue;
            }
            planned_keys.insert(key);
            new_samples.push(sample);
        }
        if existing.is_none() {
            if new_samples.is_empty() {
                plan.skipped_profiles += 1;
                plan.conflicts.push(format!(
                    "声纹档案「{}」({}) 没有符合条件的样本，未导入。",
                    profile.name, profile.id
                ));
                continue;
            }
            let verified = voiceprint_samples_verified(&new_samples);
            if verified {
                plan.verified_profiles += 1;
            }
            plan.profiles_create.push(NewProfile {
                id: profile.id.clone(),
                name: profile.name.clone(),
                model_version: model_version.clone(),
                verified,
                consent_at: now.to_string(),
            });
            plan.consents_create.push(NewConsent {
                id: uuid::Uuid::new_v4().to_string(),
                target: profile.id.clone(),
            });
            for sample in new_samples {
                let sample_id = uuid::Uuid::new_v4().to_string();
                plan.samples_create.push(NewSample {
                    id: sample_id.clone(),
                    profile_id: profile.id.clone(),
                    origin_id: sample.meeting_id.clone(),
                    track: sample.track.clone(),
                    start_frame: sample.start_frame,
                    end_frame: sample.end_frame,
                    vector: sample.vector.clone(),
                });
                existing_keys.insert((
                    profile.id.clone(),
                    sample.meeting_id.clone(),
                    sample.track.clone(),
                    sample.start_frame,
                    sample.end_frame,
                ));
            }
            existing_profiles.insert(
                profile.id.clone(),
                (profile.name.clone(), model_version.clone(), if verified { 1 } else { 0 }),
            );
        } else if allow_add {
            for sample in new_samples {
                let sample_id = uuid::Uuid::new_v4().to_string();
                plan.samples_create.push(NewSample {
                    id: sample_id.clone(),
                    profile_id: profile.id.clone(),
                    origin_id: sample.meeting_id.clone(),
                    track: sample.track.clone(),
                    start_frame: sample.start_frame,
                    end_frame: sample.end_frame,
                    vector: sample.vector.clone(),
                });
                existing_keys.insert((
                    profile.id.clone(),
                    sample.meeting_id.clone(),
                    sample.track.clone(),
                    sample.start_frame,
                    sample.end_frame,
                ));
            }
        }
    }
    plan
}

fn build_library_report(
    source: &LibrarySource,
    plan: &LibraryPlan,
    options: &ImportOptions,
    settings: &SummarySettingsPlan,
    phase: &str,
) -> Value {
    let done = phase == "done";
    let glossary = &plan.glossary;
    let voiceprints = &plan.voiceprints;
    let glossary_imported = done && glossary.included && source.glossary_present;
    let voiceprints_imported = done
        && voiceprints.included
        && voiceprints.present
        && voiceprints.compatible == Some(true);
    let mut issues: Vec<Value> = source.issues.iter().map(Issue::to_json).collect();
    for issue in &settings.issues {
        issues.push(issue.to_json());
    }
    let glossary_conflicts = glossary.conflicts.clone();
    let voiceprint_conflicts = voiceprints.conflicts.clone();
    json!({
        "glossary": {
            "present": source.glossary_present,
            "included": glossary.included,
            "includeInbox": glossary.include_inbox,
            "imported": glossary_imported,
            "categories": 3 + source.categories_source.len(),
            "entries": source.entries.len(),
            "inbox": source.proposals.len(),
            "importable": glossary.importable_entries,
            "created": if done { glossary.terms_create.len() } else { 0 },
            "updated": if done { glossary.terms_update.len() } else { 0 },
            "skipped": if done { glossary.skipped_entries } else { 0 },
            "importableCategories": glossary.categories_create.len(),
            "createdCategories": if done { glossary.categories_create.len() } else { 0 },
            "skippedCategories": if done { glossary.skipped_categories } else { 0 },
            "importableBatches": glossary.batches_create.len(),
            "createdBatches": if done { glossary.batches_create.len() } else { 0 },
            "skippedBatches": if done { glossary.skipped_batches } else { 0 },
            "conflicts": glossary_conflicts,
            "confirmedStandard": glossary.confirmed_standards,
        },
        "voiceprints": {
            "present": voiceprints.present,
            "included": voiceprints.included,
            "imported": voiceprints_imported,
            "compatible": voiceprints.compatible,
            "profiles": voiceprints.source_profiles,
            "samples": voiceprints.source_samples,
            "importableProfiles": voiceprints.profiles_create.len(),
            "importableSamples": voiceprints.samples_create.len(),
            "createdProfiles": if done { voiceprints.profiles_create.len() } else { 0 },
            "createdSamples": if done { voiceprints.samples_create.len() } else { 0 },
            "skippedProfiles": voiceprints.skipped_profiles,
            "skippedSamples": voiceprints.skipped_samples,
            "verifiedProfiles": voiceprints.verified_profiles,
            "consents": if done { voiceprints.consents_create.len() } else { 0 },
            "consentRequired": true,
            "consentSatisfied": voiceprints.consent,
            "modelVersion": voiceprints.model_version,
            "vectorDimension": voiceprints.expected_dimension,
            "sourceVectorDimensions": voiceprints.source_dimensions,
            "ownerProfiles": voiceprints.owner_profiles,
            "droppedSamples": voiceprints.dropped_samples,
            "conflicts": voiceprint_conflicts,
        },
        "summarySettings": summary_settings_report(settings),
        "issues": issues,
        "options": options.full_json(),
    })
}

fn library_raw_rels(source: &LibrarySource, options: &ImportOptions) -> Vec<String> {
    source
        .files
        .iter()
        .filter_map(|f| {
            if f.rel == "summary-settings.json" {
                None
            } else if f.rel.starts_with("Glossary/Inbox/") {
                if options.include_inbox {
                    Some(f.rel.clone())
                } else {
                    None
                }
            } else if f.rel.starts_with("Glossary/") {
                if options.include_glossary {
                    Some(f.rel.clone())
                } else {
                    None
                }
            } else if f.rel.starts_with("Voiceprints/") {
                if options.include_voiceprints {
                    Some(f.rel.clone())
                } else {
                    None
                }
            } else {
                None
            }
        })
        .collect()
}

fn prepare_library_raw(
    source_dir: &Path,
    library: &LibrarySource,
    options: &ImportOptions,
    raw_root: &Path,
) -> Result<Vec<String>, Fault> {
    let mut copied = Vec::new();
    for rel in library_raw_rels(library, options) {
        let Some(fact) = library.files.iter().find(|f| f.rel == rel) else {
            continue;
        };
        let dst = raw_root.join("library").join(&rel);
        let (size, sha) = copy_file_hashed(&source_dir.join(&rel), &dst)?;
        if size != fact.size || sha != fact.sha256 {
            return Err(Fault::new(
                codes::HASH_MISMATCH,
                format!("{rel} 在预检后发生变化，拒绝导入。"),
            ));
        }
        copied.push(rel);
    }
    Ok(copied)
}

// ---------------------------------------------------------------------------
// Reports and import plans
// ---------------------------------------------------------------------------

fn describe_plan(plan: &MeetingPlan) -> Value {
    let tracks: Vec<Value> = plan
        .tracks
        .iter()
        .map(|t| {
            json!({
                "track": t.track,
                "bytes": t.bytes,
                "frames": t.frames,
                "seconds": t.seconds,
                "sha256": t.sha256,
                "oddTail": t.odd_tail,
                "path": format!("Meetings/{}/{}", plan.id, format!("{}.pcm", t.track)),
            })
        })
        .collect();
    let entries: Vec<Value> = plan
        .entries
        .iter()
        .map(|e| {
            let attachment = e.screenshot.as_ref().map(|s| {
                json!({
                    "sha256": s.sha256,
                    "bytes": s.bytes,
                    "width": s.width,
                    "height": s.height,
                    "path": format!("Meetings/{}/Timeline/{}/screenshot.png", plan.id, e.id),
                })
            });
            json!({
                "id": e.id,
                "seconds": e.seconds,
                "timeMs": e.time_ms,
                "kind": e.kind,
                "text": e.body,
                "ord": e.ord,
                "attachment": attachment,
            })
        })
        .collect();
    let docs: Vec<Value> = plan
        .transcripts
        .iter()
        .map(|t| {
            let manual = t.segments.iter().filter(|s| s.manual_text.is_some()).count();
            let overrides = t.segments.iter().filter(|s| s.speaker_override).count();
            let possible = t.segments.iter().filter(|s| s.possible_echo).count();
            let duplicates = t.segments.iter().filter(|s| s.duplicate).count();
            let hidden = t.segments.iter().filter(|s| s.hidden_echo).count();
            let pending_reviews: usize = t.segments.iter().map(|s| s.reviews.len()).sum();
            json!({
                "model": t.model,
                "revision": if t.previous.is_some() { 2 } else { 1 },
                "segments": t.segments.len(),
                "speakers": t.speakers.len(),
                "hasPrevious": t.previous.is_some(),
                "manualLayer": {
                    "manualText": manual,
                    "speakerOverrides": overrides,
                    "possibleEcho": possible,
                    "echoDuplicates": duplicates,
                    "hiddenEcho": hidden,
                    "pendingReviews": pending_reviews,
                },
            })
        })
        .collect();
    let minutes: Vec<Value> = plan
        .analyses
        .iter()
        .map(|a| {
            json!({
                "model": a.model,
                "revision": a.revision,
                "active": a.active,
                "current": a.is_current,
                "skillVersion": a.skill_version,
                "summaryStyle": a.summary_style,
                "tasks": a.tasks.len(),
                "createdAt": a.created_at,
                "sourceHash": a.raw_sha256,
                "invalidRefs": a.invalid_refs.len(),
            })
        })
        .collect();
    let job = plan.job.as_ref().map(|j| {
        json!({
            "id": j.id,
            "model": j.model,
            "mode": j.mode,
            "stage": j.stage,
            "sourceStage": j.source_stage,
            "errorCode": j.error_code,
            "progress": j.progress,
        })
    });
    let markers = plan.markers.clone();
    json!({
        "title": plan.title,
        "manualTitle": plan.manual_title,
        "source": plan.source,
        "mode": plan.mode,
        "status": plan.status,
        "sourceStatus": plan.source_status,
        "startedAt": plan.started_at,
        "durationMs": plan.duration_ms,
        "playbackDurationMs": plan.playback_ms,
        "sourceHash": plan.source_hash,
        "tracks": tracks,
        "missingTracks": plan.missing_tracks,
        "incidents": plan.incidents.len(),
        "entries": entries,
        "skippedEntries": plan.skipped_entries,
        "docs": docs,
        "minutes": minutes,
        "job": job,
        "markers": markers,
        "unknownFiles": plan.unknown_files,
        "qwenIntermediate": plan.qwen_intermediate,
        "unmatchedManualLayer": plan.unmatched_manual_layer,
        "archiveStatusIgnored": plan.archive_status_ignored,
    })
}

fn scanned_item_json(m: &ScannedMeeting, state_override: Option<&str>) -> Value {
    let mut obj = Map::new();
    obj.insert("id".to_string(), Value::String(m.id.clone()));
    obj.insert(
        "state".to_string(),
        Value::String(state_override.unwrap_or(m.state.as_str()).to_string()),
    );
    obj.insert("dirName".to_string(), Value::String(m.dir_name.clone()));
    obj.insert(
        "sourceHash".to_string(),
        Value::String(m.source_hash.clone()),
    );
    if let Some(reason) = &m.reason {
        obj.insert("reason".to_string(), Value::String(reason.clone()));
    }
    obj.insert(
        "issues".to_string(),
        Value::Array(m.issues.iter().map(Issue::to_json).collect()),
    );
    if let Some(plan) = &m.plan {
        obj.insert("plan".to_string(), describe_plan(plan));
    }
    Value::Object(obj)
}

fn migration_lists(
    meetings: &[ScannedMeeting],
    _saved: Option<&BTreeMap<String, String>>,
) -> (Vec<String>, Vec<String>, Vec<String>) {
    let mut created = Vec::new();
    let mut skipped = Vec::new();
    let mut conflicts = Vec::new();
    for m in meetings {
        match m.state {
            ItemState::Importable => created.push(m.id.clone()),
            ItemState::Existing => skipped.push(m.id.clone()),
            _ => conflicts.push(m.id.clone()),
        }
    }
    (created, skipped, conflicts)
}

fn build_preview_report(
    scan: &ScanResult,
    token: &str,
    now: &str,
    options: &ImportOptions,
) -> Value {
    let (created, skipped, conflicts) = migration_lists(&scan.meetings, None);
    let items: Vec<Value> = scan
        .meetings
        .iter()
        .map(|m| scanned_item_json(m, None))
        .collect();
    let mut importable = 0usize;
    let mut existing = 0usize;
    let mut conflict = 0usize;
    let mut blocked = 0usize;
    let mut trashed = 0usize;
    for m in &scan.meetings {
        match m.state {
            ItemState::Importable => importable += 1,
            ItemState::Existing => existing += 1,
            ItemState::Conflict => conflict += 1,
            ItemState::Blocked => blocked += 1,
            ItemState::ExistingTrashed => trashed += 1,
        }
    }
    json!({
        "phase": "preview",
        "token": token,
        "createdAt": now,
        "sourceDir": scan.requested_source.to_string_lossy(),
        "canonicalSourceDir": scan.canonical_source.to_string_lossy(),
        "sourceFingerprint": scan.source_fingerprint,
        "options": options.full_json(),
        "created": created,
        "skipped": skipped,
        "conflicts": conflicts,
        "items": items,
        "summary": {
            "total": scan.meetings.len(),
            "importable": importable,
            "existing": existing,
            "conflict": conflict,
            "blocked": blocked,
            "existingTrashed": trashed,
        },
        "library": scan.library,
        "ignored": scan.ignored,
    })
}

struct ImportPlan {
    selected: Vec<usize>,
    skipped: Vec<String>,
    conflicts: Vec<String>,
    backfill: Vec<usize>,
    final_states: BTreeMap<String, String>,
}

fn plan_fresh(scan: &ScanResult) -> ImportPlan {
    let mut selected = Vec::new();
    let mut skipped = Vec::new();
    let mut conflicts = Vec::new();
    let mut backfill = Vec::new();
    let mut final_states = BTreeMap::new();
    for (i, m) in scan.meetings.iter().enumerate() {
        match m.state {
            ItemState::Importable => {
                selected.push(i);
                final_states.insert(m.id.clone(), "imported".to_string());
            }
            ItemState::Existing => {
                skipped.push(m.id.clone());
                final_states.insert(m.id.clone(), "existing".to_string());
                if m.semantic_existing && !m.import_row_matches {
                    backfill.push(i);
                }
            }
            other => {
                conflicts.push(m.id.clone());
                final_states.insert(m.id.clone(), other.as_str().to_string());
            }
        }
    }
    ImportPlan {
        selected,
        skipped,
        conflicts,
        backfill,
        final_states,
    }
}

fn plan_confirmation(scan: &ScanResult, saved: &BTreeMap<String, String>) -> ImportPlan {
    let mut selected = Vec::new();
    let mut skipped = Vec::new();
    let mut conflicts = Vec::new();
    let mut backfill = Vec::new();
    let mut final_states = BTreeMap::new();
    for (i, m) in scan.meetings.iter().enumerate() {
        let saved_state = saved.get(&m.id).map(|s| s.as_str());
        match m.state {
            ItemState::Importable => match saved_state {
                Some("importable") => {
                    selected.push(i);
                    final_states.insert(m.id.clone(), "imported".to_string());
                }
                Some("existing") => {
                    skipped.push(m.id.clone());
                    final_states.insert(m.id.clone(), "existing".to_string());
                }
                _ => {
                    conflicts.push(m.id.clone());
                    final_states.insert(m.id.clone(), "conflict".to_string());
                }
            },
            ItemState::Existing => {
                skipped.push(m.id.clone());
                final_states.insert(m.id.clone(), "existing".to_string());
                if m.semantic_existing && !m.import_row_matches {
                    backfill.push(i);
                }
            }
            other => {
                conflicts.push(m.id.clone());
                final_states.insert(m.id.clone(), other.as_str().to_string());
            }
        }
    }
    ImportPlan {
        selected,
        skipped,
        conflicts,
        backfill,
        final_states,
    }
}

fn build_done_report(
    store: &Store,
    scan: &ScanResult,
    token: &str,
    now: &str,
    plan: &ImportPlan,
    library_report: &Value,
    options: &ImportOptions,
) -> Value {
    let created: Vec<String> = plan
        .selected
        .iter()
        .map(|i| scan.meetings[*i].id.clone())
        .collect();
    let items: Vec<Value> = scan
        .meetings
        .iter()
        .map(|m| {
            let state = plan
                .final_states
                .get(&m.id)
                .map(String::as_str)
                .unwrap_or(m.state.as_str());
            scanned_item_json(m, Some(state))
        })
        .collect();
    let imports_root = store.jobs_dir().join("imports").join(token);
    json!({
        "phase": "done",
        "token": token,
        "createdAt": now,
        "finishedAt": unix_now_iso(),
        "sourceDir": scan.requested_source.to_string_lossy(),
        "canonicalSourceDir": scan.canonical_source.to_string_lossy(),
        "sourceFingerprint": scan.source_fingerprint,
        "options": options.full_json(),
        "created": created,
        "skipped": plan.skipped,
        "conflicts": plan.conflicts,
        "items": items,
        "summary": {
            "total": scan.meetings.len(),
            "created": plan.selected.len(),
            "skipped": plan.skipped.len(),
            "conflicts": plan.conflicts.len(),
        },
        "rawDir": imports_root.join("raw").to_string_lossy(),
        "reportPath": imports_root.join("report.json").to_string_lossy(),
        "library": library_report,
        "ignored": scan.ignored,
        "note": "历史任务仅作静态记录，不会自动续跑；Mac 归档路径与密钥未继承，请重新绑定。",
    })
}

// ---------------------------------------------------------------------------
// Staging, validation, atomic commit and rollback
// ---------------------------------------------------------------------------

fn prepare_target(plan: &MeetingPlan, staging_root: &Path) -> Result<(), Fault> {
    let staged = staging_root.join(&plan.id);
    fs::create_dir_all(&staged).map_err(io_fault)?;
    // meeting.json：保留未知键，归一化 id。
    let meeting_src = plan.source_dir.join("meeting.json");
    let (bytes, value) = read_json_file(&meeting_src)
        .map_err(|e| Fault::new(codes::HASH_MISMATCH, format!("meeting.json 无法读取或已变化：{}", e.message)))?;
    let expected = plan
        .inventory
        .get("meeting.json")
        .map(|f| f.sha256.clone())
        .unwrap_or_default();
    if sha256_bytes(&bytes) != expected {
        return Err(Fault::new(
            codes::HASH_MISMATCH,
            "meeting.json 在预检后发生变化，请重新预检。",
        ));
    }
    let mut obj = value
        .as_object()
        .cloned()
        .ok_or_else(|| Fault::new(codes::HASH_MISMATCH, "meeting.json 不是对象。"))?;
    obj.insert("id".to_string(), Value::String(plan.id.clone()));
    write_json_file(&staged.join("meeting.json"), &Value::Object(obj))?;
    // 音轨：逐字节复制，并按预检长度/哈希复核。
    for track in &plan.tracks {
        let rel = format!("{}.pcm", track.track);
        let (size, sha) = copy_file_hashed(&plan.source_dir.join(&rel), &staged.join(&rel))?;
        if size != track.bytes || sha != track.sha256 || size / 2 != track.frames {
            return Err(Fault::new(
                codes::HASH_MISMATCH,
                format!("音轨 {rel} 的长度、帧数或哈希与预检不一致，拒绝导入。"),
            ));
        }
    }
    // Timeline 事件与截图。
    for entry in &plan.entries {
        let entry_dir = staged.join("Timeline").join(&entry.id);
        write_json_file(&entry_dir.join("entry.json"), &entry.target_json)?;
        if let Some(shot) = &entry.screenshot {
            let rel = format!("Timeline/{}/screenshot.png", entry.id);
            let (size, sha) = copy_file_hashed(
                &plan.source_dir.join(&rel),
                &entry_dir.join("screenshot.png"),
            )?;
            if size != shot.bytes || sha != shot.sha256 {
                return Err(Fault::new(
                    codes::HASH_MISMATCH,
                    format!("截图 {rel} 的长度或哈希与预检不一致，拒绝导入。"),
                ));
            }
        }
    }
    validate_staged(plan, &staged)
}

fn validate_staged(plan: &MeetingPlan, staged: &Path) -> Result<(), Fault> {
    let (_bytes, value) = read_json_file(&staged.join("meeting.json")).map_err(|e| {
        Fault::new(
            codes::HASH_MISMATCH,
            format!("暂存 meeting.json 无法解析：{}", e.message),
        )
    })?;
    let staged_id = value
        .get("id")
        .and_then(Value::as_str)
        .and_then(norm_uuid)
        .unwrap_or_default();
    if staged_id != plan.id {
        return Err(Fault::new(
            codes::HASH_MISMATCH,
            "暂存 meeting.json 的 id 与计划不一致。",
        ));
    }
    for track in &plan.tracks {
        let path = staged.join(format!("{}.pcm", track.track));
        let (size, sha) = hash_file_stream(&path)?;
        if size != track.bytes || sha != track.sha256 || size / 2 != track.frames {
            return Err(Fault::new(
                codes::HASH_MISMATCH,
                format!("暂存音轨 {} 的长度、帧数或哈希校验失败。", track.track),
            ));
        }
    }
    for entry in &plan.entries {
        let entry_dir = staged.join("Timeline").join(&entry.id);
        let (_b, entry_value) = read_json_file(&entry_dir.join("entry.json")).map_err(|e| {
            Fault::new(
                codes::HASH_MISMATCH,
                format!("暂存 Timeline/{}/entry.json 无法解析：{}", entry.id, e.message),
            )
        })?;
        let id_ok = entry_value
            .get("id")
            .and_then(Value::as_str)
            .and_then(norm_uuid)
            .map(|id| id == entry.id)
            .unwrap_or(false);
        let kind_ok = entry_value.get("kind").and_then(Value::as_str) == Some(entry.kind.as_str());
        if !id_ok || !kind_ok {
            return Err(Fault::new(
                codes::HASH_MISMATCH,
                format!("暂存 Timeline/{}/entry.json 的 id 或 kind 校验失败。", entry.id),
            ));
        }
        if let Some(shot) = &entry.screenshot {
            let png = entry_dir.join("screenshot.png");
            validate_png_header(&png).map_err(|e| {
                Fault::new(
                    codes::HASH_MISMATCH,
                    format!("暂存 Timeline/{}/screenshot.png 校验失败：{e}", entry.id),
                )
            })?;
            let (size, sha) = hash_file_stream(&png)?;
            if size != shot.bytes || sha != shot.sha256 {
                return Err(Fault::new(
                    codes::HASH_MISMATCH,
                    format!("暂存 Timeline/{}/screenshot.png 的哈希校验失败。", entry.id),
                ));
            }
        }
    }
    Ok(())
}

/// 原始快照：除已复制到目标布局的音轨与截图外，保留源 JSON 原件与未知文件。
fn prepare_raw(plan: &MeetingPlan, raw_root: &Path) -> Result<(), Fault> {
    let raw_dir = raw_root.join(&plan.id);
    fs::create_dir_all(&raw_dir).map_err(io_fault)?;
    let mut target_rels: BTreeSet<String> = BTreeSet::new();
    for track in &plan.tracks {
        target_rels.insert(format!("{}.pcm", track.track));
    }
    for entry in &plan.entries {
        if entry.screenshot.is_some() {
            target_rels.insert(format!("Timeline/{}/screenshot.png", entry.id));
        }
    }
    for (rel, facts) in &plan.inventory.files {
        if target_rels.contains(rel) {
            continue;
        }
        let src = plan.source_dir.join(rel);
        let dst = raw_dir.join(rel);
        let (size, sha) = copy_file_hashed(&src, &dst)?;
        if size != facts.size || sha != facts.sha256 {
            return Err(Fault::new(
                codes::HASH_MISMATCH,
                format!("{rel} 在预检后发生变化，拒绝导入。"),
            ));
        }
    }
    Ok(())
}

fn journal_write(
    store: &Store,
    token: &str,
    state: &str,
    metadata: &Value,
    now: &str,
) -> Result<(), Fault> {
    let meta = metadata.to_string();
    store.write(|conn| {
        conn.execute(
            "INSERT INTO journal(id,op,state,metadata_json,created_at) VALUES(?1,'import',?2,?3,?4)
             ON CONFLICT(id) DO UPDATE SET state=excluded.state, metadata_json=excluded.metadata_json",
            (token, state, meta.as_str(), now),
        )
        .map_err(db_fault)?;
        Ok(())
    })
}

fn delete_preview(store: &Store, token: &str) -> Result<(), Fault> {
    store.write(|conn| {
        conn.execute("DELETE FROM import_previews WHERE token=?1", [token])
            .map_err(db_fault)?;
        Ok(())
    })
}

fn remove_if_exists(path: &Path) {
    if path.exists() {
        let _ = fs::remove_dir_all(path);
    }
}

fn execute_import(
    store: &Store,
    scan: &ScanResult,
    token: &str,
    now: &str,
    import_plan: ImportPlan,
    from_token: bool,
    options: &ImportOptions,
) -> Result<Migration, Fault> {
    let created_ids: Vec<String> = import_plan
        .selected
        .iter()
        .map(|i| scan.meetings[*i].id.clone())
        .collect();
    let selected_plans: Vec<MeetingPlan> = import_plan
        .selected
        .iter()
        .filter_map(|i| scan.meetings[*i].plan.clone())
        .collect();
    let db_state = load_library_db_state(store)?;
    let library_plan = compute_library_plan(
        &scan.library_source,
        options,
        &db_state,
        &selected_plans,
        now,
    );
    let library_work = (options.include_glossary && scan.library_source.glossary_present)
        || (options.include_inbox
            && scan
                .library_source
                .files
                .iter()
                .any(|f| f.rel.starts_with("Glossary/Inbox/")))
        || (options.include_voiceprints && scan.library_source.voiceprints_present);
    let planned_library = build_library_report(
        &scan.library_source,
        &library_plan,
        options,
        &scan.settings_plan,
        "preview",
    );
    if import_plan.selected.is_empty() && !library_work {
        let backfill_plans: Vec<MeetingPlan> = import_plan
            .backfill
            .iter()
            .filter_map(|i| scan.meetings[*i].plan.clone())
            .collect();
        if !backfill_plans.is_empty() {
            store.tx(|tx| {
                for p in &backfill_plans {
                    let rep = json!({
                        "state": "existing",
                        "backfilled": true,
                        "sourceHash": p.source_hash,
                        "sourceDirName": p.source_rel,
                        "checkedAt": now,
                    })
                    .to_string();
                    tx.execute(
                        "INSERT OR REPLACE INTO imports(source_id,source_hash,meeting_id,report_json) VALUES(?1,?2,?3,?4)",
                        (p.id.as_str(), p.source_hash.as_str(), p.id.as_str(), rep.as_str()),
                    )
                    .map_err(db_fault)?;
                }
                Ok(())
            })?;
        }
        let jobs_root = store.jobs_dir().join("imports").join(token);
        fs::create_dir_all(&jobs_root).map_err(io_fault)?;
        let done_library = build_library_report(
            &scan.library_source,
            &library_plan,
            options,
            &scan.settings_plan,
            "done",
        );
        let report = build_done_report(
            store,
            scan,
            token,
            now,
            &import_plan,
            &done_library,
            options,
        );
        let _ = write_json_file(&jobs_root.join("report.json"), &report);
        if from_token {
            let _ = delete_preview(store, token);
        }
        return Ok(Migration {
            token: token.to_string(),
            created: vec![],
            skipped: import_plan.skipped,
            conflicts: import_plan.conflicts,
            library: Some(done_library),
        });
    }

    let staging_root = store.temp_dir().join(format!("import-{token}"));
    let jobs_root = store.jobs_dir().join("imports").join(token);
    let raw_root = jobs_root.join("raw");
    remove_if_exists(&staging_root);
    remove_if_exists(&raw_root);
    let prepared = (|| -> Result<(), Fault> {
        fs::create_dir_all(&staging_root).map_err(io_fault)?;
        fs::create_dir_all(&raw_root).map_err(io_fault)?;
        for p in &selected_plans {
            prepare_target(p, &staging_root)?;
        }
        for p in &selected_plans {
            prepare_raw(p, &raw_root)?;
        }
        prepare_library_raw(
            &scan.canonical_source,
            &scan.library_source,
            options,
            &raw_root,
        )?;
        Ok(())
    })();
    if let Err(e) = prepared {
        remove_if_exists(&staging_root);
        remove_if_exists(&raw_root);
        return Err(e);
    }

    let meta = json!({
        "token": token,
        "sourceDir": scan.canonical_source.to_string_lossy(),
        "sourceFingerprint": scan.source_fingerprint,
        "options": options.full_json(),
        "importing": created_ids,
        "skipped": import_plan.skipped,
        "conflicts": import_plan.conflicts,
        "library": planned_library,
        "libraryRaw": library_raw_rels(&scan.library_source, options),
        "preparedAt": now,
    });
    let mut placed: Vec<PathBuf> = Vec::new();
    let mut failure: Option<Fault> = None;
    if let Err(e) = journal_write(store, token, "prepared", &meta, now) {
        failure = Some(e);
    }
    if failure.is_none() {
        for p in &selected_plans {
            let target = store.meeting_dir(&p.id);
            if target.exists() {
                failure = Some(Fault::new(
                    codes::BUSY,
                    format!("目标会议目录 {} 已存在，拒绝覆盖。", p.id),
                ));
                break;
            }
            match fs::rename(staging_root.join(&p.id), &target) {
                Ok(_) => placed.push(target),
                Err(e) => {
                    failure = Some(io_fault(e));
                    break;
                }
            }
        }
    }
    if failure.is_none() {
        if let Err(e) = journal_write(store, token, "files_placed", &meta, now) {
            failure = Some(e);
        }
    }

    let mut reports: BTreeMap<String, String> = BTreeMap::new();
    for p in &selected_plans {
        let report = json!({
            "state": "imported",
            "token": token,
            "sourceHash": p.source_hash,
            "sourceDirName": p.source_rel,
            "importedAt": now,
            "plan": describe_plan(p),
        })
        .to_string();
        reports.insert(p.id.clone(), report);
    }
    // 库级模板/Skill：只读取 template 字段；connection/密钥不进入导入计划。
    let skills_plan = load_summary_settings(&scan.canonical_source);
    let mut skill_created: Vec<(String, String)> = Vec::new();
    let mut skill_skipped: Vec<(String, String, &'static str)> = Vec::new();
    let mut active_mapping: Option<Value> = None;

    if failure.is_none() {
        let selected_for_tx = selected_plans.clone();
        let backfill_plans: Vec<MeetingPlan> = import_plan
            .backfill
            .iter()
            .filter_map(|i| scan.meetings[*i].plan.clone())
            .collect();
        let created_for_tx = created_ids.clone();
        let skipped_for_tx = import_plan.skipped.clone();
        let conflicts_for_tx = import_plan.conflicts.clone();
        let meta_for_tx = meta.to_string();
        let token_owned = token.to_string();
        let tx_result = store.tx(|tx| {
            let insert_one = |p: &MeetingPlan| -> Result<(), Fault> {
                let exists = {
                    let mut stmt = tx
                        .prepare("SELECT 1 FROM meetings WHERE id=?1")
                        .map_err(db_fault)?;
                    let mut rows = stmt
                        .query_map([p.id.as_str()], |r| r.get::<_, i64>(0))
                        .map_err(db_fault)?;
                    rows.next().is_some()
                };
                if exists {
                    return Err(Fault::new(
                        codes::BUSY,
                        format!("会议 {} 已存在，拒绝覆盖。", p.id),
                    ));
                }
                let extra_json = p.extra.to_string();
                tx.execute(
                    "INSERT INTO meetings(id,title,manual_title,source,started_at,duration_ms,status,revision,trash_handle,extra_json)
                     VALUES(?1,?2,?3,?4,?5,?6,?7,1,NULL,?8)",
                    (
                        p.id.as_str(),
                        p.title.as_str(),
                        if p.manual_title { 1i64 } else { 0i64 },
                        p.source.as_str(),
                        p.started_at.as_str(),
                        p.duration_ms,
                        p.status.as_str(),
                        extra_json.as_str(),
                    ),
                )
                .map_err(db_fault)?;
                for track in &p.tracks {
                    let rel_path = format!("Meetings/{}/{}.pcm", p.id, track.track);
                    tx.execute(
                        "INSERT INTO tracks(meeting_id,track,path,sample_rate,channels,frames,sha256,origin_offset)
                         VALUES(?1,?2,?3,48000,1,?4,?5,0)",
                        (
                            p.id.as_str(),
                            track.track.as_str(),
                            rel_path.as_str(),
                            track.frames as i64,
                            track.sha256.as_str(),
                        ),
                    )
                    .map_err(db_fault)?;
                }
                for incident in &p.incidents {
                    tx.execute(
                        "INSERT INTO incidents(id,meeting_id,track,start_ms,end_ms,reason) VALUES(?1,?2,?3,?4,?5,?6)",
                        (
                            incident.id.as_str(),
                            p.id.as_str(),
                            incident.track.as_str(),
                            incident.start_ms,
                            incident.end_ms,
                            incident.reason.as_str(),
                        ),
                    )
                    .map_err(db_fault)?;
                }
                for entry in &p.entries {
                    if let Some(shot) = &entry.screenshot {
                        let rel_path =
                            format!("Meetings/{}/Timeline/{}/screenshot.png", p.id, entry.id);
                        tx.execute(
                            "INSERT INTO attachments(id,meeting_id,path,sha256,bytes,mime,ocr,description,engine)
                             VALUES(?1,?2,?3,?4,?5,'image/png',NULL,NULL,NULL)",
                            (
                                entry.id.as_str(),
                                p.id.as_str(),
                                rel_path.as_str(),
                                shot.sha256.as_str(),
                                shot.bytes as i64,
                            ),
                        )
                        .map_err(db_fault)?;
                    }
                }
                for entry in &p.entries {
                    let attachment_id: Option<&str> = if entry.screenshot.is_some() {
                        Some(entry.id.as_str())
                    } else {
                        None
                    };
                    tx.execute(
                        "INSERT INTO entries(id,meeting_id,time_ms,kind,body,attachment_id,revision,removed_at,ord)
                         VALUES(?1,?2,?3,?4,?5,?6,1,NULL,?7)",
                        (
                            entry.id.as_str(),
                            p.id.as_str(),
                            entry.time_ms,
                            entry.kind.as_str(),
                            entry.body.as_deref(),
                            attachment_id,
                            entry.ord,
                        ),
                    )
                    .map_err(db_fault)?;
                }
                let insert_doc = |doc_id: &str,
                                  model: &str,
                                  revision: i64,
                                  created_at: &str,
                                  parent: Option<&str>,
                                  active: bool,
                                  input_hash: &str,
                                  segments: &[SegmentPlan],
                                  speakers: &[SpeakerPlan]|
                 -> Result<(), Fault> {
                    tx.execute(
                        "INSERT INTO docs(id,meeting_id,model,revision,created_at,parent_id,active,input_hash)
                         VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",
                        (
                            doc_id,
                            p.id.as_str(),
                            model,
                            revision,
                            created_at,
                            parent,
                            if active { 1i64 } else { 0i64 },
                            input_hash,
                        ),
                    )
                    .map_err(db_fault)?;
                    for speaker in speakers {
                        tx.execute(
                            "INSERT INTO speakers(doc_id,id,name,confirmed,match_state,profile_id) VALUES(?1,?2,?3,?4,?5,?6)",
                            (
                                doc_id,
                                speaker.id.as_str(),
                                speaker.name.as_str(),
                                if speaker.confirmed { 1i64 } else { 0i64 },
                                speaker.match_state.as_deref(),
                                speaker.profile_id.as_deref(),
                            ),
                        )
                        .map_err(db_fault)?;
                    }
                    for seg in segments {
                        let details = seg.details.to_string();
                        tx.execute(
                            "INSERT INTO segments(doc_id,id,ordinal,track,start_ms,end_ms,raw,speaker_id,glossary_text,amount_text,manual_text,speaker_override,needs_review,possible_echo,duplicate,details_json)
                             VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16)",
                            (
                                doc_id,
                                seg.id.as_str(),
                                seg.ordinal,
                                seg.track.as_str(),
                                seg.start_ms,
                                seg.end_ms,
                                seg.raw.as_str(),
                                seg.speaker_id.as_deref(),
                                seg.glossary_text.as_deref(),
                                seg.amount_text.as_deref(),
                                seg.manual_text.as_deref(),
                                if seg.speaker_override { 1i64 } else { 0i64 },
                                if seg.needs_review { 1i64 } else { 0i64 },
                                if seg.possible_echo { 1i64 } else { 0i64 },
                                if seg.duplicate { 1i64 } else { 0i64 },
                                details.as_str(),
                            ),
                        )
                        .map_err(db_fault)?;
                        for review in &seg.reviews {
                            let review_id = uuid::Uuid::new_v4().to_string();
                            let payload = review.payload.to_string();
                            tx.execute(
                                "INSERT INTO text_reviews(id,doc_id,segment_id,kind,original,candidate,choice,payload_json,created_at)
                                 VALUES(?1,?2,?3,?4,?5,?6,'pending',?7,?8)",
                                (
                                    review_id.as_str(),
                                    doc_id,
                                    seg.id.as_str(),
                                    review.kind,
                                    review.original.as_str(),
                                    review.candidate.as_str(),
                                    payload.as_str(),
                                    now,
                                ),
                            )
                            .map_err(db_fault)?;
                        }
                    }
                    Ok(())
                };
                let mut doc_ids: BTreeMap<String, (String, i64)> = BTreeMap::new();
                for t in &p.transcripts {
                    let mut previous_id: Option<String> = None;
                    if let Some(prev) = &t.previous {
                        let prev_doc_id = uuid::Uuid::new_v4().to_string();
                        insert_doc(
                            &prev_doc_id,
                            &t.model,
                            1,
                            &prev.created_at,
                            None,
                            false,
                            &prev.input_hash,
                            &prev.segments,
                            &prev.speakers,
                        )?;
                        previous_id = Some(prev_doc_id);
                    }
                    let doc_id = uuid::Uuid::new_v4().to_string();
                    let revision = if previous_id.is_some() { 2i64 } else { 1i64 };
                    insert_doc(
                        &doc_id,
                        &t.model,
                        revision,
                        &t.created_at,
                        previous_id.as_deref(),
                        true,
                        &t.input_hash,
                        &t.segments,
                        &t.speakers,
                    )?;
                    doc_ids.insert(t.model.clone(), (doc_id, revision));
                }
                for analysis in &p.analyses {
                    let Some((doc_id, _doc_rev)) = doc_ids.get(&analysis.model) else {
                        continue;
                    };
                    let Some(transcript) = p.current_transcript(&analysis.model) else {
                        continue;
                    };
                    let summary_id = uuid::Uuid::new_v4().to_string();
                    let skill_id: Option<&str> = match analysis.summary_style.as_deref() {
                        Some("simple") => Some(SKILL_SIMPLE_ID),
                        Some("general") => Some(SKILL_GENERAL_ID),
                        Some("full") => Some(SKILL_FULL_ID),
                        _ => None,
                    };
                    let template_name: Option<&str> = match analysis.summary_style.as_deref() {
                        Some("simple") => Some("简单"),
                        Some("general") => Some("通用"),
                        Some("full") => Some("完整"),
                        _ => None,
                    };
                    let skill_snapshot = json!({
                        "skillVersion": analysis.skill_version,
                        "summaryStyle": analysis.summary_style,
                        "profileRevision": analysis.profile_revision,
                        "skill_id": skill_id,
                        "taskBody": analysis.task_body,
                        "source": "mac",
                        "provider": "mac-import",
                    })
                    .to_string();
                    let findings_json = json!({
                        "inputRevision": analysis.input_revision,
                        "assignmentRevision": analysis.assignment_revision,
                        "ownerEdit": analysis.owner_edit,
                        "transcriptSegments": analysis.transcript_segments,
                        "screenshots": analysis.screenshots,
                        "notes": analysis.notes,
                        "taskBody": analysis.task_body,
                        "legacy": true,
                        "skillVersion": analysis.skill_version,
                        "summaryStyle": analysis.summary_style,
                        "profileRevision": analysis.profile_revision,
                        "invalidRefs": analysis.invalid_refs,
                        "unknown": analysis.unknown,
                    })
                    .to_string();
                    let owner_reviews: Vec<Value> = analysis
                        .tasks
                        .iter()
                        .map(|t| {
                            json!({
                                "id": t.db_id,
                                "original": t.original,
                                "candidate": t.candidate,
                                "explicitlyUnknown": t.explicitly_unknown,
                                "human": t.human,
                                "speakerID": t.speaker_id,
                                "role": t.role,
                                "sourceOwner": t.source_owner,
                                "ownerState": t.owner_state,
                                "owners": t.owners,
                                "aiRelation": t.ai_relation,
                                "aiEvidence": t.ai_evidence,
                                "ownerEdit": analysis.owner_edit,
                            })
                        })
                        .collect();
                    let owner_review_json = Value::Array(owner_reviews).to_string();
                    let active = if analysis.active { 1i64 } else { 0i64 };
                    tx.execute(
                        "INSERT INTO minutes(id,meeting_id,doc_id,revision,generated_at,provider,skill_snapshot,input_hash,body,manual_text,findings_json,active,source_hash,skill_id,owner_review_json,template_name)
                         VALUES(?1,?2,?3,?4,?5,'mac-import',?6,?7,?8,?9,?10,?11,?12,?13,?14,?15)",
                        (
                            summary_id.as_str(),
                            p.id.as_str(),
                            doc_id.as_str(),
                            analysis.revision,
                            analysis.created_at.as_str(),
                            skill_snapshot.as_str(),
                            analysis.input_revision.as_str(),
                            analysis.markdown.as_str(),
                            Option::<String>::None,
                            findings_json.as_str(),
                            active,
                            analysis.raw_sha256.as_str(),
                            skill_id,
                            owner_review_json.as_str(),
                            template_name,
                        ),
                    )
                    .map_err(db_fault)?;
                    for task in &analysis.tasks {
                        let owners_json = Value::Array(
                            task.owners
                                .iter()
                                .map(|s| Value::String(s.clone()))
                                .collect(),
                        )
                        .to_string();
                        let manual_json = task.manual_json.to_string();
                        tx.execute(
                            "INSERT INTO results(summary_id,id,kind,body,owners_json,owner_state,due_text,due_date,checked,manual_json)
                             VALUES(?1,?2,'task',?3,?4,?5,?6,NULL,0,?7)",
                            (
                                summary_id.as_str(),
                                task.db_id.as_str(),
                                task.body.as_str(),
                                owners_json.as_str(),
                                task.owner_state.as_str(),
                                task.due_text.as_deref(),
                                manual_json.as_str(),
                            ),
                        )
                        .map_err(db_fault)?;
                        for n in &task.valid_refs {
                            let Some(seg) = transcript.segments.get((*n - 1) as usize) else {
                                continue;
                            };
                            let ref_label = format!("T{n}");
                            tx.execute(
                                "INSERT INTO evidence(summary_id,item_id,ref,meeting_id,doc_id,target_id,time_ms,track,quote,status,kind,ordinal)
                                 VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,'valid','T',?10)",
                                (
                                    summary_id.as_str(),
                                    task.db_id.as_str(),
                                    ref_label.as_str(),
                                    p.id.as_str(),
                                    doc_id.as_str(),
                                    seg.id.as_str(),
                                    seg.start_ms,
                                    seg.track.as_str(),
                                    seg.display_text.as_str(),
                                    *n,
                                ),
                            )
                            .map_err(db_fault)?;
                        }
                    }
                }
                if let Some(job) = &p.job {
                    let (base_doc_id, base_rev): (Option<&str>, i64) =
                        match doc_ids.get(&job.model) {
                            Some((id, rev)) => (Some(id.as_str()), *rev),
                            None => (None, 0),
                        };
                    let params_json = job.params.to_string();
                    let error_json = job
                        .error
                        .as_ref()
                        .map(|f| serde_json::to_string(f).unwrap_or_default());
                    tx.execute(
                        "INSERT INTO jobs(id,meeting_id,kind,mode,model,stage,base_rev,params_json,updated_at,error_code,progress,error_json,created_at,can_cancel,base_doc_id)
                         VALUES(?1,?2,'post_meeting',?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,0,?13)",
                        (
                            job.id.as_str(),
                            p.id.as_str(),
                            job.mode.as_str(),
                            job.model.as_str(),
                            job.stage.as_str(),
                            base_rev,
                            params_json.as_str(),
                            job.updated_at.as_str(),
                            job.error_code.as_deref(),
                            job.progress,
                            error_json.as_deref(),
                            job.created_at.as_str(),
                            base_doc_id,
                        ),
                    )
                    .map_err(db_fault)?;
                }
                let rep = reports
                    .get(&p.id)
                    .map(|s| s.as_str())
                    .unwrap_or("{}");
                tx.execute(
                    "INSERT OR REPLACE INTO imports(source_id,source_hash,meeting_id,report_json) VALUES(?1,?2,?3,?4)",
                    (p.id.as_str(), p.source_hash.as_str(), p.id.as_str(), rep),
                )
                .map_err(db_fault)?;
                Ok(())
            };
            for p in &selected_for_tx {
                insert_one(p)?;
            }
            for p in &backfill_plans {
                let rep = json!({
                    "state": "existing",
                    "backfilled": true,
                    "sourceHash": p.source_hash,
                    "sourceDirName": p.source_rel,
                    "checkedAt": now,
                })
                .to_string();
                tx.execute(
                    "INSERT OR REPLACE INTO imports(source_id,source_hash,meeting_id,report_json) VALUES(?1,?2,?3,?4)",
                    (p.id.as_str(), p.source_hash.as_str(), p.id.as_str(), rep.as_str()),
                )
                .map_err(db_fault)?;
            }
            // 模板/Skill：导入为未激活项，不覆盖已有 Skill、不改当前模板。
            let mut existing_by_id: BTreeMap<String, (String, String)> = BTreeMap::new();
            let mut existing_by_name: BTreeMap<String, (String, String)> = BTreeMap::new();
            {
                let mut stmt = tx
                    .prepare("SELECT id,name,body FROM skills")
                    .map_err(db_fault)?;
                let rows = stmt
                    .query_map([], |r| {
                        Ok((
                            r.get::<_, String>(0)?,
                            r.get::<_, String>(1)?,
                            r.get::<_, String>(2)?,
                        ))
                    })
                    .map_err(db_fault)?;
                for row in rows {
                    let (id, name, body) = row.map_err(db_fault)?;
                    existing_by_id.insert(id.clone(), (name.clone(), body.clone()));
                    existing_by_name.insert(name, (id, body));
                }
            }
            for skill in &skills_plan.skills {
                if skill.builtin_identical {
                    skill_skipped.push((
                        skill.id.clone(),
                        skill.name.clone(),
                        "builtin_identical",
                    ));
                    continue;
                }
                let id_same = existing_by_id
                    .get(&skill.id)
                    .map(|(name, body)| name == &skill.name && body == &skill.body)
                    .unwrap_or(false);
                let name_same = existing_by_name
                    .get(&skill.name)
                    .map(|(_, body)| body == &skill.body)
                    .unwrap_or(false);
                if id_same || name_same {
                    skill_skipped.push((
                        skill.id.clone(),
                        skill.name.clone(),
                        "already_present",
                    ));
                    continue;
                }
                if existing_by_id.contains_key(&skill.id) {
                    skill_skipped.push((skill.id.clone(), skill.name.clone(), "id_conflict"));
                    continue;
                }
                if existing_by_name.contains_key(&skill.name) {
                    skill_skipped.push((skill.id.clone(), skill.name.clone(), "name_conflict"));
                    continue;
                }
                tx.execute(
                    "INSERT INTO skills(id,name,body,revision,active,origin) VALUES(?1,?2,?3,1,0,'mac-import')",
                    (skill.id.as_str(), skill.name.as_str(), skill.body.as_str()),
                )
                .map_err(db_fault)?;
                existing_by_id.insert(skill.id.clone(), (skill.name.clone(), skill.body.clone()));
                existing_by_name
                    .insert(skill.name.clone(), (skill.id.clone(), skill.body.clone()));
                skill_created.push((skill.id.clone(), skill.name.clone()));
            }
            if let Some(active_id) = &skills_plan.active {
                let builtin = active_id == SKILL_SIMPLE_ID
                    || active_id == SKILL_GENERAL_ID
                    || active_id == SKILL_FULL_ID;
                let imported = skill_created.iter().any(|(id, _)| id == active_id);
                let existing = existing_by_id.contains_key(active_id);
                let mapped = if builtin || imported || existing {
                    Some(active_id.clone())
                } else {
                    None
                };
                let mut mapping = Map::new();
                mapping.insert("macActive".to_string(), Value::String(active_id.clone()));
                mapping.insert("windowsSkillId".to_string(), json!(mapped));
                mapping.insert("applied".to_string(), Value::Bool(false));
                active_mapping = Some(Value::Object(mapping));
            }
            // 库级 Glossary / Inbox / Voiceprints：与会议在同一事务中提交。
            let mut glossary_changed = false;
            for category in &library_plan.glossary.categories_create {
                tx.execute(
                    "INSERT OR IGNORE INTO categories(id,name,builtin) VALUES(?1,?2,0)",
                    (category.id.as_str(), category.name.as_str()),
                )
                .map_err(db_fault)?;
                glossary_changed = true;
            }
            for term in &library_plan.glossary.terms_create {
                let variants = serde_json::to_string(&term.variants).unwrap_or_else(|_| "[]".into());
                let aliases = serde_json::to_string(&term.aliases).unwrap_or_else(|_| "[]".into());
                let confirmed = serde_json::to_string(&term.confirmed).unwrap_or_else(|_| "[]".into());
                tx.execute(
                    "INSERT INTO terms(id,category_id,standard,policy,variants_json,aliases_json,confirmed_json,note) VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",
                    (
                        term.id.as_str(),
                        term.category_id.as_str(),
                        term.standard.as_str(),
                        term.policy.as_str(),
                        variants.as_str(),
                        aliases.as_str(),
                        confirmed.as_str(),
                        term.note.as_str(),
                    ),
                )
                .map_err(db_fault)?;
                glossary_changed = true;
            }
            for term in &library_plan.glossary.terms_update {
                let variants = serde_json::to_string(&term.variants).unwrap_or_else(|_| "[]".into());
                let aliases = serde_json::to_string(&term.aliases).unwrap_or_else(|_| "[]".into());
                let confirmed = serde_json::to_string(&term.confirmed).unwrap_or_else(|_| "[]".into());
                tx.execute(
                    "UPDATE terms SET category_id=?1,variants_json=?2,aliases_json=?3,confirmed_json=?4,note=?5 WHERE id=?6",
                    (
                        term.category_id.as_str(),
                        variants.as_str(),
                        aliases.as_str(),
                        confirmed.as_str(),
                        term.note.as_str(),
                        term.id.as_str(),
                    ),
                )
                .map_err(db_fault)?;
                glossary_changed = true;
            }
            for batch in &library_plan.glossary.batches_create {
                let payload = batch.payload.to_string();
                tx.execute(
                    "INSERT OR IGNORE INTO term_batches(id,state,created_at,payload_json) VALUES(?1,'pending',?2,?3)",
                    (batch.id.as_str(), batch.created_at.as_str(), payload.as_str()),
                )
                .map_err(db_fault)?;
                glossary_changed = true;
            }
            if glossary_changed {
                let _ = crate::glossary::bump_revision(tx, "glossary_rev")?;
            }
            for profile in &library_plan.voiceprints.profiles_create {
                tx.execute(
                    "INSERT INTO profiles(id,name,model_version,verified,consent_at) VALUES(?1,?2,?3,?4,?5)",
                    (
                        profile.id.as_str(),
                        profile.name.as_str(),
                        profile.model_version.as_str(),
                        if profile.verified { 1i64 } else { 0i64 },
                        profile.consent_at.as_str(),
                    ),
                )
                .map_err(db_fault)?;
            }
            for sample in &library_plan.voiceprints.samples_create {
                let protected = crate::ops_voice::protect_vector(&sample.vector)?;
                tx.execute(
                    "INSERT INTO samples(id,profile_id,origin_id,track,start_frame,end_frame,protected_vector,quality) VALUES(?1,?2,?3,?4,?5,?6,?7,NULL)",
                    (
                        sample.id.as_str(),
                        sample.profile_id.as_str(),
                        sample.origin_id.as_str(),
                        sample.track.as_str(),
                        sample.start_frame,
                        sample.end_frame,
                        protected.as_slice(),
                    ),
                )
                .map_err(db_fault)?;
            }
            for consent in &library_plan.voiceprints.consents_create {
                tx.execute(
                    "INSERT OR IGNORE INTO consents(id,purpose,target,scope,at,expires_at,revoked_at) VALUES(?1,'voice',?2,'mac-import',?3,NULL,NULL)",
                    (consent.id.as_str(), consent.target.as_str(), now),
                )
                .map_err(db_fault)?;
            }
            tx.execute(
                "UPDATE journal SET state='committed', metadata_json=?1 WHERE id=?2",
                (meta_for_tx.as_str(), token_owned.as_str()),
            )
            .map_err(db_fault)?;
            let payload = json!({
                "phase": "done",
                "token": token_owned,
                "created": created_for_tx,
                "skipped": skipped_for_tx,
                "conflicts": conflicts_for_tx,
            });
            shengji_store::emit_tx(tx, "migration.changed", None, None, None, None, payload)?;
            Ok(())
        });
        if let Err(e) = tx_result {
            failure = Some(e);
        }
    }

    if let Some(e) = failure {
        for target in placed.iter().rev() {
            let _ = fs::remove_dir_all(target);
        }
        remove_if_exists(&raw_root);
        remove_if_exists(&staging_root);
        let mut failed_meta = meta.clone();
        if let Some(obj) = failed_meta.as_object_mut() {
            obj.insert("error".to_string(), Value::String(e.message.clone()));
            obj.insert("failedAt".to_string(), Value::String(unix_now_iso()));
        }
        let _ = journal_write(
            store,
            token,
            "failed",
            &failed_meta,
            now,
        );
        return Err(e);
    }

    // 提交成功：写报告、收尾 journal、清暂存、消费预检令牌。
    remove_if_exists(&staging_root);
    fs::create_dir_all(&jobs_root).map_err(io_fault)?;
    let done_library = build_library_report(
        &scan.library_source,
        &library_plan,
        options,
        &scan.settings_plan,
        "done",
    );
    let mut report = build_done_report(
        store,
        scan,
        token,
        now,
        &import_plan,
        &done_library,
        options,
    );
    let created_skills: Vec<Value> = skill_created
        .iter()
        .map(|(id, name)| {
            json!({"id": id, "name": name, "origin": "mac-import", "active": false})
        })
        .collect();
    let skipped_skills: Vec<Value> = skill_skipped
        .iter()
        .map(|(id, name, reason)| json!({"id": id, "name": name, "reason": reason}))
        .collect();
    let skills_report = json!({
        "present": skills_plan.present,
        "valid": skills_plan.valid,
        "created": created_skills,
        "skipped": skipped_skills,
        "active": active_mapping,
        "note": "自定义模板导入为未激活 Skill；当前模板不自动改写，用户确认后按 active.windowsSkillId 更新。",
    });
    if let Some(obj) = report.as_object_mut() {
        obj.insert("skills".to_string(), skills_report);
        if skills_plan.present && skills_plan.valid {
            if let Some(summary) = obj
                .get_mut("library")
                .and_then(|l| l.get_mut("summarySettings"))
                .and_then(|s| s.as_object_mut())
            {
                summary.insert("imported".to_string(), Value::Bool(true));
                summary.insert("createdSkills".to_string(), Value::Array(created_skills));
            }
        }
    }
    let _ = write_json_file(&jobs_root.join("report.json"), &report);
    let library_summary = report
        .get("library")
        .cloned()
        .unwrap_or_else(|| done_library.clone());
    let mut done_meta = meta.clone();
    if let Some(obj) = done_meta.as_object_mut() {
        obj.insert("created".to_string(), json!(created_ids));
        obj.insert("finishedAt".to_string(), Value::String(unix_now_iso()));
        obj.insert("library".to_string(), library_summary.clone());
    }
    let _ = journal_write(
        store,
        token,
        "done",
        &done_meta,
        now,
    );
    if from_token {
        let _ = delete_preview(store, token);
    }
    Ok(Migration {
        token: token.to_string(),
        created: created_ids,
        skipped: import_plan.skipped,
        conflicts: import_plan.conflicts,
        library: Some(library_summary),
    })
}

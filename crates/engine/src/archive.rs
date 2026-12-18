//! Markdown archive protocol for Windows (build 66 ObsidianSync /
//! GeneratedMeetingArchive semantics, plus the `[Win]` rules in
//! `docs/specs/archive.md`).
//!
//! The module is split into pure protocol helpers (escaping, timestamps,
//! minutes demotion, todo parsing, filename sanitising, managed-block
//! rendering/parsing) and the file/DB side-effect layer (`sync_meeting`).
//! All protocol text is byte-compatible with the Mac reference fixture; only
//! the explicitly marked `[Win]` rules (Chinese date format, CRLF/BOM/UTF-16
//! preservation, reserved names, no-overwrite moves, status rows) extend it.

use chrono::{DateTime, Datelike, FixedOffset, Local, NaiveDateTime, Timelike, Utc};
use parking_lot::Mutex;
use regex::Regex;
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use shengji_domain::{codes, Archive, Fault, Model, Track};
use shengji_store::{emit_tx, Store};
use std::collections::HashMap;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};
use unicode_segmentation::UnicodeSegmentation;
use uuid::Uuid;

// ---------------------------------------------------------------------------
// Protocol constants
// ---------------------------------------------------------------------------

pub const BEGIN_MARKER: &str = "<!-- 双轨会议逐字稿开始 -->";
pub const END_MARKER: &str = "<!-- 双轨会议逐字稿结束 -->";
pub const TODO_MARKER: &str = "<!-- 声迹待办：以下由你维护，重复同步不会改动 -->";
pub const ATTACHMENT_DIR: &str = "声迹附件";
pub const SHA256_PREFIX: &str = "<!-- sha256 ";
pub const SHA256_SUFFIX: &str = " -->";
pub const MEETING_MARKER_PREFIX: &str = "<!-- 声迹会议 ";
pub const MEETING_MARKER_SUFFIX: &str = " -->";

/// Summary generated from a different transcript than the archived one.
pub const ANALYSIS_NOTE_OTHER_TRANSCRIPT: &str = "以下为此前使用另一份逐字稿生成的纪要。";
/// Summary exists for the selected transcript but is no longer current.
pub const ANALYSIS_NOTE_STALE: &str = "逐字稿、时间轴或纪要设置已更新，以下为上次生成的纪要。";

/// Fine-grained operation codes suggested by `docs/specs/archive.md` §5.1.
pub mod archive_codes {
    pub const NO_TRANSCRIPT: &str = "ARCHIVE_NO_TRANSCRIPT";
    pub const UNWRITABLE: &str = "ARCHIVE_UNWRITABLE";
    pub const ACCESS: &str = "ARCHIVE_ACCESS";
    pub const LOCKED: &str = "ARCHIVE_LOCKED";
    pub const MARKER_MISSING: &str = "ARCHIVE_MARKER_MISSING";
    pub const CHECKSUM_MISMATCH: &str = "ARCHIVE_CHECKSUM_MISMATCH";
    pub const ID_MISMATCH: &str = "ARCHIVE_ID_MISMATCH";
    pub const DUPLICATE_ID: &str = "ARCHIVE_DUPLICATE_ID";
    pub const CONCURRENT_EDIT: &str = "ARCHIVE_CONCURRENT_EDIT";
    pub const TARGET_NOT_FILE: &str = "ARCHIVE_TARGET_NOT_FILE";
    pub const ATTACHMENT_CONFLICT: &str = "ARCHIVE_ATTACHMENT_CONFLICT";
    pub const UNSUPPORTED_ENCODING: &str = "ARCHIVE_UNSUPPORTED_ENCODING";
    pub const IO: &str = "ARCHIVE_IO";
    pub const NO_FOLDER: &str = "ARCHIVE_NO_FOLDER";
    /// Timeline data is corrupt / a note or screenshot record is unusable.
    pub const TIMELINE: &str = "ARCHIVE_TIMELINE";
}

/// Reasons shared with the Mac implementation and the Windows spec table.
pub mod archive_reasons {
    pub const MANUALLY_EDITED: &str = "归档笔记的自动更新区域已被手动修改，原文件已保留。";
    pub const MARKER_MISSING: &str = "Obsidian 中已有同名笔记且同步标记缺失，原文件已保留";
    pub const ID_MISMATCH: &str = "归档中的会议编号不匹配，原文件已保留。";
    pub const DUPLICATE_NOTE: &str = "找到多篇同一会议的归档笔记，请先确认要保留哪一篇。";
    pub const CONCURRENT_EDIT: &str = "归档笔记刚刚被修改，原文件已保留。请重新同步。";
    pub const RENAME_CONCURRENT_EDIT: &str = "归档笔记在改名时被修改，请重新同步。";
    pub const OLD_NOTE_NOT_FILE: &str = "旧归档不是普通文件，请检查归档目录。";
    pub const TARGET_NOT_FILE: &str = "归档位置已有同名的非普通文件。";
    pub const ATTACHMENT_DIFFERENT: &str =
        "归档中已有同名截图且内容不同，原图已保留。请检查声迹附件目录。";
    pub const ATTACHMENT_UNSAFE: &str = "无法安全写入截图，请检查声迹附件目录。";
    pub const SCREENSHOT_MISSING: &str = "找不到时间轴中的截图";
    pub const NOTE_TEXT_MISSING: &str = "找不到时间轴中的文字笔记";
    pub const TIMELINE_CORRUPT: &str = "时间轴记录损坏";
    pub const ENCODING: &str = "归档笔记不是可保留的文本编码，原文件已保留。";
    pub const NO_TRANSCRIPT: &str = "没有可归档的逐字稿。";
    pub const NO_FOLDER: &str = "请先选择归档文件夹。";
    pub const FOLDER_UNAVAILABLE: &str = "归档文件夹不可访问，请重新选择文件夹。";
    pub const LOCKED: &str = "无法锁定会议归档。";
    pub const WRITE_FAILED: &str = "无法写入归档笔记，原文件已保留。";
    pub fn screenshot_missing_at(stamp: &str) -> String {
        format!("没有找到 {stamp} 的截图，请检查会议附件。")
    }
}

// ---------------------------------------------------------------------------
// Public result types
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncStatus {
    Synced,
    Conflict,
    Failed,
}

impl SyncStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            SyncStatus::Synced => "synced",
            SyncStatus::Conflict => "conflict",
            SyncStatus::Failed => "failed",
        }
    }
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "synced" => Some(SyncStatus::Synced),
            "conflict" => Some(SyncStatus::Conflict),
            "failed" => Some(SyncStatus::Failed),
            _ => None,
        }
    }
}

/// An operational archive problem. Conflicts and failures are expressed as
/// `Archive` statuses (archive.md §3.3/§4.4); `Fault` is reserved for protocol
/// errors such as unknown meetings/versions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArchiveProblem {
    pub status: SyncStatus,
    pub code: &'static str,
    pub reason: String,
}

impl ArchiveProblem {
    pub fn conflict(code: &'static str, reason: impl Into<String>) -> Self {
        Self {
            status: SyncStatus::Conflict,
            code,
            reason: reason.into(),
        }
    }
    pub fn failed(code: &'static str, reason: impl Into<String>) -> Self {
        Self {
            status: SyncStatus::Failed,
            code,
            reason: reason.into(),
        }
    }
}

/// Result of [`sync_meeting_detailed`]: the `Archive` returned by the port plus
/// a stable code service/MCP layers can map (e.g. `ARCHIVE_CONFLICT`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncOutcome {
    pub archive: Archive,
    /// `None` for a successful sync; a fine-grained `ARCHIVE_*` code otherwise.
    pub code: Option<&'static str>,
}

impl SyncOutcome {
    pub fn status(&self) -> Option<SyncStatus> {
        SyncStatus::parse(&self.archive.status)
    }
    pub fn is_synced(&self) -> bool {
        self.archive.status == SyncStatus::Synced.as_str()
    }
    pub fn is_conflict(&self) -> bool {
        self.archive.status == SyncStatus::Conflict.as_str()
    }
    pub fn is_failed(&self) -> bool {
        self.archive.status == SyncStatus::Failed.as_str()
    }
    /// Coarse code for MCP error envelopes: every conflict maps to the single
    /// `ARCHIVE_CONFLICT` code, failures keep their specific code.
    pub fn fault_code(&self) -> Option<&'static str> {
        match self.status()? {
            SyncStatus::Synced => None,
            SyncStatus::Conflict => Some(codes::ARCHIVE_CONFLICT),
            SyncStatus::Failed => Some(self.code.unwrap_or(archive_codes::IO)),
        }
    }
    /// Convenience conversion for callers that need a `Fault` (MCP layer).
    pub fn to_fault(&self) -> Option<Fault> {
        let code = self.fault_code()?;
        let message = self
            .archive
            .reason
            .clone()
            .unwrap_or_else(|| "归档同步失败。".to_string());
        let retryable = self.is_failed();
        Some(Fault::new(code, message).retryable(retryable))
    }
}

/// Error returned by the read-only input loader.
#[derive(Debug, Clone, PartialEq)]
pub enum ArchiveLoadError {
    /// Protocol/DB error (unknown meeting/version, malformed id).
    Protocol(Fault),
    /// Operational failure (no transcript, missing screenshot, ...).
    Problem(ArchiveProblem),
}

impl From<Fault> for ArchiveLoadError {
    fn from(value: Fault) -> Self {
        ArchiveLoadError::Protocol(value)
    }
}
impl From<ArchiveProblem> for ArchiveLoadError {
    fn from(value: ArchiveProblem) -> Self {
        ArchiveLoadError::Problem(value)
    }
}

// ---------------------------------------------------------------------------
// Pure protocol helpers
// ---------------------------------------------------------------------------

/// Swift `Character.isNewline` set (CRLF is handled as one newline).
fn is_newline_char(c: char) -> bool {
    matches!(
        c,
        '\n' | '\r' | '\u{000B}' | '\u{000C}' | '\u{0085}' | '\u{2028}' | '\u{2029}'
    )
}

/// `ObsidianSync.markdown()`: newline characters become one space and the
/// listed Markdown punctuation is backslash-escaped.
pub fn markdown_escape(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 8);
    let mut chars = value.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\r' {
            if chars.peek() == Some(&'\n') {
                chars.next();
            }
            out.push(' ');
        } else if is_newline_char(c) {
            out.push(' ');
        } else {
            if matches!(
                c,
                '\\' | '`' | '*' | '_' | '{' | '}' | '[' | ']' | '<' | '>' | '!' | '|' | '#'
            ) {
                out.push('\\');
            }
            out.push(c);
        }
    }
    out
}

/// `ts(sec)`: floor to non-negative seconds, `MM:SS` below one hour and
/// `HH:MM:SS` from one hour on.
pub fn timestamp(seconds: f64) -> String {
    let total = if seconds.is_finite() && seconds > 0.0 {
        seconds.floor() as i64
    } else {
        0
    };
    format_timestamp_seconds(total)
}

/// `ts(ms)` for the millisecond timestamps stored in SQLite.
pub fn timestamp_ms(ms: i64) -> String {
    format_timestamp_seconds(ms.max(0) / 1000)
}

fn format_timestamp_seconds(total: i64) -> String {
    let total = total.max(0);
    let hours = total / 3600;
    let minutes = (total % 3600) / 60;
    let seconds = total % 60;
    if hours > 0 {
        format!("{hours:02}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes:02}:{seconds:02}")
    }
}

/// `normalize_eol(body, LF)`: CRLF→LF; lone CR is left untouched (matching
/// the spec's checksum rule).
pub fn normalize_eol_lf(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\r' && chars.peek() == Some(&'\n') {
            chars.next();
            out.push('\n');
        } else {
            out.push(c);
        }
    }
    out
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

/// SHA-256 of the managed body after LF normalisation (the checksum line and
/// `archives.block_hash`).
pub fn managed_body_sha256(body: &str) -> String {
    sha256_hex(normalize_eol_lf(body).as_bytes())
}

/// Source label used in the metadata line.
pub fn source_label(source: &str) -> String {
    match source {
        "room" => "现场".to_string(),
        "feishu" => "飞书".to_string(),
        "tencent" => "腾讯会议".to_string(),
        "imported" => "导入录音".to_string(),
        other => other.to_string(),
    }
}

/// Track label. Imported meetings label every track as `源录音`.
pub fn track_label(source: &str, track: Track) -> &'static str {
    if source == "imported" {
        return "源录音";
    }
    match track {
        Track::Microphone => "内置麦克风",
        Track::Meeting => "会议声音",
    }
}

/// Model label written under the transcript heading. Note that the domain
/// `Model::label()` uses different (older) wording; the archive protocol keeps
/// the build-66 titles.
pub fn model_label(model: Model) -> &'static str {
    match model {
        Model::SenseVoice => "SenseVoice · 离线多语种",
        Model::FireRed => "FireRedASR2 · 普通话",
        Model::Qwen => "Qwen 3.1 · 百炼云端",
    }
}

/// Parse the stored UTC ISO timestamp (also tolerates offset-less UTC).
pub fn parse_started_at(iso: &str) -> Result<DateTime<FixedOffset>, ArchiveProblem> {
    if let Ok(dt) = DateTime::parse_from_rfc3339(iso) {
        return Ok(dt);
    }
    for fmt in [
        "%Y-%m-%dT%H:%M:%S%.f",
        "%Y-%m-%d %H:%M:%S%.f",
        "%Y-%m-%dT%H:%M:%S",
        "%Y-%m-%d %H:%M:%S",
    ] {
        if let Ok(naive) = NaiveDateTime::parse_from_str(iso, fmt) {
            let utc = FixedOffset::east_opt(0).unwrap();
            return Ok(DateTime::from_naive_utc_and_offset(naive, utc));
        }
    }
    Err(ArchiveProblem::failed(
        archive_codes::ACCESS,
        "会议时间格式不正确，无法归档。",
    ))
}

/// `[Win]` Chinese metadata date: `<YYYY>年<M>月<D>日 <HH>:<mm>` in the given
/// timezone.
pub fn format_started_at(iso: &str, offset: FixedOffset) -> Result<String, ArchiveProblem> {
    let utc = parse_started_at(iso)?;
    let local = utc.with_timezone(&offset);
    Ok(format!(
        "{}年{}月{}日 {:02}:{:02}",
        local.year(),
        local.month(),
        local.day(),
        local.hour(),
        local.minute()
    ))
}

/// Local UTC offset at the meeting's start time (used by the sync entry point;
/// tests call `render_plan` with an explicit offset instead).
pub fn local_offset_at(iso: &str) -> Result<FixedOffset, ArchiveProblem> {
    let utc = parse_started_at(iso)?;
    Ok(*utc.with_timezone(&Local).offset())
}

fn trailing_space_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\s+$").expect("valid trailing-space regex"))
}

fn multi_space_bracket_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\s{2,}\[").expect("valid bracket-space regex"))
}

/// `ObsidianSync.demoted()`: strip trailing whitespace, collapse runs of
/// spaces before `[`, drop the whole `时间轴资料` section, add one `#` to the
/// remaining headings, and trim trailing empty lines.
pub fn demote_minutes(markdown: &str) -> Vec<String> {
    let trailing = trailing_space_regex();
    let brackets = multi_space_bracket_regex();
    let mut skipping = false;
    let mut result: Vec<String> = Vec::new();
    for raw in markdown.split('\n') {
        let trimmed = trailing.replace(raw, "");
        let line = brackets.replace_all(&trimmed, " [").into_owned();
        if line.starts_with('#') {
            skipping = line.contains("时间轴资料");
            if skipping {
                continue;
            }
            result.push(format!("#{line}"));
        } else if !skipping {
            result.push(line);
        }
    }
    while result.last().map(|line| line.is_empty()).unwrap_or(false) {
        result.pop();
    }
    result
}

/// Parse action items from the effective minutes Markdown (`行动项`/`待办`
/// headings). Also handles the `负责人`/`截止` split-bullet merge.
pub fn parse_todos(markdown: Option<&str>) -> Vec<String> {
    let Some(markdown) = markdown else {
        return Vec::new();
    };
    let mut in_actions = false;
    let mut result: Vec<String> = Vec::new();
    for raw in markdown.split('\n') {
        let line = raw.trim();
        if line.starts_with('#') {
            in_actions =
                !line.contains("我的待办") && (line.contains("行动项") || line.contains("待办"));
            continue;
        }
        if !in_actions || !(line.starts_with("- ") || line.starts_with("* ")) {
            continue;
        }
        let item = line[2..].trim();
        if item.is_empty() || item.starts_with("[ ]") || item.starts_with('无') {
            continue;
        }
        let fragment = item.starts_with("负责人") || item.starts_with("截止");
        if fragment {
            if let Some(last) = result.last() {
                if last.starts_with("负责人") || last.starts_with("截止") {
                    let merged = format!("{last}，{item}");
                    *result.last_mut().unwrap() = merged;
                    continue;
                }
            }
        }
        result.push(item.to_string());
    }
    result
}

/// The user-maintained todo block. Never part of the checksum.
pub fn todo_section(todos: &[String], eol: &str) -> String {
    let mut lines: Vec<String> = vec![
        "## 待办".to_string(),
        TODO_MARKER.to_string(),
        String::new(),
    ];
    lines.extend(todos.iter().map(|task| format!("- [ ] {task}")));
    let mut out = lines.join(eol);
    out.push_str(eol);
    out
}

fn append_todo_after(text: &str, todos: &[String], eol: &str) -> String {
    if todos.is_empty() || text.contains(TODO_MARKER) {
        return text.to_string();
    }
    let mut out = text.to_string();
    if !out.ends_with('\n') {
        out.push_str(eol);
    }
    out.push_str(eol);
    out.push_str(&todo_section(todos, eol));
    out
}

// --- File naming (`[Win]` rules in archive.md §3.5) ------------------------

const FILENAME_REPLACEMENTS: &[(char, char)] = &[
    ('/', '／'),
    ('\\', '＼'),
    (':', '：'),
    ('*', '＊'),
    ('?', '？'),
    ('"', '＂'),
    ('<', '＜'),
    ('>', '＞'),
    ('|', '｜'),
    ('#', '＃'),
    ('^', '＾'),
    ('[', '［'),
    (']', '］'),
];

fn is_control_grapheme(grapheme: &str) -> bool {
    grapheme.chars().any(|c| {
        let n = c as u32;
        n <= 0x1F || (0x7F..=0x9F).contains(&n)
    })
}

fn map_title_graphemes(title: &str) -> String {
    let mut name = String::new();
    for grapheme in title.graphemes(true) {
        let mapped: String = if grapheme.chars().count() == 1 {
            let c = grapheme.chars().next().unwrap();
            if let Some((_, replacement)) =
                FILENAME_REPLACEMENTS.iter().find(|(from, _)| *from == c)
            {
                replacement.to_string()
            } else if is_control_grapheme(grapheme) {
                " ".to_string()
            } else {
                grapheme.to_string()
            }
        } else if is_control_grapheme(grapheme) {
            " ".to_string()
        } else {
            grapheme.to_string()
        };
        if name.is_empty() && mapped == "." {
            name.push('．');
        } else {
            name.push_str(&mapped);
        }
    }
    name
}

fn trim_trailing_spaces_dots(name: &str) -> String {
    name.trim_end_matches(|c| c == ' ' || c == '.').to_string()
}

fn is_reserved_device_name(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or("");
    let stem = stem.trim_end_matches(' ');
    let upper = stem.to_ascii_uppercase();
    if upper.is_empty() {
        return false;
    }
    const FIXED: &[&str] = &[
        "CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$", "COM¹", "COM²", "COM³", "LPT¹", "LPT²",
        "LPT³",
    ];
    if FIXED.contains(&upper.as_str()) {
        return true;
    }
    if let Some(rest) = upper
        .strip_prefix("COM")
        .or_else(|| upper.strip_prefix("LPT"))
    {
        if rest.len() == 1 && matches!(rest.as_bytes()[0], b'1'..=b'9') {
            return true;
        }
    }
    false
}

fn truncate_graphemes(name: &str, max_bytes: usize) -> String {
    let mut out = String::new();
    for g in name.graphemes(true) {
        if out.len() + g.len() > max_bytes {
            break;
        }
        out.push_str(g);
    }
    out
}

fn pop_last_grapheme(name: &str) -> String {
    let mut out = String::new();
    for (idx, g) in name.grapheme_indices(true) {
        if idx + g.len() == name.len() {
            out.push_str(&name[..idx]);
            break;
        }
    }
    out
}

/// Sanitised note filename (`noteName(meeting, number)` plus `[Win]` rules),
/// including the `.md` suffix.
pub fn note_file_name(title: &str, number: u32) -> String {
    let suffix = if number <= 1 {
        ".md".to_string()
    } else {
        format!("（{number}）.md")
    };
    let max_name_bytes = 255usize.saturating_sub(suffix.len());
    let trimmed_title = title.trim();
    let mut name = trim_trailing_spaces_dots(&map_title_graphemes(trimmed_title));
    if name.is_empty() {
        name = "会议".to_string();
    }
    if is_reserved_device_name(&name) {
        name.insert(0, '_');
    }
    name = truncate_graphemes(&name, max_name_bytes);
    name = trim_trailing_spaces_dots(&name);
    if name.is_empty() {
        name = "会议".to_string();
    }
    if is_reserved_device_name(&name) {
        name.insert(0, '_');
        while name.len() > max_name_bytes {
            let shorter = pop_last_grapheme(&name);
            if shorter == name {
                break;
            }
            name = shorter;
        }
        name = trim_trailing_spaces_dots(&name);
        if name.is_empty() {
            name = "会议".to_string();
        }
    }
    format!("{name}{suffix}")
}

// --- Segment output text ---------------------------------------------------

/// `textForOutput`: display text plus pending term/amount review suffixes and
/// the old-edit marker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewView {
    pub original: String,
    pub candidates: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EntryKind {
    Screenshot,
    Note,
    Highlight,
}

impl EntryKind {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "screenshot" => Some(EntryKind::Screenshot),
            "note" => Some(EntryKind::Note),
            "highlight" => Some(EntryKind::Highlight),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpeakerView {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SegmentView {
    pub id: String,
    pub ordinal: i64,
    pub track: Track,
    pub start_ms: i64,
    pub end_ms: i64,
    pub raw: String,
    pub glossary_text: Option<String>,
    pub amount_text: Option<String>,
    pub manual_text: Option<String>,
    pub speaker_id: Option<String>,
    pub hidden: bool,
    pub possible_echo: bool,
    pub restored: bool,
    pub prior_edits_need_review: bool,
    pub term_reviews: Vec<ReviewView>,
    pub amount_reviews: Vec<ReviewView>,
}

/// Build `textForOutput` from the effective segment layers.
pub fn segment_text_for_output(segment: &SegmentView) -> String {
    let display = segment
        .manual_text
        .clone()
        .or_else(|| segment.amount_text.clone())
        .or_else(|| segment.glossary_text.clone())
        .unwrap_or_else(|| segment.raw.clone());

    let term_reviews: Vec<&ReviewView> = match &segment.manual_text {
        None => segment.term_reviews.iter().collect(),
        Some(manual) => segment
            .term_reviews
            .iter()
            .filter(|review| {
                let mut candidate_text = manual.clone();
                for candidate in &review.candidates {
                    if candidate != &review.original && candidate.contains(&review.original) {
                        candidate_text = candidate_text.replace(candidate.as_str(), " ");
                    }
                }
                candidate_text.contains(&review.original)
            })
            .collect(),
    };
    let amount_reviews: Vec<&ReviewView> = match &segment.manual_text {
        None => segment.amount_reviews.iter().collect(),
        Some(manual) => segment
            .amount_reviews
            .iter()
            .filter(|review| manual.contains(&review.original))
            .collect(),
    };

    let mut out = display;
    if !term_reviews.is_empty() {
        out.push_str(" 【术语待确认：");
        out.push_str(
            &term_reviews
                .iter()
                .map(|review| review.original.as_str())
                .collect::<Vec<_>>()
                .join("、"),
        );
        out.push('】');
    }
    if !amount_reviews.is_empty() {
        out.push_str(" 【金额待确认：");
        out.push_str(
            &amount_reviews
                .iter()
                .map(|review| review.original.as_str())
                .collect::<Vec<_>>()
                .join("、"),
        );
        out.push('】');
    }
    if segment.prior_edits_need_review && segment.manual_text.is_none() {
        out.push_str(" 【旧稿人工修改待核对】");
    }
    out
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TranscriptView {
    pub doc_id: String,
    pub model: Model,
    pub revision: i64,
    pub speakers: Vec<SpeakerView>,
    pub segments: Vec<SegmentView>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MeetingView {
    /// Canonical uppercase meeting UUID.
    pub id: String,
    pub title: String,
    pub source: String,
    /// UTC ISO-8601 timestamp from `meetings.started_at`.
    pub started_at: String,
    pub duration_ms: i64,
    pub tracks: Vec<Track>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MinutesTaskView {
    pub id: String,
    pub kind: String,
    pub body: String,
    pub owners: Vec<String>,
    pub owner_state: Option<String>,
    pub due_text: Option<String>,
    pub checked: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MinutesEvidenceView {
    pub item_id: String,
    pub ref_: String,
    pub kind: String,
    pub ordinal: i64,
    pub quote: String,
}

/// Effective minutes as archived: `manual_text` wins over the generated body.
/// Tasks/evidence are read for the read-only snapshot but, per archive.md
/// §1.4, the todo block is always parsed from the effective Markdown itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MinutesView {
    pub id: String,
    pub doc_id: String,
    pub revision: i64,
    pub current: bool,
    pub effective_markdown: String,
    pub analysis_note: Option<String>,
    pub tasks: Vec<MinutesTaskView>,
    pub evidence: Vec<MinutesEvidenceView>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttachmentView {
    pub attachment_id: String,
    pub source_path: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntryView {
    pub id: String,
    pub time_ms: i64,
    pub ord: i64,
    pub kind: EntryKind,
    pub text: Option<String>,
    /// Primary attachment first, extra attachments in their final order.
    pub attachments: Vec<AttachmentView>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArchiveInput {
    pub meeting: MeetingView,
    pub transcript: TranscriptView,
    pub minutes: Option<MinutesView>,
    pub entries: Vec<EntryView>,
}

// ---------------------------------------------------------------------------
// Encoding, checksums and the managed block
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Eol {
    Lf,
    CrLf,
}

impl Eol {
    pub fn as_str(self) -> &'static str {
        match self {
            Eol::Lf => "\n",
            Eol::CrLf => "\r\n",
        }
    }
    /// Any CRLF in the file makes the whole managed block use CRLF.
    pub fn detect(text: &str) -> Self {
        if text.contains("\r\n") {
            Eol::CrLf
        } else {
            Eol::Lf
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextEncoding {
    Utf8,
    Utf16Le,
    Utf16Be,
}

/// Decode a note's bytes, preserving the detected encoding and BOM presence.
/// Supported: UTF-8 (with/without BOM), UTF-16LE/BE with BOM.
pub fn decode_note_text(raw: &[u8]) -> Result<(String, TextEncoding, bool), ArchiveProblem> {
    let encoding_error = || {
        ArchiveProblem::conflict(
            archive_codes::UNSUPPORTED_ENCODING,
            archive_reasons::ENCODING,
        )
    };
    // UTF-32 BOMs are explicitly unsupported (and would otherwise be mistaken
    // for UTF-16LE).
    if raw.starts_with(&[0xFF, 0xFE, 0x00, 0x00]) || raw.starts_with(&[0x00, 0x00, 0xFE, 0xFF]) {
        return Err(encoding_error());
    }
    if let Some(rest) = raw.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        let text = std::str::from_utf8(rest).map_err(|_| encoding_error())?;
        return Ok((text.to_string(), TextEncoding::Utf8, true));
    }
    if let Some(rest) = raw.strip_prefix(&[0xFF, 0xFE]) {
        return decode_utf16(rest, true).map(|text| (text, TextEncoding::Utf16Le, true));
    }
    if let Some(rest) = raw.strip_prefix(&[0xFE, 0xFF]) {
        return decode_utf16(rest, false).map(|text| (text, TextEncoding::Utf16Be, true));
    }
    let text = std::str::from_utf8(raw).map_err(|_| encoding_error())?;
    Ok((text.to_string(), TextEncoding::Utf8, false))
}

fn decode_utf16(bytes: &[u8], little_endian: bool) -> Result<String, ArchiveProblem> {
    let encoding_error = || {
        ArchiveProblem::conflict(
            archive_codes::UNSUPPORTED_ENCODING,
            archive_reasons::ENCODING,
        )
    };
    if bytes.len() % 2 != 0 {
        return Err(encoding_error());
    }
    let mut units = Vec::with_capacity(bytes.len() / 2);
    for chunk in bytes.chunks_exact(2) {
        let unit = if little_endian {
            u16::from_le_bytes([chunk[0], chunk[1]])
        } else {
            u16::from_be_bytes([chunk[0], chunk[1]])
        };
        units.push(unit);
    }
    String::from_utf16(&units).map_err(|_| encoding_error())
}

/// Encode text in the file's original encoding/BOM.
pub fn encode_note_text(text: &str, encoding: TextEncoding, bom: bool) -> Vec<u8> {
    match encoding {
        TextEncoding::Utf8 => {
            let mut out = Vec::with_capacity(text.len() + 3);
            if bom {
                out.extend_from_slice(&[0xEF, 0xBB, 0xBF]);
            }
            out.extend_from_slice(text.as_bytes());
            out
        }
        TextEncoding::Utf16Le => {
            let mut out = Vec::with_capacity(text.len() * 2 + 2);
            if bom {
                out.extend_from_slice(&[0xFF, 0xFE]);
            }
            for unit in text.encode_utf16() {
                out.extend_from_slice(&unit.to_le_bytes());
            }
            out
        }
        TextEncoding::Utf16Be => {
            let mut out = Vec::with_capacity(text.len() * 2 + 2);
            if bom {
                out.extend_from_slice(&[0xFE, 0xFF]);
            }
            for unit in text.encode_utf16() {
                out.extend_from_slice(&unit.to_be_bytes());
            }
            out
        }
    }
}

/// Canonical uppercase hyphenated UUID, or `None` for malformed ids.
pub fn canonical_uuid(value: &str) -> Option<String> {
    Uuid::parse_str(value)
        .ok()
        .map(|uuid| uuid.hyphenated().to_string().to_ascii_uppercase())
}

/// Parse a full ID marker line (`<!-- 声迹会议 <UUID> -->`) and return the
/// canonical uppercase UUID.
pub fn parse_id_marker_line(line: &str) -> Option<String> {
    let rest = line.strip_prefix(MEETING_MARKER_PREFIX)?;
    let uuid_part = rest.strip_suffix(MEETING_MARKER_SUFFIX)?;
    if uuid_part.len() != 36 || !uuid_part.is_ascii() {
        return None;
    }
    let uuid = Uuid::parse_str(uuid_part).ok()?;
    if uuid.hyphenated().to_string().len() != 36 {
        return None;
    }
    Some(uuid.hyphenated().to_string().to_ascii_uppercase())
}

/// All well-formed ID markers in the file, in order. Used for candidate
/// discovery (`文件任意位置`) and multi-ID detection.
fn marker_uuids(text: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut search = text;
    while let Some(idx) = search.find(MEETING_MARKER_PREFIX) {
        let after = &search[idx + MEETING_MARKER_PREFIX.len()..];
        let bytes = after.as_bytes();
        if bytes.len() >= 40
            && bytes[..36].iter().all(|b| b.is_ascii())
            && &bytes[36..40] == b" -->"
        {
            if let Ok(text_uuid) = std::str::from_utf8(&bytes[..36]) {
                if let Ok(uuid) = Uuid::parse_str(text_uuid) {
                    found.push(uuid.hyphenated().to_string().to_ascii_uppercase());
                }
            }
        }
        search = &search[idx + MEETING_MARKER_PREFIX.len()..];
    }
    found
}

fn file_contains_meeting_marker(text: &str, canonical_meeting: &str) -> bool {
    marker_uuids(text)
        .iter()
        .any(|uuid| uuid == canonical_meeting)
}

fn parse_sha_line(line: &str) -> Option<String> {
    let rest = line.strip_prefix(SHA256_PREFIX)?;
    let hex_part = rest.strip_suffix(SHA256_SUFFIX)?;
    if hex_part.len() == 64 && hex_part.bytes().all(|b| b.is_ascii_hexdigit()) {
        Some(hex_part.to_ascii_lowercase())
    } else {
        None
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedNote {
    /// Managed body exactly as stored (internal EOL preserved, no trailing EOL
    /// belonging to the `end` marker).
    pub body: String,
    /// Lowercase SHA-256 from the checksum line (validated against the body).
    pub sha256: String,
    pub encoding: TextEncoding,
    pub bom: bool,
    pub eol: Eol,
    /// Decoded text before the begin marker (BOM excluded).
    pub prefix: String,
    /// Decoded text after the end marker.
    pub suffix: String,
}

/// Validate an existing archive note and return its managed block and
/// surrounding text. Every failure is a conflict; the caller must keep the
/// original file untouched.
pub fn parse_note(
    raw: &[u8],
    meeting_id: &str,
    legacy_allowed: bool,
) -> Result<ParsedNote, ArchiveProblem> {
    let canonical_meeting = canonical_uuid(meeting_id).ok_or_else(|| {
        ArchiveProblem::failed(archive_codes::ID_MISMATCH, "会议编号不是有效的 UUID。")
    })?;
    let (text, encoding, bom) = decode_note_text(raw)?;
    let marker_missing = || {
        ArchiveProblem::conflict(
            archive_codes::MARKER_MISSING,
            archive_reasons::MARKER_MISSING,
        )
    };
    let checksum_mismatch = || {
        ArchiveProblem::conflict(
            archive_codes::CHECKSUM_MISMATCH,
            archive_reasons::MANUALLY_EDITED,
        )
    };
    let id_mismatch =
        || ArchiveProblem::conflict(archive_codes::ID_MISMATCH, archive_reasons::ID_MISMATCH);

    if text.matches(BEGIN_MARKER).count() != 1 || text.matches(END_MARKER).count() != 1 {
        return Err(marker_missing());
    }
    let begin_pos = text.find(BEGIN_MARKER).ok_or_else(marker_missing)?;
    let end_pos = text.find(END_MARKER).ok_or_else(marker_missing)?;
    if begin_pos >= end_pos {
        return Err(marker_missing());
    }
    let prefix = text[..begin_pos].to_string();
    let suffix = text[end_pos + END_MARKER.len()..].to_string();
    let inner = &text[begin_pos + BEGIN_MARKER.len()..end_pos];

    // begin + EOL + sha line + EOL + body + EOL + end
    let start_len = if inner.starts_with("\r\n") {
        2
    } else if inner.starts_with('\n') {
        1
    } else {
        return Err(marker_missing());
    };
    let end_len = if inner.ends_with("\r\n") {
        2
    } else if inner.ends_with('\n') {
        1
    } else {
        return Err(marker_missing());
    };
    if inner.len() < start_len + end_len {
        return Err(marker_missing());
    }
    let rest = &inner[start_len..inner.len() - end_len];
    let Some(first_lf) = rest.find('\n') else {
        return Err(marker_missing());
    };
    let mut sha_line = &rest[..first_lf];
    if let Some(stripped) = sha_line.strip_suffix('\r') {
        sha_line = stripped;
    }
    let body = &rest[first_lf + 1..];
    let Some(stored_sha) = parse_sha_line(sha_line) else {
        return Err(checksum_mismatch());
    };
    let computed = managed_body_sha256(body);
    if stored_sha != computed {
        return Err(checksum_mismatch());
    }

    // Meeting identity: the first body line must be our marker. Legacy notes
    // claimed by old file name / DB mapping may omit the marker entirely, but
    // only when the managed block contains no `<!-- 声迹会议 ` literal at all.
    let normalized_body = normalize_eol_lf(body);
    let mut markers: Vec<(usize, String)> = Vec::new();
    for (idx, line) in normalized_body.split('\n').enumerate() {
        if let Some(uuid) = parse_id_marker_line(line) {
            markers.push((idx, uuid));
        }
    }
    if markers.is_empty() {
        let legacy_exception = legacy_allowed && !inner.contains(MEETING_MARKER_PREFIX);
        if !legacy_exception {
            return Err(id_mismatch());
        }
    } else if markers.len() != 1 || markers[0].0 != 0 || markers[0].1 != canonical_meeting {
        return Err(id_mismatch());
    }

    let eol = Eol::detect(&text);
    Ok(ParsedNote {
        body: body.to_string(),
        sha256: stored_sha,
        encoding,
        bom,
        eol,
        prefix,
        suffix,
    })
}

// ---------------------------------------------------------------------------
// Managed-block rendering and plan
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedAttachment {
    /// Path relative to the archive folder, using `/` (no `./` prefix).
    pub relative_path: String,
    pub source_path: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderPlan {
    /// Body lines; joining with the target EOL gives the managed body.
    pub lines: Vec<String>,
    /// Body with LF newlines (the checksum input).
    pub body_lf: String,
    /// `archives.block_hash` / checksum value.
    pub sha256: String,
    /// Tasks parsed from the effective minutes Markdown (new-file todo block).
    pub todo_tasks: Vec<String>,
    /// Screenshot attachments referenced by the managed block, in order.
    pub attachments: Vec<PlannedAttachment>,
}

impl RenderPlan {
    /// Managed block in the requested EOL, without a trailing newline.
    pub fn block_for_eol(&self, eol: Eol) -> String {
        let sep = eol.as_str();
        let body = self.lines.join(sep);
        let sha_line = format!("{SHA256_PREFIX}{}{SHA256_SUFFIX}", self.sha256);
        format!("{BEGIN_MARKER}{sep}{sha_line}{sep}{body}{sep}{END_MARKER}")
    }

    /// Bytes of a brand-new note: UTF-8 without BOM, LF, ending with `\n`.
    pub fn new_file_bytes(&self) -> Vec<u8> {
        let mut text = self.block_for_eol(Eol::Lf);
        text.push('\n');
        if !self.todo_tasks.is_empty() {
            text.push('\n');
            text.push_str(&todo_section(&self.todo_tasks, "\n"));
        }
        text.into_bytes()
    }

    /// Updated full-note bytes for an existing parsed note. Preserves the
    /// file's encoding, BOM and EOL; appends the todo block once if the file
    /// has no todo marker and the effective minutes contain tasks.
    pub fn updated_bytes(&self, parsed: &ParsedNote) -> Vec<u8> {
        let sep = parsed.eol.as_str();
        let block = self.block_for_eol(parsed.eol);
        let mut text =
            String::with_capacity(parsed.prefix.len() + block.len() + parsed.suffix.len() + 64);
        text.push_str(&parsed.prefix);
        text.push_str(&block);
        text.push_str(&parsed.suffix);
        let text = append_todo_after(&text, &self.todo_tasks, sep);
        encode_note_text(&text, parsed.encoding, parsed.bom)
    }
}

fn split_note_paragraphs(text: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\r' {
            if chars.peek() == Some(&'\n') {
                chars.next();
            }
            parts.push(std::mem::take(&mut current));
        } else if is_newline_char(c) {
            parts.push(std::mem::take(&mut current));
        } else {
            current.push(c);
        }
    }
    parts.push(current);
    parts
}

fn push_event_block(
    lines: &mut Vec<String>,
    entry: &EntryView,
    meeting_uuid: &str,
    attachments: &mut Vec<PlannedAttachment>,
) -> Result<(), ArchiveProblem> {
    if entry.time_ms < 0 {
        return Err(ArchiveProblem::failed(
            archive_codes::TIMELINE,
            archive_reasons::TIMELINE_CORRUPT,
        ));
    }
    let stamp = timestamp_ms(entry.time_ms);
    if lines.last().map(|line| !line.is_empty()).unwrap_or(true) {
        lines.push(String::new());
    }
    match entry.kind {
        EntryKind::Screenshot => {
            if entry.attachments.is_empty() {
                return Err(ArchiveProblem::failed(
                    archive_codes::TIMELINE,
                    archive_reasons::screenshot_missing_at(&stamp),
                ));
            }
            let entry_uuid = canonical_uuid(&entry.id).ok_or_else(|| {
                ArchiveProblem::failed(archive_codes::TIMELINE, archive_reasons::TIMELINE_CORRUPT)
            })?;
            lines.push(format!("> `{stamp}` **截图**"));
            lines.push(">".to_string());
            let total = entry.attachments.len();
            for (index, attachment) in entry.attachments.iter().enumerate() {
                let number = index + 1;
                let file_name = if number == 1 {
                    format!("{entry_uuid}.png")
                } else {
                    format!("{entry_uuid}-{number}.png")
                };
                let relative = format!("{ATTACHMENT_DIR}/{meeting_uuid}/{file_name}");
                lines.push(format!("> ![截图 {stamp}](./{relative})"));
                if number < total {
                    lines.push(">".to_string());
                }
                attachments.push(PlannedAttachment {
                    relative_path: relative,
                    source_path: attachment.source_path.clone(),
                });
            }
        }
        EntryKind::Note => {
            let text = entry.text.as_deref().ok_or_else(|| {
                ArchiveProblem::failed(archive_codes::TIMELINE, archive_reasons::NOTE_TEXT_MISSING)
            })?;
            if text.is_empty() {
                return Err(ArchiveProblem::failed(
                    archive_codes::TIMELINE,
                    archive_reasons::NOTE_TEXT_MISSING,
                ));
            }
            lines.push(format!("> `{stamp}` **笔记**"));
            lines.push(">".to_string());
            for paragraph in split_note_paragraphs(text) {
                lines.push(format!("> {}  ", markdown_escape(&paragraph)));
            }
        }
        EntryKind::Highlight => {
            lines.push(format!("> `{stamp}` **⭐ 重点**"));
        }
    }
    lines.push(String::new());
    Ok(())
}

/// Render the managed block, todo list and attachment plan from pure inputs.
/// `offset` is injected so the date formatting is deterministic in tests;
/// `sync_meeting` passes the machine's local offset at `started_at`.
pub fn render_plan(
    input: &ArchiveInput,
    offset: FixedOffset,
) -> Result<RenderPlan, ArchiveProblem> {
    let meeting_uuid = canonical_uuid(&input.meeting.id).ok_or_else(|| {
        ArchiveProblem::failed(archive_codes::ACCESS, "会议编号不是有效的 UUID。")
    })?;
    let date = format_started_at(&input.meeting.started_at, offset)?;
    let source = source_label(&input.meeting.source);
    let duration = timestamp_ms(input.meeting.duration_ms);

    let mut lines: Vec<String> = Vec::new();
    lines.push(format!(
        "{MEETING_MARKER_PREFIX}{meeting_uuid}{MEETING_MARKER_SUFFIX}"
    ));
    lines.push(String::new());
    lines.push(format!("# {}", markdown_escape(&input.meeting.title)));
    lines.push(String::new());
    lines.push(format!("{date} · {source} · {duration}"));
    lines.push(String::new());

    if let Some(minutes) = &input.minutes {
        if !minutes.effective_markdown.trim().is_empty() {
            lines.push("## 会议纪要".to_string());
            lines.push(String::new());
            if let Some(note) = &minutes.analysis_note {
                lines.push(format!("> {note}"));
                lines.push(String::new());
            }
            lines.extend(demote_minutes(&minutes.effective_markdown));
            lines.push(String::new());
        }
    }

    let mut visible: Vec<&SegmentView> = input
        .transcript
        .segments
        .iter()
        .filter(|segment| !segment.hidden)
        .collect();
    visible.sort_by_key(|segment| segment.ordinal);
    let checked = visible
        .iter()
        .any(|segment| segment.glossary_text.is_some() || segment.amount_text.is_some());
    lines.push(if checked {
        "## 校对后逐字稿".to_string()
    } else {
        "## 原声逐字稿".to_string()
    });
    lines.push(String::new());
    lines.push(model_label(input.transcript.model).to_string());
    lines.push(String::new());

    let speaker_names: HashMap<&str, &str> = input
        .transcript
        .speakers
        .iter()
        .map(|speaker| (speaker.id.as_str(), speaker.name.as_str()))
        .collect();

    let mut entries: Vec<&EntryView> = input.entries.iter().collect();
    entries.sort_by(|a, b| {
        a.time_ms
            .cmp(&b.time_ms)
            .then_with(|| a.ord.cmp(&b.ord))
            .then_with(|| a.id.to_uppercase().cmp(&b.id.to_uppercase()))
    });

    let mut planned_attachments: Vec<PlannedAttachment> = Vec::new();
    let mut next_event = 0usize;
    for segment in &visible {
        while next_event < entries.len() && entries[next_event].time_ms < segment.start_ms {
            push_event_block(
                &mut lines,
                entries[next_event],
                &meeting_uuid,
                &mut planned_attachments,
            )?;
            next_event += 1;
        }
        let speaker_name = match segment.speaker_id.as_deref() {
            Some(id) => speaker_names.get(id).copied().unwrap_or("待确认"),
            None => "待确认",
        };
        let track = track_label(&input.meeting.source, segment.track);
        let text = segment_text_for_output(segment);
        lines.push(format!(
            "- `{}` **{}** · {}  {}",
            timestamp_ms(segment.start_ms),
            markdown_escape(speaker_name),
            track,
            markdown_escape(&text)
        ));
    }
    while next_event < entries.len() {
        push_event_block(
            &mut lines,
            entries[next_event],
            &meeting_uuid,
            &mut planned_attachments,
        )?;
        next_event += 1;
    }

    let body_lf = lines.join("\n");
    let sha256 = managed_body_sha256(&body_lf);
    let todo_tasks = parse_todos(
        input
            .minutes
            .as_ref()
            .map(|minutes| minutes.effective_markdown.as_str()),
    );
    Ok(RenderPlan {
        lines,
        body_lf,
        sha256,
        todo_tasks,
        attachments: planned_attachments,
    })
}

// ---------------------------------------------------------------------------
// Path helpers (Windows reparse-point aware)
// ---------------------------------------------------------------------------

fn strip_verbatim(path: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
        return PathBuf::from(format!(r"\\{rest}"));
    }
    if let Some(rest) = text.strip_prefix(r"\\?\") {
        return PathBuf::from(rest);
    }
    path.to_path_buf()
}

/// User-facing absolute path for a directory argument (lexical normalisation,
/// symlinks left as the user chose them).
fn display_dir(archive_dir: &Path) -> PathBuf {
    match std::path::absolute(archive_dir) {
        Ok(abs) => strip_verbatim(&abs),
        Err(_) => strip_verbatim(archive_dir),
    }
}

fn display_for_actual(dir_display: &Path, folder_actual: &Path, actual: &Path) -> PathBuf {
    match actual.strip_prefix(folder_actual) {
        Ok(relative) => dir_display.join(relative),
        Err(_) => strip_verbatim(actual),
    }
}

fn path_to_string(path: &Path) -> String {
    path.to_string_lossy().to_string()
}

#[cfg(windows)]
fn has_reparse_attribute(meta: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    // FILE_ATTRIBUTE_REPARSE_POINT
    meta.file_attributes() & 0x400 != 0
}

#[cfg(not(windows))]
fn has_reparse_attribute(_meta: &fs::Metadata) -> bool {
    false
}

fn is_reparse(meta: &fs::Metadata) -> bool {
    meta.file_type().is_symlink() || has_reparse_attribute(meta)
}

fn is_plain_file(meta: &fs::Metadata) -> bool {
    meta.is_file() && !is_reparse(meta)
}

fn is_plain_dir(meta: &fs::Metadata) -> bool {
    meta.is_dir() && !is_reparse(meta)
}

fn resolve_folder(archive_dir: &Path) -> Result<(PathBuf, PathBuf), ArchiveProblem> {
    if archive_dir.as_os_str().is_empty() {
        return Err(ArchiveProblem::failed(
            archive_codes::NO_FOLDER,
            archive_reasons::NO_FOLDER,
        ));
    }
    let display = display_dir(archive_dir);
    let folder_actual = fs::canonicalize(archive_dir).map_err(|_| {
        ArchiveProblem::failed(archive_codes::ACCESS, archive_reasons::FOLDER_UNAVAILABLE)
    })?;
    let meta = fs::metadata(&folder_actual).map_err(|_| {
        ArchiveProblem::failed(archive_codes::ACCESS, archive_reasons::FOLDER_UNAVAILABLE)
    })?;
    if !meta.is_dir() {
        return Err(ArchiveProblem::failed(
            archive_codes::ACCESS,
            archive_reasons::FOLDER_UNAVAILABLE,
        ));
    }
    // Accessible directory: creating an iterator is enough to surface ACL
    // problems before we take locks or touch any note.
    if fs::read_dir(&folder_actual).is_err() {
        return Err(ArchiveProblem::failed(
            archive_codes::ACCESS,
            archive_reasons::FOLDER_UNAVAILABLE,
        ));
    }
    Ok((folder_actual, display))
}

fn folder_still_same(archive_dir: &Path, expected: &Path) -> bool {
    match fs::canonicalize(archive_dir) {
        Ok(actual) => {
            actual == expected && fs::metadata(&actual).map(|m| m.is_dir()).unwrap_or(false)
        }
        Err(_) => false,
    }
}

fn ensure_plain_dir(parent: &Path, name: &str) -> Result<PathBuf, ArchiveProblem> {
    let dir = parent.join(name);
    let unsafe_dir = || {
        ArchiveProblem::conflict(
            archive_codes::ATTACHMENT_CONFLICT,
            archive_reasons::ATTACHMENT_UNSAFE,
        )
    };
    match fs::symlink_metadata(&dir) {
        Ok(meta) => {
            if is_plain_dir(&meta) {
                Ok(dir)
            } else {
                Err(unsafe_dir())
            }
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => match fs::create_dir(&dir) {
            Ok(()) => Ok(dir),
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
                match fs::symlink_metadata(&dir) {
                    Ok(meta) if is_plain_dir(&meta) => Ok(dir),
                    _ => Err(unsafe_dir()),
                }
            }
            Err(_) => Err(unsafe_dir()),
        },
        Err(_) => Err(unsafe_dir()),
    }
}

/// Check (without creating) the attachment directory chain and return the
/// meeting's attachment directory when it exists.
fn existing_attachment_dir(
    folder_actual: &Path,
    meeting_uuid: &str,
) -> Result<Option<PathBuf>, ArchiveProblem> {
    let unsafe_dir = || {
        ArchiveProblem::conflict(
            archive_codes::ATTACHMENT_CONFLICT,
            archive_reasons::ATTACHMENT_UNSAFE,
        )
    };
    let root = folder_actual.join(ATTACHMENT_DIR);
    match fs::symlink_metadata(&root) {
        Ok(meta) => {
            if !is_plain_dir(&meta) {
                return Err(unsafe_dir());
            }
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(unsafe_dir()),
    }
    let meeting_dir = root.join(meeting_uuid);
    match fs::symlink_metadata(&meeting_dir) {
        Ok(meta) => {
            if is_plain_dir(&meta) {
                Ok(Some(meeting_dir))
            } else {
                Err(unsafe_dir())
            }
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(_) => Err(unsafe_dir()),
    }
}

fn ensure_attachment_dirs(
    folder_actual: &Path,
    meeting_uuid: &str,
) -> Result<PathBuf, ArchiveProblem> {
    let root = ensure_plain_dir(folder_actual, ATTACHMENT_DIR)?;
    ensure_plain_dir(&root, meeting_uuid)
}

fn write_temp_file(folder: &Path, bytes: &[u8]) -> std::io::Result<PathBuf> {
    let path = folder.join(format!(".shengji-archive-{}.tmp", Uuid::new_v4()));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    Ok(path)
}

/// Publish bytes to `target` without ever overwriting an existing file.
/// Uses a hard link from the already-flushed temp file when available and
/// falls back to `create_new` + write on filesystems without hard links.
fn publish_no_overwrite(temp: &Path, target: &Path, bytes: &[u8]) -> std::io::Result<()> {
    match fs::hard_link(temp, target) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => Err(err),
        Err(_) => {
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(target)?;
            file.write_all(bytes)?;
            file.sync_all()?;
            Ok(())
        }
    }
}

/// Removes staged temp files on every exit path.
struct TempFiles {
    paths: Vec<PathBuf>,
}

impl TempFiles {
    fn new() -> Self {
        Self { paths: Vec::new() }
    }
    fn track(&mut self, path: PathBuf) -> PathBuf {
        self.paths.push(path.clone());
        path
    }
    fn forget(&mut self, path: &Path) {
        self.paths.retain(|item| item != path);
    }
}

impl Drop for TempFiles {
    fn drop(&mut self) {
        for path in &self.paths {
            let _ = fs::remove_file(path);
        }
    }
}

// ---------------------------------------------------------------------------
// In-process locks and test hooks
// ---------------------------------------------------------------------------

const LOCK_TIMEOUT: Duration = Duration::from_secs(10);
/// A lock file older than this is treated as left behind by a crashed process.
const STALE_LOCK_AGE: Duration = Duration::from_secs(120);

fn lock_registry() -> &'static Mutex<HashMap<String, Arc<Mutex<()>>>> {
    static REGISTRY: OnceLock<Mutex<HashMap<String, Arc<Mutex<()>>>>> = OnceLock::new();
    REGISTRY.get_or_init(|| Mutex::new(HashMap::new()))
}

fn lock_handle(key: &str) -> Arc<Mutex<()>> {
    let mut registry = lock_registry().lock();
    registry
        .entry(key.to_string())
        .or_insert_with(|| Arc::new(Mutex::new(())))
        .clone()
}

fn meeting_lock_key(canonical_meeting: &str) -> String {
    format!("meeting:{canonical_meeting}")
}

fn folder_lock_key(folder_actual: &Path) -> String {
    let text = path_to_string(folder_actual).to_lowercase();
    format!("folder:{text}")
}

/// Cross-process lock file kept in application data (`<root>/Temp/archive-locks`),
/// never inside the user's archive folder. Removed on drop; stale files from a
/// crashed process are reclaimed after [`STALE_LOCK_AGE`].
struct FileLock {
    path: PathBuf,
}

impl Drop for FileLock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

fn acquire_lock_file(store: &Store, key: &str) -> Result<FileLock, ArchiveProblem> {
    let locked = || ArchiveProblem::failed(archive_codes::LOCKED, archive_reasons::LOCKED);
    let dir = store.root().join("Temp").join("archive-locks");
    fs::create_dir_all(&dir).map_err(|_| locked())?;
    let path = dir.join(format!("{}.lock", sha256_hex(key.as_bytes())));
    let started = Instant::now();
    loop {
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut file) => {
                let _ = writeln!(
                    file,
                    "pid={} at={} key={}",
                    std::process::id(),
                    Utc::now().to_rfc3339(),
                    key
                );
                return Ok(FileLock { path });
            }
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
                let stale = fs::metadata(&path)
                    .and_then(|meta| meta.modified())
                    .ok()
                    .and_then(|modified| modified.elapsed().ok())
                    .map(|age| age > STALE_LOCK_AGE)
                    .unwrap_or(false);
                if stale {
                    let _ = fs::remove_file(&path);
                    continue;
                }
                if started.elapsed() >= LOCK_TIMEOUT {
                    return Err(locked());
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(_) => return Err(locked()),
        }
    }
}

/// Deterministic failure-injection hooks for concurrency/rename tests. Hooks
/// are thread-local so they only affect the sync running on the test thread.
#[doc(hidden)]
pub mod test_hooks {
    use std::cell::RefCell;

    thread_local! {
        static HOOK: RefCell<Option<Box<dyn FnMut(&str)>>> = RefCell::new(None);
    }

    pub fn set(hook: Option<Box<dyn FnMut(&str)>>) {
        HOOK.with(|cell| *cell.borrow_mut() = hook);
    }

    pub fn clear() {
        set(None);
    }

    pub fn run(stage: &str) {
        HOOK.with(|cell| {
            if let Some(hook) = cell.borrow_mut().as_mut() {
                hook(stage);
            }
        });
    }
}

// ---------------------------------------------------------------------------
// Read-only DB snapshot and input loading
// ---------------------------------------------------------------------------

fn db_fault(err: rusqlite::Error) -> Fault {
    Fault::new(codes::INTERNAL, format!("本地数据库错误：{err}"))
}

#[derive(Debug, Clone)]
struct MeetingRow {
    db_id: String,
    canonical_id: String,
    title: String,
    source: String,
    started_at: String,
    duration_ms: i64,
    status: String,
    revision: i64,
}

#[derive(Debug, Clone)]
struct DocRow {
    id: String,
    model: Model,
    revision: i64,
    speakers: Vec<SpeakerView>,
    segments: Vec<SegmentView>,
}

#[derive(Debug, Clone)]
struct MinutesRow {
    id: String,
    doc_id: String,
    revision: i64,
    effective_markdown: String,
    current: bool,
    analysis_note: Option<String>,
    tasks: Vec<MinutesTaskView>,
    evidence: Vec<MinutesEvidenceView>,
}

#[derive(Debug, Clone)]
struct EntryRow {
    id: String,
    time_ms: i64,
    ord: i64,
    kind: String,
    body: Option<String>,
    attachment_id: Option<String>,
}

#[derive(Debug, Clone)]
struct AttachmentRow {
    id: String,
    path: String,
}

#[derive(Debug, Clone)]
#[allow(dead_code)] // snapshot keeps the full mapping row for status queries/tests
struct ArchiveRow {
    path: String,
    block_hash: String,
    synced_rev: i64,
    status: String,
    last_file_hash: Option<String>,
}

#[derive(Debug, Clone)]
struct Snapshot {
    meeting: MeetingRow,
    doc: Option<DocRow>,
    minutes: Option<MinutesRow>,
    entries: Vec<EntryRow>,
    attachments: HashMap<String, AttachmentRow>,
    archive_row: Option<ArchiveRow>,
    tracks: Vec<Track>,
}

fn known_preference_model(conn: &Connection) -> Result<Option<Model>, Fault> {
    let raw: Option<String> = conn
        .query_row(
            "SELECT value_json FROM settings WHERE key='preferences'",
            [],
            |row| row.get(0),
        )
        .optional()
        .map_err(db_fault)?;
    let Some(raw) = raw else {
        return Ok(None);
    };
    let Ok(value) = serde_json::from_str::<Value>(&raw) else {
        return Ok(None);
    };
    Ok(value
        .get("model")
        .and_then(|model| model.as_str())
        .and_then(Model::parse))
}

/// Pick the transcript when `version_id` is absent: the preference model's
/// active non-empty doc first, then `fireRed → senseVoice → qwen`. This is the
/// source fallback order; the previous-archived/queued-model hints are not
/// stored in the current schema, so the preference + source order is used.
fn select_active_doc(
    conn: &Connection,
    meeting_canonical: &str,
) -> Result<Option<(String, Model, i64)>, Fault> {
    let preference = known_preference_model(conn)?;
    let mut order: Vec<Model> = Vec::new();
    if let Some(model) = preference {
        order.push(model);
    }
    for model in [Model::FireRed, Model::SenseVoice, Model::Qwen] {
        if !order.contains(&model) {
            order.push(model);
        }
    }
    for model in order {
        let row: Option<(String, i64)> = conn
            .query_row(
                "SELECT d.id, d.revision FROM docs d
                 WHERE upper(d.meeting_id)=?1 AND d.model=?2 AND d.active=1
                   AND EXISTS (SELECT 1 FROM segments s WHERE s.doc_id=d.id)
                 ORDER BY d.id DESC LIMIT 1",
                params![meeting_canonical, model.as_str()],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()
            .map_err(db_fault)?;
        if let Some((id, revision)) = row {
            return Ok(Some((id, model, revision)));
        }
    }
    Ok(None)
}

fn parse_reviews_from_value(value: &Value) -> Option<Vec<ReviewView>> {
    let array = value.as_array()?;
    let mut out = Vec::new();
    for item in array {
        match item {
            Value::String(original) => out.push(ReviewView {
                original: original.clone(),
                candidates: Vec::new(),
            }),
            Value::Object(object) => {
                let Some(original) = object.get("original").and_then(|v| v.as_str()) else {
                    continue;
                };
                let candidates = object
                    .get("candidates")
                    .and_then(|v| v.as_array())
                    .map(|items| {
                        items
                            .iter()
                            .filter_map(|item| item.as_str().map(|s| s.to_string()))
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default();
                out.push(ReviewView {
                    original: original.to_string(),
                    candidates,
                });
            }
            _ => {}
        }
    }
    Some(out)
}

fn details_reviews(details: &Value, kind: &str) -> Option<Vec<ReviewView>> {
    let (explicit_key, correction_keys): (&str, &[&str]) = if kind == "term" {
        (
            "glossary_reviews",
            &["glossaryCorrection", "glossary_correction"],
        )
    } else {
        ("amount_reviews", &["amountCorrection", "amount_correction"])
    };
    if let Some(value) = details.get(explicit_key).filter(|value| value.is_array()) {
        return parse_reviews_from_value(value);
    }
    for key in correction_keys {
        if let Some(reviews) = details
            .get(*key)
            .and_then(|correction| correction.get("reviews"))
        {
            if let Some(parsed) = parse_reviews_from_value(reviews) {
                return Some(parsed);
            }
        }
    }
    None
}

fn details_prior_flag(details: &Value) -> bool {
    details
        .get("priorEditsNeedReview")
        .and_then(|v| v.as_bool())
        .or_else(|| {
            details
                .get("prior_edits_need_review")
                .and_then(|v| v.as_bool())
        })
        .unwrap_or(false)
}

fn payload_candidates(payload: &str) -> Vec<String> {
    let Ok(value) = serde_json::from_str::<Value>(payload) else {
        return Vec::new();
    };
    let array = value
        .get("candidates")
        .and_then(|v| v.as_array())
        .or_else(|| value.as_array());
    array
        .map(|items| {
            items
                .iter()
                .filter_map(|item| item.as_str().map(|s| s.to_string()))
                .collect()
        })
        .unwrap_or_default()
}

/// Pending `text_reviews` rows grouped by `(segment_id, kind)`, preserving
/// first-seen order and merging duplicate originals into one review.
fn load_pending_reviews(
    conn: &Connection,
    doc_id: &str,
) -> Result<HashMap<(String, String), Vec<ReviewView>>, Fault> {
    let mut stmt = conn
        .prepare(
            "SELECT segment_id, kind, original, candidate, payload_json
             FROM text_reviews WHERE doc_id=?1 AND choice='pending' ORDER BY rowid",
        )
        .map_err(db_fault)?;
    let rows = stmt
        .query_map(params![doc_id], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
            ))
        })
        .map_err(db_fault)?;
    let mut map: HashMap<(String, String), Vec<ReviewView>> = HashMap::new();
    for row in rows {
        let (segment_id, kind, original, candidate, payload) = row.map_err(db_fault)?;
        let kind = match kind.as_str() {
            "term" | "glossary" => "term".to_string(),
            "amount" => "amount".to_string(),
            _ => continue,
        };
        let mut candidates = Vec::new();
        if !candidate.is_empty() {
            candidates.push(candidate);
        }
        for candidate in payload_candidates(&payload) {
            if !candidates.contains(&candidate) {
                candidates.push(candidate);
            }
        }
        let entry = map.entry((segment_id, kind)).or_default();
        if let Some(existing) = entry.iter_mut().find(|item| item.original == original) {
            for candidate in candidates {
                if !existing.candidates.contains(&candidate) {
                    existing.candidates.push(candidate);
                }
            }
        } else {
            entry.push(ReviewView {
                original,
                candidates,
            });
        }
    }
    Ok(map)
}

fn load_segments(conn: &Connection, doc_id: &str) -> Result<Vec<SegmentView>, Fault> {
    let pending_reviews = load_pending_reviews(conn, doc_id)?;
    let mut stmt = conn
        .prepare(
            "SELECT id, ordinal, track, start_ms, end_ms, raw, glossary_text, amount_text,
                    manual_text, speaker_id, speaker_override, needs_review, possible_echo,
                    duplicate, restored, details_json
             FROM segments WHERE doc_id=?1 ORDER BY ordinal",
        )
        .map_err(db_fault)?;
    let rows = stmt
        .query_map(params![doc_id], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, i64>(3)?,
                row.get::<_, i64>(4)?,
                row.get::<_, String>(5)?,
                row.get::<_, Option<String>>(6)?,
                row.get::<_, Option<String>>(7)?,
                row.get::<_, Option<String>>(8)?,
                row.get::<_, Option<String>>(9)?,
                row.get::<_, i64>(10)?,
                row.get::<_, i64>(11)?,
                row.get::<_, i64>(12)?,
                row.get::<_, i64>(13)?,
                row.get::<_, i64>(14)?,
                row.get::<_, String>(15)?,
            ))
        })
        .map_err(db_fault)?;
    let mut out = Vec::new();
    for row in rows {
        let (
            id,
            ordinal,
            track_text,
            start_ms,
            end_ms,
            raw,
            glossary_text,
            amount_text,
            manual_text,
            speaker_id,
            speaker_override,
            needs_review,
            possible_echo,
            duplicate,
            restored,
            details_json,
        ) = row.map_err(db_fault)?;
        let details: Value = serde_json::from_str(&details_json).unwrap_or(Value::Null);
        let hidden = duplicate != 0
            && restored == 0
            && needs_review == 0
            && manual_text.is_none()
            && speaker_override == 0;
        let prior_edits_need_review = needs_review != 0 || details_prior_flag(&details);
        let table_term = pending_reviews.get(&(id.clone(), "term".to_string()));
        let table_amount = pending_reviews.get(&(id.clone(), "amount".to_string()));
        let term_reviews = match table_term {
            Some(reviews) => reviews.clone(),
            None => details_reviews(&details, "term").unwrap_or_default(),
        };
        let amount_reviews = match table_amount {
            Some(reviews) => reviews.clone(),
            None => details_reviews(&details, "amount").unwrap_or_default(),
        };
        out.push(SegmentView {
            id,
            ordinal,
            track: Track::parse(&track_text).unwrap_or(Track::Microphone),
            start_ms,
            end_ms,
            raw,
            glossary_text,
            amount_text,
            manual_text,
            speaker_id,
            hidden,
            possible_echo: possible_echo != 0,
            restored: restored != 0,
            prior_edits_need_review,
            term_reviews,
            amount_reviews,
        });
    }
    Ok(out)
}

fn load_minutes_for(
    conn: &Connection,
    meeting_canonical: &str,
    doc_id: &str,
) -> Result<Option<MinutesRow>, Fault> {
    struct Row {
        id: String,
        doc_id: String,
        revision: i64,
        body: String,
        manual_text: Option<String>,
        active: i64,
    }
    let mut stmt = conn
        .prepare(
            "SELECT id, doc_id, revision, body, manual_text, active
             FROM minutes WHERE upper(meeting_id)=?1 AND doc_id=?2
             ORDER BY active DESC, generated_at DESC, revision DESC",
        )
        .map_err(db_fault)?;
    let rows = stmt
        .query_map(params![meeting_canonical, doc_id], |row| {
            Ok(Row {
                id: row.get(0)?,
                doc_id: row.get(1)?,
                revision: row.get(2)?,
                body: row.get(3)?,
                manual_text: row.get(4)?,
                active: row.get(5)?,
            })
        })
        .map_err(db_fault)?;
    let mut own: Vec<Row> = Vec::new();
    for row in rows {
        own.push(row.map_err(db_fault)?);
    }
    let (row, current, note) = if let Some(row) = own.into_iter().next() {
        let current = row.active != 0;
        let note = if current {
            None
        } else {
            Some(ANALYSIS_NOTE_STALE.to_string())
        };
        (row, current, note)
    } else {
        let backup: Option<Row> = conn
            .query_row(
                "SELECT id, doc_id, revision, body, manual_text, active
                 FROM minutes WHERE upper(meeting_id)=?1 AND doc_id<>?2
                 ORDER BY generated_at DESC, revision DESC LIMIT 1",
                params![meeting_canonical, doc_id],
                |row| {
                    Ok(Row {
                        id: row.get(0)?,
                        doc_id: row.get(1)?,
                        revision: row.get(2)?,
                        body: row.get(3)?,
                        manual_text: row.get(4)?,
                        active: row.get(5)?,
                    })
                },
            )
            .optional()
            .map_err(db_fault)?;
        let Some(row) = backup else {
            return Ok(None);
        };
        (row, false, Some(ANALYSIS_NOTE_OTHER_TRANSCRIPT.to_string()))
    };

    let mut tasks = Vec::new();
    let mut task_stmt = conn
        .prepare(
            "SELECT id, kind, body, owners_json, owner_state, due_text, checked
             FROM results WHERE summary_id=?1 ORDER BY rowid",
        )
        .map_err(db_fault)?;
    let task_rows = task_stmt
        .query_map(params![row.id], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, Option<String>>(4)?,
                row.get::<_, Option<String>>(5)?,
                row.get::<_, i64>(6)?,
            ))
        })
        .map_err(db_fault)?;
    for task in task_rows {
        let (id, kind, body, owners_json, owner_state, due_text, checked) =
            task.map_err(db_fault)?;
        let owners: Vec<String> = serde_json::from_str(&owners_json).unwrap_or_default();
        tasks.push(MinutesTaskView {
            id,
            kind,
            body,
            owners,
            owner_state,
            due_text,
            checked: checked != 0,
        });
    }

    let mut evidence = Vec::new();
    let mut evidence_stmt = conn
        .prepare(
            "SELECT item_id, ref, kind, ordinal, quote
             FROM evidence WHERE summary_id=?1 ORDER BY time_ms, ref",
        )
        .map_err(db_fault)?;
    let evidence_rows = evidence_stmt
        .query_map(params![row.id], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, i64>(3)?,
                row.get::<_, String>(4)?,
            ))
        })
        .map_err(db_fault)?;
    for item in evidence_rows {
        let (item_id, ref_, kind, ordinal, quote) = item.map_err(db_fault)?;
        evidence.push(MinutesEvidenceView {
            item_id,
            ref_,
            kind,
            ordinal,
            quote,
        });
    }

    Ok(Some(MinutesRow {
        id: row.id,
        doc_id: row.doc_id,
        revision: row.revision,
        effective_markdown: row.manual_text.unwrap_or(row.body),
        current,
        analysis_note: note,
        tasks,
        evidence,
    }))
}

fn load_snapshot(
    conn: &Connection,
    meeting_canonical: &str,
    version_canonical: Option<&str>,
) -> Result<Snapshot, Fault> {
    let meeting_row: Option<(String, String, i64, String, String, i64, String, i64)> = conn
        .query_row(
            "SELECT id, title, manual_title, source, started_at, duration_ms, status, revision
             FROM meetings WHERE upper(id)=?1",
            params![meeting_canonical],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                    row.get(5)?,
                    row.get(6)?,
                    row.get(7)?,
                ))
            },
        )
        .optional()
        .map_err(db_fault)?;
    let Some((db_id, title, _manual_title, source, started_at, duration_ms, status, revision)) =
        meeting_row
    else {
        return Err(Fault::new(codes::NOT_FOUND, "找不到这场会议。"));
    };
    if status == "trashed" {
        // Trashed meetings are invisible to readers and must never be updated.
        return Err(Fault::new(codes::NOT_FOUND, "找不到这场会议。"));
    }
    let meeting = MeetingRow {
        db_id,
        canonical_id: meeting_canonical.to_string(),
        title,
        source,
        started_at,
        duration_ms,
        status,
        revision,
    };

    let mut doc: Option<DocRow> = None;
    let selected: Option<(String, Model, i64)> = if let Some(version) = version_canonical {
        let row: Option<(String, String, i64)> = conn
            .query_row(
                "SELECT id, model, revision FROM docs
                 WHERE upper(id)=?1 AND upper(meeting_id)=?2",
                params![version, meeting_canonical],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()
            .map_err(db_fault)?;
        match row {
            Some((id, model_text, revision)) => {
                let model = Model::parse(&model_text).ok_or_else(|| {
                    Fault::new(codes::UNSUPPORTED, "逐字稿模型不受支持，无法归档。")
                })?;
                Some((id, model, revision))
            }
            None => {
                return Err(Fault::new(codes::NOT_FOUND, "没有找到指定的逐字稿版本。"));
            }
        }
    } else {
        select_active_doc(conn, meeting_canonical)?
    };

    if let Some((doc_id, model, revision)) = selected {
        let mut speaker_stmt = conn
            .prepare("SELECT id, name FROM speakers WHERE doc_id=?1 ORDER BY id")
            .map_err(db_fault)?;
        let speaker_rows = speaker_stmt
            .query_map(params![doc_id], |row| {
                Ok(SpeakerView {
                    id: row.get(0)?,
                    name: row.get(1)?,
                })
            })
            .map_err(db_fault)?;
        let mut speakers = Vec::new();
        for speaker in speaker_rows {
            speakers.push(speaker.map_err(db_fault)?);
        }
        let segments = load_segments(conn, &doc_id)?;
        doc = Some(DocRow {
            id: doc_id,
            model,
            revision,
            speakers,
            segments,
        });
    }

    let minutes = if let Some(doc) = &doc {
        load_minutes_for(conn, meeting_canonical, &doc.id)?
    } else {
        None
    };

    let mut entry_stmt = conn
        .prepare(
            "SELECT id, time_ms, ord, kind, body, attachment_id
             FROM entries WHERE upper(meeting_id)=?1 AND removed_at IS NULL
             ORDER BY time_ms, ord, id",
        )
        .map_err(db_fault)?;
    let entry_rows = entry_stmt
        .query_map(params![meeting_canonical], |row| {
            Ok(EntryRow {
                id: row.get(0)?,
                time_ms: row.get(1)?,
                ord: row.get(2)?,
                kind: row.get(3)?,
                body: row.get(4)?,
                attachment_id: row.get(5)?,
            })
        })
        .map_err(db_fault)?;
    let mut entries = Vec::new();
    for entry in entry_rows {
        entries.push(entry.map_err(db_fault)?);
    }

    let mut attachment_stmt = conn
        .prepare("SELECT id, path FROM attachments WHERE upper(meeting_id)=?1")
        .map_err(db_fault)?;
    let attachment_rows = attachment_stmt
        .query_map(params![meeting_canonical], |row| {
            Ok(AttachmentRow {
                id: row.get(0)?,
                path: row.get(1)?,
            })
        })
        .map_err(db_fault)?;
    let mut attachments = HashMap::new();
    for attachment in attachment_rows {
        let attachment = attachment.map_err(db_fault)?;
        attachments.insert(attachment.id.clone(), attachment);
    }

    let mut track_stmt = conn
        .prepare("SELECT track FROM tracks WHERE upper(meeting_id)=?1 ORDER BY track")
        .map_err(db_fault)?;
    let track_rows = track_stmt
        .query_map(params![meeting_canonical], |row| row.get::<_, String>(0))
        .map_err(db_fault)?;
    let mut tracks = Vec::new();
    for track in track_rows {
        if let Some(track) = Track::parse(&track.map_err(db_fault)?) {
            tracks.push(track);
        }
    }

    let archive_row: Option<ArchiveRow> = conn
        .query_row(
            "SELECT path, block_hash, synced_rev, status, last_file_hash
             FROM archives WHERE upper(meeting_id)=?1",
            params![meeting_canonical],
            |row| {
                Ok(ArchiveRow {
                    path: row.get(0)?,
                    block_hash: row.get(1)?,
                    synced_rev: row.get(2)?,
                    status: row.get(3)?,
                    last_file_hash: row.get(4)?,
                })
            },
        )
        .optional()
        .map_err(db_fault)?;

    Ok(Snapshot {
        meeting,
        doc,
        minutes,
        entries,
        attachments,
        archive_row,
        tracks,
    })
}

fn precheck_transcript(snapshot: &Snapshot) -> Option<ArchiveProblem> {
    if snapshot.meeting.status == "active" || snapshot.meeting.status == "saving" {
        return Some(ArchiveProblem::failed(
            archive_codes::NO_TRANSCRIPT,
            archive_reasons::NO_TRANSCRIPT,
        ));
    }
    match &snapshot.doc {
        None => Some(ArchiveProblem::failed(
            archive_codes::NO_TRANSCRIPT,
            archive_reasons::NO_TRANSCRIPT,
        )),
        Some(doc) if doc.segments.is_empty() => Some(ArchiveProblem::failed(
            archive_codes::NO_TRANSCRIPT,
            archive_reasons::NO_TRANSCRIPT,
        )),
        Some(_) => None,
    }
}

fn attachment_source_candidates(
    store: &Store,
    meeting_db_id: &str,
    meeting_canonical: &str,
    entry_id: &str,
    attachment_path: &str,
) -> Vec<PathBuf> {
    let mut candidates = Vec::new();
    let stored = Path::new(attachment_path);
    if stored.is_absolute() {
        candidates.push(stored.to_path_buf());
    } else {
        candidates.push(store.root().join(stored));
    }
    candidates.push(store.entry_png_path(meeting_db_id, entry_id));
    candidates.push(store.entry_png_path(meeting_canonical, entry_id));
    candidates
}

fn resolve_attachment_source(
    store: &Store,
    meeting_db_id: &str,
    meeting_canonical: &str,
    entry_id: &str,
    attachment_path: &str,
) -> Option<PathBuf> {
    attachment_source_candidates(
        store,
        meeting_db_id,
        meeting_canonical,
        entry_id,
        attachment_path,
    )
    .into_iter()
    .find(|candidate| fs::symlink_metadata(candidate).is_ok())
}

/// Build the render input, validating timeline records and screenshot sources
/// (read-only: no directory is created and no file is written).
fn build_input(store: &Store, snapshot: &Snapshot) -> Result<ArchiveInput, ArchiveProblem> {
    if let Some(problem) = precheck_transcript(snapshot) {
        return Err(problem);
    }
    let doc = snapshot.doc.as_ref().ok_or_else(|| {
        ArchiveProblem::failed(archive_codes::NO_TRANSCRIPT, archive_reasons::NO_TRANSCRIPT)
    })?;

    let mut entries = Vec::with_capacity(snapshot.entries.len());
    for entry in &snapshot.entries {
        if entry.time_ms < 0 {
            return Err(ArchiveProblem::failed(
                archive_codes::TIMELINE,
                archive_reasons::TIMELINE_CORRUPT,
            ));
        }
        let kind = EntryKind::parse(&entry.kind).ok_or_else(|| {
            ArchiveProblem::failed(archive_codes::TIMELINE, archive_reasons::TIMELINE_CORRUPT)
        })?;
        let mut attachments = Vec::new();
        let text = match kind {
            EntryKind::Screenshot => {
                let stamp = timestamp_ms(entry.time_ms);
                let attachment_id = entry.attachment_id.as_deref().ok_or_else(|| {
                    ArchiveProblem::failed(
                        archive_codes::TIMELINE,
                        archive_reasons::screenshot_missing_at(&stamp),
                    )
                })?;
                let attachment = snapshot.attachments.get(attachment_id).ok_or_else(|| {
                    ArchiveProblem::failed(
                        archive_codes::TIMELINE,
                        archive_reasons::screenshot_missing_at(&stamp),
                    )
                })?;
                let source = resolve_attachment_source(
                    store,
                    &snapshot.meeting.db_id,
                    &snapshot.meeting.canonical_id,
                    &entry.id,
                    &attachment.path,
                )
                .ok_or_else(|| {
                    ArchiveProblem::failed(
                        archive_codes::TIMELINE,
                        archive_reasons::SCREENSHOT_MISSING,
                    )
                })?;
                let meta = fs::symlink_metadata(&source).map_err(|_| {
                    ArchiveProblem::failed(
                        archive_codes::TIMELINE,
                        archive_reasons::SCREENSHOT_MISSING,
                    )
                })?;
                if !is_plain_file(&meta) {
                    return Err(ArchiveProblem::failed(
                        archive_codes::TIMELINE,
                        archive_reasons::SCREENSHOT_MISSING,
                    ));
                }
                attachments.push(AttachmentView {
                    attachment_id: attachment.id.clone(),
                    source_path: source,
                });
                None
            }
            EntryKind::Note => {
                let body = entry.body.clone().ok_or_else(|| {
                    ArchiveProblem::failed(
                        archive_codes::TIMELINE,
                        archive_reasons::NOTE_TEXT_MISSING,
                    )
                })?;
                if body.is_empty() {
                    return Err(ArchiveProblem::failed(
                        archive_codes::TIMELINE,
                        archive_reasons::NOTE_TEXT_MISSING,
                    ));
                }
                Some(body)
            }
            EntryKind::Highlight => entry.body.clone(),
        };
        entries.push(EntryView {
            id: entry.id.clone(),
            time_ms: entry.time_ms,
            ord: entry.ord,
            kind,
            text,
            attachments,
        });
    }

    let minutes = snapshot.minutes.as_ref().map(|minutes| MinutesView {
        id: minutes.id.clone(),
        doc_id: minutes.doc_id.clone(),
        revision: minutes.revision,
        current: minutes.current,
        effective_markdown: minutes.effective_markdown.clone(),
        analysis_note: minutes.analysis_note.clone(),
        tasks: minutes.tasks.clone(),
        evidence: minutes.evidence.clone(),
    });

    Ok(ArchiveInput {
        meeting: MeetingView {
            id: snapshot.meeting.canonical_id.clone(),
            title: snapshot.meeting.title.clone(),
            source: snapshot.meeting.source.clone(),
            started_at: snapshot.meeting.started_at.clone(),
            duration_ms: snapshot.meeting.duration_ms,
            tracks: snapshot.tracks.clone(),
        },
        transcript: TranscriptView {
            doc_id: doc.id.clone(),
            model: doc.model,
            revision: doc.revision,
            speakers: doc.speakers.clone(),
            segments: doc.segments.clone(),
        },
        minutes,
        entries,
    })
}

/// Read-only loader for pure rendering/preview use. No filesystem writes and
/// no DB changes are performed.
pub fn load_archive_input(
    store: &Store,
    meeting_id: &str,
    version_id: Option<&str>,
) -> Result<ArchiveInput, ArchiveLoadError> {
    let canonical = canonical_uuid(meeting_id).ok_or_else(|| {
        ArchiveLoadError::Protocol(Fault::new(codes::INVALID_REQUEST, "会议编号格式不正确。"))
    })?;
    let version = match version_id {
        Some(value) => Some(canonical_uuid(value).ok_or_else(|| {
            ArchiveLoadError::Protocol(Fault::new(
                codes::INVALID_REQUEST,
                "逐字稿版本编号格式不正确。",
            ))
        })?),
        None => None,
    };
    let snapshot = store
        .read(|conn| load_snapshot(conn, &canonical, version.as_deref()))
        .map_err(ArchiveLoadError::Protocol)?;
    build_input(store, &snapshot).map_err(ArchiveLoadError::Problem)
}

// ---------------------------------------------------------------------------
// Finding the existing note for a meeting
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
struct Candidate {
    /// Real path under the canonical archive folder.
    actual: PathBuf,
    /// User-facing path under the configured folder.
    display: PathBuf,
    from_old_name: bool,
    from_mapping: bool,
}

struct CandidateFailure {
    problem: ArchiveProblem,
    path: Option<PathBuf>,
}

fn is_legacy_file_name(name: &str, meeting_canonical: &str) -> bool {
    if !name.starts_with("会议 ") {
        return false;
    }
    let lower = name.to_lowercase();
    let suffix = format!(" {}.md", meeting_canonical.to_lowercase());
    lower.len() >= "会议 ".len() + suffix.len() && lower.ends_with(&suffix)
}

fn candidate_is_legacy_for_meeting(text: &str, meeting_canonical: &str) -> bool {
    file_contains_meeting_marker(text, meeting_canonical)
}

fn resolve_mapping_file(
    folder_actual: &Path,
    dir_display: &Path,
    mapping_path: &str,
) -> Option<(String, PathBuf)> {
    if mapping_path.is_empty() {
        return None;
    }
    let stored = Path::new(mapping_path);
    let mut tries = Vec::new();
    if stored.is_absolute() {
        tries.push(stored.to_path_buf());
    } else {
        tries.push(dir_display.join(stored));
        tries.push(folder_actual.join(stored));
    }
    for candidate in tries {
        if fs::symlink_metadata(&candidate).is_err() {
            continue;
        }
        let Some(parent) = candidate.parent() else {
            continue;
        };
        let Ok(parent_actual) = fs::canonicalize(parent) else {
            continue;
        };
        if parent_actual != folder_actual {
            continue;
        }
        let Some(file_name) = candidate.file_name() else {
            continue;
        };
        return Some((file_name.to_string_lossy().to_string(), candidate));
    }
    None
}

/// Candidate sources (archive.md §3.1): DB mapping, embedded meeting marker
/// anywhere in the file, and the legacy `会议 <title> <UUID>.md` filename.
/// Same-name files belonging to other meetings are never candidates.
fn find_candidates(
    folder_actual: &Path,
    dir_display: &Path,
    meeting_canonical: &str,
    mapping_path: Option<&str>,
) -> Result<Vec<Candidate>, CandidateFailure> {
    let mapping =
        mapping_path.and_then(|raw| resolve_mapping_file(folder_actual, dir_display, raw));
    let mapping_lower = mapping
        .as_ref()
        .map(|(name, _)| name.to_lowercase())
        .unwrap_or_default();
    let mut mapping_consumed = false;

    let read_dir = fs::read_dir(folder_actual).map_err(|_| CandidateFailure {
        problem: ArchiveProblem::failed(archive_codes::ACCESS, archive_reasons::FOLDER_UNAVAILABLE),
        path: None,
    })?;
    let mut found: HashMap<String, Candidate> = HashMap::new();
    for item in read_dir {
        let item = item.map_err(|_| CandidateFailure {
            problem: ArchiveProblem::failed(
                archive_codes::ACCESS,
                archive_reasons::FOLDER_UNAVAILABLE,
            ),
            path: None,
        })?;
        let path = item.path();
        let Some(name_os) = path.file_name() else {
            continue;
        };
        let name = name_os.to_string_lossy().to_string();
        let lower = name.to_lowercase();
        let is_md = path
            .extension()
            .map(|ext| ext.to_string_lossy().eq_ignore_ascii_case("md"))
            .unwrap_or(false);
        let old_name = is_md && is_legacy_file_name(&name, meeting_canonical);
        let mapping_hit = !mapping_lower.is_empty() && mapping_lower == lower;
        if !is_md && !mapping_hit && !old_name {
            continue;
        }
        let display = dir_display.join(&name);
        let meta = match fs::symlink_metadata(&path) {
            Ok(meta) => meta,
            Err(_) => {
                if mapping_hit || old_name {
                    return Err(CandidateFailure {
                        problem: ArchiveProblem::failed(
                            archive_codes::ACCESS,
                            archive_reasons::FOLDER_UNAVAILABLE,
                        ),
                        path: Some(display),
                    });
                }
                continue;
            }
        };
        let regular = is_plain_file(&meta);
        let mut from_id = false;
        if regular || is_md || mapping_hit {
            // A non-regular candidate (e.g. a directory named `*.md`) is
            // reported as a conflict below; an unreadable mapped file is
            // reported by the parse step, so read errors do not short-circuit
            // candidate classification here.
            if let Ok(bytes) = fs::read(&path) {
                if let Ok((text, _, _)) = decode_note_text(&bytes) {
                    from_id = candidate_is_legacy_for_meeting(&text, meeting_canonical);
                }
            }
        }
        if !(old_name || mapping_hit || from_id) {
            continue;
        }
        if !regular {
            let problem = if old_name {
                ArchiveProblem::conflict(
                    archive_codes::TARGET_NOT_FILE,
                    archive_reasons::OLD_NOTE_NOT_FILE,
                )
            } else {
                ArchiveProblem::conflict(
                    archive_codes::TARGET_NOT_FILE,
                    archive_reasons::TARGET_NOT_FILE,
                )
            };
            // The path is not a note file, so it is not reported as
            // `Archive.path`; the reason tells the user what to check.
            return Err(CandidateFailure {
                problem,
                path: None,
            });
        }
        if mapping_hit {
            mapping_consumed = true;
        }
        found.insert(
            lower,
            Candidate {
                actual: path,
                display,
                from_old_name: old_name,
                from_mapping: mapping_hit,
            },
        );
    }

    // Normally the mapping file is enumerated above. Handle the rare case
    // where it exists but was not returned by read_dir (e.g. a transient
    // enumeration failure) so a DB-mapped note is never silently duplicated.
    if let Some((mapping_name, _)) = &mapping {
        if !mapping_consumed {
            let lower = mapping_name.to_lowercase();
            if !found.contains_key(&lower) {
                let actual = folder_actual.join(mapping_name);
                if fs::symlink_metadata(&actual).is_ok() {
                    let display = dir_display.join(mapping_name);
                    let meta = fs::symlink_metadata(&actual).map_err(|_| CandidateFailure {
                        problem: ArchiveProblem::failed(
                            archive_codes::ACCESS,
                            archive_reasons::FOLDER_UNAVAILABLE,
                        ),
                        path: Some(display.clone()),
                    })?;
                    if !is_plain_file(&meta) {
                        return Err(CandidateFailure {
                            problem: ArchiveProblem::conflict(
                                archive_codes::TARGET_NOT_FILE,
                                archive_reasons::TARGET_NOT_FILE,
                            ),
                            path: None,
                        });
                    }
                    found.insert(
                        lower,
                        Candidate {
                            actual,
                            display,
                            from_old_name: false,
                            from_mapping: true,
                        },
                    );
                }
            }
        }
    }

    Ok(found.into_values().collect())
}

fn choose_note_path(
    folder_actual: &Path,
    title: &str,
    source_actual: Option<&Path>,
) -> Result<PathBuf, ArchiveProblem> {
    let old_lower = source_actual
        .and_then(|path| path.file_name())
        .map(|name| name.to_string_lossy().to_lowercase());
    for number in 1u32..=100_000 {
        let name = note_file_name(title, number);
        let candidate = folder_actual.join(&name);
        if let Some(old) = &old_lower {
            if old == &name.to_lowercase() {
                return Ok(candidate);
            }
        }
        if fs::symlink_metadata(&candidate).is_err() {
            return Ok(candidate);
        }
    }
    Err(ArchiveProblem::failed(
        archive_codes::IO,
        archive_reasons::WRITE_FAILED,
    ))
}

fn restore_bytes(target: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let folder = target.parent().unwrap_or_else(|| Path::new("."));
    let temp = write_temp_file(folder, bytes)?;
    match fs::rename(&temp, target) {
        Ok(()) => Ok(()),
        Err(err) => {
            let _ = fs::remove_file(&temp);
            Err(err)
        }
    }
}

fn backup_for_rename(
    store: &Store,
    meeting_canonical: &str,
    old_name: &str,
    bytes: &[u8],
) -> Result<PathBuf, ArchiveProblem> {
    let dir = store.backups_dir().join("archive").join(meeting_canonical);
    fs::create_dir_all(&dir)
        .map_err(|_| ArchiveProblem::failed(archive_codes::IO, archive_reasons::WRITE_FAILED))?;
    let stamp = Utc::now().format("%Y%m%dT%H%M%S%.3fZ").to_string();
    let mut path = dir.join(format!("{stamp}-{old_name}"));
    let mut counter = 1u32;
    while fs::symlink_metadata(&path).is_ok() {
        path = dir.join(format!("{stamp}-{counter}-{old_name}"));
        counter += 1;
        if counter > 1000 {
            break;
        }
    }
    fs::write(&path, bytes)
        .map_err(|_| ArchiveProblem::failed(archive_codes::IO, archive_reasons::WRITE_FAILED))?;
    Ok(path)
}

// ---------------------------------------------------------------------------
// Status rows and events for conflict/failed outcomes
// ---------------------------------------------------------------------------

/// `archive.changed` payload. archive.md §4.3 names `{meetingId?, archive}`,
/// while the desktop event handler consumes the `Archive` fields directly from
/// the payload (as the fixture backend does). Both shapes are emitted: the
/// archive fields are flattened at the top level and repeated under `archive`;
/// `meetingId` is also carried by the event envelope.
fn archive_event_payload(meeting_id: &str, archive: &Archive) -> Value {
    let nested = serde_json::to_value(archive).unwrap_or(Value::Null);
    let mut payload = nested.clone();
    if let Some(object) = payload.as_object_mut() {
        object.insert("meetingId".to_string(), json!(meeting_id));
        object.insert("archive".to_string(), nested);
    }
    payload
}

fn record_unsuccessful(
    store: &Store,
    snapshot: &Snapshot,
    dir_display: &Path,
    source_display: Option<&Path>,
    block_hash: Option<&str>,
    file_hash: Option<&str>,
    problem: ArchiveProblem,
) -> Result<SyncOutcome, Fault> {
    let existing = snapshot.archive_row.as_ref();
    let source_string = source_display.map(path_to_string);
    let archive_path: Option<String> = source_string.clone().or_else(|| {
        existing.and_then(|row| {
            let stored = Path::new(&row.path);
            match fs::symlink_metadata(stored) {
                Ok(meta) if is_plain_file(&meta) => Some(path_to_string(&strip_verbatim(stored))),
                _ => None,
            }
        })
    });
    let archive = Archive {
        directory: path_to_string(dir_display),
        path: archive_path,
        status: problem.status.as_str().to_string(),
        reason: Some(problem.reason.clone()),
    };
    let meeting_db_id = snapshot.meeting.db_id.clone();
    let revision = snapshot.meeting.revision.max(0) as u64;
    let payload = archive_event_payload(&meeting_db_id, &archive);
    let status = problem.status.as_str().to_string();
    let stored_path = source_string.or_else(|| existing.map(|row| row.path.clone()));
    let is_existing = existing.is_some();
    let insert_block_hash = block_hash.unwrap_or("").to_string();
    let insert_file_hash = file_hash.map(|value| value.to_string());
    let meeting_for_tx = meeting_db_id.clone();
    store.tx(|tx| {
        if is_existing {
            if let Some(path) = &stored_path {
                tx.execute(
                    "UPDATE archives SET status=?1, path=?2 WHERE meeting_id=?3",
                    params![status, path, meeting_for_tx],
                )
                .map_err(db_fault)?;
            } else {
                tx.execute(
                    "UPDATE archives SET status=?1 WHERE meeting_id=?2",
                    params![status, meeting_for_tx],
                )
                .map_err(db_fault)?;
            }
        } else if let Some(path) = &stored_path {
            tx.execute(
                "INSERT INTO archives(meeting_id,path,block_hash,synced_rev,status,last_file_hash)
                 VALUES(?1,?2,?3,0,?4,?5)",
                params![
                    meeting_for_tx,
                    path,
                    insert_block_hash,
                    status,
                    insert_file_hash
                ],
            )
            .map_err(db_fault)?;
        }
        emit_tx(
            tx,
            "archive.changed",
            Some(&meeting_for_tx),
            None,
            None,
            Some(revision),
            payload,
        )?;
        Ok(())
    })?;
    Ok(SyncOutcome {
        archive,
        code: Some(problem.code),
    })
}

fn lock_failed_outcome(dir_display: &Path, snapshot: &Snapshot) -> SyncOutcome {
    let path = snapshot.archive_row.as_ref().and_then(|row| {
        let stored = Path::new(&row.path);
        match fs::symlink_metadata(stored) {
            Ok(meta) if is_plain_file(&meta) => Some(path_to_string(&strip_verbatim(stored))),
            _ => None,
        }
    });
    SyncOutcome {
        archive: Archive {
            directory: path_to_string(dir_display),
            path,
            status: SyncStatus::Failed.as_str().to_string(),
            reason: Some(archive_reasons::LOCKED.to_string()),
        },
        code: Some(archive_codes::LOCKED),
    }
}

// ---------------------------------------------------------------------------
// Sync entry points
// ---------------------------------------------------------------------------

struct SourceState {
    candidate: Candidate,
    raw: Vec<u8>,
    file_hash: String,
    parsed: ParsedNote,
}

struct StagedAttachment {
    file_name: String,
    bytes: Vec<u8>,
    temp: Option<PathBuf>,
}

/// Synchronize one meeting's archive. Operational conflicts/failures are
/// returned as `Ok(Archive { status: "conflict" | "failed", .. })`; only
/// protocol errors (malformed ids, unknown meeting/version) are `Err(Fault)`.
/// Use [`sync_meeting_detailed`] to also receive a stable `ARCHIVE_*` code.
pub fn sync_meeting(
    store: &Store,
    archive_dir: &Path,
    meeting_id: &str,
    version_id: Option<&str>,
) -> Result<Archive, Fault> {
    sync_meeting_detailed(store, archive_dir, meeting_id, version_id).map(|outcome| outcome.archive)
}

/// Same as [`sync_meeting`] but keeps the fine-grained outcome code for
/// service/MCP error mapping.
pub fn sync_meeting_detailed(
    store: &Store,
    archive_dir: &Path,
    meeting_id: &str,
    version_id: Option<&str>,
) -> Result<SyncOutcome, Fault> {
    let canonical = canonical_uuid(meeting_id)
        .ok_or_else(|| Fault::new(codes::INVALID_REQUEST, "会议编号格式不正确。"))?;
    let version = match version_id {
        Some(value) => Some(
            canonical_uuid(value)
                .ok_or_else(|| Fault::new(codes::INVALID_REQUEST, "逐字稿版本编号格式不正确。"))?,
        ),
        None => None,
    };
    let dir_display = display_dir(archive_dir);

    // Protocol checks first: unknown meeting/version must surface as Faults
    // regardless of the folder state.
    let pre = store.read(|conn| load_snapshot(conn, &canonical, version.as_deref()))?;
    if let Some(problem) = precheck_transcript(&pre) {
        return record_unsuccessful(store, &pre, &dir_display, None, None, None, problem);
    }

    let (folder_actual, _resolved_display) = match resolve_folder(archive_dir) {
        Ok(value) => value,
        Err(problem) => {
            return record_unsuccessful(store, &pre, &dir_display, None, None, None, problem);
        }
    };

    // Serialize per meeting, then per archive directory. The order is always
    // meeting → folder, so two meetings sharing a folder cannot deadlock.
    let meeting_lock = lock_handle(&meeting_lock_key(&canonical));
    let _meeting_guard = match meeting_lock.try_lock_for(LOCK_TIMEOUT) {
        Some(guard) => guard,
        None => return Ok(lock_failed_outcome(&dir_display, &pre)),
    };
    let folder_lock = lock_handle(&folder_lock_key(&folder_actual));
    let _folder_guard = match folder_lock.try_lock_for(LOCK_TIMEOUT) {
        Some(guard) => guard,
        None => return Ok(lock_failed_outcome(&dir_display, &pre)),
    };

    // Cross-process locks are files under application data, never in the
    // user's vault. They are removed on drop; stale files are reclaimed.
    let _meeting_file_lock = match acquire_lock_file(store, &meeting_lock_key(&canonical)) {
        Ok(lock) => lock,
        Err(_) => return Ok(lock_failed_outcome(&dir_display, &pre)),
    };
    let _folder_file_lock = match acquire_lock_file(store, &folder_lock_key(&folder_actual)) {
        Ok(lock) => lock,
        Err(_) => return Ok(lock_failed_outcome(&dir_display, &pre)),
    };

    // Reload under the locks so the write reflects the latest committed data.
    let snapshot = store.read(|conn| load_snapshot(conn, &canonical, version.as_deref()))?;
    if let Some(problem) = precheck_transcript(&snapshot) {
        return record_unsuccessful(store, &snapshot, &dir_display, None, None, None, problem);
    }
    let input = match build_input(store, &snapshot) {
        Ok(input) => input,
        Err(problem) => {
            return record_unsuccessful(store, &snapshot, &dir_display, None, None, None, problem);
        }
    };

    // 1. Locate the existing note (read-only) and validate its managed block.
    let mapping_path = snapshot.archive_row.as_ref().map(|row| row.path.as_str());
    let candidates = match find_candidates(&folder_actual, &dir_display, &canonical, mapping_path) {
        Ok(candidates) => candidates,
        Err(failure) => {
            return record_unsuccessful(
                store,
                &snapshot,
                &dir_display,
                failure.path.as_deref(),
                None,
                None,
                failure.problem,
            );
        }
    };
    if candidates.len() > 1 {
        let mapped = candidates
            .iter()
            .find(|candidate| candidate.from_mapping)
            .map(|candidate| candidate.display.clone());
        let problem =
            ArchiveProblem::conflict(archive_codes::DUPLICATE_ID, archive_reasons::DUPLICATE_NOTE);
        return record_unsuccessful(
            store,
            &snapshot,
            &dir_display,
            mapped.as_deref(),
            None,
            None,
            problem,
        );
    }

    let source: Option<SourceState> = match candidates.into_iter().next() {
        None => None,
        Some(candidate) => {
            let meta = match fs::symlink_metadata(&candidate.actual) {
                Ok(meta) => meta,
                Err(_) => {
                    let problem = ArchiveProblem::failed(
                        archive_codes::ACCESS,
                        archive_reasons::FOLDER_UNAVAILABLE,
                    );
                    return record_unsuccessful(
                        store,
                        &snapshot,
                        &dir_display,
                        Some(&candidate.display),
                        None,
                        None,
                        problem,
                    );
                }
            };
            if !is_plain_file(&meta) {
                let problem = if candidate.from_old_name {
                    ArchiveProblem::conflict(
                        archive_codes::TARGET_NOT_FILE,
                        archive_reasons::OLD_NOTE_NOT_FILE,
                    )
                } else {
                    ArchiveProblem::conflict(
                        archive_codes::TARGET_NOT_FILE,
                        archive_reasons::TARGET_NOT_FILE,
                    )
                };
                return record_unsuccessful(
                    store,
                    &snapshot,
                    &dir_display,
                    None,
                    None,
                    None,
                    problem,
                );
            }
            let raw = match fs::read(&candidate.actual) {
                Ok(raw) => raw,
                Err(_) => {
                    let problem = ArchiveProblem::failed(
                        archive_codes::ACCESS,
                        archive_reasons::FOLDER_UNAVAILABLE,
                    );
                    return record_unsuccessful(
                        store,
                        &snapshot,
                        &dir_display,
                        Some(&candidate.display),
                        None,
                        None,
                        problem,
                    );
                }
            };
            let file_hash = sha256_hex(&raw);
            match parse_note(
                &raw,
                &canonical,
                candidate.from_old_name || candidate.from_mapping,
            ) {
                Ok(parsed) => Some(SourceState {
                    candidate,
                    raw,
                    file_hash,
                    parsed,
                }),
                Err(problem) => {
                    return record_unsuccessful(
                        store,
                        &snapshot,
                        &dir_display,
                        Some(&candidate.display),
                        None,
                        Some(&file_hash),
                        problem,
                    );
                }
            }
        }
    };

    let source_display: Option<PathBuf> =
        source.as_ref().map(|item| item.candidate.display.clone());
    let source_block: Option<String> = source.as_ref().map(|item| item.parsed.sha256.clone());
    let source_file_hash: Option<String> = source.as_ref().map(|item| item.file_hash.clone());

    // 2. Render the managed block and attachment plan from the snapshot.
    let offset = match local_offset_at(&input.meeting.started_at) {
        Ok(offset) => offset,
        Err(problem) => {
            return record_unsuccessful(
                store,
                &snapshot,
                &dir_display,
                source_display.as_deref(),
                source_block.as_deref(),
                source_file_hash.as_deref(),
                problem,
            );
        }
    };
    let plan = match render_plan(&input, offset) {
        Ok(plan) => plan,
        Err(problem) => {
            return record_unsuccessful(
                store,
                &snapshot,
                &dir_display,
                source_display.as_deref(),
                source_block.as_deref(),
                source_file_hash.as_deref(),
                problem,
            );
        }
    };

    // 3. Decide the target filename before attaching anything.
    let mut target_actual: Option<PathBuf> = None;
    let mut target_display: Option<PathBuf> = None;
    if let Some(src) = &source {
        match choose_note_path(
            &folder_actual,
            &input.meeting.title,
            Some(&src.candidate.actual),
        ) {
            Ok(actual) => {
                target_display = Some(display_for_actual(&dir_display, &folder_actual, &actual));
                target_actual = Some(actual);
            }
            Err(problem) => {
                return record_unsuccessful(
                    store,
                    &snapshot,
                    &dir_display,
                    source_display.as_deref(),
                    source_block.as_deref(),
                    source_file_hash.as_deref(),
                    problem,
                );
            }
        }
    }

    // 4. Compute the new full-note bytes and sanity-check them before writing.
    let (new_bytes, unchanged) = match &source {
        Some(src) => {
            let bytes = plan.updated_bytes(&src.parsed);
            let same = bytes == src.raw;
            (bytes, same)
        }
        None => (plan.new_file_bytes(), false),
    };
    match parse_note(&new_bytes, &canonical, false) {
        Ok(parsed) if parsed.sha256 == plan.sha256 => {}
        _ => {
            let problem = ArchiveProblem::failed(archive_codes::IO, archive_reasons::WRITE_FAILED);
            return record_unsuccessful(
                store,
                &snapshot,
                &dir_display,
                source_display.as_deref(),
                Some(&plan.sha256),
                Some(&sha256_hex(&new_bytes)),
                problem,
            );
        }
    }

    let moved = match (&source, &target_actual) {
        (Some(src), Some(target)) => src.candidate.actual.file_name() != target.file_name(),
        _ => false,
    };

    // 5. Validate attachment targets and stage missing bytes to temp files.
    let mut temps = TempFiles::new();
    let mut staged: Vec<StagedAttachment> = Vec::new();
    if !plan.attachments.is_empty() {
        let existing_dir = match existing_attachment_dir(&folder_actual, &canonical) {
            Ok(dir) => dir,
            Err(problem) => {
                return record_unsuccessful(
                    store,
                    &snapshot,
                    &dir_display,
                    source_display.as_deref(),
                    source_block.as_deref(),
                    source_file_hash.as_deref(),
                    problem,
                );
            }
        };
        for attachment in &plan.attachments {
            let parts: Vec<&str> = attachment.relative_path.split('/').collect();
            let valid = parts.len() == 3
                && parts[0] == ATTACHMENT_DIR
                && parts[1] == canonical
                && !parts[2].is_empty()
                && !parts[2].contains('\\')
                && parts[2] != "."
                && parts[2] != "..";
            if !valid {
                let problem =
                    ArchiveProblem::failed(archive_codes::IO, archive_reasons::WRITE_FAILED);
                return record_unsuccessful(
                    store,
                    &snapshot,
                    &dir_display,
                    source_display.as_deref(),
                    source_block.as_deref(),
                    source_file_hash.as_deref(),
                    problem,
                );
            }
            let file_name = parts[2].to_string();
            let source_meta = match fs::symlink_metadata(&attachment.source_path) {
                Ok(meta) if is_plain_file(&meta) => meta,
                _ => {
                    let problem = ArchiveProblem::failed(
                        archive_codes::TIMELINE,
                        archive_reasons::SCREENSHOT_MISSING,
                    );
                    return record_unsuccessful(
                        store,
                        &snapshot,
                        &dir_display,
                        source_display.as_deref(),
                        source_block.as_deref(),
                        source_file_hash.as_deref(),
                        problem,
                    );
                }
            };
            let _ = source_meta;
            let bytes = match fs::read(&attachment.source_path) {
                Ok(bytes) => bytes,
                Err(_) => {
                    let problem = ArchiveProblem::failed(
                        archive_codes::TIMELINE,
                        archive_reasons::SCREENSHOT_MISSING,
                    );
                    return record_unsuccessful(
                        store,
                        &snapshot,
                        &dir_display,
                        source_display.as_deref(),
                        source_block.as_deref(),
                        source_file_hash.as_deref(),
                        problem,
                    );
                }
            };
            if let Some(dir) = &existing_dir {
                let target = dir.join(&file_name);
                match fs::symlink_metadata(&target) {
                    Ok(meta) => {
                        if !is_plain_file(&meta) {
                            let problem = ArchiveProblem::conflict(
                                archive_codes::TARGET_NOT_FILE,
                                archive_reasons::TARGET_NOT_FILE,
                            );
                            return record_unsuccessful(
                                store,
                                &snapshot,
                                &dir_display,
                                source_display.as_deref(),
                                source_block.as_deref(),
                                source_file_hash.as_deref(),
                                problem,
                            );
                        }
                        let existing_bytes = match fs::read(&target) {
                            Ok(existing) => existing,
                            Err(_) => {
                                let problem = ArchiveProblem::failed(
                                    archive_codes::IO,
                                    archive_reasons::WRITE_FAILED,
                                );
                                return record_unsuccessful(
                                    store,
                                    &snapshot,
                                    &dir_display,
                                    source_display.as_deref(),
                                    source_block.as_deref(),
                                    source_file_hash.as_deref(),
                                    problem,
                                );
                            }
                        };
                        if existing_bytes == bytes {
                            continue;
                        }
                        let problem = ArchiveProblem::conflict(
                            archive_codes::ATTACHMENT_CONFLICT,
                            archive_reasons::ATTACHMENT_DIFFERENT,
                        );
                        return record_unsuccessful(
                            store,
                            &snapshot,
                            &dir_display,
                            source_display.as_deref(),
                            source_block.as_deref(),
                            source_file_hash.as_deref(),
                            problem,
                        );
                    }
                    Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                    Err(_) => {
                        let problem = ArchiveProblem::failed(
                            archive_codes::IO,
                            archive_reasons::WRITE_FAILED,
                        );
                        return record_unsuccessful(
                            store,
                            &snapshot,
                            &dir_display,
                            source_display.as_deref(),
                            source_block.as_deref(),
                            source_file_hash.as_deref(),
                            problem,
                        );
                    }
                }
            }
            staged.push(StagedAttachment {
                file_name,
                bytes,
                temp: None,
            });
        }
        for item in &mut staged {
            let temp = match write_temp_file(&folder_actual, &item.bytes) {
                Ok(temp) => temp,
                Err(_) => {
                    let problem =
                        ArchiveProblem::failed(archive_codes::IO, archive_reasons::WRITE_FAILED);
                    return record_unsuccessful(
                        store,
                        &snapshot,
                        &dir_display,
                        source_display.as_deref(),
                        source_block.as_deref(),
                        source_file_hash.as_deref(),
                        problem,
                    );
                }
            };
            item.temp = Some(temps.track(temp));
        }
    }

    // 6. Re-check the source file and folder before publishing anything.
    test_hooks::run("before_resnapshot");
    if let Some(src) = &source {
        match fs::read(&src.candidate.actual) {
            Ok(now) if now == src.raw => {}
            Ok(now) => {
                let hash = sha256_hex(&now);
                let problem = ArchiveProblem::conflict(
                    archive_codes::CONCURRENT_EDIT,
                    archive_reasons::CONCURRENT_EDIT,
                );
                return record_unsuccessful(
                    store,
                    &snapshot,
                    &dir_display,
                    source_display.as_deref(),
                    source_block.as_deref(),
                    Some(&hash),
                    problem,
                );
            }
            Err(_) => {
                let problem = ArchiveProblem::conflict(
                    archive_codes::CONCURRENT_EDIT,
                    archive_reasons::CONCURRENT_EDIT,
                );
                return record_unsuccessful(
                    store,
                    &snapshot,
                    &dir_display,
                    source_display.as_deref(),
                    source_block.as_deref(),
                    source_file_hash.as_deref(),
                    problem,
                );
            }
        }
    }
    if !folder_still_same(archive_dir, &folder_actual) {
        let problem =
            ArchiveProblem::failed(archive_codes::ACCESS, archive_reasons::FOLDER_UNAVAILABLE);
        return record_unsuccessful(
            store,
            &snapshot,
            &dir_display,
            source_display.as_deref(),
            source_block.as_deref(),
            source_file_hash.as_deref(),
            problem,
        );
    }

    // Rename recovery copy: written before any name/content change so a
    // failure can always be rolled back.
    if let (Some(src), true) = (&source, moved) {
        let old_name = src
            .candidate
            .actual
            .file_name()
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or_else(|| "archive.md".to_string());
        if let Err(problem) = backup_for_rename(store, &canonical, &old_name, &src.raw) {
            return record_unsuccessful(
                store,
                &snapshot,
                &dir_display,
                source_display.as_deref(),
                source_block.as_deref(),
                source_file_hash.as_deref(),
                problem,
            );
        }
    }

    // 7. Publish staged attachments (no overwrite; identical bytes are reused).
    for item in &mut staged {
        let meeting_dir = match ensure_attachment_dirs(&folder_actual, &canonical) {
            Ok(dir) => dir,
            Err(problem) => {
                return record_unsuccessful(
                    store,
                    &snapshot,
                    &dir_display,
                    source_display.as_deref(),
                    source_block.as_deref(),
                    source_file_hash.as_deref(),
                    problem,
                );
            }
        };
        let target = meeting_dir.join(&item.file_name);
        let mut published = false;
        for _ in 0..3 {
            match fs::symlink_metadata(&target) {
                Ok(meta) => {
                    if !is_plain_file(&meta) {
                        let problem = ArchiveProblem::conflict(
                            archive_codes::TARGET_NOT_FILE,
                            archive_reasons::TARGET_NOT_FILE,
                        );
                        return record_unsuccessful(
                            store,
                            &snapshot,
                            &dir_display,
                            source_display.as_deref(),
                            source_block.as_deref(),
                            source_file_hash.as_deref(),
                            problem,
                        );
                    }
                    let existing = match fs::read(&target) {
                        Ok(existing) => existing,
                        Err(_) => {
                            let problem = ArchiveProblem::conflict(
                                archive_codes::ATTACHMENT_CONFLICT,
                                archive_reasons::ATTACHMENT_UNSAFE,
                            );
                            return record_unsuccessful(
                                store,
                                &snapshot,
                                &dir_display,
                                source_display.as_deref(),
                                source_block.as_deref(),
                                source_file_hash.as_deref(),
                                problem,
                            );
                        }
                    };
                    if existing == item.bytes {
                        published = true;
                        break;
                    }
                    let problem = ArchiveProblem::conflict(
                        archive_codes::ATTACHMENT_CONFLICT,
                        archive_reasons::ATTACHMENT_DIFFERENT,
                    );
                    return record_unsuccessful(
                        store,
                        &snapshot,
                        &dir_display,
                        source_display.as_deref(),
                        source_block.as_deref(),
                        source_file_hash.as_deref(),
                        problem,
                    );
                }
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                    let Some(temp) = item.temp.as_ref() else {
                        break;
                    };
                    match publish_no_overwrite(temp, &target, &item.bytes) {
                        Ok(()) => {
                            let _ = fs::remove_file(temp);
                            temps.forget(temp);
                            item.temp = None;
                            published = true;
                            break;
                        }
                        Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
                        Err(_) => {
                            let problem = ArchiveProblem::conflict(
                                archive_codes::ATTACHMENT_CONFLICT,
                                archive_reasons::ATTACHMENT_UNSAFE,
                            );
                            return record_unsuccessful(
                                store,
                                &snapshot,
                                &dir_display,
                                source_display.as_deref(),
                                source_block.as_deref(),
                                source_file_hash.as_deref(),
                                problem,
                            );
                        }
                    }
                }
                Err(_) => {
                    let problem = ArchiveProblem::conflict(
                        archive_codes::ATTACHMENT_CONFLICT,
                        archive_reasons::ATTACHMENT_UNSAFE,
                    );
                    return record_unsuccessful(
                        store,
                        &snapshot,
                        &dir_display,
                        source_display.as_deref(),
                        source_block.as_deref(),
                        source_file_hash.as_deref(),
                        problem,
                    );
                }
            }
        }
        if !published {
            let problem = ArchiveProblem::conflict(
                archive_codes::ATTACHMENT_CONFLICT,
                archive_reasons::ATTACHMENT_UNSAFE,
            );
            return record_unsuccessful(
                store,
                &snapshot,
                &dir_display,
                source_display.as_deref(),
                source_block.as_deref(),
                source_file_hash.as_deref(),
                problem,
            );
        }
    }

    // 8. Commit the note. New files are linked without overwrite; renames use
    // a no-overwrite link (or a case-only rename) and preserve the old bytes
    // in the recovery area first.
    let final_target_actual: PathBuf;
    let final_target_display: PathBuf;
    let final_bytes: Vec<u8>;
    match &source {
        None => {
            let temp = match write_temp_file(&folder_actual, &new_bytes) {
                Ok(temp) => temps.track(temp),
                Err(_) => {
                    let problem =
                        ArchiveProblem::failed(archive_codes::IO, archive_reasons::WRITE_FAILED);
                    return record_unsuccessful(
                        store,
                        &snapshot,
                        &dir_display,
                        None,
                        Some(&plan.sha256),
                        Some(&sha256_hex(&new_bytes)),
                        problem,
                    );
                }
            };
            let mut chosen: Option<(PathBuf, PathBuf)> = None;
            for _ in 0..64 {
                let target_actual =
                    match choose_note_path(&folder_actual, &input.meeting.title, None) {
                        Ok(target) => target,
                        Err(problem) => {
                            return record_unsuccessful(
                                store,
                                &snapshot,
                                &dir_display,
                                None,
                                Some(&plan.sha256),
                                Some(&sha256_hex(&new_bytes)),
                                problem,
                            );
                        }
                    };
                test_hooks::run("before_create");
                match publish_no_overwrite(&temp, &target_actual, &new_bytes) {
                    Ok(()) => {
                        let display =
                            display_for_actual(&dir_display, &folder_actual, &target_actual);
                        chosen = Some((target_actual, display));
                        break;
                    }
                    Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
                    Err(_) => {
                        let problem = ArchiveProblem::failed(
                            archive_codes::IO,
                            archive_reasons::WRITE_FAILED,
                        );
                        return record_unsuccessful(
                            store,
                            &snapshot,
                            &dir_display,
                            None,
                            Some(&plan.sha256),
                            Some(&sha256_hex(&new_bytes)),
                            problem,
                        );
                    }
                }
            }
            let Some((target_actual, target_display)) = chosen else {
                let problem =
                    ArchiveProblem::failed(archive_codes::IO, archive_reasons::WRITE_FAILED);
                return record_unsuccessful(
                    store,
                    &snapshot,
                    &dir_display,
                    None,
                    Some(&plan.sha256),
                    Some(&sha256_hex(&new_bytes)),
                    problem,
                );
            };
            let _ = fs::remove_file(&temp);
            temps.forget(&temp);
            final_target_actual = target_actual;
            final_target_display = target_display;
            final_bytes = new_bytes.clone();
        }
        Some(src) => {
            let mut target_actual = target_actual
                .clone()
                .expect("target chosen for existing note");
            let mut target_display = target_display
                .clone()
                .expect("target display chosen for existing note");
            if !moved {
                if unchanged {
                    final_bytes = src.raw.clone();
                } else {
                    let temp = match write_temp_file(&folder_actual, &new_bytes) {
                        Ok(temp) => temps.track(temp),
                        Err(_) => {
                            let problem = ArchiveProblem::failed(
                                archive_codes::IO,
                                archive_reasons::WRITE_FAILED,
                            );
                            return record_unsuccessful(
                                store,
                                &snapshot,
                                &dir_display,
                                source_display.as_deref(),
                                source_block.as_deref(),
                                source_file_hash.as_deref(),
                                problem,
                            );
                        }
                    };
                    // Final read-after-snapshot check, then atomic replace.
                    match fs::read(&src.candidate.actual) {
                        Ok(now) if now == src.raw => {}
                        Ok(now) => {
                            let hash = sha256_hex(&now);
                            let problem = ArchiveProblem::conflict(
                                archive_codes::CONCURRENT_EDIT,
                                archive_reasons::CONCURRENT_EDIT,
                            );
                            return record_unsuccessful(
                                store,
                                &snapshot,
                                &dir_display,
                                source_display.as_deref(),
                                source_block.as_deref(),
                                Some(&hash),
                                problem,
                            );
                        }
                        Err(_) => {
                            let problem = ArchiveProblem::conflict(
                                archive_codes::CONCURRENT_EDIT,
                                archive_reasons::CONCURRENT_EDIT,
                            );
                            return record_unsuccessful(
                                store,
                                &snapshot,
                                &dir_display,
                                source_display.as_deref(),
                                source_block.as_deref(),
                                source_file_hash.as_deref(),
                                problem,
                            );
                        }
                    }
                    if fs::rename(&temp, &target_actual).is_err() {
                        let problem = ArchiveProblem::failed(
                            archive_codes::IO,
                            archive_reasons::WRITE_FAILED,
                        );
                        return record_unsuccessful(
                            store,
                            &snapshot,
                            &dir_display,
                            source_display.as_deref(),
                            source_block.as_deref(),
                            source_file_hash.as_deref(),
                            problem,
                        );
                    }
                    temps.forget(&temp);
                    final_bytes = new_bytes.clone();
                }
                final_target_actual = target_actual;
                final_target_display = target_display;
            } else {
                let same_file_ci = src
                    .candidate
                    .actual
                    .file_name()
                    .map(|name| name.to_string_lossy().to_lowercase())
                    == target_actual
                        .file_name()
                        .map(|name| name.to_string_lossy().to_lowercase());
                let temp = if unchanged {
                    None
                } else {
                    match write_temp_file(&folder_actual, &new_bytes) {
                        Ok(temp) => Some(temps.track(temp)),
                        Err(_) => {
                            let problem = ArchiveProblem::failed(
                                archive_codes::IO,
                                archive_reasons::WRITE_FAILED,
                            );
                            return record_unsuccessful(
                                store,
                                &snapshot,
                                &dir_display,
                                source_display.as_deref(),
                                source_block.as_deref(),
                                source_file_hash.as_deref(),
                                problem,
                            );
                        }
                    }
                };
                if same_file_ci {
                    if fs::rename(&src.candidate.actual, &target_actual).is_err() {
                        let problem = ArchiveProblem::failed(
                            archive_codes::IO,
                            archive_reasons::WRITE_FAILED,
                        );
                        return record_unsuccessful(
                            store,
                            &snapshot,
                            &dir_display,
                            source_display.as_deref(),
                            source_block.as_deref(),
                            source_file_hash.as_deref(),
                            problem,
                        );
                    }
                } else {
                    let mut moved_ok = false;
                    for _ in 0..64 {
                        match fs::hard_link(&src.candidate.actual, &target_actual) {
                            Ok(()) => {
                                moved_ok = true;
                                break;
                            }
                            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
                                match choose_note_path(
                                    &folder_actual,
                                    &input.meeting.title,
                                    Some(&src.candidate.actual),
                                ) {
                                    Ok(actual) => {
                                        target_display = display_for_actual(
                                            &dir_display,
                                            &folder_actual,
                                            &actual,
                                        );
                                        target_actual = actual;
                                    }
                                    Err(problem) => {
                                        return record_unsuccessful(
                                            store,
                                            &snapshot,
                                            &dir_display,
                                            source_display.as_deref(),
                                            source_block.as_deref(),
                                            source_file_hash.as_deref(),
                                            problem,
                                        );
                                    }
                                }
                                continue;
                            }
                            Err(_) => {
                                // Filesystem without hard links: fall back to a
                                // rename only after confirming the target is free.
                                if fs::symlink_metadata(&target_actual).is_ok() {
                                    match choose_note_path(
                                        &folder_actual,
                                        &input.meeting.title,
                                        Some(&src.candidate.actual),
                                    ) {
                                        Ok(actual) => {
                                            target_display = display_for_actual(
                                                &dir_display,
                                                &folder_actual,
                                                &actual,
                                            );
                                            target_actual = actual;
                                            continue;
                                        }
                                        Err(problem) => {
                                            return record_unsuccessful(
                                                store,
                                                &snapshot,
                                                &dir_display,
                                                source_display.as_deref(),
                                                source_block.as_deref(),
                                                source_file_hash.as_deref(),
                                                problem,
                                            );
                                        }
                                    }
                                }
                                if fs::rename(&src.candidate.actual, &target_actual).is_err() {
                                    let problem = ArchiveProblem::failed(
                                        archive_codes::IO,
                                        archive_reasons::WRITE_FAILED,
                                    );
                                    return record_unsuccessful(
                                        store,
                                        &snapshot,
                                        &dir_display,
                                        source_display.as_deref(),
                                        source_block.as_deref(),
                                        source_file_hash.as_deref(),
                                        problem,
                                    );
                                }
                                moved_ok = true;
                                break;
                            }
                        }
                    }
                    if !moved_ok {
                        let problem = ArchiveProblem::failed(
                            archive_codes::IO,
                            archive_reasons::WRITE_FAILED,
                        );
                        return record_unsuccessful(
                            store,
                            &snapshot,
                            &dir_display,
                            source_display.as_deref(),
                            source_block.as_deref(),
                            source_file_hash.as_deref(),
                            problem,
                        );
                    }
                    // With hard links the old name still exists until unlinked.
                    if target_actual.exists() && src.candidate.actual.exists() {
                        let same_inode_like = fs::read(&target_actual)
                            .map(|bytes| bytes == src.raw)
                            .unwrap_or(false);
                        if same_inode_like && fs::remove_file(&src.candidate.actual).is_err() {
                            let _ = fs::remove_file(&target_actual);
                            let problem = ArchiveProblem::failed(
                                archive_codes::IO,
                                archive_reasons::WRITE_FAILED,
                            );
                            return record_unsuccessful(
                                store,
                                &snapshot,
                                &dir_display,
                                source_display.as_deref(),
                                source_block.as_deref(),
                                source_file_hash.as_deref(),
                                problem,
                            );
                        }
                    }
                }

                // Detect external edits made during the rename. The moved file
                // is still at the new path, so a rollback preserves the edit.
                test_hooks::run("after_rename");
                match fs::read(&target_actual) {
                    Ok(now) if now == src.raw => {}
                    Ok(now) => {
                        let hash = sha256_hex(&now);
                        let _ = fs::rename(&target_actual, &src.candidate.actual);
                        let problem = ArchiveProblem::conflict(
                            archive_codes::CONCURRENT_EDIT,
                            archive_reasons::RENAME_CONCURRENT_EDIT,
                        );
                        return record_unsuccessful(
                            store,
                            &snapshot,
                            &dir_display,
                            source_display.as_deref(),
                            source_block.as_deref(),
                            Some(&hash),
                            problem,
                        );
                    }
                    Err(_) => {
                        let _ = fs::rename(&target_actual, &src.candidate.actual);
                        let problem = ArchiveProblem::conflict(
                            archive_codes::CONCURRENT_EDIT,
                            archive_reasons::RENAME_CONCURRENT_EDIT,
                        );
                        return record_unsuccessful(
                            store,
                            &snapshot,
                            &dir_display,
                            source_display.as_deref(),
                            source_block.as_deref(),
                            source_file_hash.as_deref(),
                            problem,
                        );
                    }
                }
                if let Some(temp) = &temp {
                    if fs::rename(temp, &target_actual).is_err() {
                        let _ = fs::rename(&target_actual, &src.candidate.actual);
                        let problem = ArchiveProblem::failed(
                            archive_codes::IO,
                            archive_reasons::WRITE_FAILED,
                        );
                        return record_unsuccessful(
                            store,
                            &snapshot,
                            &dir_display,
                            source_display.as_deref(),
                            source_block.as_deref(),
                            source_file_hash.as_deref(),
                            problem,
                        );
                    }
                    temps.forget(temp);
                }
                final_bytes = if unchanged {
                    src.raw.clone()
                } else {
                    new_bytes.clone()
                };
                final_target_actual = target_actual;
                final_target_display = target_display;
            }
        }
    }

    // 9. Verify the final file (checksum + identity) before reporting success.
    let read_back = fs::read(&final_target_actual).ok();
    let verified = read_back
        .as_ref()
        .and_then(|bytes| parse_note(bytes, &canonical, false).ok())
        .map(|parsed| parsed.sha256 == plan.sha256)
        .unwrap_or(false);
    if !verified {
        if let Some(src) = &source {
            if final_target_actual == src.candidate.actual {
                let _ = restore_bytes(&src.candidate.actual, &src.raw);
            } else {
                let _ = fs::remove_file(&final_target_actual);
                let _ = restore_bytes(&src.candidate.actual, &src.raw);
            }
        } else {
            let _ = fs::remove_file(&final_target_actual);
        }
        let problem = ArchiveProblem::failed(archive_codes::IO, archive_reasons::WRITE_FAILED);
        return record_unsuccessful(
            store,
            &snapshot,
            &dir_display,
            source_display.as_deref(),
            source_block.as_deref(),
            source_file_hash.as_deref(),
            problem,
        );
    }
    let final_file_hash = sha256_hex(read_back.as_ref().unwrap_or(&final_bytes));

    // 10. Persist mapping/status and emit `archive.changed` in one short tx.
    let archive = Archive {
        directory: path_to_string(&dir_display),
        path: Some(path_to_string(&final_target_display)),
        status: SyncStatus::Synced.as_str().to_string(),
        reason: None,
    };
    let meeting_db_id = snapshot.meeting.db_id.clone();
    let revision = snapshot.meeting.revision.max(0) as u64;
    let path_string = path_to_string(&final_target_display);
    let block_hash = plan.sha256.clone();
    let payload = archive_event_payload(&meeting_db_id, &archive);
    let archive_for_return = archive.clone();
    let meeting_for_tx = meeting_db_id.clone();
    store.tx(|tx| {
        tx.execute(
            "INSERT INTO archives(meeting_id,path,block_hash,synced_rev,status,last_file_hash)
             VALUES(?1,?2,?3,?4,'synced',?5)
             ON CONFLICT(meeting_id) DO UPDATE SET
                 path=excluded.path,
                 block_hash=excluded.block_hash,
                 synced_rev=excluded.synced_rev,
                 status='synced',
                 last_file_hash=excluded.last_file_hash",
            params![
                meeting_for_tx,
                path_string,
                block_hash,
                revision as i64,
                final_file_hash
            ],
        )
        .map_err(db_fault)?;
        emit_tx(
            tx,
            "archive.changed",
            Some(&meeting_for_tx),
            None,
            None,
            Some(revision),
            payload,
        )?;
        Ok(())
    })?;
    Ok(SyncOutcome {
        archive: archive_for_return,
        code: None,
    })
}

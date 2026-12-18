use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub type Id = String;
pub type Ms = i64;

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[serde(rename_all = "camelCase")]
pub enum Track {
    Microphone,
    Meeting,
}

impl Track {
    pub fn as_str(self) -> &'static str {
        match self {
            Track::Microphone => "microphone",
            Track::Meeting => "meeting",
        }
    }
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "microphone" => Some(Track::Microphone),
            "meeting" => Some(Track::Meeting),
            _ => None,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Track::Microphone => "内置麦克风",
            Track::Meeting => "会议声音",
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[serde(rename_all = "camelCase")]
pub enum Model {
    SenseVoice,
    FireRed,
    Qwen,
}

impl Model {
    pub fn as_str(self) -> &'static str {
        match self {
            Model::SenseVoice => "senseVoice",
            Model::FireRed => "fireRed",
            Model::Qwen => "qwen",
        }
    }
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "senseVoice" => Some(Model::SenseVoice),
            "fireRed" => Some(Model::FireRed),
            "qwen" => Some(Model::Qwen),
            _ => None,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Model::SenseVoice => "SenseVoice · 离线多语种",
            Model::FireRed => "FireRedASR2 · 离线普通话",
            Model::Qwen => "Qwen · 云端",
        }
    }
    pub fn is_cloud(self) -> bool {
        matches!(self, Model::Qwen)
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[serde(rename_all = "camelCase")]
pub enum Mode {
    Manual,
    Transcript,
    TranscriptAndSummary,
}

impl Mode {
    pub fn as_str(self) -> &'static str {
        match self {
            Mode::Manual => "manual",
            Mode::Transcript => "transcript",
            Mode::TranscriptAndSummary => "transcriptAndSummary",
        }
    }
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "manual" => Some(Mode::Manual),
            "transcript" => Some(Mode::Transcript),
            "transcriptAndSummary" => Some(Mode::TranscriptAndSummary),
            _ => None,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Mode::Manual => "仅保存录音",
            Mode::Transcript => "保存后自动转写",
            Mode::TranscriptAndSummary => "自动转写并生成纪要",
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[serde(rename_all = "camelCase")]
pub enum HotAction {
    Record,
    Capture,
    Note,
    Mark,
}

impl HotAction {
    pub fn as_str(self) -> &'static str {
        match self {
            HotAction::Record => "record",
            HotAction::Capture => "capture",
            HotAction::Note => "note",
            HotAction::Mark => "mark",
        }
    }
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "record" => Some(HotAction::Record),
            "capture" => Some(HotAction::Capture),
            "note" => Some(HotAction::Note),
            "mark" => Some(HotAction::Mark),
            _ => None,
        }
    }
    pub fn default_combo(self) -> &'static str {
        match self {
            HotAction::Record => "Ctrl+Shift+E",
            HotAction::Capture => "Ctrl+Shift+S",
            HotAction::Note => "Ctrl+Shift+J",
            HotAction::Mark => "Ctrl+Alt+M",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            HotAction::Record => "开始 / 结束录音",
            HotAction::Capture => "截图",
            HotAction::Note => "记一笔",
            HotAction::Mark => "标记重点",
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Route {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub meeting_id: Option<Id>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tab: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Page<T> {
    pub items: Vec<T>,
    pub total: usize,
    pub next_offset: Option<usize>,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ack {
    pub accepted: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Check {
    pub kind: String,
    pub state: String,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub action: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Stream {
    pub track: Track,
    pub state: String,
    pub peak: f32,
    pub frames: u64,
    pub last_frame_ms: Ms,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Incident {
    pub id: Id,
    pub track: Track,
    pub start_ms: Ms,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub end_ms: Option<Ms>,
    pub reason: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Session {
    pub id: Id,
    pub meeting_id: Id,
    pub phase: String,
    pub time_ms: Ms,
    pub streams: Vec<Stream>,
    pub issues: Vec<Incident>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Meeting {
    pub id: Id,
    pub title: String,
    pub manual_title: bool,
    pub source: String,
    pub started_at: String,
    pub duration_ms: Ms,
    pub status: String,
    pub tracks: Vec<Track>,
    pub revision: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Anchor {
    pub meeting_id: Id,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session_id: Option<Id>,
    pub position_ms: Ms,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub token: Option<Id>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    pub id: Id,
    pub meeting_id: Id,
    pub time_ms: Ms,
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub attachment_id: Option<Id>,
    pub revision: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ImageGrant {
    pub url: String,
    pub expires_at: String,
    pub sha256: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Undo {
    pub token: Id,
    pub expires_at: String,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum JobStage {
    Queued,
    Transcribing,
    LocalSpeakers,
    Normalizing,
    Naming,
    Analyzing,
    Committing,
    Cancelling,
    Complete,
    Failed,
    Cancelled,
}

impl JobStage {
    pub fn as_str(self) -> &'static str {
        match self {
            JobStage::Queued => "queued",
            JobStage::Transcribing => "transcribing",
            JobStage::LocalSpeakers => "localSpeakers",
            JobStage::Normalizing => "normalizing",
            JobStage::Naming => "naming",
            JobStage::Analyzing => "analyzing",
            JobStage::Committing => "committing",
            JobStage::Cancelling => "cancelling",
            JobStage::Complete => "complete",
            JobStage::Failed => "failed",
            JobStage::Cancelled => "cancelled",
        }
    }
    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "queued" => JobStage::Queued,
            "transcribing" => JobStage::Transcribing,
            "localSpeakers" => JobStage::LocalSpeakers,
            "normalizing" => JobStage::Normalizing,
            "naming" => JobStage::Naming,
            "analyzing" => JobStage::Analyzing,
            "committing" => JobStage::Committing,
            "cancelling" => JobStage::Cancelling,
            "complete" => JobStage::Complete,
            "failed" => JobStage::Failed,
            "cancelled" => JobStage::Cancelled,
            _ => return None,
        })
    }
    pub fn is_terminal(self) -> bool {
        matches!(
            self,
            JobStage::Complete | JobStage::Failed | JobStage::Cancelled
        )
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Fault {
    pub code: String,
    pub message: String,
    pub retryable: bool,
    pub retained: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub action: Option<String>,
    pub trace_id: Id,
}

impl Fault {
    pub fn new(code: &str, message: impl Into<String>) -> Self {
        Self {
            code: code.to_string(),
            message: message.into(),
            retryable: false,
            retained: Vec::new(),
            action: None,
            trace_id: uuid::Uuid::new_v4().to_string(),
        }
    }
    pub fn retryable(mut self, value: bool) -> Self {
        self.retryable = value;
        self
    }
    pub fn retained(mut self, items: &[&str]) -> Self {
        self.retained = items.iter().map(|s| s.to_string()).collect();
        self
    }
    pub fn action(mut self, action: &str) -> Self {
        self.action = Some(action.to_string());
        self
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Job {
    pub id: Id,
    pub meeting_id: Id,
    pub kind: String,
    pub stage: JobStage,
    pub attempt: u32,
    pub model: Model,
    pub mode: Mode,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub progress: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<Fault>,
    pub can_cancel: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Speaker {
    pub id: Id,
    pub name: String,
    pub confirmed: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub r#match: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile_id: Option<Id>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Segment {
    pub id: Id,
    pub ordinal: i64,
    pub track: Track,
    pub start_ms: Ms,
    pub end_ms: Ms,
    pub raw: String,
    pub display: String,
    pub speaker_id: Option<Id>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub manual_text: Option<String>,
    pub speaker_override: bool,
    pub hidden_echo: bool,
    pub possible_echo: bool,
    pub restored: bool,
    pub needs_review: bool,
    /// Additive Windows field: pending glossary/amount review choices for
    /// `text.review`. Not required by older clients.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reviews: Option<Vec<ReviewRef>>,
    /// Mac 74 `EchoExcerpt`: the character range hidden from the meeting row's
    /// immutable `raw` text, addressed in UTF-16 code units (the unit used by
    /// the WebView and this API). `original` is the index of the microphone row
    /// in the loaded, ordinal-ordered segment list. Additive; absent on old
    /// documents.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub echo_excerpt: Option<EchoExcerpt>,
    /// Mac 74 `pairedIndex`: the other row that carries this turn's audio
    /// (current row is the earlier/primary row, target is hidden). Positional
    /// in the loaded, ordinal-ordered list; Windows persistence uses stable ids
    /// and derives this index on load.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paired_index: Option<usize>,
    /// Mac 74 `sharedEdge`: Some(false) blocks echo candidates; Some(true)
    /// only allows an exact single-row edge match.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shared_edge: Option<bool>,
    /// Mac 74 `echoReviewed`: true means a user decision must survive a rerun;
    /// a rerun must not clear `echoDuplicate` for this row.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub echo_reviewed: Option<bool>,
}

/// Mac 74 `EchoExcerpt` (OfflineTranscription.swift:20-25). Offsets are
/// **UTF-16 code units** into the immutable meeting `raw` text, not bytes and
/// not Unicode scalar values. The owning segment is the meeting row; `original`
/// is the index of the microphone row. Windows stores ids and derives indices.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct EchoExcerpt {
    pub original: usize,
    pub start: usize,
    pub end: usize,
    pub source_time_ms: i64,
}

impl Segment {
    /// Mac 74 `protectsReview` (SpeechReview.swift:17-21) with the fields this
    /// Windows build currently models. `rejectedVoices` / `automaticTurn` are
    /// added when SpeechReview is ported (S6); until then they are absent.
    pub fn protects_review(&self) -> bool {
        self.manual_text.is_some()
            || self.speaker_override
            || self.needs_review
            || self.restored
            || self.echo_reviewed == Some(true)
    }

    /// Mac 74 `compactEcho` / `readingText` (OfflineTranscription.swift:29-39).
    /// Only a raw, unhidden, unreviewed row with no pending reviews can hide an
    /// edge of its text. The slice is by UTF-16 code units; a range that splits
    /// a surrogate pair is invalid and falls back to the full display text.
    pub fn compact_echo(&self) -> Option<&EchoExcerpt> {
        let part = self.echo_excerpt.as_ref()?;
        if self.hidden_echo
            || self.protects_review()
            || self.display != self.raw
            || self.reviews.as_ref().is_some_and(|r| !r.is_empty())
        {
            return None;
        }
        let len = self.raw.encode_utf16().count();
        if part.start >= part.end || part.end > len || part.end - part.start >= len {
            return None;
        }
        Some(part)
    }

    pub fn reading_text(&self) -> String {
        let Some(part) = self.compact_echo() else {
            return self.display.clone();
        };
        match utf16_remove(&self.raw, part.start, part.end) {
            Some((prefix, suffix)) => format!("{prefix}…{suffix}"),
            None => self.display.clone(),
        }
    }
}

/// Remove the UTF-16 range `start..end` from `text`, returning the prefix and
/// suffix around a single ellipsis marker. Returns None if either boundary
/// lands inside a surrogate pair or the range is out of bounds.
fn utf16_remove(text: &str, start: usize, end: usize) -> Option<(String, String)> {
    use unicode_segmentation::UnicodeSegmentation;
    let mut units = 0usize;
    let mut start_byte = None;
    let mut end_byte = None;
    let mut byte = 0usize;
    for cluster in text.graphemes(true) {
        if units == start {
            start_byte = Some(byte);
        }
        if units == end {
            end_byte = Some(byte);
        }
        units += cluster.encode_utf16().count();
        byte += cluster.len();
    }
    if units == start {
        start_byte = Some(text.len());
    }
    if units == end {
        end_byte = Some(text.len());
    }
    let (s, e) = (start_byte?, end_byte?);
    if s > e || e > text.len() {
        return None;
    }
    Some((text[..s].to_string(), text[e..].to_string()))
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ReviewRef {
    pub id: Id,
    pub kind: String,
    pub original: String,
    pub candidates: Vec<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Doc {
    pub id: Id,
    pub meeting_id: Id,
    pub model: Model,
    pub revision: u64,
    pub segment_count: usize,
    pub speakers: Vec<Speaker>,
    pub created_at: String,
    /// Additive Windows field: set only by text.apply so the UI can undo the
    /// replacement it just committed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub edit_id: Option<Id>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PreviewItem {
    pub id: Id,
    pub before: String,
    pub after: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Preview {
    pub token: Id,
    pub count: usize,
    pub segment_count: usize,
    pub preview: Vec<PreviewItem>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Player {
    pub id: Id,
    pub meeting_id: Id,
    pub track: Track,
    pub position_ms: Ms,
    pub playing: bool,
    pub duration_ms: Ms,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tour_index: Option<usize>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Profile {
    pub id: Id,
    pub name: String,
    pub verified: bool,
    pub sample_count: usize,
    pub model_version: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Enrollment {
    pub active: bool,
    pub elapsed_ms: Ms,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<Fault>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Term {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<Id>,
    pub category: String,
    pub standard: String,
    pub variants: Vec<String>,
    pub aliases: Vec<String>,
    pub confirmed_aliases: Vec<String>,
    pub policy: String,
    pub note: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Batch {
    pub id: Id,
    pub count: usize,
    pub conflicts: Vec<String>,
    pub entries: Vec<Term>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Catalog {
    pub categories: Vec<String>,
    pub terms: Vec<Term>,
    pub pending: Vec<Batch>,
    pub revision: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Citation {
    pub meeting_id: Id,
    pub version_id: Id,
    pub target_id: Id,
    pub kind: String,
    pub ordinal: i64,
    pub time_ms: Ms,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub track: Option<Track>,
    pub quote: String,
    pub status: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Assignment {
    pub task_id: Id,
    pub operation: String,
    pub speaker_ids: Vec<Id>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Task {
    pub id: Id,
    pub text: String,
    pub owner_state: String,
    pub owners: Vec<String>,
    pub due_text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub due_date: Option<String>,
    pub evidence: Vec<Citation>,
    pub checked: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Finding {
    pub id: Id,
    pub reason: String,
    pub resolved: bool,
    pub evidence: Vec<Citation>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Minutes {
    pub id: Id,
    pub version_id: Id,
    pub meeting_id: Id,
    pub markdown: String,
    pub tasks: Vec<Task>,
    pub references: Vec<Citation>,
    pub findings: Vec<Finding>,
    pub current: bool,
    /// True only for the active Minutes row; history/candidates are false.
    pub active: bool,
    /// Active row only: current inputs differ from the generation snapshot.
    /// History/candidates and display/manual-layer-only changes are false.
    pub stale: bool,
    pub revision: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub manual_text: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Detail {
    pub meeting: Meeting,
    pub incidents: Vec<Incident>,
    pub timeline: Vec<Entry>,
    pub active_doc: Option<Doc>,
    pub minutes: Option<Minutes>,
    pub jobs: Vec<Job>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TemplateDraft {
    pub name: String,
    pub body: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Template {
    pub id: Id,
    pub name: String,
    pub body: String,
    pub revision: u64,
    pub active: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Archive {
    pub directory: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    pub status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Provider {
    pub preset: String,
    pub base_url: String,
    pub model: String,
    pub sends_images: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Asset {
    pub id: Id,
    pub state: String,
    pub bytes: u64,
    pub total: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Preferences {
    pub mode: Mode,
    pub model: Model,
    pub summary: Provider,
    pub hotkeys: BTreeMap<String, String>,
    pub active_skill_id: Id,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub archive_dir: Option<String>,
    pub has_key: bool,
    pub revision: u64,
    /// Additive Windows field: configuration state for the cloud transcription
    /// endpoint. Summary provider state remains in `summary`/`has_key`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub transcription: Option<TranscriptionPreferences>,
    /// Additive Windows field: the active library directory, shown in settings.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub library_dir: Option<String>,
    /// Additive Windows field: startup registration problem for a configured
    /// recording shortcut (for example another app already owns the combo).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hotkey_issue: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TranscriptionPreferences {
    pub preset: String,
    pub base_url: String,
    pub model: String,
    pub has_key: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AppSnapshot {
    pub seq: i64,
    pub preferences: Preferences,
    pub guide: bool,
    pub session: Option<Session>,
    pub player: Option<Player>,
    pub jobs: Vec<Job>,
    pub assets: Vec<Asset>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Hit {
    pub meeting_id: Id,
    pub version_id: Id,
    pub segment_id: Id,
    pub snippet: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Migration {
    pub token: Id,
    pub created: Vec<Id>,
    pub skipped: Vec<Id>,
    pub conflicts: Vec<String>,
    /// 库级导入摘要（术语库/Inbox/声纹，可选；旧响应无此字段）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub library: Option<serde_json::Value>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct EventEnvelope<T> {
    pub seq: i64,
    pub r#type: String,
    pub at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub meeting_id: Option<Id>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub job_id: Option<Id>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub attempt: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub revision: Option<u64>,
    pub payload: T,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(untagged)]
pub enum ResultEnvelope<T> {
    Ok {
        ok: bool,
        data: T,
        #[serde(skip_serializing_if = "Option::is_none")]
        revision: Option<u64>,
    },
    Err {
        ok: bool,
        error: Fault,
    },
}

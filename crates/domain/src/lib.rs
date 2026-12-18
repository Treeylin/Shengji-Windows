pub mod text;
pub mod types;

pub use types::*;

pub fn now_iso() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

pub fn unix_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

pub fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

pub const SKILL_SIMPLE_ID: &str = "00000000-0000-0000-0000-000000000002";
pub const SKILL_GENERAL_ID: &str = "00000000-0000-0000-0000-000000000003";
pub const SKILL_FULL_ID: &str = "00000000-0000-0000-0000-000000000004";

/// The three starter templates bundled in build 59/66. Kept byte-compatible
/// with `MeetingSummaryConfiguration.swift` so existing libraries migrate
/// without inventing a different default summary.
pub fn builtin_skills() -> Vec<(&'static str, &'static str, &'static str, bool)> {
    vec![
        (
            SKILL_SIMPLE_ID,
            "简单",
            "# 简单纪要\n适合快速同步。只列已确认结论和行动项，去掉讨论过程和重复信息。\n每个结论只写一句。待办逐条写明事项、执行人和期限，缺失的字段标为待确认。\n保留原话引用。没有明确通过的建议不要写成结论。",
            false,
        ),
        (
            SKILL_GENERAL_ID,
            "通用",
            "# 通用纪要\n适合例会与日常协作。概括会议目标，按议题归纳讨论要点。\n分开列出已确认结论、行动项、待确认事项。排期和未定提案不要当作决议。\n待办写明执行人、截止时间，缺失的字段分别标为待确认。附上对应的原话引用。",
            true,
        ),
        (
            SKILL_FULL_ID,
            "完整",
            "# 完整纪要\n适合项目评审和会后跟进。先列任务总览，再按议题展开。\n## 任务总览\n提炼主要目标、我的待办、全体待办、会上通过的决议和对接人。任务按执行人和交付物拆分。\n## 正文\n分开整理目标、已确认结论、行动项、会议摘要和待确认事项。说明关键依据、分歧与风险。\n保留发言引用、笔记和截图依据。核对后续改期、撤回及分工调整，责任人或期限不明时单独标注。",
            false,
        ),
    ]
}

pub mod codes {
    pub const PERMISSION_DENIED: &str = "PERMISSION_DENIED";
    pub const DEVICE_GONE: &str = "DEVICE_GONE";
    pub const SOURCE_UNAVAILABLE: &str = "SOURCE_UNAVAILABLE";
    pub const BUSY: &str = "BUSY";
    pub const STALE_REVISION: &str = "STALE_REVISION";
    pub const WRONG_SCOPE: &str = "WRONG_SCOPE";
    pub const NOT_FOUND: &str = "NOT_FOUND";
    pub const ASSET_MISSING: &str = "ASSET_MISSING";
    pub const HASH_MISMATCH: &str = "HASH_MISMATCH";
    pub const NO_SPEECH: &str = "NO_SPEECH";
    pub const UNSUPPORTED_MEDIA: &str = "UNSUPPORTED_MEDIA";
    pub const DISK_FULL: &str = "DISK_FULL";
    pub const NO_CONSENT: &str = "NO_CONSENT";
    pub const AUTH_FAILED: &str = "AUTH_FAILED";
    pub const RATE_LIMIT: &str = "RATE_LIMIT";
    pub const NETWORK: &str = "NETWORK";
    pub const REMOTE_PENDING: &str = "REMOTE_PENDING";
    pub const CANCELLED: &str = "CANCELLED";
    pub const COMMITTING: &str = "COMMITTING";
    pub const WORKER_DIED: &str = "WORKER_DIED";
    pub const NEEDS_CONFIRMATION: &str = "NEEDS_CONFIRMATION";
    pub const EVIDENCE_STALE: &str = "EVIDENCE_STALE";
    pub const OWNER_UNCERTAIN: &str = "OWNER_UNCERTAIN";
    pub const ARCHIVE_CONFLICT: &str = "ARCHIVE_CONFLICT";
    pub const INVALID_REQUEST: &str = "INVALID_REQUEST";
    pub const UNKNOWN_COMMAND: &str = "UNKNOWN_COMMAND";
    pub const APP_REQUIRED: &str = "APP_REQUIRED";
    pub const MODEL_MISSING: &str = "MODEL_MISSING";
    pub const UNSUPPORTED: &str = "UNSUPPORTED";
    pub const INTERNAL: &str = "INTERNAL";
}

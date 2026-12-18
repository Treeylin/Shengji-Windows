use crate::intelligence::{completion_url, workspace_origin};
use crate::resources::{
    asset_def, asset_dir, asset_installed, asset_total, manifest_digest, Resources, ASSET_DEFS,
};
use crate::util::*;
use parking_lot::Mutex;
use rusqlite::{params, OptionalExtension};
use shengji_domain as domain;
use shengji_domain::types::*;
use shengji_domain::{codes, Fault};
use shengji_platform::playback::PlaybackEngine;
use shengji_platform::recorder::Recorder;
use shengji_platform::system::{self, SecretStore};
use shengji_store::{emit_tx, last_seq, read_outbox_after, Store};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub trait UiHooks: Send + Sync {
    /// Focus/create the window that owns `route`. Main-window routes are
    /// delivered as an `app.route` event; settings/library open/focus their
    /// own single-instance window.
    fn open_route(&self, route: &Route) -> Result<(), Fault>;
    fn hud_show(&self, show: bool) -> Result<(), Fault>;
    fn hud_move(&self, display_id: &str, x_dip: f64, y_dip: f64) -> Result<(), Fault>;
    fn hud_expand(&self, expanded: bool, focus_note: bool) -> Result<(), Fault>;
    fn shutter_flash(&self, display_id: &str) -> Result<(), Fault>;
    fn tray_state(&self, recording: bool) -> Result<(), Fault>;
    fn quit(&self) -> Result<(), Fault>;
    fn notify(&self, meeting_id: &str, title: &str, body: &str) -> Result<(), Fault>;
    fn try_hotkey(&self, action: &str, combo: &str) -> Result<(), Fault>;
}

#[derive(Clone, Debug)]
pub struct EngineConfig {
    pub data_root: PathBuf,
    pub resources_dir: Option<PathBuf>,
    pub exe_path: PathBuf,
    pub qa: bool,
    pub main_instance: bool,
    pub enable_scheduler: bool,
}

pub struct RecordingState {
    pub session_id: String,
    pub meeting_id: String,
    pub recorder: Arc<Recorder>,
    pub started_at: String,
    pub title: String,
    pub manual_title: bool,
    pub target_names: Vec<String>,
}

struct Grant {
    path: PathBuf,
    purpose: String,
    expires: Instant,
}

#[derive(Clone)]
pub struct ImageToken {
    pub path: PathBuf,
    pub sha256: String,
    pub expires: Instant,
}

#[derive(Default)]
struct TokenStore {
    grants: HashMap<String, Grant>,
    images: HashMap<String, ImageToken>,
}

pub struct Engine {
    pub cfg: EngineConfig,
    pub store: Arc<Store>,
    pub resources: Resources,
    pub secrets: SecretStore,
    pub playback: Arc<PlaybackEngine>,
    pub(crate) hooks: Mutex<Option<Arc<dyn UiHooks>>>,
    pub recording: Mutex<Option<RecordingState>>,
    pub(crate) tokens: Mutex<TokenStore>,
    pub(crate) downloads: Mutex<HashMap<String, Arc<AtomicBool>>>,
    pub enroll: Mutex<Option<EnrollmentRuntime>>,
    pub(crate) hotkeys: Mutex<BTreeMap<String, String>>,
    pub(crate) hotkey_issue: Mutex<Option<String>>,
    /// Recording start/save/recovery and input-check activities that must block
    /// the heavy-job scheduler (jobs.md §2.1 recording priority).
    pub(crate) recording_activity: AtomicUsize,
    pub(crate) input_checks: AtomicUsize,
    #[cfg(debug_assertions)]
    pub(crate) qa_scheduler_block: Mutex<Option<&'static str>>,
    #[cfg(debug_assertions)]
    pub(crate) qa_yield_hits: AtomicUsize,
}

pub struct EnrollmentRuntime {
    pub active: bool,
    pub started: Instant,
    pub cancel: Arc<AtomicBool>,
    pub error: Option<Fault>,
    pub name: String,
    pub consent_id: String,
}

/// RAII counter guard for foreground scheduler blockers.
pub(crate) struct ActivityGuard<'a>(&'a AtomicUsize);

impl Drop for ActivityGuard<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

impl Engine {
    pub fn new(cfg: EngineConfig) -> Result<Arc<Self>, Fault> {
        let store = Store::open(&cfg.data_root, cfg.qa)?;
        let resources = Resources::discover(cfg.resources_dir.as_deref(), &cfg.exe_path);
        let secrets = SecretStore::new(&cfg.data_root);
        let playback = PlaybackEngine::new();
        let hotkeys = Mutex::new(shengji_platform::hotkeys::default_hotkeys());
        let engine = Arc::new(Self {
            cfg,
            store,
            resources,
            secrets,
            playback,
            hooks: Mutex::new(None),
            recording: Mutex::new(None),
            tokens: Mutex::new(TokenStore::default()),
            downloads: Mutex::new(HashMap::new()),
            enroll: Mutex::new(None),
            hotkeys,
            hotkey_issue: Mutex::new(None),
            recording_activity: AtomicUsize::new(0),
            input_checks: AtomicUsize::new(0),
            #[cfg(debug_assertions)]
            qa_scheduler_block: Mutex::new(None),
            #[cfg(debug_assertions)]
            qa_yield_hits: AtomicUsize::new(0),
        });
        if engine.cfg.main_instance {
            engine.recover_interrupted_meetings()?;
        }
        if engine.cfg.enable_scheduler {
            crate::jobs::start_scheduler(engine.clone());
        }
        Ok(engine)
    }

    pub fn set_hooks(&self, hooks: Arc<dyn UiHooks>) {
        *self.hooks.lock() = Some(hooks);
    }

    pub fn hooks(&self) -> Option<Arc<dyn UiHooks>> {
        self.hooks.lock().clone()
    }

    pub fn set_hotkey_issue(&self, issue: Option<String>) {
        *self.hotkey_issue.lock() = issue;
    }

    pub fn root(&self) -> &Path {
        self.store.root()
    }
    pub fn models_root(&self) -> PathBuf {
        self.store.model_dir()
    }
    pub fn temp_root(&self) -> PathBuf {
        self.store.temp_dir()
    }

    /// Active reason the scheduler must not dequeue/start new heavy work.
    /// `recording` covers starting/recording/saving/recovering; `import` covers
    /// audio import setup and library import; `input-check` covers preflight and
    /// the 3-second test recording; `enrollment` covers voiceprint enrollment.
    pub fn scheduler_block_reason(&self) -> Option<&'static str> {
        #[cfg(debug_assertions)]
        {
            if let Some(reason) = *self.qa_scheduler_block.lock() {
                return Some(reason);
            }
        }
        if self.recording.lock().is_some() || self.recording_activity.load(Ordering::SeqCst) > 0 {
            return Some("recording");
        }
        if self
            .enroll
            .lock()
            .as_ref()
            .map(|e| e.active)
            .unwrap_or(false)
        {
            return Some("enrollment");
        }
        if self.store.is_importing() {
            return Some("import");
        }
        if self.input_checks.load(Ordering::SeqCst) > 0 {
            return Some("input-check");
        }
        None
    }

    /// QA/test hook (debug builds only): simulate a foreground activity. Pass
    /// `None` to resume scheduling.
    #[cfg(debug_assertions)]
    pub fn qa_set_scheduler_block(&self, reason: Option<&'static str>) {
        *self.qa_scheduler_block.lock() = reason;
    }

    /// QA-only counter of worker yield waits (deterministic pause detection).
    #[cfg(debug_assertions)]
    pub fn qa_yield_hits(&self) -> usize {
        self.qa_yield_hits.load(Ordering::SeqCst)
    }

    #[cfg(debug_assertions)]
    pub(crate) fn note_qa_yield(&self) {
        self.qa_yield_hits.fetch_add(1, Ordering::SeqCst);
    }

    pub(crate) fn activity_guard<'a>(&'a self, counter: &'a AtomicUsize) -> ActivityGuard<'a> {
        counter.fetch_add(1, Ordering::SeqCst);
        ActivityGuard(counter)
    }

    pub fn register_grant(&self, path: &Path, purpose: &str) -> String {
        let token = domain::new_id();
        let mut store = self.tokens.lock();
        store.grants.insert(
            token.clone(),
            Grant {
                path: path.to_path_buf(),
                purpose: purpose.to_string(),
                expires: Instant::now() + Duration::from_secs(1800),
            },
        );
        token
    }

    pub fn resolve_grant(&self, token: &str, purpose: &str) -> Result<PathBuf, Fault> {
        let mut store = self.tokens.lock();
        store.grants.retain(|_, g| g.expires > Instant::now());
        let grant = store.grants.get(token).ok_or_else(|| {
            Fault::new(codes::WRONG_SCOPE, "文件选择已过期，请重新选择。")
        })?;
        if grant.purpose != purpose {
            return Err(Fault::new(codes::WRONG_SCOPE, "这个文件授权不能用于当前操作。"));
        }
        Ok(grant.path.clone())
    }

    pub fn register_image(&self, path: PathBuf, sha256: String) -> String {
        let token = domain::new_id();
        self.tokens.lock().images.insert(
            token.clone(),
            ImageToken {
                path,
                sha256,
                expires: Instant::now() + Duration::from_secs(300),
            },
        );
        token
    }

    pub fn resolve_image(&self, token: &str) -> Option<ImageToken> {
        let mut store = self.tokens.lock();
        store.images.retain(|_, g| g.expires > Instant::now());
        store.images.get(token).map(|t| ImageToken {
            path: t.path.clone(),
            sha256: t.sha256.clone(),
            expires: t.expires,
        })
    }

    pub fn emit_event(
        &self,
        type_: &str,
        meeting_id: Option<&str>,
        job_id: Option<&str>,
        attempt: Option<u32>,
        revision: Option<u64>,
        payload: serde_json::Value,
    ) -> Result<i64, Fault> {
        self.store
            .emit(type_, meeting_id, job_id, attempt, revision, payload)
    }

    pub fn run_hook(&self, f: impl FnOnce(&dyn UiHooks) -> Result<(), Fault>) -> Result<(), Fault> {
        match self.hooks() {
            Some(hooks) => f(hooks.as_ref()),
            None => Err(Fault::new(codes::APP_REQUIRED, "这个操作需要打开声迹窗口。")),
        }
    }

    // ------------------------------------------------------------------
    // Preferences and bootstrap
    // ------------------------------------------------------------------

    pub fn raw_preferences(&self) -> Result<serde_json::Value, Fault> {
        self.store.read(|conn| {
            let s: String = conn
                .query_row("SELECT value_json FROM settings WHERE key='preferences'", [], |r| r.get(0))
                .map_err(db_fault)?;
            serde_json::from_str(&s).map_err(|e| Fault::new(codes::INTERNAL, format!("设置无法解析：{e}")))
        })
    }

    pub fn read_preferences(&self) -> Result<Preferences, Fault> {
        let raw = self.raw_preferences()?;
        self.preferences_from_value(&raw)
    }

    fn preferences_from_value(&self, raw: &serde_json::Value) -> Result<Preferences, Fault> {
        let mode = raw.get("mode").and_then(|v| v.as_str()).and_then(Mode::parse).unwrap_or(Mode::Transcript);
        let model = raw.get("model").and_then(|v| v.as_str()).and_then(Model::parse).unwrap_or(Model::SenseVoice);
        let summary_v = raw.get("summary").cloned().unwrap_or(serde_json::Value::Null);
        let preset = summary_v.get("preset").and_then(|v| v.as_str()).unwrap_or("local").to_string();
        let base_url = summary_v.get("baseUrl").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let summary_model = summary_v.get("model").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let sends_images = summary_v.get("sendsImages").and_then(|v| v.as_bool()).unwrap_or(false);
        let mut has_key = false;
        if preset != "local" {
            if let Ok(url) = completion_url(&base_url) {
                has_key = self
                    .secrets
                    .get(&format!("summary:{url}"))
                    .ok()
                    .flatten()
                    .is_some();
            }
        }
        let mut hotkeys: BTreeMap<String, String> = BTreeMap::new();
        if let Some(obj) = raw.get("hotkeys").and_then(|v| v.as_object()) {
            for (k, v) in obj {
                if let Some(s) = v.as_str() {
                    hotkeys.insert(k.clone(), s.to_string());
                }
            }
        }
        for action in [
            HotAction::Record,
            HotAction::Capture,
            HotAction::Note,
            HotAction::Mark,
        ] {
            hotkeys
                .entry(action.as_str().to_string())
                .or_insert_with(|| action.default_combo().to_string());
        }
        let active_skill_id = raw
            .get("activeSkillId")
            .and_then(|v| v.as_str())
            .unwrap_or(domain::SKILL_GENERAL_ID)
            .to_string();
        let archive_dir = raw
            .get("archiveDir")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string());
        let revision: u64 = self
            .store
            .read(|conn| {
                conn.query_row(
                    "SELECT revision FROM settings WHERE key='preferences'",
                    [],
                    |r| r.get::<_, i64>(0),
                )
                .map_err(db_fault)
            })
            .unwrap_or(1)
            .max(1) as u64;
        let (transcription_base, transcription_model) = self
            .store
            .read(|conn| {
                let mut stmt = conn
                    .prepare("SELECT base_url, model FROM providers WHERE id='transcription'")
                    .map_err(db_fault)?;
                let mut rows = stmt
                    .query_map([], |r| {
                        Ok((
                            r.get::<_, Option<String>>(0)?.unwrap_or_default(),
                            r.get::<_, Option<String>>(1)?.unwrap_or_default(),
                        ))
                    })
                    .map_err(db_fault)?;
                match rows.next() {
                    Some(row) => row.map_err(db_fault),
                    None => Ok((String::new(), String::new())),
                }
            })
            .unwrap_or((String::new(), String::new()));
        let mut transcription_has_key = false;
        if let Ok(origin) = workspace_origin(&transcription_base) {
            transcription_has_key = self
                .secrets
                .get(&format!("transcription:{origin}"))
                .ok()
                .flatten()
                .is_some();
        }
        Ok(Preferences {
            mode,
            model,
            summary: Provider {
                preset,
                base_url,
                model: summary_model,
                sends_images,
            },
            hotkeys,
            active_skill_id,
            archive_dir,
            has_key,
            revision,
            transcription: Some(TranscriptionPreferences {
                preset: "qwen".into(),
                base_url: transcription_base,
                model: if transcription_model.is_empty() {
                    "qwen-audio-3.1-asr-flash-filetrans".into()
                } else {
                    transcription_model
                },
                has_key: transcription_has_key,
            }),
            library_dir: Some(self.root().to_string_lossy().to_string()),
            hotkey_issue: self.hotkey_issue.lock().clone(),
        })
    }

    pub fn update_preferences_json(
        &self,
        f: impl FnOnce(&mut serde_json::Value) -> Result<(), Fault>,
    ) -> Result<Preferences, Fault> {
        let updated = self.store.tx(|tx| {
            let s: String = tx
                .query_row("SELECT value_json FROM settings WHERE key='preferences'", [], |r| r.get(0))
                .map_err(db_fault)?;
            let mut raw: serde_json::Value =
                serde_json::from_str(&s).map_err(|e| Fault::new(codes::INTERNAL, format!("设置无法解析：{e}")))?;
            f(&mut raw)?;
            let current_rev: i64 = tx
                .query_row(
                    "SELECT revision FROM settings WHERE key='preferences'",
                    [],
                    |r| r.get::<_, i64>(0),
                )
                .map_err(db_fault)?;
            let rev: i64 = current_rev + 1;
            tx.execute(
                "UPDATE settings SET value_json=?1, revision=?2 WHERE key='preferences'",
                params![raw.to_string(), rev],
            )
            .map_err(db_fault)?;
            emit_tx(
                tx,
                "settings.changed",
                None,
                None,
                None,
                Some(rev as u64),
                serde_json::json!({"revision": rev}),
            )?;
            Ok(raw)
        })?;
        self.preferences_from_value(&updated)
    }

    pub fn guide_seen(&self) -> Result<bool, Fault> {
        self.store.read(|conn| {
            let v: Option<String> = conn
                .query_row("SELECT value_json FROM settings WHERE key='guide'", [], |r| r.get(0))
                .optional()
                .map_err(db_fault)?;
            Ok(v.map(|s| s.trim() == "true").unwrap_or(false))
        })
    }

    pub fn mark_guide_seen(&self) -> Result<(), Fault> {
        self.store.write(|conn| {
            conn.execute(
                "UPDATE settings SET value_json='true', revision=revision+1 WHERE key='guide'",
                [],
            )
            .map_err(db_fault)?;
            Ok(())
        })
    }

    pub fn app_bootstrap(&self) -> Result<AppSnapshot, Fault> {
        self.app_bootstrap_with(true)
    }

    /// Same snapshot as `app_bootstrap`; `consume_guide` is false for secondary
    /// windows such as the HUD so they cannot consume the first-run guide.
    pub fn app_bootstrap_with(&self, consume_guide: bool) -> Result<AppSnapshot, Fault> {
        let seq = self.store.read(|conn| Ok(last_seq(conn)))?;
        let preferences = self.read_preferences()?;
        let guide = if consume_guide && !self.guide_seen()? {
            // Mac 74 `GuideLaunch.consume`: an old library with prior use must
            // not get the first-run tour even if its onboarding flag is absent
            // (for example after this Windows build's default `guide=false`
            // seed). Consume the flag in either case.
            let prior_use = self.has_prior_use()?;
            self.mark_guide_seen()?;
            !prior_use
        } else {
            false
        };
        let session = self.session_snapshot();
        let player = self.playback.status().map(player_dto);
        let jobs = self.store.read(|conn| jobs_for(conn, None))?;
        let assets = self.assets_snapshot()?;
        Ok(AppSnapshot {
            seq,
            preferences,
            guide,
            session,
            player,
            jobs,
            assets,
        })
    }

    /// Mac 74's `hasPriorUse`: existing recordings or a saved summary
    /// configuration mean the library is not first-run. The default provider
    /// rows are seeded with empty fields / `local` preset.
    fn has_prior_use(&self) -> Result<bool, Fault> {
        self.store.read(|conn| {
            let meetings: i64 = conn
                .query_row("SELECT COUNT(*) FROM meetings", [], |r| r.get(0))
                .map_err(db_fault)?;
            if meetings > 0 {
                return Ok(true);
            }
            let saved_summary: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM providers WHERE id='summary' AND (preset<>'local' OR base_url<>'' OR model<>'' OR secret_ref IS NOT NULL OR send_image<>0)",
                    [],
                    |r| r.get(0),
                )
                .map_err(db_fault)?;
            Ok(saved_summary > 0)
        })
    }

    pub fn assets_snapshot(&self) -> Result<Vec<Asset>, Fault> {
        let mut out = Vec::new();
        let bundled = self.resources.has_bundled_sense_voice();
        out.push(Asset {
            id: "senseVoice".into(),
            state: if bundled { "installed" } else { "missing" }.into(),
            bytes: if bundled { 302_000_000 } else { 0 },
            total: 302_000_000,
            reason: if bundled { None } else { Some("内置转写组件缺失，请重新安装声迹。".into()) },
        });
        for def in ASSET_DEFS {
            let total = asset_total(def);
            let installed = asset_installed(&self.models_root(), def);
            if installed.is_some() {
                out.push(Asset {
                    id: def.id.into(),
                    state: "installed".into(),
                    bytes: total,
                    total,
                    reason: None,
                });
            } else {
                let db = self.store.read(|conn| {
                    let r = conn
                        .query_row(
                            "SELECT state, path, reason, bytes FROM assets WHERE id=?1",
                            params![def.id],
                            |row| {
                                Ok((
                                    row.get::<_, String>(0)?,
                                    row.get::<_, Option<String>>(1)?,
                                    row.get::<_, Option<String>>(2)?,
                                    row.get::<_, i64>(3)?,
                                ))
                            },
                        )
                        .optional()
                        .map_err(db_fault)?;
                    Ok(r)
                })?;
                let (state, bytes, reason) = match db {
                    Some((state, _, reason, bytes))
                        if matches!(state.as_str(), "downloading" | "verifying" | "failed" | "cancelled") =>
                    {
                        (state, bytes.max(0) as u64, reason)
                    }
                    _ => ("missing".into(), 0, None),
                };
                out.push(Asset {
                    id: def.id.into(),
                    state,
                    bytes,
                    total,
                    reason,
                });
            }
        }
        Ok(out)
    }

    pub fn scan_assets(&self) -> Result<Vec<Asset>, Fault> {
        let mut out = self.assets_snapshot()?;
        for asset in out.iter_mut() {
            if asset.id == "senseVoice" {
                continue;
            }
            if let Some(def) = asset_def(&asset.id) {
                if asset.state == "installed" {
                    let ok = crate::resources::verify_asset(&self.models_root(), def);
                    if !ok {
                        asset.state = "failed".into();
                        asset.reason = Some("模型校验失败，请重新下载。".into());
                        asset.bytes = 0;
                    }
                }
            }
        }
        Ok(out)
    }

    pub fn session_snapshot(&self) -> Option<Session> {
        let state = self.recording.lock();
        let state = state.as_ref()?;
        let snap = state.recorder.snapshot();
        Some(Session {
            id: state.session_id.clone(),
            meeting_id: state.meeting_id.clone(),
            phase: if state.recorder.is_recording() { "recording".into() } else { "saving".into() },
            time_ms: snap.elapsed_ms,
            streams: snap
                .streams
                .iter()
                .map(|s| Stream {
                    track: s.track,
                    state: s.state.clone(),
                    peak: s.peak,
                    frames: s.frames,
                    last_frame_ms: s.last_frame_ms,
                })
                .collect(),
            issues: snap.incidents,
        })
    }

    /// Called once by the primary desktop instance at startup. Unsealed
    /// recordings become interrupted meetings whose readable PCM remains
    /// available for playback and recovery.
    pub fn recover_interrupted_meetings(&self) -> Result<(), Fault> {
        let _recovering = self.activity_guard(&self.recording_activity);
        let rows: Vec<(String, String)> = self.store.read(|conn| {
            let mut stmt = conn
                .prepare("SELECT id,extra_json FROM meetings WHERE status IN ('active','saving')")
                .map_err(db_fault)?;
            let rows = stmt
                .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
                .map_err(db_fault)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(db_fault)?;
            Ok(rows)
        })?;
        for (id, extra_json) in rows {
            let mut extra: serde_json::Value =
                serde_json::from_str(&extra_json).unwrap_or_else(|_| serde_json::json!({}));
            if let Some(obj) = extra.as_object_mut() {
                obj.insert("recovered".into(), serde_json::json!(false));
                obj.insert("recoveryReason".into(), serde_json::json!("上次录音未正常结束"));
            }
            let dir = self.store.meeting_dir(&id);
            let mut max_frames: u64 = 0;
            for track in [Track::Microphone, Track::Meeting] {
                let path = self.store.pcm_path(&id, track);
                if let Ok(meta) = std::fs::metadata(&path) {
                    let frames = meta.len() / 2;
                    if frames == 0 {
                        continue;
                    }
                    max_frames = max_frames.max(frames);
                    self.store.write(|conn| {
                        conn.execute(
                            "INSERT OR IGNORE INTO tracks(meeting_id,track,path,sample_rate,channels,frames,origin_offset) VALUES(?1,?2,?3,48000,1,?4,0)",
                            params![id, track.as_str(), format!("{}.pcm", track.as_str()), frames as i64],
                        )
                        .map_err(db_fault)?;
                        Ok(())
                    })?;
                }
            }
            let duration_ms = (max_frames * 1000 / 48000) as i64;
            let meeting = self
                .store
                .read(|conn| load_meeting(conn, &id))?
                .ok_or_else(|| Fault::new(codes::NOT_FOUND, "找不到异常退出的会议。"))?;
            let started_at = meeting.started_at.clone();
            let status = "interrupted";
            let _ = std::fs::create_dir_all(&dir);
            let manifest = serde_json::json!({
                "id": id,
                "title": meeting.title,
                "startedAt": started_at,
                "status": status,
                "duration": duration_ms as f64 / 1000.0,
                "mode": "feishu"
            });
            let _ = std::fs::write(
                self.store.meeting_json_path(&id),
                serde_json::to_vec(&manifest).unwrap_or_default(),
            );
            self.store.tx(|tx| {
                tx.execute(
                    "UPDATE meetings SET status='interrupted', duration_ms=?1, revision=revision+1, extra_json=?2 WHERE id=?3",
                    params![duration_ms, extra.to_string(), id],
                )
                .map_err(db_fault)?;
                emit_tx(
                    tx,
                    "meeting.changed",
                    Some(&id),
                    None,
                    None,
                    None,
                    serde_json::json!({"meetingId": id, "recovered": true}),
                )?;
                Ok(())
            })?;
        }
        Ok(())
    }
}

impl Engine {
    /// `migration.run` 的库级选项入口：按需读取 Windows 当前声纹模型版本/维度。
    pub fn migration_run_with_options(
        &self,
        folder_grant: &str,
        preview: bool,
        token: Option<&str>,
        mut options: crate::import::ImportOptions,
    ) -> Result<Migration, Fault> {
        let _importing = self.store.import_guard();
        let source = self.resolve_grant(folder_grant, "migration")?;
        if options.include_voiceprints && (preview || options.voice_consent) {
            options.voice_model_version = Some(crate::ops_voice::model_version(&self.resources));
            if options.voice_dimension.is_none() {
                options.voice_dimension = crate::voice_embed::VoiceEmbedder::load(&self.resources)
                    .ok()
                    .map(|e| e.dim());
            }
        }
        crate::import::run_with_options(&self.store, &source, preview, token, &options)
    }
}

pub fn player_dto(p: shengji_platform::playback::PlayerView) -> Player {
    Player {
        id: p.id,
        meeting_id: p.meeting_id,
        track: p.track,
        position_ms: p.position_ms,
        playing: p.playing,
        duration_ms: p.duration_ms,
        tour_index: p.tour_index,
    }
}

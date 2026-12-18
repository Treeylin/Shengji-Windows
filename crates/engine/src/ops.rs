use crate::intelligence::{resolve_summary_provider, resolve_transcription_provider};
use crate::jobs;
use crate::resources::{asset_def, asset_dir, asset_installed, manifest_digest, verify_asset};
use crate::service::{player_dto, Engine, RecordingState};
use crate::util::*;
use rusqlite::{params, OptionalExtension};
use shengji_domain as domain;
use shengji_domain::types::*;
use shengji_domain::{codes, Fault};
use shengji_domain::text::escape_like;
use shengji_platform::recorder::Recorder;
use shengji_store::emit_tx;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

fn require_meeting(conn: &rusqlite::Connection, meeting_id: &str) -> Result<Meeting, Fault> {
    let meeting = load_meeting(conn, meeting_id)?
        .ok_or_else(|| Fault::new(codes::NOT_FOUND, "找不到这场会议。"))?;
    if meeting.status == "trashed" {
        return Err(Fault::new(codes::NOT_FOUND, "这场会议已在回收站。"));
    }
    Ok(meeting)
}

fn require_doc(conn: &rusqlite::Connection, version_id: &str) -> Result<Doc, Fault> {
    let doc = load_doc(conn, version_id)?
        .ok_or_else(|| Fault::new(codes::NOT_FOUND, "找不到这份逐字稿。"))?;
    Ok(doc)
}

fn temp_title(conn: &rusqlite::Connection) -> Result<String, Fault> {
    let base = format!("新录音 {}", chrono::Local::now().format("%m-%d %H:%M"));
    for i in 1..100 {
        let candidate = if i == 1 { base.clone() } else { format!("{base} ({i})") };
        let exists: Option<i64> = conn
            .query_row(
                "SELECT 1 FROM meetings WHERE title=?1 AND status != 'trashed' LIMIT 1",
                params![candidate],
                |r| r.get(0),
            )
            .optional()
            .map_err(db_fault)?;
        if exists.is_none() {
            return Ok(candidate);
        }
    }
    Ok(format!("{base} ({})", domain::new_id().chars().take(4).collect::<String>()))
}

fn write_entry_json(engine: &Engine, meeting_id: &str, entry: &Entry) -> std::io::Result<()> {
    let dir = engine.store.entry_dir(meeting_id, &entry.id);
    std::fs::create_dir_all(&dir)?;
    let mut value = serde_json::json!({
        "kind": entry.kind,
        "id": entry.id,
        "seconds": entry.time_ms as f64 / 1000.0,
    });
    if let Some(text) = &entry.text {
        value["text"] = serde_json::json!(text);
    }
    std::fs::write(dir.join("entry.json"), serde_json::to_vec(&value).unwrap_or_default())
}

fn track_duration_ms(engine: &Engine, meeting_id: &str, track: Track) -> Result<i64, Fault> {
    let path = engine.store.pcm_path(meeting_id, track);
    let len = std::fs::metadata(&path)
        .map_err(|_| Fault::new(codes::ASSET_MISSING, "这条音轨不存在或已被移除。"))?
        .len();
    Ok((len / 2 * 1000 / 48000) as i64)
}

fn target_process_names(engine: &Engine) -> Vec<String> {
    let mut names = vec!["feishu.exe".to_string(), "lark.exe".to_string()];
    if engine.cfg.qa {
        if let Ok(extra) = std::env::var("SHENGJI_TEST_AUDIO_TARGET") {
            for n in extra.split(',').map(|s| s.trim()).filter(|s| !s.is_empty()) {
                names.push(n.to_string());
            }
        }
    }
    names
}

impl Engine {
    // ------------------------------------------------------------------
    // App and window-level actions
    // ------------------------------------------------------------------
    pub fn app_activate(&self, target: Route) -> Result<Ack, Fault> {
        let hooks = self
            .hooks()
            .ok_or_else(|| Fault::new(codes::APP_REQUIRED, "需要打开声迹窗口后重试。"))?;
        hooks.open_route(&target)?;
        Ok(Ack { accepted: true })
    }

    pub fn app_exit(&self, intent: &str) -> Result<Ack, Fault> {
        match intent {
            "cancel" => Ok(Ack { accepted: true }),
            "quit" => {
                if self.recording.lock().is_some() {
                    return Err(Fault::new(
                        codes::BUSY,
                        "正在录音，请先结束并保存，或继续录音。",
                    )
                    .action("record-stop"));
                }
                self.run_hook(|h| h.quit())?;
                Ok(Ack { accepted: true })
            }
            "save" => {
                if let Some(session) = self.session_snapshot() {
                    self.record_stop(&session.id)?;
                }
                self.run_hook(|h| h.quit())?;
                Ok(Ack { accepted: true })
            }
            _ => Err(Fault::new(codes::INVALID_REQUEST, "未知的退出方式。")),
        }
    }

    // ------------------------------------------------------------------
    // Meetings and clipboard
    // ------------------------------------------------------------------
    pub fn meeting_list(&self, query: &str, offset: usize, limit: usize) -> Result<Page<Meeting>, Fault> {
        let limit = limit.clamp(1, 500);
        let offset = offset.min(i64::MAX as usize) as i64;
        let query = query.trim();
        let like = format!("%{}%", escape_like(query));
        self.store.read(|conn| {
            let total: i64 = if query.is_empty() {
                conn.query_row(
                    "SELECT count(*) FROM meetings WHERE status != 'trashed'",
                    [],
                    |r| r.get(0),
                )
                .map_err(db_fault)?
            } else {
                conn.query_row(
                    "SELECT count(*) FROM meetings WHERE status != 'trashed' AND title LIKE ?1 ESCAPE '\\'",
                    params![like],
                    |r| r.get(0),
                )
                .map_err(db_fault)?
            };
            let mut stmt = conn
                .prepare(
                    "SELECT id FROM meetings WHERE status != 'trashed' AND (?1 = '' OR title LIKE ?2 ESCAPE '\\') ORDER BY started_at DESC, id DESC LIMIT ?3 OFFSET ?4",
                )
                .map_err(db_fault)?;
            let ids: Vec<String> = stmt
                .query_map(params![query, like, limit as i64, offset], |r| r.get(0))
                .map_err(db_fault)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(db_fault)?;
            let mut items = Vec::new();
            for id in ids {
                if let Some(m) = load_meeting(conn, &id)? {
                    items.push(m);
                }
            }
            let total = total as usize;
            let next = if offset as usize + items.len() < total {
                Some(offset as usize + items.len())
            } else {
                None
            };
            Ok(Page { items, total, next_offset: next })
        })
    }

    pub fn meeting_open(&self, meeting_id: &str, model: Option<Model>) -> Result<Detail, Fault> {
        self.store.tx(|conn| {
            let meeting = require_meeting(conn, meeting_id)?;
            let incidents = load_incidents(conn, meeting_id)?;
            let timeline = load_entries(conn, meeting_id, false)?;
            let doc_id = if let Some(model) = model {
                active_doc(conn, meeting_id, model.as_str())?
            } else {
                any_active_doc(conn, meeting_id)?.map(|(id, _)| id)
            };
            if let Some(id) = doc_id.as_deref() {
                // W74-08: opening an old transcript refreshes its derived
                // glossary layer from raw + current terms + local choices.
                crate::ops_text::refresh_glossary_display(conn, id)?;
            }
            let active_doc_val = match doc_id.as_deref() {
                Some(id) => load_doc(conn, id)?,
                None => None,
            };
            let minutes_val = match crate::minutes::read_minutes(conn, meeting_id, None)? {
                Some(m) => Some(m),
                None => None,
            };
            let jobs = jobs_for(conn, Some(meeting_id))?;
            Ok(Detail {
                meeting,
                incidents,
                timeline,
                active_doc: active_doc_val,
                minutes: minutes_val,
                jobs,
            })
        })
    }

    pub fn meeting_rename(&self, meeting_id: &str, title: &str, expected_rev: Option<u64>) -> Result<Meeting, Fault> {
        let title = clean_title(title);
        if title.is_empty() {
            return Err(Fault::new(codes::INVALID_REQUEST, "会议名称不能为空。"));
        }
        if title.chars().count() > 200 {
            return Err(Fault::new(codes::INVALID_REQUEST, "会议名称过长。"));
        }
        self.store.tx(|tx| {
            let meeting = require_meeting(tx, meeting_id)?;
            if let Some(rev) = expected_rev {
                if meeting.revision != rev {
                    return Err(Fault::new(codes::STALE_REVISION, "会议已更新，请刷新后重试。"));
                }
            }
            tx.execute(
                "UPDATE meetings SET title=?1, manual_title=1, revision=revision+1 WHERE id=?2",
                params![title, meeting_id],
            )
            .map_err(db_fault)?;
            tx.execute(
                "UPDATE archives SET status='pending' WHERE meeting_id=?1",
                params![meeting_id],
            )
            .map_err(db_fault)?;
            let updated = require_meeting(tx, meeting_id)?;
            emit_tx(
                tx,
                "meeting.changed",
                Some(meeting_id),
                None,
                None,
                Some(updated.revision),
                serde_json::to_value(&updated).unwrap_or(serde_json::Value::Null),
            )?;
            Ok(updated)
        })
    }

    pub fn meeting_title(&self, meeting_id: &str, allow_overwrite: bool) -> Result<Job, Fault> {
        let meeting = self.store.read(|conn| require_meeting(conn, meeting_id))?;
        if meeting.status == "active" || meeting.status == "saving" {
            return Err(Fault::new(codes::BUSY, "录音结束后才能生成标题。"));
        }
        let doc = self.store.read(|conn| -> Result<Doc, Fault> {
            let (id, _) = any_active_doc(conn, meeting_id)?
                .ok_or_else(|| Fault::new(codes::NOT_FOUND, "先生成逐字稿，再用 AI 命名。"))?;
            load_doc(conn, &id)?
                .ok_or_else(|| Fault::new(codes::NOT_FOUND, "先生成逐字稿，再用 AI 命名。"))
        })?;
        jobs::create_job(
            &self.store,
            meeting_id,
            "title",
            doc.model,
            Mode::Transcript,
            serde_json::json!({"allowOverwrite": allow_overwrite}),
            meeting.revision as i64,
        )
    }

    pub fn meeting_trash(&self, meeting_id: &str, confirm: bool) -> Result<Ack, Fault> {
        if !confirm {
            return Err(Fault::new(codes::NO_CONSENT, "删除会议前需要确认。"));
        }
        if let Some(session) = self.session_snapshot() {
            if session.meeting_id == meeting_id {
                return Err(Fault::new(codes::BUSY, "正在录音的会议不能删除。"));
            }
        }
        let live_jobs: i64 = self.store.read(|conn| {
            conn.query_row(
                "SELECT count(*) FROM jobs WHERE meeting_id=?1 AND stage NOT IN ('complete','failed','cancelled')",
                params![meeting_id],
                |r| r.get(0),
            )
            .map_err(db_fault)
        })?;
        if live_jobs > 0 {
            return Err(Fault::new(codes::BUSY, "这场会议仍有后台任务在处理，完成或取消后再删除。"));
        }
        self.store.read(|conn| {
            require_meeting(conn, meeting_id)?;
            Ok(())
        })?;
        let dir = self.store.meeting_dir(meeting_id);
        if dir.exists() {
            shengji_platform::system::recycle_path(&dir).map_err(|mut f| {
                f.message = "无法把录音移入回收站，会议已保留。请检查文件是否被占用后重试。".into();
                f
            })?;
        }
        self.store.tx(|tx| {
            tx.execute(
                "UPDATE meetings SET status='trashed', revision=revision+1 WHERE id=?1",
                params![meeting_id],
            )
            .map_err(db_fault)?;
            tx.execute("DELETE FROM archives WHERE meeting_id=?1", params![meeting_id])
                .map_err(db_fault)?;
            emit_tx(
                tx,
                "meeting.removed",
                Some(meeting_id),
                None,
                None,
                None,
                serde_json::json!({"meetingId": meeting_id}),
            )?;
            Ok(())
        })?;
        Ok(Ack { accepted: true })
    }

    pub fn clipboard_copy(&self, kind: &str, meeting_id: &str, target_id: Option<&str>) -> Result<Ack, Fault> {
        let text = self.store.read(|conn| {
            let meeting = require_meeting(conn, meeting_id)?;
            match kind {
                "title" => Ok(meeting.title),
                "raw" | "corrected" => {
                    let (_, model) = any_active_doc(conn, meeting_id)?
                        .ok_or_else(|| Fault::new(codes::NOT_FOUND, "还没有可复制的逐字稿。"))?;
                    let doc_id = active_doc(conn, meeting_id, &model)?
                        .ok_or_else(|| Fault::new(codes::NOT_FOUND, "还没有可复制的逐字稿。"))?;
                    let segments = load_segments(conn, &doc_id)?;
                    if segments.is_empty() {
                        return Err(Fault::new(codes::NOT_FOUND, "还没有可复制的逐字稿。"));
                    }
                    if let Some(target) = target_id {
                        let seg = segments
                            .iter()
                            .find(|s| s.id == target)
                            .ok_or_else(|| Fault::new(codes::NOT_FOUND, "找不到这句逐字稿。"))?;
                        return Ok(if kind == "raw" {
                            seg.raw.clone()
                        } else {
                            seg.display.clone()
                        });
                    }
                    if kind == "raw" {
                        // Raw transcript never substitutes the corrected display text
                        // and, like the source app, does not filter hidden echo rows.
                        return Ok(segments
                            .iter()
                            .map(|s| s.raw.clone())
                            .collect::<Vec<_>>()
                            .join("\n"));
                    }
                    let names: std::collections::HashMap<String, String> = load_speakers(conn, &doc_id)?
                        .into_iter()
                        .map(|s| (s.id, s.name))
                        .collect();
                    let mut lines: Vec<String> = Vec::new();
                    for seg in segments.iter().filter(|s| !s.hidden_echo) {
                        let name = names
                            .get(seg.speaker_id.as_deref().unwrap_or(""))
                            .cloned()
                            .unwrap_or_else(|| "待确认".into());
                        lines.push(format!(
                            "[{}] {} · {}  {}",
                            clock_text(seg.start_ms),
                            name,
                            seg.track.label(),
                            seg.display
                        ));
                    }
                    Ok(lines.join("\n"))
                }
                "minutes" => {
                    let minutes = crate::minutes::read_minutes(conn, meeting_id, target_id)?
                        .ok_or_else(|| Fault::new(codes::NOT_FOUND, "还没有可复制的纪要。"))?;
                    Ok(minutes.markdown)
                }
                "note" => {
                    let entry_id = target_id.ok_or_else(|| Fault::new(codes::INVALID_REQUEST, "缺少要复制的笔记。"))?;
                    let body: Option<String> = conn
                        .query_row(
                            "SELECT body FROM entries WHERE id=?1 AND meeting_id=?2 AND removed_at IS NULL",
                            params![entry_id, meeting_id],
                            |r| r.get(0),
                        )
                        .optional()
                        .map_err(db_fault)?;
                    body.ok_or_else(|| Fault::new(codes::NOT_FOUND, "这条记录已不存在。"))
                }
                _ => Err(Fault::new(codes::INVALID_REQUEST, "未知的复制内容。")),
            }
        })?;
        shengji_platform::system::copy_text(&text)?;
        Ok(Ack { accepted: true })
    }

    pub fn shell_reveal(&self, kind: &str, meeting_id: Option<&str>, entry_id: Option<&str>) -> Result<Ack, Fault> {
        let path: PathBuf = match kind {
            "library" => self.root().to_path_buf(),
            "meeting" => {
                let id = meeting_id.ok_or_else(|| Fault::new(codes::INVALID_REQUEST, "缺少会议。"))?;
                self.store.read(|conn| {
                    require_meeting(conn, id)?;
                    Ok(())
                })?;
                self.store.meeting_dir(id)
            }
            "entry" | "image" => {
                let id = meeting_id.ok_or_else(|| Fault::new(codes::INVALID_REQUEST, "缺少会议。"))?;
                let entry = entry_id.ok_or_else(|| Fault::new(codes::INVALID_REQUEST, "缺少记录。"))?;
                if kind == "image" {
                    self.store.entry_png_path(id, entry)
                } else {
                    self.store.entry_dir(id, entry)
                }
            }
            "archive" => {
                self.store.read(|conn| {
                    let archive: Option<(String, String)> = conn
                        .query_row(
                            "SELECT path, meeting_id FROM archives WHERE meeting_id=?1",
                            params![meeting_id.unwrap_or("")],
                            |r| Ok((r.get(0)?, r.get(1)?)),
                        )
                        .optional()
                        .map_err(db_fault)?;
                    if let Some((path, _)) = archive {
                        return Ok(PathBuf::from(path));
                    }
                    let pref_json: Option<String> = conn
                        .query_row(
                            "SELECT value_json FROM settings WHERE key='preferences'",
                            [],
                            |r| r.get::<_, String>(0),
                        )
                        .optional()
                        .map_err(db_fault)?;
                    let dir: Option<String> = pref_json
                        .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
                        .and_then(|v| v.get("archiveDir").and_then(|d| d.as_str()).map(|s| s.to_string()));
                    dir.map(PathBuf::from)
                        .ok_or_else(|| Fault::new(codes::NOT_FOUND, "尚未设置归档位置。"))
                })?
            }
            _ => return Err(Fault::new(codes::INVALID_REQUEST, "未知的打开位置。")),
        };
        if !path.exists() {
            return Err(Fault::new(codes::NOT_FOUND, "对应文件或目录已不存在。"));
        }
        shengji_platform::system::reveal_in_explorer(&path)?;
        Ok(Ack { accepted: true })
    }

    // ------------------------------------------------------------------
    // Recording, preflight and timeline
    // ------------------------------------------------------------------
    pub fn record_preflight(&self) -> Result<Vec<Check>, Fault> {
        let _checking = self.activity_guard(&self.input_checks);
        let input = shengji_platform::system::default_input_device_name();
        let names = target_process_names(self);
        let target = shengji_platform::system::find_process_tree(&names);
        let mut checks = Vec::new();
        match input {
            Some(name) => checks.push(Check {
                kind: "microphone".into(),
                state: "ready".into(),
                message: format!("麦克风可用：{name}"),
                action: None,
            }),
            None => checks.push(Check {
                kind: "microphone".into(),
                state: "blocked".into(),
                message: "没有可用的麦克风。请检查设备连接和系统隐私设置。".into(),
                action: Some("settings:microphone".into()),
            }),
        }
        match target {
            Some(t) => checks.push(Check {
                kind: "meeting".into(),
                state: "ready".into(),
                message: format!("已找到飞书音源（{}），录音时会自动接入。", t.root_name),
                action: None,
            }),
            None => checks.push(Check {
                kind: "meeting".into(),
                state: "waiting".into(),
                message: "未检测到飞书声音。仍可录现场，加入会议后会自动接入。".into(),
                action: None,
            }),
        }
        // Probe a real primary-display capture instead of assuming screenshot
        // permission on Windows; a failed capture is surfaced before recording.
        let screenshot = match shengji_platform::system::displays()
            .into_iter()
            .find(|d| d.primary)
        {
            Some(display) => match shengji_platform::screen::capture_display(&display.id) {
                Ok(capture) => match shengji_platform::screen::validate_png(&capture.png) {
                    Ok((w, h)) => Check {
                        kind: "screenshot".into(),
                        state: "ready".into(),
                        message: format!(
                            "可以截取当前屏幕（{w} × {h}）。截图会包含屏幕上的其他窗口。"
                        ),
                        action: None,
                    },
                    Err(fault) => Check {
                        kind: "screenshot".into(),
                        state: "error".into(),
                        message: format!("无法截取屏幕：{}", fault.message),
                        action: Some("test".into()),
                    },
                },
                Err(fault) => Check {
                    kind: "screenshot".into(),
                    state: "error".into(),
                    message: format!("无法截取屏幕：{}", fault.message),
                    action: Some("test".into()),
                },
            },
            None => Check {
                kind: "screenshot".into(),
                state: "error".into(),
                message: "找不到主显示器，无法截屏。".into(),
                action: Some("test".into()),
            },
        };
        checks.push(screenshot);
        Ok(checks)
    }

    pub fn record_test(&self) -> Result<Vec<Check>, Fault> {
        let _checking = self.activity_guard(&self.input_checks);
        if self.recording.lock().is_some() {
            return Err(Fault::new(codes::BUSY, "正在录音时不能试收音。"));
        }
        let test_root = self.store.temp_dir().join(format!("test-{}", domain::new_id()));
        let meeting_id = "test";
        let rec = match Recorder::start(&test_root, meeting_id, target_process_names(self)) {
            Ok(r) => r,
            Err(fault) => {
                let _ = std::fs::remove_dir_all(&test_root);
                return Ok(vec![
                    Check {
                        kind: "microphone".into(),
                        state: "error".into(),
                        message: fault.message,
                        action: Some("test".into()),
                    },
                    Check {
                        kind: "meeting".into(),
                        state: "waiting".into(),
                        message: "飞书声音未确认。".into(),
                        action: None,
                    },
                ]);
            }
        };
        std::thread::sleep(Duration::from_millis(3000));
        let snap = rec.snapshot();
        let stopped = rec.stop(None);
        let _ = std::fs::remove_dir_all(&test_root);
        if let Err(fault) = stopped {
            return Ok(vec![Check {
                kind: "microphone".into(),
                state: "error".into(),
                message: fault.message,
                action: Some("test".into()),
            }]);
        }
        let mic = snap.streams.iter().find(|s| s.track == Track::Microphone);
        let meet = snap.streams.iter().find(|s| s.track == Track::Meeting);
        Ok(vec![
            Check {
                kind: "microphone".into(),
                state: mic.map(|s| s.state == "live").unwrap_or(false).then(|| "ready".into()).unwrap_or_else(|| "error".into()),
                message: format!(
                    "试收音 3 秒：麦克风峰值 {:.3}，{} 帧。",
                    mic.map(|s| s.peak).unwrap_or(0.0),
                    mic.map(|s| s.frames).unwrap_or(0)
                ),
                action: None,
            },
            Check {
                kind: "meeting".into(),
                state: meet
                    .map(|s| matches!(s.state.as_str(), "live" | "silent"))
                    .unwrap_or(false)
                    .then(|| "ready".into())
                    .unwrap_or_else(|| "waiting".into()),
                message: match meet {
                    Some(s) if matches!(s.state.as_str(), "live" | "silent") => format!(
                        "试收音 3 秒：飞书声音峰值 {:.3}，{} 帧。",
                        s.peak, s.frames
                    ),
                    _ => "试收音期间没有收到飞书声音；现场录音仍可继续。".into(),
                },
                action: None,
            },
        ])
    }

    pub fn record_start(&self, title: Option<&str>) -> Result<Session, Fault> {
        let _starting = self.activity_guard(&self.recording_activity);
        if let Some(enroll) = self.enroll.lock().as_ref() {
            if enroll.active {
                return Err(Fault::new(codes::BUSY, "正在录入声纹，请等待完成或取消后再录音。"));
            }
        }
        if let Some(session) = self.session_snapshot() {
            if session.phase == "recording" {
                return Ok(session);
            }
            return Err(Fault::new(codes::BUSY, "录音正在保存，请稍候。"));
        }
        let requested = title.map(clean_title).filter(|s| !s.is_empty());
        let meeting_id = domain::new_id();
        let session_id = domain::new_id();
        let names = target_process_names(self);
        let recorder = Recorder::start(self.root(), &meeting_id, names.clone()).map_err(|mut f| {
            if f.code == codes::PERMISSION_DENIED {
                f.action = Some("settings:microphone".into());
            }
            f
        })?;
        let started_at = domain::now_iso();
        let insert = self.store.tx(|tx| {
            let title = match &requested {
                Some(t) => t.clone(),
                None => temp_title(tx)?,
            };
            tx.execute(
                "INSERT INTO meetings(id,title,manual_title,source,started_at,duration_ms,status,revision,extra_json) VALUES(?1,?2,?3,'room',?4,0,'active',1,'{}')",
                params![meeting_id, title, requested.is_some() as i64, started_at],
            )
            .map_err(db_fault)?;
            let meeting = load_meeting(tx, &meeting_id)?.unwrap();
            emit_tx(
                tx,
                "meeting.changed",
                Some(&meeting_id),
                None,
                None,
                Some(meeting.revision),
                serde_json::to_value(&meeting).unwrap(),
            )?;
            Ok(meeting)
        });
        if let Err(fault) = insert {
            let _ = recorder.stop(None);
            let _ = std::fs::remove_dir_all(self.store.meeting_dir(&meeting_id));
            return Err(fault);
        }
        {
            let mut state = self.recording.lock();
            *state = Some(RecordingState {
                session_id: session_id.clone(),
                meeting_id: meeting_id.clone(),
                recorder,
                started_at,
                title: requested.clone().unwrap_or_else(|| "新录音".into()),
                manual_title: requested.is_some(),
                target_names: names,
            });
        }
        let session = self
            .session_snapshot()
            .ok_or_else(|| Fault::new(codes::INTERNAL, "录音会话没有建立。"))?;
        let _ = self.emit_event(
            "record.phase",
            Some(&meeting_id),
            None,
            None,
            None,
            serde_json::to_value(&session).unwrap_or(serde_json::Value::Null),
        );
        if let Some(hooks) = self.hooks() {
            let _ = hooks.hud_show(true);
            let _ = hooks.tray_state(true);
        }
        Ok(session)
    }

    pub fn record_watch(&self, session_id: &str) -> Result<Session, Fault> {
        let snapshot = self.session_snapshot();
        let snapshot = snapshot.ok_or_else(|| Fault::new(codes::NOT_FOUND, "没有正在进行的录音。"))?;
        if snapshot.id != session_id {
            return Err(Fault::new(codes::WRONG_SCOPE, "录音会话已经切换。"));
        }
        Ok(snapshot)
    }

    pub fn record_status(&self) -> Result<Option<Session>, Fault> {
        Ok(self.session_snapshot())
    }

    pub fn record_reconnect(&self, session_id: &str, track: Track) -> Result<Ack, Fault> {
        let state = self.recording.lock();
        let state = state.as_ref().ok_or_else(|| Fault::new(codes::NOT_FOUND, "没有正在进行的录音。"))?;
        if state.session_id != session_id {
            return Err(Fault::new(codes::WRONG_SCOPE, "录音会话已经切换。"));
        }
        state.recorder.reconnect(track);
        Ok(Ack { accepted: true })
    }

    pub fn record_anchor(&self, session_id: &str) -> Result<Anchor, Fault> {
        let state = self.recording.lock();
        let state = state.as_ref().ok_or_else(|| Fault::new(codes::NOT_FOUND, "没有正在进行的录音。"))?;
        if state.session_id != session_id {
            return Err(Fault::new(codes::WRONG_SCOPE, "录音会话已经切换。"));
        }
        Ok(Anchor {
            meeting_id: state.meeting_id.clone(),
            session_id: Some(state.session_id.clone()),
            position_ms: state.recorder.elapsed_ms(),
            token: None,
        })
    }

    pub fn record_stop(&self, session_id: &str) -> Result<Meeting, Fault> {
        let (state, elapsed_at_stop) = {
            let guard = self.recording.lock();
            let state = guard
                .as_ref()
                .ok_or_else(|| Fault::new(codes::NOT_FOUND, "没有正在进行的录音。"))?;
            if state.session_id != session_id {
                return Err(Fault::new(codes::WRONG_SCOPE, "录音会话已经切换。"));
            }
            // Keep the state until persistence completes so the HUD keeps the
            // saving phase and a concurrent stop cannot start a second save.
            let elapsed = state.recorder.elapsed_ms();
            (
                RecordingStateSnapshot {
                    meeting_id: state.meeting_id.clone(),
                    started_at: state.started_at.clone(),
                    title: state.title.clone(),
                    manual_title: state.manual_title,
                },
                elapsed,
            )
        };
        let recorder = {
            let guard = self.recording.lock();
            guard.as_ref().unwrap().recorder.clone()
        };
        let stop = recorder.stop(None)?;
        let meeting_id = state.meeting_id.clone();
        let meeting_dir = self.store.meeting_dir(&meeting_id);
        let mic_path = self.store.pcm_path(&meeting_id, Track::Microphone);
        let meeting_path = self.store.pcm_path(&meeting_id, Track::Meeting);
        let mut mic_sha = None;
        let mut meeting_sha = None;
        if mic_path.exists() {
            mic_sha = sha256_file(&mic_path).ok();
        }
        if stop.meeting_exists && meeting_path.exists() {
            meeting_sha = sha256_file(&meeting_path).ok();
        }
        let source = if stop.meeting_exists { "feishu" } else { "room" };
        let saved = self.store.tx(|tx| {
            let current = load_meeting(tx, &meeting_id)?
                .ok_or_else(|| Fault::new(codes::NOT_FOUND, "找不到正在保存的会议。"))?;
            tx.execute(
                "UPDATE meetings SET status='complete', duration_ms=?1, source=?2, revision=revision+1, extra_json=?3 WHERE id=?4",
                params![stop.duration_ms, source, serde_json::json!({"recovered": false}).to_string(), meeting_id],
            )
            .map_err(db_fault)?;
            tx.execute(
                "INSERT OR REPLACE INTO tracks(meeting_id,track,path,sample_rate,channels,frames,sha256,origin_offset) VALUES(?1,'microphone','microphone.pcm',48000,1,?2,?3,0)",
                params![meeting_id, stop.mic_frames as i64, mic_sha],
            )
            .map_err(db_fault)?;
            if stop.meeting_exists {
                tx.execute(
                    "INSERT OR REPLACE INTO tracks(meeting_id,track,path,sample_rate,channels,frames,sha256,origin_offset) VALUES(?1,'meeting','meeting.pcm',48000,1,?2,?3,0)",
                    params![meeting_id, stop.meeting_frames as i64, meeting_sha],
                )
                .map_err(db_fault)?;
            }
            for incident in &stop.incidents {
                tx.execute(
                    "INSERT OR IGNORE INTO incidents(id,meeting_id,track,start_ms,end_ms,reason) VALUES(?1,?2,?3,?4,?5,?6)",
                    params![
                        incident.id,
                        meeting_id,
                        incident.track.as_str(),
                        incident.start_ms,
                        incident.end_ms,
                        incident.reason
                    ],
                )
                .map_err(db_fault)?;
            }
            let updated = load_meeting(tx, &meeting_id)?.unwrap();
            emit_tx(
                tx,
                "meeting.changed",
                Some(&meeting_id),
                None,
                None,
                Some(updated.revision),
                serde_json::to_value(&updated).unwrap(),
            )?;
            emit_tx(
                tx,
                "record.saved",
                Some(&meeting_id),
                None,
                None,
                Some(updated.revision),
                serde_json::json!({"meetingId": meeting_id, "title": updated.title}),
            )?;
            Ok((updated.clone(), current))
        });
        if let Err(fault) = saved {
            return Err(fault);
        }
        // Write a Mac-compatible meeting manifest for diagnostics and import compatibility.
        let manifest = serde_json::json!({
            "id": meeting_id,
            "title": state.title,
            "startedAt": chrono::DateTime::parse_from_rfc3339(&state.started_at)
                .map(|dt| dt.timestamp() as f64 - 978307200.0)
                .unwrap_or(0.0),
            "status": "complete",
            "duration": stop.duration_ms as f64 / 1000.0,
            "mode": if stop.meeting_exists { "feishu" } else { "room" },
            "manualTitle": state.manual_title,
        });
        let _ = std::fs::create_dir_all(&meeting_dir);
        let _ = std::fs::write(
            self.store.meeting_json_path(&meeting_id),
            serde_json::to_vec(&manifest).unwrap_or_default(),
        );
        let meeting = self.store.read(|conn| require_meeting(conn, &meeting_id))?;
        // Auto post-processing follows the saved preference. An explicit
        // desktop action can enqueue later with its own mode.
        let prefs = self.read_preferences()?;
        if prefs.mode != Mode::Manual && meeting.tracks.iter().any(|t| *t == Track::Microphone) {
            let mode = prefs.mode;
            let model = prefs.model;
            let _ = jobs::create_job(
                &self.store,
                &meeting_id,
                "post_meeting",
                model,
                mode,
                serde_json::json!({"mode": mode.as_str(), "refresh": false}),
                meeting.revision as i64,
            );
        }
        {
            let mut guard = self.recording.lock();
            if guard.as_ref().map(|s| s.session_id == session_id).unwrap_or(false) {
                *guard = None;
            }
        }
        if let Some(hooks) = self.hooks() {
            let _ = hooks.hud_show(false);
            let _ = hooks.tray_state(false);
        }
        let _ = self.emit_event(
            "record.phase",
            Some(&meeting_id),
            None,
            None,
            None,
            serde_json::json!({"phase": "idle", "meetingId": meeting_id}),
        );
        let _ = elapsed_at_stop;
        Ok(meeting)
    }

    pub fn record_recover(&self) -> Result<Vec<Meeting>, Fault> {
        let _recovering = self.activity_guard(&self.recording_activity);
        let ids: Vec<String> = self.store.read(|conn| {
            let mut stmt = conn
                .prepare("SELECT id FROM meetings WHERE status='interrupted' ORDER BY started_at DESC")
                .map_err(db_fault)?;
            let rows = stmt
                .query_map([], |r| r.get::<_, String>(0))
                .map_err(db_fault)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(db_fault)?;
            Ok(rows)
        })?;
        let mut out = Vec::new();
        for id in ids {
            let extra: Option<String> = self.store.read(|conn| {
                conn.query_row(
                    "SELECT extra_json FROM meetings WHERE id=?1",
                    params![id],
                    |r| r.get(0),
                )
                .optional()
                .map_err(db_fault)
            })?;
            let value: serde_json::Value = extra
                .as_deref()
                .and_then(|s| serde_json::from_str(s).ok())
                .unwrap_or_else(|| serde_json::json!({}));
            if value.get("recovered").and_then(|v| v.as_bool()) == Some(true) {
                continue;
            }
            let mut value = value;
            if let Some(obj) = value.as_object_mut() {
                obj.insert("recovered".into(), serde_json::json!(true));
            }
            self.store.write(|conn| {
                conn.execute(
                    "UPDATE meetings SET extra_json=?1 WHERE id=?2",
                    params![value.to_string(), id],
                )
                .map_err(db_fault)?;
                Ok(())
            })?;
            if let Some(m) = self.store.read(|conn| load_meeting(conn, &id))? {
                out.push(m);
            }
        }
        Ok(out)
    }

    pub fn timeline_list(&self, meeting_id: &str) -> Result<Vec<Entry>, Fault> {
        self.store.read(|conn| {
            require_meeting(conn, meeting_id)?;
            load_entries(conn, meeting_id, false)
        })
    }

    pub fn timeline_mark(&self, session_id: &str, anchor: &Anchor) -> Result<Entry, Fault> {
        let state = self.recording.lock();
        let state = state.as_ref().ok_or_else(|| Fault::new(codes::NOT_FOUND, "没有正在进行的录音。"))?;
        if state.session_id != session_id || anchor.meeting_id != state.meeting_id {
            return Err(Fault::new(codes::WRONG_SCOPE, "录音已经切换，标记没有写入。"));
        }
        let time_ms = anchor.position_ms.clamp(0, state.recorder.elapsed_ms()).max(0);
        let entry = Entry {
            id: domain::new_id(),
            meeting_id: state.meeting_id.clone(),
            time_ms,
            kind: "highlight".into(),
            text: Some("重点标记".into()),
            attachment_id: None,
            revision: 1,
        };
        self.insert_timeline_entry(&entry)?;
        Ok(entry)
    }

    pub fn timeline_note(&self, meeting_id: &str, anchor: &Anchor, text: &str) -> Result<Entry, Fault> {
        let text = text.trim();
        if text.is_empty() {
            return Err(Fault::new(codes::INVALID_REQUEST, "空白笔记不会保存。"));
        }
        if anchor.meeting_id != meeting_id {
            return Err(Fault::new(codes::WRONG_SCOPE, "笔记不属于这场会议。"));
        }
        let max_ms = {
            let state = self.recording.lock();
            if let Some(s) = state.as_ref() {
                if let Some(session) = &anchor.session_id {
                    if session != &s.session_id || s.meeting_id != meeting_id {
                        return Err(Fault::new(codes::WRONG_SCOPE, "录音已经切换，笔记没有写入。"));
                    }
                }
                s.recorder.elapsed_ms()
            } else {
                if anchor.session_id.is_some() {
                    return Err(Fault::new(codes::WRONG_SCOPE, "录音已经结束，笔记没有写入。"));
                }
                self.store
                    .read(|conn| Ok(require_meeting(conn, meeting_id)?.duration_ms))?
            }
        };
        let time_ms = anchor.position_ms.clamp(0, max_ms.max(0)).max(0);
        let entry = Entry {
            id: domain::new_id(),
            meeting_id: meeting_id.to_string(),
            time_ms,
            kind: "note".into(),
            text: Some(text.to_string()),
            attachment_id: None,
            revision: 1,
        };
        self.insert_timeline_entry(&entry)?;
        Ok(entry)
    }

    fn insert_timeline_entry(&self, entry: &Entry) -> Result<(), Fault> {
        self.store.tx(|tx| {
            let ord: i64 = tx
                .query_row(
                    "SELECT coalesce(max(ord),0)+1 FROM entries WHERE meeting_id=?1",
                    params![entry.meeting_id],
                    |r| r.get(0),
                )
                .map_err(db_fault)?;
            tx.execute(
                "INSERT INTO entries(id,meeting_id,time_ms,kind,body,attachment_id,revision,ord) VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",
                params![
                    entry.id,
                    entry.meeting_id,
                    entry.time_ms,
                    entry.kind,
                    entry.text,
                    entry.attachment_id,
                    entry.revision as i64,
                    ord
                ],
            )
            .map_err(db_fault)?;
            emit_tx(
                tx,
                "timeline.changed",
                Some(&entry.meeting_id),
                None,
                None,
                None,
                serde_json::json!({"entryId": entry.id, "kind": entry.kind}),
            )?;
            Ok(())
        })?;
        let _ = write_entry_json(self, &entry.meeting_id, entry);
        Ok(())
    }

    pub fn timeline_edit(
        &self,
        meeting_id: &str,
        entry_id: &str,
        text: &str,
        expected_rev: Option<u64>,
    ) -> Result<Entry, Fault> {
        let text = text.trim();
        if text.is_empty() {
            return Err(Fault::new(codes::INVALID_REQUEST, "空白笔记不会保存。"));
        }
        let entry = self.store.tx(|tx| {
            let row: Option<(String, i64, i64)> = tx
                .query_row(
                    "SELECT kind,revision,removed_at IS NOT NULL FROM entries WHERE id=?1 AND meeting_id=?2",
                    params![entry_id, meeting_id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .optional()
                .map_err(db_fault)?;
            let (kind, revision, removed) = row.ok_or_else(|| Fault::new(codes::NOT_FOUND, "这条记录已不存在。"))?;
            if removed != 0 {
                return Err(Fault::new(codes::NOT_FOUND, "这条记录已删除。"));
            }
            if kind == "screenshot" {
                return Err(Fault::new(codes::INVALID_REQUEST, "截图没有可编辑的文字。"));
            }
            if let Some(rev) = expected_rev {
                if revision as u64 != rev {
                    return Err(Fault::new(codes::STALE_REVISION, "记录已更新，请刷新后重试。"));
                }
            }
            tx.execute(
                "UPDATE entries SET body=?1, revision=revision+1 WHERE id=?2 AND meeting_id=?3",
                params![text, entry_id, meeting_id],
            )
            .map_err(db_fault)?;
            let entry: Entry = tx
                .query_row(
                    "SELECT id,meeting_id,time_ms,kind,body,attachment_id,revision FROM entries WHERE id=?1",
                    params![entry_id],
                    |r| {
                        Ok(Entry {
                            id: r.get(0)?,
                            meeting_id: r.get(1)?,
                            time_ms: r.get(2)?,
                            kind: r.get(3)?,
                            text: r.get(4)?,
                            attachment_id: r.get(5)?,
                            revision: r.get::<_, i64>(6)? as u64,
                        })
                    },
                )
                .map_err(db_fault)?;
            emit_tx(
                tx,
                "timeline.changed",
                Some(meeting_id),
                None,
                None,
                None,
                serde_json::json!({"entryId": entry_id, "kind": entry.kind}),
            )?;
            Ok(entry)
        })?;
        let _ = write_entry_json(self, meeting_id, &entry);
        Ok(entry)
    }

    pub fn timeline_remove(
        &self,
        meeting_id: &str,
        entry_id: &str,
        expected_rev: Option<u64>,
    ) -> Result<Undo, Fault> {
        self.store.tx(|tx| {
            let row: Option<(i64, i64, String)> = tx
                .query_row(
                    "SELECT revision,removed_at IS NOT NULL,kind FROM entries WHERE id=?1 AND meeting_id=?2",
                    params![entry_id, meeting_id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .optional()
                .map_err(db_fault)?;
            let (revision, removed, _kind) =
                row.ok_or_else(|| Fault::new(codes::NOT_FOUND, "这条记录已不存在。"))?;
            if removed != 0 {
                return Err(Fault::new(codes::NOT_FOUND, "这条记录已删除。"));
            }
            if let Some(rev) = expected_rev {
                if revision as u64 != rev {
                    return Err(Fault::new(codes::STALE_REVISION, "记录已更新，请刷新后重试。"));
                }
            }
            let token = domain::new_id();
            let expires = (chrono::Utc::now() + chrono::Duration::seconds(8))
                .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
            let payload = serde_json::json!({"entryId": entry_id});
            tx.execute(
                "UPDATE entries SET removed_at=?1, revision=revision+1 WHERE id=?2 AND meeting_id=?3",
                params![domain::now_iso(), entry_id, meeting_id],
            )
            .map_err(db_fault)?;
            tx.execute(
                "INSERT INTO undo_tokens(token,meeting_id,entry_id,payload_json,expires_at,used) VALUES(?1,?2,?3,?4,?5,0)",
                params![token, meeting_id, entry_id, payload.to_string(), expires],
            )
            .map_err(db_fault)?;
            emit_tx(
                tx,
                "timeline.changed",
                Some(meeting_id),
                None,
                None,
                None,
                serde_json::json!({"entryId": entry_id, "removed": true}),
            )?;
            Ok(Undo { token, expires_at: expires })
        })
    }

    pub fn timeline_undo(&self, meeting_id: &str, token: &str) -> Result<Entry, Fault> {
        self.store.tx(|tx| {
            let row: Option<(String, String, String, i64)> = tx
                .query_row(
                    "SELECT meeting_id,entry_id,expires_at,used FROM undo_tokens WHERE token=?1",
                    params![token],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                )
                .optional()
                .map_err(db_fault)?;
            let (token_meeting, entry_id, expires, used) =
                row.ok_or_else(|| Fault::new(codes::NOT_FOUND, "撤销已过期。"))?;
            if token_meeting != meeting_id {
                return Err(Fault::new(codes::WRONG_SCOPE, "撤销不属于这场会议。"));
            }
            let expiry = chrono::DateTime::parse_from_rfc3339(&expires)
                .map(|d| d.with_timezone(&chrono::Utc))
                .unwrap_or_else(|_| chrono::Utc::now() - chrono::Duration::seconds(1));
            if used == 0 && chrono::Utc::now() > expiry {
                return Err(Fault::new(codes::NOT_FOUND, "撤销已过期。"));
            }
            if used == 0 {
                tx.execute(
                    "UPDATE entries SET removed_at=NULL, revision=revision+1 WHERE id=?1 AND meeting_id=?2",
                    params![entry_id, meeting_id],
                )
                .map_err(db_fault)?;
                tx.execute("UPDATE undo_tokens SET used=1 WHERE token=?1", params![token])
                    .map_err(db_fault)?;
                emit_tx(
                    tx,
                    "timeline.changed",
                    Some(meeting_id),
                    None,
                    None,
                    None,
                    serde_json::json!({"entryId": entry_id, "restored": true}),
                )?;
            }
            let entry: Entry = tx
                .query_row(
                    "SELECT id,meeting_id,time_ms,kind,body,attachment_id,revision FROM entries WHERE id=?1 AND meeting_id=?2",
                    params![entry_id, meeting_id],
                    |r| {
                        Ok(Entry {
                            id: r.get(0)?,
                            meeting_id: r.get(1)?,
                            time_ms: r.get(2)?,
                            kind: r.get(3)?,
                            text: r.get(4)?,
                            attachment_id: r.get(5)?,
                            revision: r.get::<_, i64>(6)? as u64,
                        })
                    },
                )
                .map_err(|_| Fault::new(codes::NOT_FOUND, "这条记录已不存在。"))?;
            Ok(entry)
        })
    }

    pub fn timeline_image(&self, meeting_id: &str, entry_id: &str, _size: &str) -> Result<ImageGrant, Fault> {
        let (path, sha) = self.store.read(|conn| {
            let row: Option<(String, String)> = conn
                .query_row(
                    "SELECT a.path,a.sha256 FROM entries e JOIN attachments a ON a.id=e.attachment_id WHERE e.id=?1 AND e.meeting_id=?2 AND e.removed_at IS NULL",
                    params![entry_id, meeting_id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()
                .map_err(db_fault)?;
            row.ok_or_else(|| Fault::new(codes::ASSET_MISSING, "找不到这条截图。"))
        })?;
        let path = resolve_attachment_path(&self.store, meeting_id, entry_id, &path);
        if !path.exists() {
            return Err(Fault::new(codes::ASSET_MISSING, "截图文件已缺失。"));
        }
        let token = self.register_image(path, sha.clone());
        Ok(ImageGrant {
            url: format!("http://sjasset.localhost/{token}"),
            expires_at: (chrono::Utc::now() + chrono::Duration::seconds(300))
                .to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
            sha256: sha,
        })
    }

    pub fn timeline_capture(
        &self,
        session_id: &str,
        anchor: &Anchor,
        display_id: &str,
    ) -> Result<Entry, Fault> {
        let (meeting_id, elapsed) = {
            let state = self.recording.lock();
            let state = state.as_ref().ok_or_else(|| Fault::new(codes::NOT_FOUND, "没有正在进行的录音。"))?;
            if state.session_id != session_id || anchor.meeting_id != state.meeting_id {
                return Err(Fault::new(codes::WRONG_SCOPE, "录音已经切换，截图没有写入。"));
            }
            (state.meeting_id.clone(), state.recorder.elapsed_ms())
        };
        let display = if display_id.is_empty() {
            shengji_platform::system::cursor_info()?.display_id
        } else {
            display_id.to_string()
        };
        let capture = shengji_platform::screen::capture_display(&display)?;
        shengji_platform::screen::validate_png(&capture.png)?;
        let time_ms = anchor.position_ms.clamp(0, elapsed).max(0);
        let entry_id = domain::new_id();
        let dir = self.store.entry_dir(&meeting_id, &entry_id);
        std::fs::create_dir_all(&dir).map_err(io_fault)?;
        let tmp = dir.join("screenshot.tmp.png");
        let final_path = dir.join("screenshot.png");
        std::fs::write(&tmp, &capture.png).map_err(io_fault)?;
        let sha = sha256_bytes(&capture.png);
        std::fs::rename(&tmp, &final_path).map_err(io_fault)?;
        let rel = format!("Timeline/{entry_id}/screenshot.png");
        let entry = Entry {
            id: entry_id.clone(),
            meeting_id: meeting_id.clone(),
            time_ms,
            kind: "screenshot".into(),
            text: None,
            attachment_id: Some(entry_id.clone()),
            revision: 1,
        };
        let insert = self.store.tx(|tx| {
            tx.execute(
                "INSERT INTO attachments(id,meeting_id,path,sha256,bytes,mime) VALUES(?1,?2,?3,?4,?5,'image/png')",
                params![entry_id, meeting_id, rel, sha, capture.png.len() as i64],
            )
            .map_err(db_fault)?;
            let ord: i64 = tx
                .query_row(
                    "SELECT coalesce(max(ord),0)+1 FROM entries WHERE meeting_id=?1",
                    params![meeting_id],
                    |r| r.get(0),
                )
                .map_err(db_fault)?;
            tx.execute(
                "INSERT INTO entries(id,meeting_id,time_ms,kind,body,attachment_id,revision,ord) VALUES(?1,?2,?3,'screenshot',NULL,?4,1,?5)",
                params![entry_id, meeting_id, time_ms, entry_id, ord],
            )
            .map_err(db_fault)?;
            emit_tx(
                tx,
                "timeline.changed",
                Some(&meeting_id),
                None,
                None,
                None,
                serde_json::json!({"entryId": entry_id, "kind": "screenshot"}),
            )?;
            emit_tx(
                tx,
                "shutter.flash",
                Some(&meeting_id),
                None,
                None,
                None,
                serde_json::json!({"displayId": display, "entryId": entry_id}),
            )?;
            Ok(())
        });
        if let Err(fault) = insert {
            let _ = std::fs::remove_dir_all(&dir);
            return Err(fault);
        }
        let _ = write_entry_json(self, &meeting_id, &entry);
        if let Some(hooks) = self.hooks() {
            let _ = hooks.shutter_flash(&display);
        }
        Ok(entry)
    }

    // ------------------------------------------------------------------
    // Playback
    // ------------------------------------------------------------------
    fn current_player_id(&self) -> Option<String> {
        self.playback.status().map(|p| p.id)
    }

    pub fn play_status(&self) -> Result<Option<Player>, Fault> {
        Ok(self.playback.status().map(player_dto))
    }

    pub fn play_start(
        &self,
        meeting_id: &str,
        track: Track,
        position_ms: i64,
        stop_ms: Option<i64>,
    ) -> Result<Player, Fault> {
        if position_ms < 0 {
            return Err(Fault::new(codes::INVALID_REQUEST, "播放位置不能为负数。"));
        }
        self.store.read(|conn| {
            require_meeting(conn, meeting_id)?;
            Ok(())
        })?;
        let path = self.store.pcm_path(meeting_id, track);
        let duration = track_duration_ms(self, meeting_id, track)?;
        let stop = stop_ms.map(|s| s.clamp(0, duration));
        let player_id = "player-main";
        let player = self
            .playback
            .start(player_id, meeting_id, track, &path, duration, position_ms, stop)
            .map_err(|e| e)?;
        let dto = player_dto(player);
        let _ = self.emit_event(
            "play.changed",
            Some(meeting_id),
            None,
            None,
            None,
            serde_json::to_value(&dto).unwrap_or(serde_json::Value::Null),
        );
        Ok(dto)
    }

    fn ensure_player(&self, player_id: &str) -> Result<(), Fault> {
        match self.current_player_id() {
            Some(id) if id == player_id => Ok(()),
            Some(_) => Err(Fault::new(codes::STALE_REVISION, "播放器已经切换，请刷新后重试。")),
            None => Err(Fault::new(codes::NOT_FOUND, "当前没有正在播放的音轨。")),
        }
    }

    pub fn play_toggle(&self, player_id: &str, playing: bool) -> Result<Player, Fault> {
        self.ensure_player(player_id)?;
        let dto = player_dto(self.playback.toggle(playing)?);
        if let Some(m) = self.playback.status() {
            let _ = self.emit_event(
                "play.changed",
                Some(&m.meeting_id),
                None,
                None,
                None,
                serde_json::to_value(&dto).unwrap_or(serde_json::Value::Null),
            );
        }
        Ok(dto)
    }

    pub fn play_track(&self, player_id: &str, track: Track) -> Result<Player, Fault> {
        self.ensure_player(player_id)?;
        let current = self.playback.status().ok_or_else(|| Fault::new(codes::NOT_FOUND, "当前没有正在播放的音轨。"))?;
        let path = self.store.pcm_path(&current.meeting_id, track);
        if !path.exists() {
            return Err(Fault::new(codes::ASSET_MISSING, "这场会议没有所选音轨。"));
        }
        let duration = (std::fs::metadata(&path).map_err(io_fault)?.len() / 2 * 1000 / 48000) as i64;
        let dto = player_dto(self.playback.switch_track(&path, track, duration)?);
        let _ = self.emit_event(
            "play.changed",
            Some(&current.meeting_id),
            None,
            None,
            None,
            serde_json::to_value(&dto).unwrap_or(serde_json::Value::Null),
        );
        Ok(dto)
    }

    pub fn play_seek(&self, player_id: &str, position_ms: i64) -> Result<Player, Fault> {
        if position_ms < 0 {
            return Err(Fault::new(codes::INVALID_REQUEST, "播放位置不能为负数。"));
        }
        self.ensure_player(player_id)?;
        let current = self.playback.status().ok_or_else(|| Fault::new(codes::NOT_FOUND, "当前没有正在播放的音轨。"))?;
        let dto = player_dto(self.playback.seek(position_ms)?);
        let _ = self.emit_event(
            "play.changed",
            Some(&current.meeting_id),
            None,
            None,
            None,
            serde_json::to_value(&dto).unwrap_or(serde_json::Value::Null),
        );
        Ok(dto)
    }

    pub fn play_tour(&self, meeting_id: &str, entry_ids: &[String], action: &str) -> Result<Player, Fault> {
        self.store.read(|conn| {
            require_meeting(conn, meeting_id)?;
            Ok(())
        })?;
        let entries = self.store.read(|conn| load_entries(conn, meeting_id, false))?;
        let mut selected: Vec<Entry> = if entry_ids.is_empty() {
            entries.into_iter().filter(|e| e.kind == "highlight").collect()
        } else {
            let wanted: std::collections::HashSet<&str> = entry_ids.iter().map(|s| s.as_str()).collect();
            entries.into_iter().filter(|e| wanted.contains(e.id.as_str())).collect()
        };
        selected.sort_by(|a, b| a.time_ms.cmp(&b.time_ms).then(a.id.cmp(&b.id)));
        if selected.is_empty() {
            return Err(Fault::new(codes::NOT_FOUND, "没有可巡听的重点。"));
        }
        let duration = self.store.read(|conn| Ok(require_meeting(conn, meeting_id)?.duration_ms))?;
        let segments: Vec<(i64, i64)> = selected
            .iter()
            .map(|e| {
                let start = (e.time_ms - 8000).max(0);
                let end = (e.time_ms + 12000).min(duration.max(e.time_ms + 1000));
                (start, end.max(start + 1000))
            })
            .collect();
        let current = self.playback.status();
        let (player_id, current_track, current_meeting) = match &current {
            Some(p) => (p.id.clone(), p.track, p.meeting_id.clone()),
            None => {
                let track = if self.store.pcm_path(meeting_id, Track::Microphone).exists() {
                    Track::Microphone
                } else {
                    Track::Meeting
                };
                let path = self.store.pcm_path(meeting_id, track);
                if !path.exists() {
                    return Err(Fault::new(codes::ASSET_MISSING, "这场会议没有可播放的音轨。"));
                }
                let dur = track_duration_ms(self, meeting_id, track)?;
                let view = self
                    .playback
                    .start("player-main", meeting_id, track, &path, dur, segments[0].0, Some(segments[0].1))?;
                (view.id, track, meeting_id.to_string())
            }
        };
        if current_meeting != meeting_id {
            return Err(Fault::new(codes::WRONG_SCOPE, "播放器正在播放另一场会议，请先开始本场播放。"));
        }
        let result = match action {
            "start" => self.playback.tour(segments, Some(0), true),
            "next" => {
                let idx = current
                    .as_ref()
                    .and_then(|p| p.tour_index)
                    .map(|i| (i + 1).min(segments.len() - 1))
                    .unwrap_or(0);
                self.playback.tour(segments, Some(idx), true)
            }
            "previous" => {
                let idx = current
                    .as_ref()
                    .and_then(|p| p.tour_index)
                    .map(|i| i.saturating_sub(1))
                    .unwrap_or(0);
                self.playback.tour(segments, Some(idx), true)
            }
            "stop" => self.playback.tour(Vec::new(), None, false),
            _ => return Err(Fault::new(codes::INVALID_REQUEST, "未知的巡听操作。")),
        };
        let _ = (player_id, current_track);
        let dto = player_dto(result?);
        let _ = self.emit_event(
            "play.changed",
            Some(meeting_id),
            None,
            None,
            None,
            serde_json::to_value(&dto).unwrap_or(serde_json::Value::Null),
        );
        Ok(dto)
    }

    // ------------------------------------------------------------------
    // Jobs and supporting actions
    // ------------------------------------------------------------------
    pub fn jobs_get(&self, meeting_id: Option<&str>) -> Result<Vec<Job>, Fault> {
        self.store.read(|conn| jobs_for(conn, meeting_id))
    }

    pub fn jobs_enqueue(
        &self,
        meeting_id: &str,
        model: Model,
        mode: Mode,
        refresh: bool,
        consent_id: Option<&str>,
    ) -> Result<Job, Fault> {
        let meeting = self.store.read(|conn| require_meeting(conn, meeting_id))?;
        if let Some(s) = self.session_snapshot() {
            if s.meeting_id == meeting_id {
                return Err(Fault::new(codes::BUSY, "录音结束后才能整理这场会议。"));
            }
        }
        if !meeting.tracks.iter().any(|t| *t == Track::Microphone) {
            return Err(Fault::new(codes::ASSET_MISSING, "这场会议没有可转写的音轨。"));
        }
        match model {
            Model::SenseVoice => {
                if !self.resources.has_bundled_sense_voice() {
                    return Err(Fault::new(codes::MODEL_MISSING, "内置 SenseVoice 模型缺失，请重新安装声迹。"));
                }
            }
            Model::FireRed => {
                if crate::resources::fire_red_files(&self.models_root()).is_none() {
                    return Err(Fault::new(codes::MODEL_MISSING, "请先下载 FireRedASR2 模型。").action("settings:models"));
                }
            }
            Model::Qwen => {
                let provider = resolve_transcription_provider(&self.store, self.root())?;
                if provider.api_key.is_none() {
                    return Err(Fault::new(
                        codes::NO_CONSENT,
                        "请在「转写与纪要」填写百炼工作空间专属 HTTPS 地址与 API Key，或切回本机转写。",
                    )
                    .action("settings:asr"));
                }
                let consent = consent_id
                    .map(|id| self.consent_valid(id, "transcription", "qwen"))
                    .transpose()?
                    .unwrap_or(false);
                if !consent {
                    return Err(Fault::new(
                        codes::NO_CONSENT,
                        "Qwen 云端转写将发送录音音轨至阿里云百炼，请先确认外发。",
                    )
                    .action("consent"));
                }
            }
        }
        let effective_mode = if mode == Mode::Manual { Mode::Transcript } else { mode };
        let params = serde_json::json!({
            "mode": effective_mode.as_str(),
            "requestedMode": mode.as_str(),
            "refresh": refresh,
            "consentId": consent_id,
        });
        // Explicit "重新转写/重做" from the UI is an interactive port; automatic
        // record.stop enqueue keeps the default 50.
        jobs::create_job_with_priority(
            &self.store,
            meeting_id,
            "post_meeting",
            model,
            effective_mode,
            params,
            meeting.revision as i64,
            80,
        )
    }

    pub fn jobs_retry(&self, job_id: &str, consent_id: Option<&str>) -> Result<Job, Fault> {
        // NOT_FOUND / complete / active (idempotent) / same-key BUSY are checked
        // before input validation so a completed or running job keeps its old
        // error contract even if settings changed. Terminal failed/cancelled
        // jobs are validated before attempt is touched (jobs.md §4.3).
        let job = jobs::retry_precheck(&self.store, job_id)?;
        if !job.stage.is_terminal() {
            return Ok(job);
        }
        let (params, updated_at, error_code): (serde_json::Value, String, Option<String>) = self
            .store
            .read(|conn| {
                let (raw, updated, code): (String, String, Option<String>) = conn
                    .query_row(
                        "SELECT params_json,updated_at,error_code FROM jobs WHERE id=?1",
                        params![job_id],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                    )
                    .map_err(db_fault)?;
                Ok((
                    serde_json::from_str(&raw).unwrap_or_else(|_| serde_json::json!({})),
                    updated,
                    code,
                ))
            })?;
        self.validate_retry_inputs(&job, &params, consent_id, &updated_at, error_code.as_deref())?;
        // A fresh explicit consent replaces the revoked one stored in the
        // request snapshot (e.g. screenshot vision consent for minutes).
        let mut new_params: Option<serde_json::Value> = None;
        if let Some(cid) = consent_id {
            if params.as_object().map(|o| o.contains_key("consentId")).unwrap_or(false) {
                let mut refreshed = params.clone();
                if let Some(obj) = refreshed.as_object_mut() {
                    obj.insert("consentId".into(), serde_json::json!(cid));
                }
                new_params = Some(refreshed);
            }
        }
        jobs::retry_job_with_params(&self.store, job_id, new_params.as_ref())
    }

    fn needs_confirmation_fault(&self) -> Fault {
        Fault::new(
            codes::NEEDS_CONFIRMATION,
            "上次外部请求的结果尚未确认，请重新确认外发并携带新的确认后再重试。",
        )
        .action("consent")
    }

    fn consent_issued_after(&self, consent_id: &str, failed_at: &str) -> Result<bool, Fault> {
        let at: Option<String> = self.store.read(|conn| {
            conn.query_row(
                "SELECT at FROM consents WHERE id=?1",
                params![consent_id],
                |r| r.get(0),
            )
            .optional()
            .map_err(db_fault)
        })?;
        Ok(at.map(|a| a.as_str() > failed_at).unwrap_or(false))
    }

    /// External provider targets a job needs, without checking consent/key.
    fn retry_external_needs(
        &self,
        job: &Job,
        mode: Mode,
        send_original: bool,
    ) -> Result<Vec<(&'static str, String)>, Fault> {
        let summary_need = || -> Result<Option<(&'static str, String)>, Fault> {
            let provider = resolve_summary_provider(&self.store, self.root())?;
            Ok(if provider.remote {
                Some(("summary", provider.host))
            } else {
                None
            })
        };
        let mut needs = Vec::new();
        match job.kind.as_str() {
            "minutes" | "minutes_multi" | "title" => {
                if let Some(need) = summary_need()? {
                    needs.push(need);
                }
            }
            "post_meeting" | "import" if mode != Mode::Manual => {
                if job.model == Model::Qwen {
                    needs.push(("transcription", "qwen".to_string()));
                }
                if mode == Mode::TranscriptAndSummary {
                    if let Some(need) = summary_need()? {
                        needs.push(need);
                    }
                }
            }
            "vision" if send_original => {
                if let Some(need) = summary_need()? {
                    needs.push(need);
                }
            }
            _ => {}
        }
        Ok(needs)
    }

    fn validate_retry_inputs(
        &self,
        job: &Job,
        params: &serde_json::Value,
        consent_id: Option<&str>,
        updated_at: &str,
        error_code: Option<&str>,
    ) -> Result<(), Fault> {
        let kind = job.kind.as_str();
        let mode = params
            .get("mode")
            .and_then(|v| v.as_str())
            .and_then(Mode::parse)
            .unwrap_or(job.mode);
        let send_original = params
            .get("sendOriginal")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let param_consent = params.get("consentId").and_then(|v| v.as_str());
        let explicit_consent = consent_id.or(param_consent);

        // 1. NEEDS_CONFIRMATION: never auto-resubmit an external request whose
        //    outcome is unknown; a new consent issued after the failure is
        //    required (and must match one of the job's external targets).
        if error_code == Some(codes::NEEDS_CONFIRMATION) {
            let Some(cid) = consent_id else {
                return Err(self.needs_confirmation_fault());
            };
            let needs = self.retry_external_needs(job, mode, send_original)?;
            let mut fresh = false;
            for (purpose, target) in &needs {
                if self.consent_valid(cid, purpose, target)?
                    && self.consent_issued_after(cid, updated_at)?
                {
                    fresh = true;
                    break;
                }
            }
            if needs.is_empty() || !fresh {
                return Err(self.needs_confirmation_fault());
            }
        }

        // 2. Target version / source availability and content hashes.
        match kind {
            "post_meeting" => {
                self.retry_check_meeting_ready(&job.meeting_id)?;
                self.retry_check_audio(&job.meeting_id, true)?;
            }
            "import" => {
                self.retry_check_meeting_ready(&job.meeting_id)?;
                self.retry_check_import_source(job, params)?;
            }
            "minutes" => {
                self.retry_check_meeting_ready(&job.meeting_id)?;
                self.retry_check_minutes_target(job, params)?;
            }
            "minutes_multi" => {
                self.retry_check_multi_targets(params)?;
            }
            "title" => {
                self.retry_check_meeting_ready(&job.meeting_id)?;
                let has_doc = self
                    .store
                    .read(|conn| any_active_doc(conn, &job.meeting_id))?;
                if has_doc.is_none() {
                    return Err(Fault::new(
                        codes::STALE_REVISION,
                        "目标逐字稿版本已不可用，请重新选择版本或重新生成。",
                    ));
                }
            }
            "proof" | "dedupe" | "reidentify" => {
                self.retry_check_meeting_ready(&job.meeting_id)?;
                self.retry_check_version(job, params)?;
                if kind == "dedupe" {
                    self.retry_check_audio(&job.meeting_id, false)?;
                }
                if kind == "reidentify" {
                    self.retry_check_audio(&job.meeting_id, true)?;
                }
            }
            "vision" => {
                self.retry_check_meeting_ready(&job.meeting_id)?;
                self.retry_check_vision_target(job, params)?;
            }
            _ => {}
        }

        // 2b. Retryable analysis inputs must be unchanged since enqueue. Legacy
        //     jobs without `inputHash` keep the availability checks above.
        if matches!(
            kind,
            "proof" | "dedupe" | "reidentify" | "title" | "minutes_multi"
        ) {
            self.retry_check_input_snapshot(job, params)?;
        }

        // 3. Local models/assets and external provider consent.
        match kind {
            "post_meeting" | "import" => {
                if mode != Mode::Manual {
                    self.retry_check_transcription(job, explicit_consent)?;
                    if mode == Mode::TranscriptAndSummary {
                        self.retry_check_summary_provider(explicit_consent)?;
                    }
                }
            }
            "minutes" | "minutes_multi" | "title" => {
                self.retry_check_summary_provider(explicit_consent)?;
            }
            "vision" => {
                if send_original {
                    self.retry_check_vision_provider(explicit_consent)?;
                }
            }
            "reidentify" => self.retry_check_speaker_models()?,
            _ => {}
        }
        Ok(())
    }

    fn retry_check_meeting_ready(&self, meeting_id: &str) -> Result<(), Fault> {
        let meeting = self.store.read(|conn| load_meeting(conn, meeting_id))?;
        match meeting {
            Some(m) if m.status != "trashed" => Ok(()),
            _ => Err(Fault::new(
                codes::STALE_REVISION,
                "会议或来源资料已不可用，无法重试这个任务。",
            )),
        }
    }

    fn retry_check_input_snapshot(
        &self,
        job: &Job,
        params: &serde_json::Value,
    ) -> Result<(), Fault> {
        let Some(expected) = params
            .get("inputHash")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
        else {
            return Ok(());
        };
        let current = self
            .store
            .read(|conn| jobs::snapshot_input_hash(conn, &job.kind, &job.meeting_id, params))?;
        if current.as_deref() == Some(expected) {
            Ok(())
        } else {
            Err(Fault::new(
                codes::STALE_REVISION,
                "任务输入在失败后已发生变化，请重新发起该任务。",
            ))
        }
    }

    fn retry_check_version(&self, job: &Job, params: &serde_json::Value) -> Result<(), Fault> {
        let version_id = params
            .get("versionId")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        if version_id.is_empty() {
            return Err(Fault::new(
                codes::STALE_REVISION,
                "任务缺少目标逐字稿版本，无法重试。",
            ));
        }
        let doc = self.store.read(|conn| load_doc(conn, version_id))?;
        match doc {
            Some(d) if d.meeting_id == job.meeting_id => Ok(()),
            _ => Err(Fault::new(
                codes::STALE_REVISION,
                "目标逐字稿版本已不可用，请重新选择版本或重新生成。",
            )),
        }
    }

    fn retry_check_minutes_target(
        &self,
        job: &Job,
        params: &serde_json::Value,
    ) -> Result<(), Fault> {
        self.retry_check_version(job, params)?;
        let version_id = params
            .get("versionId")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let template_id = params
            .get("templateId")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        if template_id.is_empty() {
            return Err(Fault::new(
                codes::STALE_REVISION,
                "任务缺少纪要模板，请重新生成纪要。",
            ));
        }
        // Also verifies the template still exists; jobs created before this
        // snapshot (no inputHash) only get the availability check.
        let actual = crate::ops_ai::minutes_input_hash(&self.store, version_id, template_id)?;
        if let Some(expected) = params.get("inputHash").and_then(|v| v.as_str()) {
            if !expected.is_empty() && actual != expected {
                return Err(Fault::new(
                    codes::STALE_REVISION,
                    "逐字稿、时间轴或模板在失败后已变化，请重新生成纪要。",
                ));
            }
        }
        Ok(())
    }

    fn retry_check_multi_targets(&self, params: &serde_json::Value) -> Result<(), Fault> {
        let ids: Vec<String> = params
            .get("meetingIds")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|x| x.as_str().map(|s| s.to_string()))
                    .collect()
            })
            .unwrap_or_default();
        if ids.len() < 2 {
            return Err(Fault::new(
                codes::STALE_REVISION,
                "跨会总结的源会议已不可用，请重新选择会议。",
            ));
        }
        let mut with_material = 0usize;
        for id in &ids {
            let state: Option<bool> = self.store.read(|conn| {
                let Some(meeting) = load_meeting(conn, id)? else {
                    return Ok(None);
                };
                if meeting.status == "trashed" {
                    return Ok(None);
                }
                let Some((doc_id, _)) = any_active_doc(conn, id)? else {
                    return Ok(Some(false));
                };
                let segments = load_segments(conn, &doc_id)?;
                Ok(Some(
                    segments
                        .iter()
                        .any(|s| !s.hidden_echo && !s.display.trim().is_empty()),
                ))
            })?;
            match state {
                None => {
                    return Err(Fault::new(
                        codes::STALE_REVISION,
                        "跨会总结的源会议已不可用，请重新选择会议。",
                    ))
                }
                Some(true) => with_material += 1,
                Some(false) => {}
            }
        }
        if with_material < 2 {
            return Err(Fault::new(
                codes::STALE_REVISION,
                "至少两场源会议的逐字稿已不可用，请重新选择会议。",
            ));
        }
        Ok(())
    }

    fn retry_check_vision_target(
        &self,
        job: &Job,
        params: &serde_json::Value,
    ) -> Result<(), Fault> {
        let entry_id = params
            .get("entryId")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        if entry_id.is_empty() {
            return Err(Fault::new(
                codes::STALE_REVISION,
                "任务缺少目标截图，无法重试。",
            ));
        }
        let row: Option<(String, Option<String>, Option<String>)> = self.store.read(|conn| {
            conn.query_row(
                "SELECT kind,attachment_id,removed_at FROM entries WHERE id=?1 AND meeting_id=?2",
                params![entry_id, job.meeting_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()
            .map_err(db_fault)
        })?;
        let Some((kind, attachment_id, removed_at)) = row else {
            return Err(Fault::new(
                codes::STALE_REVISION,
                "目标截图已不可用，请重新选择截图。",
            ));
        };
        if removed_at.is_some() || kind != "screenshot" {
            return Err(Fault::new(
                codes::STALE_REVISION,
                "目标截图已不可用，请重新选择截图。",
            ));
        }
        let Some(att) = attachment_id else {
            return Err(Fault::new(
                codes::STALE_REVISION,
                "目标截图已不可用，请重新选择截图。",
            ));
        };
        let att_row: Option<(String, String)> = self.store.read(|conn| {
            conn.query_row(
                "SELECT path,sha256 FROM attachments WHERE id=?1 AND meeting_id=?2",
                params![att, job.meeting_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(db_fault)
        })?;
        let Some((path, sha)) = att_row else {
            return Err(Fault::new(
                codes::STALE_REVISION,
                "目标截图已不可用，请重新选择截图。",
            ));
        };
        let full = resolve_attachment_path(&self.store, &job.meeting_id, entry_id, &path);
        if !full.exists() {
            return Err(Fault::new(
                codes::STALE_REVISION,
                "目标截图文件已不可用，请重新选择截图。",
            ));
        }
        if !sha.is_empty() {
            let actual = sha256_file(&full)?;
            if !actual.eq_ignore_ascii_case(&sha) {
                return Err(Fault::new(
                    codes::HASH_MISMATCH,
                    "截图内容已变化，请重新选择截图。",
                ));
            }
        }
        Ok(())
    }

    fn retry_check_audio(&self, meeting_id: &str, require_microphone: bool) -> Result<(), Fault> {
        let tracks: Vec<(String, String, i64, Option<String>)> = self.store.read(|conn| {
            let mut stmt = conn
                .prepare("SELECT track,path,frames,sha256 FROM tracks WHERE meeting_id=?1")
                .map_err(db_fault)?;
            let rows = stmt
                .query_map(params![meeting_id], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
                })
                .map_err(db_fault)?;
            rows.collect::<Result<Vec<_>, _>>().map_err(db_fault)
        })?;
        if tracks.is_empty() {
            if require_microphone {
                return Err(Fault::new(
                    codes::STALE_REVISION,
                    "音轨已不可用，请重新导入或录音后再重试。",
                ));
            }
            return Ok(());
        }
        let mut has_mic = false;
        for (track, path, frames, sha) in tracks {
            if frames <= 0 {
                continue;
            }
            let full = retry_track_path(&self.store, meeting_id, &path);
            if !full.exists() {
                return Err(Fault::new(
                    codes::STALE_REVISION,
                    "音轨文件已不可用，请重新导入或录音后再重试。",
                ));
            }
            let len = std::fs::metadata(&full).map(|m| m.len()).unwrap_or(0);
            if len != (frames as u64) * 2 {
                return Err(Fault::new(
                    codes::HASH_MISMATCH,
                    "音轨长度与任务记录不一致，请重新转写或重新导入。",
                ));
            }
            if let Some(expected) = sha.as_deref().filter(|s| !s.is_empty()) {
                let actual = sha256_file(&full)?;
                if !actual.eq_ignore_ascii_case(expected) {
                    return Err(Fault::new(
                        codes::HASH_MISMATCH,
                        "音频内容已变化，请重新转写或重新导入。",
                    ));
                }
            }
            if track == "microphone" {
                has_mic = true;
            }
        }
        if require_microphone && !has_mic {
            return Err(Fault::new(
                codes::STALE_REVISION,
                "麦克风音轨已不可用，请重新录音后再重试。",
            ));
        }
        Ok(())
    }

    fn retry_check_import_source(
        &self,
        job: &Job,
        params: &serde_json::Value,
    ) -> Result<(), Fault> {
        let source_file = params
            .get("sourceFile")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        if source_file.is_empty() {
            return Err(Fault::new(
                codes::STALE_REVISION,
                "导入源文件记录缺失，无法重试。",
            ));
        }
        let path = self.store.meeting_dir(&job.meeting_id).join(source_file);
        if !path.is_file() {
            return Err(Fault::new(
                codes::STALE_REVISION,
                "导入源音频已不可用，请重新导入。",
            ));
        }
        if let Some(expected) = params
            .get("sourceSha256")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
        {
            let actual = sha256_file(&path)?;
            if !actual.eq_ignore_ascii_case(expected) {
                return Err(Fault::new(
                    codes::HASH_MISMATCH,
                    "导入源音频内容已变化，请重新导入。",
                ));
            }
        }
        Ok(())
    }

    fn retry_check_local_asset(&self, id: &str) -> Result<(), Fault> {
        let Some(def) = asset_def(id) else {
            return Err(Fault::new(codes::MODEL_MISSING, "模型资产定义缺失。"));
        };
        let models_root = self.models_root();
        let expected_manifest = manifest_digest(def);
        let db: Option<(String, Option<String>, Option<String>)> = self.store.read(|conn| {
            conn.query_row(
                "SELECT state,manifest_hash,reason FROM assets WHERE id=?1",
                params![id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()
            .map_err(db_fault)
        })?;
        if let Some((state, manifest, reason)) = &db {
            if let Some(m) = manifest {
                if !m.is_empty() && !m.eq_ignore_ascii_case(&expected_manifest) {
                    return Err(Fault::new(
                        codes::HASH_MISMATCH,
                        "本机模型资产版本与当前应用不一致，请重新下载模型。",
                    )
                    .action("settings:models"));
                }
            }
            if matches!(state.as_str(), "downloading" | "verifying" | "failed" | "cancelled")
                && !asset_dir(&models_root, def).exists()
            {
                let detail = reason
                    .clone()
                    .unwrap_or_else(|| "模型尚未安装完成。".into());
                return Err(Fault::new(
                    codes::MODEL_MISSING,
                    format!("本机模型尚未就绪：{detail}"),
                )
                .action("settings:models"));
            }
        }
        let dir = asset_dir(&models_root, def);
        if !dir.exists() {
            return Err(
                Fault::new(codes::MODEL_MISSING, "尚未安装本机模型，请在设置中下载。")
                    .action("settings:models"),
            );
        }
        if asset_installed(&models_root, def).is_none() {
            return Err(Fault::new(
                codes::HASH_MISMATCH,
                "本机模型文件不完整或大小不符，请重新下载模型。",
            )
            .action("settings:models"));
        }
        if !verify_asset(&models_root, def) {
            return Err(Fault::new(
                codes::HASH_MISMATCH,
                "本机模型校验失败，请重新下载模型。",
            )
            .action("settings:models"));
        }
        Ok(())
    }

    fn retry_check_speaker_models(&self) -> Result<(), Fault> {
        if !self.resources.speaker_segmentation().exists()
            || !self.resources.speaker_embedding().exists()
            || !self
                .resources
                .sherpa_bin("sherpa-onnx-offline-speaker-diarization.exe")
                .exists()
        {
            return Err(Fault::new(
                codes::MODEL_MISSING,
                "分人模型缺失，无法重新识别说话人。",
            ));
        }
        Ok(())
    }

    fn retry_check_transcription(
        &self,
        job: &Job,
        explicit_consent: Option<&str>,
    ) -> Result<(), Fault> {
        match job.model {
            Model::SenseVoice => {
                if !self.resources.has_bundled_sense_voice()
                    || !self.resources.sense_voice_tokens().exists()
                    || !self.resources.silero_vad().exists()
                {
                    return Err(Fault::new(
                        codes::MODEL_MISSING,
                        "内置 SenseVoice 模型缺失，请重新安装声迹。",
                    ));
                }
            }
            Model::FireRed => self.retry_check_local_asset("fireRed")?,
            Model::Qwen => {
                let provider = resolve_transcription_provider(&self.store, self.root())?;
                if provider.api_key.is_none() {
                    return Err(Fault::new(
                        codes::NO_CONSENT,
                        "请在「转写与纪要」填写百炼工作空间专属 HTTPS 地址与 API Key，或切回本机转写。",
                    )
                    .action("settings:asr"));
                }
                let ok = match explicit_consent {
                    Some(id) => {
                        self.consent_valid(id, "transcription", "qwen")?
                            || self.has_valid_consent("transcription", "qwen")?
                    }
                    None => self.has_valid_consent("transcription", "qwen")?,
                };
                if !ok {
                    return Err(Fault::new(
                        codes::NO_CONSENT,
                        "Qwen 云端转写将发送录音音轨至阿里云百炼，请先确认外发。",
                    )
                    .action("consent"));
                }
            }
        }
        Ok(())
    }

    fn retry_check_summary_provider(&self, explicit_consent: Option<&str>) -> Result<(), Fault> {
        let provider = resolve_summary_provider(&self.store, self.root())?;
        if provider.remote {
            if provider.api_key.is_none() {
                return Err(
                    Fault::new(codes::NO_CONSENT, "请先填写并保存对应服务的 API Key。")
                        .action("settings:summary"),
                );
            }
            let ok = match explicit_consent {
                Some(id) => {
                    self.consent_valid(id, "summary", &provider.host)?
                        || self.has_valid_consent("summary", &provider.host)?
                }
                None => self.has_valid_consent("summary", &provider.host)?,
            };
            if !ok {
                return Err(Fault::new(
                    codes::NO_CONSENT,
                    format!("外部模型会收到会议资料，请先确认发送到 {}。", provider.host),
                )
                .action("consent"));
            }
        } else {
            self.retry_check_local_asset("text")?;
        }
        Ok(())
    }

    fn retry_check_vision_provider(&self, explicit_consent: Option<&str>) -> Result<(), Fault> {
        let provider = resolve_summary_provider(&self.store, self.root())?;
        if provider.remote {
            if !provider.sends_images {
                return Err(Fault::new(codes::UNSUPPORTED, "当前模型配置没有允许图片输入。"));
            }
            if provider.api_key.is_none() {
                return Err(
                    Fault::new(codes::NO_CONSENT, "请先填写并保存对应服务的 API Key。")
                        .action("settings:summary"),
                );
            }
            let ok = match explicit_consent {
                Some(id) => {
                    self.consent_valid(id, "summary", &provider.host)?
                        || self.has_valid_consent("summary", &provider.host)?
                }
                None => self.has_valid_consent("summary", &provider.host)?,
            };
            if !ok {
                return Err(Fault::new(
                    codes::NO_CONSENT,
                    "发送截图原图前需要单独确认。",
                )
                .action("consent"));
            }
        }
        Ok(())
    }

    pub fn jobs_cancel(&self, job_id: &str, attempt: u32) -> Result<Job, Fault> {
        jobs::cancel_job(&self.store, job_id, attempt)
    }

    pub fn dialog_pick(&self, purpose: &str) -> Result<Option<String>, Fault> {
        // QA-only shortcut for native folder pickers (never active in release builds).
        let qa_pick = if self.cfg.qa {
            match purpose {
                // QA-only injection for the native audio picker; release builds never
                // set `cfg.qa`, so this branch is unreachable there.
                "audio" => std::env::var("SHENGJI_QA_AUDIO_SOURCE").ok(),
                "migration" => std::env::var("SHENGJI_QA_MIGRATION_SOURCE").ok(),
                "archive" => std::env::var("SHENGJI_QA_ARCHIVE_DIR").ok(),
                "diagnostics" => std::env::var("SHENGJI_QA_DIAGNOSTICS_DIR").ok(),
                _ => None,
            }
            .filter(|p| !p.trim().is_empty())
        } else {
            None
        };
        let path = if let Some(p) = qa_pick {
            Some(std::path::PathBuf::from(p))
        } else {
            if !matches!(purpose, "audio" | "glossary" | "skill" | "archive" | "migration" | "diagnostics") {
                return Err(Fault::new(codes::INVALID_REQUEST, "未知的文件选择用途。"));
            }
            // The dispatcher runs on a COM MTA thread (screen capture/OCR need it),
            // while rfd's Windows backend initializes COM as STA; calling it on the
            // MTA thread fails silently (RPC_E_CHANGED_MODE) and the dialog never
            // opens. Run the native dialog on a fresh thread so rfd owns its STA.
            let purpose_owned = purpose.to_string();
            std::thread::Builder::new()
                .name("sj-native-dialog".into())
                .spawn(move || -> Result<Option<std::path::PathBuf>, String> {
                    use rfd::FileDialog;
                    let picked = match purpose_owned.as_str() {
                        "audio" => FileDialog::new()
                            .add_filter("音频", &["wav", "mp3", "m4a", "aac", "flac", "mp4"])
                            .pick_file(),
                        "glossary" => FileDialog::new()
                            .add_filter("术语文件", &["txt", "json", "md", "csv"])
                            .pick_file(),
                        "skill" => FileDialog::new()
                            .add_filter("纪要 Skill", &["md", "txt"])
                            .pick_file(),
                        "archive" | "migration" | "diagnostics" => FileDialog::new().pick_folder(),
                        _ => None,
                    };
                    Ok(picked)
                })
                .map_err(|e| Fault::new(codes::INTERNAL, format!("无法打开文件选择器：{e}")))?
                .join()
                .map_err(|_| Fault::new(codes::INTERNAL, "文件选择器异常结束。"))?
                .map_err(|e| Fault::new(codes::INTERNAL, e))?
        };
        let Some(path) = path else {
            return Ok(None);
        };
        if matches!(purpose, "archive" | "diagnostics") {
            // Verify the directory is writable before issuing a grant.
            let probe = path.join(format!(".shengji-write-{}", domain::new_id()));
            std::fs::write(&probe, b"ok")
                .map_err(|_| Fault::new(codes::PERMISSION_DENIED, "所选文件夹不可写，请选择其他位置。"))?;
            let _ = std::fs::remove_file(&probe);
        }
        let token = self.register_grant(&path, purpose);
        Ok(Some(token))
    }

    pub fn consent_issue(&self, purpose: &str, target: &str, scope: &str) -> Result<Option<String>, Fault> {
        if purpose.trim().is_empty() || target.trim().is_empty() || scope.trim().is_empty() {
            return Err(Fault::new(codes::INVALID_REQUEST, "确认内容不完整。"));
        }
        let id = domain::new_id();
        let now = domain::now_iso();
        self.store.write(|conn| {
            conn.execute(
                "INSERT INTO consents(id,purpose,target,scope,at,expires_at,revoked_at) VALUES(?1,?2,?3,?4,?5,NULL,NULL)",
                params![id, purpose, target, scope, now],
            )
            .map_err(db_fault)?;
            Ok(())
        })?;
        Ok(Some(id))
    }

    pub fn consent_valid(&self, consent_id: &str, purpose: &str, target: &str) -> Result<bool, Fault> {
        let valid: Option<i64> = self.store.read(|conn| {
            conn.query_row(
                "SELECT 1 FROM consents WHERE id=?1 AND purpose=?2 AND revoked_at IS NULL AND (expires_at IS NULL OR expires_at > ?3) AND (target=?4 OR target LIKE '%' || ?4 || '%') LIMIT 1",
                params![consent_id, purpose, domain::now_iso(), target],
                |r| r.get(0),
            )
            .optional()
            .map_err(db_fault)
        })?;
        Ok(valid.is_some())
    }

    pub fn has_valid_consent(&self, purpose: &str, target: &str) -> Result<bool, Fault> {
        let valid: Option<i64> = self.store.read(|conn| {
            conn.query_row(
                "SELECT 1 FROM consents WHERE purpose=?1 AND revoked_at IS NULL AND (expires_at IS NULL OR expires_at > ?2) AND (target=?3 OR target LIKE '%' || ?3 || '%') LIMIT 1",
                params![purpose, domain::now_iso(), target],
                |r| r.get(0),
            )
            .optional()
            .map_err(db_fault)
        })?;
        Ok(valid.is_some())
    }
}

/// Track rows store path relative to the meeting folder (`microphone.pcm`) for
/// Windows recordings or relative to the library root
/// (`Meetings/<id>/microphone.pcm`) for imported Mac meetings.
fn retry_track_path(
    store: &shengji_store::Store,
    meeting_id: &str,
    stored: &str,
) -> PathBuf {
    let raw = std::path::Path::new(stored);
    if raw.is_absolute() {
        return raw.to_path_buf();
    }
    let meeting_rel = store.meeting_dir(meeting_id).join(raw);
    if meeting_rel.exists() {
        return meeting_rel;
    }
    let root_rel = store.root().join(raw);
    if root_rel.exists() {
        return root_rel;
    }
    meeting_rel
}

struct RecordingStateSnapshot {
    meeting_id: String,
    started_at: String,
    title: String,
    #[allow(dead_code)]
    manual_title: bool,
}

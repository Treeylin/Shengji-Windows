use crate::intelligence::{
    self, completion_url, preset_model, resolve_summary_provider, validate_api_key,
    validate_model_name, workspace_origin, PRESET_LOCAL,
};
use crate::jobs;
use crate::resources::{
    asset_def, asset_dir, asset_installed, asset_total, manifest_digest, sha256_file as asset_sha,
};
use crate::service::Engine;
use crate::util::*;
use rusqlite::{params, OptionalExtension};
use shengji_domain as domain;
use shengji_domain::types::*;
use shengji_domain::{codes, Fault};
use shengji_platform::system::{self, SecretStore};
use shengji_store::emit_tx;
use std::io::{Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

impl Engine {
    // ------------------------------------------------------------------
    // Settings
    // ------------------------------------------------------------------
    pub fn settings_read(&self) -> Result<Preferences, Fault> {
        self.read_preferences()
    }

    pub fn settings_update(&self, mode: Mode) -> Result<Preferences, Fault> {
        self.update_preferences_json(|raw| {
            raw["mode"] = serde_json::json!(mode.as_str());
            Ok(())
        })
    }

    pub fn settings_hotkey(&self, action: HotAction, combo: &str) -> Result<Preferences, Fault> {
        let combo = combo.trim();
        if let Some(hooks) = self.hooks() {
            if let Err(fault) = hooks.try_hotkey(action.as_str(), combo) {
                self.set_hotkey_issue(Some(fault.message.clone()));
                return Err(fault);
            }
            self.set_hotkey_issue(None);
        } else {
            shengji_platform::hotkeys::can_register(combo)?;
        }
        let prefs = self.update_preferences_json(|raw| {
            let obj = raw
                .as_object_mut()
                .ok_or_else(|| Fault::new(codes::INTERNAL, "设置无法更新。"))?;
            let hotkeys = obj
                .entry("hotkeys")
                .or_insert_with(|| serde_json::json!({}));
            if let Some(map) = hotkeys.as_object_mut() {
                map.insert(action.as_str().to_string(), serde_json::json!(combo));
            }
            Ok(())
        })?;
        self.hotkeys.lock().insert(action.as_str().to_string(), combo.to_string());
        Ok(prefs)
    }

    pub fn settings_models(&self, model: Model, consent_id: Option<&str>) -> Result<Preferences, Fault> {
        match model {
            Model::SenseVoice => {
                if !self.resources.has_bundled_sense_voice() {
                    return Err(Fault::new(codes::MODEL_MISSING, "内置 SenseVoice 缺失，请重新安装声迹。"));
                }
            }
            Model::FireRed => {
                if crate::resources::fire_red_files(&self.models_root()).is_none() {
                    return Err(Fault::new(
                        codes::MODEL_MISSING,
                        "请先下载 FireRedASR2，或选择内置的 SenseVoice。",
                    )
                    .action("settings:models"));
                }
            }
            Model::Qwen => {
                let provider = intelligence::resolve_transcription_provider(&self.store, self.root())?;
                if provider.api_key.is_none() || provider.base_url.is_empty() {
                    return Err(Fault::new(
                        codes::NO_CONSENT,
                        "请先在「转写与纪要」填写工作空间地址和 API Key。",
                    )
                    .action("settings:asr"));
                }
                let consent = match consent_id {
                    Some(id) => self.consent_valid(id, "transcription", "qwen")?,
                    None => self.has_valid_consent("transcription", "qwen")?,
                };
                if !consent {
                    return Err(Fault::new(
                        codes::NO_CONSENT,
                        "Qwen 会把音轨发送至阿里云百炼，可能产生费用，请先确认。",
                    )
                    .action("consent"));
                }
            }
        }
        self.update_preferences_json(|raw| {
            raw["model"] = serde_json::json!(model.as_str());
            Ok(())
        })
    }

    pub fn settings_permissions(&self, capability: &str, action: &str) -> Result<Check, Fault> {
        match capability {
            "microphone" => match action {
                "check" => Ok(self.preflight_mic_check()),
                "test" => {
                    let checks = self.record_test()?;
                    Ok(checks
                        .into_iter()
                        .find(|c| c.kind == "microphone")
                        .unwrap_or(Check {
                            kind: "microphone".into(),
                            state: "error".into(),
                            message: "试收音没有返回结果。".into(),
                            action: Some("test".into()),
                        }))
                }
                "open" => {
                    system::open_uri("ms-settings:privacy-microphone")?;
                    Ok(self.preflight_mic_check())
                }
                _ => Err(Fault::new(codes::INVALID_REQUEST, "未知的权限检查动作。")),
            },
            "screenshot" => match action {
                "check" => Ok(Check {
                    kind: "screenshot".into(),
                    state: "ready".into(),
                    message: "Windows 无需单独授予截图权限。截图会包含屏幕上的其他窗口。".into(),
                    action: None,
                }),
                "test" => {
                    let display = system::displays()
                        .into_iter()
                        .find(|d| d.primary)
                        .ok_or_else(|| Fault::new(codes::SOURCE_UNAVAILABLE, "找不到主显示器。"))?;
                    let capture = shengji_platform::screen::capture_display(&display.id)?;
                    let (w, h) = shengji_platform::screen::validate_png(&capture.png)?;
                    Ok(Check {
                        kind: "screenshot".into(),
                        state: "ready".into(),
                        message: format!("测试截图成功：{} × {}，不会保存到会议。", w, h),
                        action: None,
                    })
                }
                "open" => {
                    system::open_uri("ms-settings:privacy")?;
                    Ok(Check {
                        kind: "screenshot".into(),
                        state: "ready".into(),
                        message: "已打开系统隐私设置。".into(),
                        action: None,
                    })
                }
                _ => Err(Fault::new(codes::INVALID_REQUEST, "未知的权限检查动作。")),
            },
            "meeting" => {
                let target = system::find_process_tree(&["feishu.exe".into(), "lark.exe".into()]);
                let check = match target {
                    Some(t) => Check {
                        kind: "meeting".into(),
                        state: "ready".into(),
                        message: format!("已找到飞书进程树（{}），录音时可接入会议声音。", t.root_name),
                        action: None,
                    },
                    None => Check {
                        kind: "meeting".into(),
                        state: "waiting".into(),
                        message: "未检测到飞书进程。加入飞书会议后会自动接入；现场录音不受影响。".into(),
                        action: None,
                    },
                };
                if action == "open" {
                    return Err(Fault::new(codes::APP_REQUIRED, "会议声音不需要系统权限设置。"));
                }
                Ok(check)
            }
            _ => Err(Fault::new(codes::INVALID_REQUEST, "未知的权限类型。")),
        }
    }

    fn preflight_mic_check(&self) -> Check {
        match system::default_input_device_name() {
            Some(name) => Check {
                kind: "microphone".into(),
                state: "ready".into(),
                message: format!("麦克风可用：{name}"),
                action: None,
            },
            None => Check {
                kind: "microphone".into(),
                state: "blocked".into(),
                message: "没有可用的麦克风。请检查设备连接和系统隐私设置。".into(),
                action: Some("settings:microphone".into()),
            },
        }
    }

    pub fn provider_save(
        &self,
        config: Provider,
        key_action: &str,
        secret: Option<&str>,
        consent_id: Option<&str>,
        purpose: Option<&str>,
    ) -> Result<Preferences, Fault> {
        if !matches!(key_action, "retain" | "replace" | "clear") {
            return Err(Fault::new(codes::INVALID_REQUEST, "未知的密钥操作。"));
        }
        let purpose = purpose.unwrap_or("summary");
        if purpose == "transcription" {
            return self.save_transcription_provider(config, key_action, secret);
        }
        if purpose != "summary" {
            return Err(Fault::new(codes::INVALID_REQUEST, "未知的配置用途。"));
        }
        let preset = config.preset.trim();
        let mut base_url = config.base_url.trim().to_string();
        let mut model = config.model.trim().to_string();
        let mut sends_images = config.sends_images;
        let mut remote = preset != PRESET_LOCAL;
        let mut completion = String::new();
        if remote {
            if let Some((default_model, default_base, supports_images)) = preset_model(preset) {
                if base_url.is_empty() {
                    base_url = default_base.to_string();
                }
                if model.is_empty() {
                    model = default_model.to_string();
                }
                if !supports_images {
                    sends_images = false;
                }
            } else if preset != "other" {
                return Err(Fault::new(codes::INVALID_REQUEST, "未知的纪要模型预设。"));
            }
            model = validate_model_name(&model)?;
            completion = completion_url(&base_url)?;
        } else {
            sends_images = false;
            remote = false;
            if model.is_empty() {
                model = "deepseek-flash".into();
            }
            if base_url.is_empty() {
                base_url = "https://api.deepseek.com".into();
            }
        }
        let host = if remote {
            url::Url::parse(&completion)
                .ok()
                .and_then(|u| u.host_str().map(|s| s.to_string()))
                .unwrap_or_default()
        } else {
            "local".into()
        };
        let key_ref = if remote {
            format!("summary:{completion}")
        } else {
            String::new()
        };
        let secrets = SecretStore::new(self.root());
        match key_action {
            "replace" => {
                if let Some(s) = secret.filter(|s| !s.trim().is_empty()) {
                    let key = validate_api_key(s)?;
                    if remote {
                        secrets.set(&key_ref, &key)?;
                    }
                }
            }
            "clear" => {
                if remote {
                    secrets.delete(&key_ref)?;
                }
            }
            _ => {}
        }
        let prefs = self.update_preferences_json(|raw| {
            raw["summary"] = serde_json::json!({
                "preset": preset,
                "baseUrl": base_url,
                "model": model,
                "sendsImages": sends_images,
            });
            Ok(())
        })?;
        self.store.tx(|tx| {
            tx.execute(
                "INSERT INTO providers(id,preset,base_url,model,secret_ref,send_image,revision) VALUES('summary',?1,?2,?3,?4,?5,1)
                 ON CONFLICT(id) DO UPDATE SET preset=excluded.preset, base_url=excluded.base_url, model=excluded.model, secret_ref=excluded.secret_ref, send_image=excluded.send_image, revision=revision+1",
                params![preset, base_url, model, if key_ref.is_empty() { None } else { Some(key_ref.clone()) }, sends_images as i64],
            )
            .map_err(db_fault)?;
            if remote {
                let valid = match consent_id {
                    Some(id) => {
                        tx.query_row(
                            "SELECT 1 FROM consents WHERE id=?1 AND purpose='summary' AND revoked_at IS NULL AND target LIKE '%' || ?2 || '%' LIMIT 1",
                            params![id, host],
                            |r| r.get::<_, i64>(0),
                        )
                        .optional()
                        .map_err(db_fault)?
                        .is_some()
                    }
                    None => false,
                };
                if consent_id.is_some() && !valid {
                    return Err(Fault::new(codes::NO_CONSENT, "外发确认无效或已过期，请重新确认。"));
                }
                if !valid {
                    tx.execute(
                        "INSERT INTO consents(id,purpose,target,scope,at,expires_at,revoked_at) VALUES(?1,'summary',?2,'provider-save',?3,NULL,NULL)",
                        params![domain::new_id(), host, domain::now_iso()],
                    )
                    .map_err(db_fault)?;
                }
            }
            emit_tx(tx, "settings.changed", None, None, None, None, serde_json::json!({"scope":"summary"}))?;
            Ok(())
        })?;
        Ok(prefs)
    }

    fn save_transcription_provider(
        &self,
        config: Provider,
        key_action: &str,
        secret: Option<&str>,
    ) -> Result<Preferences, Fault> {
        if config.preset != "qwen" && !config.preset.is_empty() {
            return Err(Fault::new(codes::INVALID_REQUEST, "云端转写只支持 Qwen / 百炼。"));
        }
        let origin = workspace_origin(&config.base_url)?;
        let model = if config.model.trim().is_empty() {
            "qwen-audio-3.1-asr-flash-filetrans".to_string()
        } else {
            validate_model_name(&config.model)?
        };
        let key_ref = format!("transcription:{origin}");
        let secrets = SecretStore::new(self.root());
        match key_action {
            "replace" => {
                if let Some(s) = secret.filter(|s| !s.trim().is_empty()) {
                    let key = validate_api_key(s)?;
                    secrets.set(&key_ref, &key)?;
                }
            }
            "clear" => {
                secrets.delete(&key_ref)?;
            }
            _ => {}
        }
        self.store.tx(|tx| {
            tx.execute(
                "INSERT INTO providers(id,preset,base_url,model,secret_ref,send_image,revision) VALUES('transcription','qwen',?1,?2,?3,0,1)
                 ON CONFLICT(id) DO UPDATE SET preset='qwen', base_url=excluded.base_url, model=excluded.model, secret_ref=excluded.secret_ref, revision=revision+1",
                params![origin, model, key_ref],
            )
            .map_err(db_fault)?;
            tx.execute(
                "INSERT INTO consents(id,purpose,target,scope,at,expires_at,revoked_at) VALUES(?1,'transcription','qwen','workspace-save',?2,NULL,NULL)",
                params![domain::new_id(), domain::now_iso()],
            )
            .map_err(db_fault)?;
            emit_tx(tx, "settings.changed", None, None, None, None, serde_json::json!({"scope":"transcription"}))?;
            Ok(())
        })?;
        let mut prefs = self.read_preferences()?;
        if key_action == "clear" && prefs.model == Model::Qwen {
            prefs = self.update_preferences_json(|raw| {
                raw["model"] = serde_json::json!("senseVoice");
                Ok(())
            })?;
        }
        Ok(prefs)
    }

    // ------------------------------------------------------------------
    // Skills
    // ------------------------------------------------------------------
    pub fn skill_list(&self) -> Result<Vec<Template>, Fault> {
        self.store.read(|conn| {
            let mut stmt = conn
                .prepare("SELECT id,name,body,revision,active FROM skills ORDER BY rowid")
                .map_err(db_fault)?;
            let rows = stmt
                .query_map([], |r| {
                    Ok(Template {
                        id: r.get(0)?,
                        name: r.get(1)?,
                        body: r.get(2)?,
                        revision: r.get::<_, i64>(3)?.max(0) as u64,
                        active: r.get::<_, i64>(4)? != 0,
                    })
                })
                .map_err(db_fault)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(db_fault)?;
            Ok(rows)
        })
    }

    fn skill(tx: &rusqlite::Transaction, id: &str) -> Result<Template, Fault> {
        tx.query_row(
            "SELECT id,name,body,revision,active FROM skills WHERE id=?1",
            params![id],
            |r| {
                Ok(Template {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    body: r.get(2)?,
                    revision: r.get::<_, i64>(3)?.max(0) as u64,
                    active: r.get::<_, i64>(4)? != 0,
                })
            },
        )
        .map_err(|_| Fault::new(codes::NOT_FOUND, "找不到这个 Skill。"))
    }

    pub fn skill_import(&self, file_grant: &str) -> Result<TemplateDraft, Fault> {
        let path = self.resolve_grant(file_grant, "skill")?;
        let bytes = std::fs::read(&path).map_err(io_fault)?;
        if bytes.len() > 18_000 {
            return Err(Fault::new(
                codes::INVALID_REQUEST,
                "请选择不超过 18 KB 的文本 Skill 文件。",
            ));
        }
        let text = String::from_utf8(bytes).map_err(|_| {
            Fault::new(
                codes::INVALID_REQUEST,
                "Skill 文件必须是非空 UTF-8 Markdown。",
            )
        })?;
        let text = text.trim_start_matches('\u{feff}');
        if text.trim().is_empty() {
            return Err(Fault::new(
                codes::INVALID_REQUEST,
                "Skill 文件必须是非空 UTF-8 Markdown。",
            ));
        }
        let fallback = path
            .file_stem()
            .map(|s| s.to_string_lossy().trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "导入的 Skill".into());
        let lines: Vec<&str> = text.split('\n').map(|l| l.trim_end_matches('\r')).collect();
        let first = lines.first().copied().unwrap_or("").trim();
        let mut name = fallback;
        let mut body = text.trim().to_string();
        let name_line = regex::Regex::new(r"(?i)^name\s*[:：]\s*(.+)$").ok();
        if let Some(caps) = name_line.as_ref().and_then(|re| re.captures(first)) {
            let parsed = caps
                .get(1)
                .map(|m| {
                    m.as_str()
                        .trim()
                        .trim_matches(|c| matches!(c, '"' | '\'' | '“' | '”'))
                        .trim()
                        .to_string()
                })
                .unwrap_or_default();
            if !parsed.is_empty() {
                name = parsed;
            }
            body = lines
                .iter()
                .skip(1)
                .copied()
                .collect::<Vec<_>>()
                .join("\n")
                .trim()
                .to_string();
        }
        if body.is_empty() {
            return Err(Fault::new(
                codes::INVALID_REQUEST,
                "Skill 文件必须是非空 UTF-8 Markdown。",
            ));
        }
        if body.as_bytes().len() > 18_000 {
            return Err(Fault::new(
                codes::INVALID_REQUEST,
                "请选择不超过 18 KB 的文本 Skill 文件。",
            ));
        }
        let name: String = name.chars().take(60).collect();
        if name.trim().is_empty() {
            return Err(Fault::new(
                codes::INVALID_REQUEST,
                "Skill 文件必须是非空 UTF-8 Markdown。",
            ));
        }
        Ok(TemplateDraft { name, body })
    }

    pub fn skill_save(
        &self,
        template_id: Option<&str>,
        name: &str,
        body: &str,
        expected_rev: Option<u64>,
    ) -> Result<Template, Fault> {
        let name = name.trim().to_string();
        let body = body.trim().to_string();
        validate_skill(&name, &body)?;
        self.store.tx(|tx| {
            let id = if let Some(id) = template_id {
                let current = Self::skill(tx, id)?;
                if let Some(rev) = expected_rev {
                    if current.revision != rev {
                        return Err(Fault::new(codes::STALE_REVISION, "Skill 已在别处修改，请刷新后重试。"));
                    }
                }
                tx.execute(
                    "UPDATE skills SET name=?1, body=?2, revision=revision+1 WHERE id=?3",
                    params![name, body, id],
                )
                .map_err(db_fault)?;
                id.to_string()
            } else {
                let count: i64 = tx
                    .query_row("SELECT count(*) FROM skills", [], |r| r.get(0))
                    .map_err(db_fault)?;
                if count >= 34 {
                    return Err(Fault::new(codes::INVALID_REQUEST, "最多保存 34 个 Skill。"));
                }
                let id = domain::new_id();
                tx.execute(
                    "INSERT INTO skills(id,name,body,revision,active,origin) VALUES(?1,?2,?3,1,0,'custom')",
                    params![id, name, body],
                )
                .map_err(db_fault)?;
                id
            };
            let saved = Self::skill(tx, &id)?;
            emit_tx(
                tx,
                "skill.changed",
                None,
                None,
                None,
                Some(saved.revision),
                serde_json::to_value(&saved).unwrap_or(serde_json::Value::Null),
            )?;
            Ok(saved)
        })
    }

    pub fn skill_activate(&self, template_id: &str) -> Result<Template, Fault> {
        self.store.tx(|tx| {
            let _ = Self::skill(tx, template_id)?;
            tx.execute("UPDATE skills SET active=0 WHERE active=1", [])
                .map_err(db_fault)?;
            tx.execute(
                "UPDATE skills SET active=1, revision=revision+1 WHERE id=?1",
                params![template_id],
            )
            .map_err(db_fault)?;
            let s: String = tx
                .query_row(
                    "SELECT value_json FROM settings WHERE key='preferences'",
                    [],
                    |r| r.get(0),
                )
                .map_err(db_fault)?;
            let mut raw: serde_json::Value = serde_json::from_str(&s).unwrap_or_else(|_| serde_json::json!({}));
            raw["activeSkillId"] = serde_json::json!(template_id);
            tx.execute(
                "UPDATE settings SET value_json=?1, revision=revision+1 WHERE key='preferences'",
                params![raw.to_string()],
            )
            .map_err(db_fault)?;
            let saved = Self::skill(tx, template_id)?;
            emit_tx(tx, "skill.changed", None, None, None, Some(saved.revision), serde_json::to_value(&saved).unwrap())?;
            emit_tx(tx, "settings.changed", None, None, None, None, serde_json::json!({}))?;
            Ok(saved)
        })
    }

    pub fn skill_remove(&self, template_id: &str, confirm: bool) -> Result<Ack, Fault> {
        if !confirm {
            return Err(Fault::new(codes::NO_CONSENT, "删除 Skill 前需要确认。"));
        }
        self.store.tx(|tx| {
            let current = Self::skill(tx, template_id)?;
            if current.active {
                return Err(Fault::new(codes::INVALID_REQUEST, "请先把其他 Skill 设为当前，再删除此项。"));
            }
            tx.execute("DELETE FROM skills WHERE id=?1", params![template_id])
                .map_err(db_fault)?;
            emit_tx(tx, "skill.changed", None, None, None, None, serde_json::json!({"id": template_id, "removed": true}))?;
            Ok(())
        })?;
        Ok(Ack { accepted: true })
    }

    // ------------------------------------------------------------------
    // Minutes and vision
    // ------------------------------------------------------------------
    pub fn minutes_generate(
        &self,
        meeting_id: &str,
        version_id: &str,
        template_id: &str,
        consent_id: Option<&str>,
    ) -> Result<Job, Fault> {
        let meeting = self.store.read(|conn| {
            load_meeting(conn, meeting_id)?
                .ok_or_else(|| Fault::new(codes::NOT_FOUND, "找不到这场会议。"))
        })?;
        if let Some(s) = self.session_snapshot() {
            if s.meeting_id == meeting_id {
                return Err(Fault::new(codes::BUSY, "录音结束后才能生成纪要。"));
            }
        }
        let doc = self.store.read(|conn| {
            let d = load_doc(conn, version_id)?
                .ok_or_else(|| Fault::new(codes::NOT_FOUND, "找不到这份逐字稿。"))?;
            if d.meeting_id != meeting_id {
                return Err(Fault::new(codes::WRONG_SCOPE, "逐字稿不属于这场会议。"));
            }
            Ok(d)
        })?;
        // Empty or hidden-only transcripts must not create a minutes Job or
        // reach a model provider.
        let has_speech = self.store.read(|conn| {
            let segments = load_segments(conn, version_id)?;
            Ok(segments
                .iter()
                .any(|s| !s.hidden_echo && !s.display.trim().is_empty()))
        })?;
        if !has_speech {
            return Err(Fault::new(
                codes::NO_SPEECH,
                "这场会议还没有可整理成纪要的逐字稿，请先完成转写。",
            )
            .action("transcript"));
        }
        let template_exists: Option<i64> = self.store.read(|conn| {
            conn.query_row(
                "SELECT 1 FROM skills WHERE id=?1",
                params![template_id],
                |r| r.get(0),
            )
            .optional()
            .map_err(db_fault)
        })?;
        if template_exists.is_none() {
            return Err(Fault::new(codes::NOT_FOUND, "找不到所选纪要模板。"));
        }
        let provider = resolve_summary_provider(&self.store, self.root())?;
        if provider.remote {
            if provider.api_key.is_none() {
                return Err(Fault::new(
                    codes::NO_CONSENT,
                    "请先填写并保存对应服务的 API Key。",
                )
                .action("settings:summary"));
            }
            let consent = match consent_id {
                Some(id) => self.consent_valid(id, "summary", &provider.host)?,
                None => self.has_valid_consent("summary", &provider.host)?,
            };
            if !consent {
                return Err(Fault::new(
                    codes::NO_CONSENT,
                    format!("外部模型会收到会议资料，请先确认发送到 {}。", provider.host),
                )
                .action("consent"));
            }
        } else {
            let (text_model, _) = crate::resources::qwen_files(&self.models_root()).ok_or_else(|| {
                Fault::new(codes::MODEL_MISSING, "尚未安装本机纪要模型，请在设置中下载 Qwen3-VL。")
                    .action("settings:models")
            })?;
            if !text_model.exists() {
                return Err(Fault::new(codes::MODEL_MISSING, "本机纪要模型文件缺失，请重新下载。"));
            }
        }
        // Snapshot the content the minutes will be generated from so a retry
        // can refuse a changed transcript/timeline/template instead of silently
        // mixing newer material into a failed attempt (jobs.md §4.3).
        let input_hash = minutes_input_hash(&self.store, version_id, template_id)?;
        jobs::create_job(
            &self.store,
            meeting_id,
            "minutes",
            doc.model,
            Mode::TranscriptAndSummary,
            serde_json::json!({
                "versionId": version_id,
                "templateId": template_id,
                "consentId": consent_id,
                "inputHash": input_hash,
            }),
            meeting.revision as i64,
        )
    }

    pub fn minutes_cancel(&self, job_id: &str, attempt: u32) -> Result<Job, Fault> {
        let kind: Option<String> = self.store.read(|conn| {
            conn.query_row(
                "SELECT kind FROM jobs WHERE id=?1",
                params![job_id],
                |r| r.get(0),
            )
            .optional()
            .map_err(db_fault)
        })?;
        match kind.as_deref() {
            Some("minutes") | Some("minutes_multi") => {
                jobs::cancel_job(&self.store, job_id, attempt)
            }
            Some(_) => Err(Fault::new(
                codes::WRONG_SCOPE,
                "这个入口只能取消纪要任务，请使用后台任务取消入口。",
            )),
            None => Err(Fault::new(codes::NOT_FOUND, "找不到这个后台任务。")),
        }
    }

    pub fn minutes_read(&self, meeting_id: &str, summary_id: Option<&str>) -> Result<Option<Minutes>, Fault> {
        self.store.read(|conn| crate::minutes::read_minutes(conn, meeting_id, summary_id))
    }

    pub fn minutes_history(&self, meeting_id: &str) -> Result<Vec<Minutes>, Fault> {
        self.store.read(|conn| crate::minutes::history(conn, meeting_id))
    }

    fn refresh_minutes_archive(&self, meeting_id: &str, doc_id: &str) {
        let Ok(prefs) = self.read_preferences() else {
            return;
        };
        if let Some(dir) = prefs.archive_dir {
            let _ = crate::archive::sync_meeting(
                &self.store,
                std::path::Path::new(&dir),
                meeting_id,
                Some(doc_id),
            );
        }
    }

    /// Adopt a non-active Minutes version (AI-04). Flips active pointers only;
    /// both versions keep their own manualText/owner/citations, and the active
    /// row's archive is refreshed after the transaction.
    pub fn minutes_adopt(&self, summary_id: &str) -> Result<Minutes, Fault> {
        let (meeting_id, doc_id) =
            self.store.tx(|tx| crate::minutes::adopt(tx, summary_id))?;
        self.refresh_minutes_archive(&meeting_id, &doc_id);
        self.store
            .read(|conn| crate::minutes::read_minutes(conn, &meeting_id, Some(summary_id)))?
            .ok_or_else(|| Fault::new(codes::NOT_FOUND, "找不到这场会议的纪要。"))
    }

    pub fn minutes_edit(
        &self,
        summary_id: &str,
        manual_text: &str,
        expected_rev: Option<u64>,
    ) -> Result<Minutes, Fault> {
        let (meeting_id, new_id) = self.store.tx(|tx| {
            let (meeting_id, revision): (String, i64) = tx
                .query_row(
                    "SELECT meeting_id,revision FROM minutes WHERE id=?1",
                    params![summary_id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .map_err(|_| Fault::new(codes::NOT_FOUND, "找不到这场会议的纪要。"))?;
            if let Some(rev) = expected_rev {
                if revision as u64 != rev {
                    return Err(Fault::new(codes::STALE_REVISION, "纪要已变化，请刷新后重试。"));
                }
            }
            let new_id = crate::minutes::edit_manual(tx, summary_id, manual_text)?;
            Ok((meeting_id, new_id))
        })?;
        let minutes = self
            .store
            .read(|conn| crate::minutes::read_minutes(conn, &meeting_id, Some(&new_id)))?
            .ok_or_else(|| Fault::new(codes::NOT_FOUND, "找不到这场会议的纪要。"))?;
        self.refresh_minutes_archive(&meeting_id, &minutes.version_id);
        Ok(minutes)
    }

    pub fn minutes_audit(&self, summary_id: &str) -> Result<Vec<Finding>, Fault> {
        self.store.read(|conn| crate::minutes::audit_findings(conn, summary_id))
    }

    pub fn minutes_owner(
        &self,
        summary_id: &str,
        changes: &[Assignment],
        expected_rev: Option<u64>,
    ) -> Result<Minutes, Fault> {
        let (meeting_id, new_id) = self.store.tx(|tx| {
            let (meeting_id, revision): (String, i64) = tx
                .query_row(
                    "SELECT meeting_id,revision FROM minutes WHERE id=?1",
                    params![summary_id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .map_err(|_| Fault::new(codes::NOT_FOUND, "找不到这场会议的纪要。"))?;
            if let Some(rev) = expected_rev {
                if revision as u64 != rev {
                    return Err(Fault::new(codes::STALE_REVISION, "纪要已变化，请刷新后重试。"));
                }
            }
            let new_id = crate::minutes::set_owner(tx, summary_id, changes)?;
            Ok((meeting_id, new_id))
        })?;
        let minutes = self
            .store
            .read(|conn| crate::minutes::read_minutes(conn, &meeting_id, Some(&new_id)))?
            .ok_or_else(|| Fault::new(codes::NOT_FOUND, "找不到这场会议的纪要。"))?;
        self.refresh_minutes_archive(&meeting_id, &minutes.version_id);
        Ok(minutes)
    }

    pub fn minutes_multi(
        &self,
        meeting_ids: &[String],
        question: &str,
        consent_id: Option<&str>,
    ) -> Result<Job, Fault> {
        if meeting_ids.len() < 2 || meeting_ids.len() > 30 {
            return Err(Fault::new(codes::INVALID_REQUEST, "请选择 2 至 30 场会议。"));
        }
        let unique: std::collections::HashSet<&String> = meeting_ids.iter().collect();
        if unique.len() != meeting_ids.len() {
            return Err(Fault::new(codes::INVALID_REQUEST, "会议列表有重复。"));
        }
        if question.trim().is_empty() {
            return Err(Fault::new(codes::INVALID_REQUEST, "请输入要汇总的问题。"));
        }
        let mut with_material = 0usize;
        for id in meeting_ids {
            let has_material = self.store.read(|conn| {
                load_meeting(conn, id)?.ok_or_else(|| Fault::new(codes::NOT_FOUND, "找不到所选会议。"))?;
                let Some((doc_id, _)) = any_active_doc(conn, id)? else {
                    return Ok(false);
                };
                let segments = load_segments(conn, &doc_id)?;
                Ok(segments
                    .iter()
                    .any(|s| !s.hidden_echo && !s.display.trim().is_empty()))
            })?;
            if has_material {
                with_material += 1;
            }
        }
        if with_material < 2 {
            return Err(Fault::new(
                codes::NO_SPEECH,
                "至少要有两场会议已经转写或生成纪要。",
            ));
        }
        let prefs = self.read_preferences()?;
        let provider = resolve_summary_provider(&self.store, self.root())?;
        if provider.remote {
            let consent = match consent_id {
                Some(id) => self.consent_valid(id, "summary", &provider.host)?,
                None => self.has_valid_consent("summary", &provider.host)?,
            };
            if !consent {
                return Err(Fault::new(codes::NO_CONSENT, "跨会汇总会发送会议资料到外部模型，请先确认。"));
            }
        }
        jobs::create_job(
            &self.store,
            &meeting_ids[0],
            "minutes_multi",
            prefs.model,
            Mode::TranscriptAndSummary,
            serde_json::json!({
                "meetingIds": meeting_ids,
                "question": question,
                "consentId": consent_id,
            }),
            0,
        )
    }

    /// Read the stored result of a completed `minutes_multi` Job (jobs.md §8).
    /// Read-only: no meeting filter is applied (a multi-meeting Job has no
    /// single-meeting ownership beyond its anchor), and only the documented
    /// result fields plus Job metadata are returned — never file paths or keys.
    pub fn minutes_multi_read(&self, job_id: &str) -> Result<serde_json::Value, Fault> {
        let job = self.store.read(|conn| load_job(conn, job_id))?;
        let Some(job) = job else {
            return Err(Fault::new(codes::NOT_FOUND, "找不到这个后台任务。"));
        };
        if job.kind != "minutes_multi" {
            return Err(Fault::new(codes::WRONG_SCOPE, "这个任务不是跨会纪要任务。"));
        }
        if job.stage != JobStage::Complete {
            return Err(Fault::new(
                codes::NOT_FOUND,
                "跨会纪要任务尚未完成，暂无结果。",
            ));
        }
        let row: Option<(String, String)> = self.store.read(|conn| {
            conn.query_row(
                "SELECT result_json,created_at FROM job_results WHERE job_id=?1",
                params![job_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(db_fault)
        })?;
        let Some((raw, created_at)) = row else {
            return Err(Fault::new(codes::NOT_FOUND, "跨会纪要结果不存在。"));
        };
        let result: serde_json::Value = serde_json::from_str(&raw)
            .map_err(|_| Fault::new(codes::NOT_FOUND, "跨会纪要结果不存在或不可读。"))?;
        let Some(obj) = result.as_object() else {
            return Err(Fault::new(codes::NOT_FOUND, "跨会纪要结果不存在或不可读。"));
        };
        let Some(markdown) = obj.get("markdown").and_then(|v| v.as_str()) else {
            return Err(Fault::new(codes::NOT_FOUND, "跨会纪要结果不存在或不可读。"));
        };
        let list = |key: &str| {
            obj.get(key)
                .cloned()
                .filter(|v| v.is_array())
                .unwrap_or_else(|| serde_json::json!([]))
        };
        let mut out = serde_json::json!({
            "jobId": job.id,
            "kind": job.kind,
            "stage": job.stage.as_str(),
            "attempt": job.attempt,
            "createdAt": created_at,
            "markdown": markdown,
            "meetingIds": list("meetingIds"),
            "sources": list("sources"),
            "missingMeetingIds": list("missingMeetingIds"),
            "truncatedMeetingIds": list("truncatedMeetingIds"),
            "partialMeetingIds": list("partialMeetingIds"),
        });
        // Optional passthrough for a future stored citation list (jobs.md §5.5
        // requires report citations with meetingId/time/segment). The current
        // worker only stores the fields above; keep this ready without
        // inventing data or exposing unknown fields.
        if let Some(references) = obj.get("references").filter(|v| v.is_array()) {
            out["references"] = references.clone();
        }
        Ok(out)
    }

    pub fn vision_analyze(
        &self,
        meeting_id: &str,
        entry_id: &str,
        send_original: bool,
        consent_id: Option<&str>,
    ) -> Result<Job, Fault> {
        let entry_kind: Option<(String, Option<String>)> = self.store.read(|conn| {
            conn.query_row(
                "SELECT kind,attachment_id FROM entries WHERE id=?1 AND meeting_id=?2 AND removed_at IS NULL",
                params![entry_id, meeting_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(db_fault)
        })?;
        let Some((kind, attachment)) = entry_kind else {
            return Err(Fault::new(codes::NOT_FOUND, "找不到这张截图。"));
        };
        if kind != "screenshot" || attachment.is_none() {
            return Err(Fault::new(codes::INVALID_REQUEST, "只有截图可以分析。"));
        }
        let provider = resolve_summary_provider(&self.store, self.root())?;
        if send_original && provider.remote {
            if !provider.sends_images {
                return Err(Fault::new(codes::UNSUPPORTED, "当前模型配置没有允许图片输入。"));
            }
            let consent = match consent_id {
                Some(id) => self.consent_valid(id, "summary", &provider.host)?,
                None => self.has_valid_consent("summary", &provider.host)?,
            };
            if !consent {
                return Err(Fault::new(codes::NO_CONSENT, "发送截图原图前需要单独确认。"));
            }
        }
        let meeting = self.store.read(|conn| {
            load_meeting(conn, meeting_id)?
                .ok_or_else(|| Fault::new(codes::NOT_FOUND, "找不到这场会议。"))
        })?;
        let prefs = self.read_preferences()?;
        jobs::create_job(
            &self.store,
            meeting_id,
            "vision",
            prefs.model,
            Mode::TranscriptAndSummary,
            serde_json::json!({
                "entryId": entry_id,
                "sendOriginal": send_original,
                "consentId": consent_id,
            }),
            meeting.revision as i64,
        )
    }

    // ------------------------------------------------------------------
    // Archive and MCP
    // ------------------------------------------------------------------
    pub fn archive_folder(&self, folder_grant: &str, sync_meeting_id: Option<&str>) -> Result<Archive, Fault> {
        let path = self.resolve_grant(folder_grant, "archive")?;
        if !path.is_dir() {
            return Ok(Archive {
                directory: path.to_string_lossy().to_string(),
                path: None,
                status: "failed".into(),
                reason: Some("所选归档位置不是文件夹。".into()),
            });
        }
        self.update_preferences_json(|raw| {
            raw["archiveDir"] = serde_json::json!(path.to_string_lossy().to_string());
            Ok(())
        })?;
        if let Some(meeting_id) = sync_meeting_id {
            return self.archive_sync(meeting_id, None);
        }
        Ok(Archive {
            directory: path.to_string_lossy().to_string(),
            path: None,
            status: "configured".into(),
            reason: None,
        })
    }

    pub fn archive_sync(&self, meeting_id: &str, version_id: Option<&str>) -> Result<Archive, Fault> {
        let prefs = self.read_preferences()?;
        let Some(dir) = prefs.archive_dir else {
            return Ok(Archive {
                directory: String::new(),
                path: None,
                status: "failed".into(),
                reason: Some("请先选择归档文件夹。".into()),
            });
        };
        let dir = std::path::PathBuf::from(dir);
        crate::archive::sync_meeting(&self.store, &dir, meeting_id, version_id)
    }

    pub fn mcp_config(&self, mode: &str) -> Result<String, Fault> {
        let exe = self.cfg.exe_path.to_string_lossy().to_string();
        let args: Vec<String> = match mode {
            "readonly" => vec!["--meeting-mcp".into(), "--read-only".into()],
            "write" => vec!["--meeting-mcp".into()],
            "glossary" => vec!["--glossary-mcp".into()],
            _ => return Err(Fault::new(codes::INVALID_REQUEST, "未知的 MCP 模式。")),
        };
        let mut args = args;
        if self.cfg.qa && self.root() != default_data_root() {
            args.push("--test-library".into());
            args.push(self.root().to_string_lossy().to_string());
        }
        let server_name = if mode == "glossary" { "shengji-glossary" } else { "shengji" };
        let value = serde_json::json!({
            "mcpServers": {
                (server_name): {
                    "command": exe,
                    "args": args
                }
            }
        });
        Ok(serde_json::to_string_pretty(&value).unwrap_or_default())
    }

    // ------------------------------------------------------------------
    // Import / migration / diagnostics
    // ------------------------------------------------------------------
    pub fn meeting_import(&self, file_grant: &str, mode: Mode) -> Result<Job, Fault> {
        let source = self.resolve_grant(file_grant, "audio")?;
        if !source.is_file() {
            return Err(Fault::new(codes::NOT_FOUND, "选择的音频文件不存在。"));
        }
        let _importing = self.store.import_guard();
        let source_sha256 = sha256_file(&source)?;
        let ext = source
            .extension()
            .map(|s| s.to_string_lossy().to_ascii_lowercase())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "audio".into());
        let file_name = format!("source.{ext}");
        let title = source
            .file_stem()
            .map(|s| s.to_string_lossy().trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "导入的录音".into());
        let started_at = domain::now_iso();
        let prefs = self.read_preferences()?;
        let params = serde_json::json!({
            "mode": mode.as_str(),
            "sourceFile": file_name,
            "sourceSha256": source_sha256,
        });
        let dedupe_key = jobs::dedupe_key_for("import", "", prefs.model, &params);
        // Import dedupe must run before the meeting directory/row is created:
        // a duplicate active source returns the existing Job, not an orphan
        // meeting with no Job.
        if let Some(existing) =
            jobs::active_job_for_dedupe(&self.store, "import", &dedupe_key, &params)?
        {
            return Ok(existing);
        }
        let meeting_id = domain::new_id();
        let dir = self.store.meeting_dir(&meeting_id);
        std::fs::create_dir_all(&dir).map_err(io_fault)?;
        let target = dir.join(&file_name);
        std::fs::copy(&source, &target)
            .map_err(|e| Fault::new(codes::INTERNAL, format!("无法导入音频文件：{e}")))?;
        if sha256_file(&target)? != source_sha256 {
            let _ = std::fs::remove_dir_all(&dir);
            return Err(Fault::new(codes::HASH_MISMATCH, "导入的音频文件校验失败，请重试。"));
        }
        let insert = self.store.tx(|tx| {
            tx.execute(
                "INSERT INTO meetings(id,title,manual_title,source,started_at,duration_ms,status,revision,extra_json) VALUES(?1,?2,0,'imported',?3,0,'saving',1,?4)",
                params![meeting_id, title, started_at, serde_json::json!({"imported": true, "sourceFile": file_name, "mode": mode.as_str()}).to_string()],
            )
            .map_err(db_fault)?;
            let m = load_meeting(tx, &meeting_id)?.unwrap();
            emit_tx(tx, "meeting.changed", Some(&meeting_id), None, None, Some(m.revision), serde_json::to_value(&m).unwrap())?;
            Ok(())
        });
        if let Err(fault) = insert {
            let _ = std::fs::remove_dir_all(&dir);
            return Err(fault);
        }
        let result = jobs::create_job(
            &self.store,
            &meeting_id,
            "import",
            prefs.model,
            if mode == Mode::Manual { Mode::Manual } else { mode },
            params,
            1,
        );
        match result {
            Ok(job) => {
                // A concurrent enqueue may have merged this request into an
                // older Import Job; drop the meeting this call just created.
                if job.meeting_id != meeting_id {
                    let _ = std::fs::remove_dir_all(&dir);
                    let _ = self.store.write(|conn| {
                        conn.execute("DELETE FROM meetings WHERE id=?1", params![meeting_id])
                            .map_err(db_fault)?;
                        Ok(())
                    });
                }
                Ok(job)
            }
            Err(fault) => {
                let _ = std::fs::remove_dir_all(&dir);
                let _ = self.store.write(|conn| {
                    conn.execute("DELETE FROM meetings WHERE id=?1", params![meeting_id])
                        .map_err(db_fault)?;
                    Ok(())
                });
                Err(fault)
            }
        }
    }

    pub fn migration_run(
        &self,
        folder_grant: &str,
        preview: bool,
        token: Option<&str>,
    ) -> Result<Migration, Fault> {
        let source = self.resolve_grant(folder_grant, "migration")?;
        crate::import::run(&self.store, &source, preview, token)
    }

    pub fn diagnostics_export(&self, folder_grant: &str) -> Result<Ack, Fault> {
        let dir = self.resolve_grant(folder_grant, "diagnostics")?;
        if !dir.is_dir() {
            return Err(Fault::new(codes::NOT_FOUND, "所选位置不是文件夹。"));
        }
        let jobs: Vec<(String, String, String)> = self.store.read(|conn| {
            let mut stmt = conn
                .prepare("SELECT kind,stage,coalesce(error_code,'') FROM jobs")
                .map_err(db_fault)?;
            let rows = stmt
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
                .map_err(db_fault)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(db_fault)?;
            Ok(rows)
        })?;
        let counts: Vec<(String, i64)> = self.store.read(|conn| {
            let mut stmt = conn
                .prepare("SELECT status,count(*) FROM meetings GROUP BY status")
                .map_err(db_fault)?;
            let rows = stmt
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
                .map_err(db_fault)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(db_fault)?;
            Ok(rows)
        })?;
        let diagnostics = serde_json::json!({
            "app": "声迹",
            "version": env!("CARGO_PKG_VERSION"),
            "referenceBuild": 66,
            "platform": "windows",
            "arch": std::env::consts::ARCH,
            "bundleMode": if self.cfg.qa { "qa" } else { "release" },
            "meetingCountsByStatus": counts,
            "jobSummary": jobs.iter().take(500).map(|(k,s,e)| serde_json::json!({"kind":k,"stage":s,"errorCode":e})).collect::<Vec<_>>(),
            "assets": self.assets_snapshot()?.iter().map(|a| serde_json::json!({"id":a.id,"state":a.state,"bytes":a.bytes,"total":a.total})).collect::<Vec<_>>(),
            "audio": system::default_audio_summary(),
            "displays": system::displays().iter().map(|d| serde_json::json!({"width":d.width,"height":d.height,"scale":d.scale,"primary":d.primary})).collect::<Vec<_>>(),
        });
        let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
        let path = dir.join(format!("Shengji-diagnostics-{stamp}.zip"));
        let file = std::fs::File::create(&path).map_err(io_fault)?;
        let mut zip = zip::ZipWriter::new(file);
        let options = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        zip.start_file("diagnostics.json", options)
            .map_err(|e| Fault::new(codes::INTERNAL, format!("无法写入诊断包：{e}")))?;
        zip.write_all(serde_json::to_string_pretty(&diagnostics).unwrap_or_default().as_bytes())
            .map_err(io_fault)?;
        zip.start_file("README.txt", options)
            .map_err(|e| Fault::new(codes::INTERNAL, format!("无法写入诊断包：{e}")))?;
        zip.write_all("声迹诊断包\n仅包含版本、错误码、阶段、匿名计数与设备类别，不包含录音、截图、逐字稿、姓名、路径或密钥。\n".as_bytes())
            .map_err(io_fault)?;
        zip.finish().map_err(|e| Fault::new(codes::INTERNAL, format!("无法完成诊断包：{e}")))?;
        Ok(Ack { accepted: true })
    }

    // ------------------------------------------------------------------
    // Model assets
    // ------------------------------------------------------------------
    pub fn assets_install(self: &Arc<Self>, asset_id: &str, action: &str) -> Result<Asset, Fault> {
        if asset_id == "senseVoice" {
            let assets = self.assets_snapshot()?;
            return assets
                .into_iter()
                .find(|a| a.id == "senseVoice")
                .ok_or_else(|| Fault::new(codes::NOT_FOUND, "找不到这个模型。"));
        }
        let def = asset_def(asset_id).ok_or_else(|| Fault::new(codes::NOT_FOUND, "找不到这个模型。"))?;
        let current = self
            .assets_snapshot()?
            .into_iter()
            .find(|a| a.id == asset_id)
            .ok_or_else(|| Fault::new(codes::NOT_FOUND, "找不到这个模型。"))?;
        match action {
            "cancel" => {
                if let Some(flag) = self.downloads.lock().get(asset_id) {
                    flag.store(true, Ordering::SeqCst);
                }
                Ok(current)
            }
            "download" | "retry" => {
                if current.state == "installed" {
                    return Ok(current);
                }
                if let Some(existing) = self.downloads.lock().get(asset_id) {
                    let _ = existing;
                    return Ok(current);
                }
                let cancel = Arc::new(AtomicBool::new(false));
                let asset_key = def.id.to_string();
                self.downloads
                    .lock()
                    .insert(asset_key.clone(), cancel.clone());
                self.store.write(|conn| {
                    conn.execute(
                        "INSERT INTO assets(id,version,state,path,manifest_hash,installed_at,reason,updated_at,bytes) VALUES(?1,?2,'downloading',NULL,NULL,NULL,NULL,?3,0)
                         ON CONFLICT(id) DO UPDATE SET state='downloading', reason=NULL, updated_at=excluded.updated_at",
                        params![def.id, manifest_digest(def), domain::now_iso()],
                    )
                    .map_err(db_fault)?;
                    Ok(())
                })?;
                let engine = self.clone();
                std::thread::Builder::new()
                    .name(format!("sj-download-{asset_id}"))
                    .spawn(move || {
                        let result = download_asset(&engine, def, &cancel);
                        if let Err(fault) = result {
                            let state = if cancel.load(Ordering::SeqCst) { "cancelled" } else { "failed" };
                            let _ = engine.store.write(|conn| {
                                conn.execute(
                                    "UPDATE assets SET state=?1, reason=?2, updated_at=?3 WHERE id=?4",
                                    params![state, if state == "failed" { Some(fault.message) } else { None }, domain::now_iso(), def.id],
                                )
                                .map_err(db_fault)?;
                                Ok(())
                            });
                            let _ = engine.emit_event(
                                "asset.progress",
                                None,
                                None,
                                None,
                                None,
                                serde_json::json!({"id": def.id, "state": state}),
                            );
                        }
                        engine.downloads.lock().remove(&asset_key);
                    })
                    .map_err(|e| Fault::new(codes::INTERNAL, format!("无法启动模型下载：{e}")))?;
                Ok(Asset {
                    id: def.id.into(),
                    state: "downloading".into(),
                    bytes: 0,
                    total: asset_total(def),
                    reason: None,
                })
            }
            _ => Err(Fault::new(codes::INVALID_REQUEST, "未知的模型操作。")),
        }
    }
}

fn validate_skill(name: &str, body: &str) -> Result<(), Fault> {
    if name.trim().is_empty()
        || name.chars().count() > 60
        || name.contains('\n')
        || name.contains('\r')
        || body.trim().is_empty()
        || body.as_bytes().len() > 18_000
    {
        return Err(Fault::new(
            codes::INVALID_REQUEST,
            "请输入 1–60 字的 Skill 名称和不超过 18 KB 的 Markdown 正文。",
        ));
    }
    Ok(())
}

fn download_asset(engine: &Arc<Engine>, def: &crate::resources::ModelAssetDef, cancel: &Arc<AtomicBool>) -> Result<(), Fault> {
    let dir = asset_dir(&engine.models_root(), def);
    std::fs::create_dir_all(&dir).map_err(io_fault)?;
    let client = reqwest::blocking::Client::builder()
        .connect_timeout(Duration::from_secs(30))
        .timeout(Duration::from_secs(7200))
        .user_agent("Shengji/1.0")
        .build()
        .map_err(|e| Fault::new(codes::NETWORK, format!("无法创建下载客户端：{e}")))?;
    let total = asset_total(def);
    let mut completed_bytes: u64 = 0;
    for file in def.files {
        if cancel.load(Ordering::SeqCst) {
            return Err(Fault::new(codes::CANCELLED, "下载已取消。"));
        }
        let final_path = dir.join(file.name);
        if final_path.exists() {
            let ok = std::fs::metadata(&final_path).map(|m| m.len() == file.size).unwrap_or(false)
                && asset_sha(&final_path).map(|h| h.eq_ignore_ascii_case(file.sha256)).unwrap_or(false);
            if ok {
                completed_bytes += file.size;
                update_progress(engine, def, completed_bytes, total, "downloading", None);
                continue;
            }
            let _ = std::fs::remove_file(&final_path);
        }
        let part_path = dir.join(format!("{}.part", file.name));
        let etag_path = dir.join(format!("{}.etag", file.name));
        let mut last_error: Option<String> = None;
        let mut downloaded = false;
        // Canonical asset URLs are HTTPS. The only exception is the debug-only
        // local QA mirror, which is guaranteed by `asset_download_urls` to be a
        // loopback origin; release builds never produce or accept HTTP here.
        let urls = crate::resources::asset_download_urls(file);
        for url in urls {
            if cancel.load(Ordering::SeqCst) {
                return Err(Fault::new(codes::CANCELLED, "下载已取消。"));
            }
            let trusted = url::Url::parse(&url)
                .map(|parsed| {
                    parsed.scheme() == "https"
                        || (cfg!(debug_assertions)
                            && parsed.scheme() == "http"
                            && matches!(
                                parsed.host_str(),
                                Some("127.0.0.1") | Some("localhost") | Some("::1")
                            ))
                })
                .unwrap_or(false);
            if !trusted {
                last_error = Some(format!("不支持的下载地址：{url}"));
                continue;
            }
            let existing = std::fs::metadata(&part_path).map(|m| m.len()).unwrap_or(0);
            let saved_etag = std::fs::read_to_string(&etag_path).ok();
            let mut req = client.get(url.as_str());
            let resume = existing > 0 && saved_etag.is_some() && existing < file.size;
            if resume {
                req = req.header("Range", format!("bytes={}-", existing));
            }
            let resp = match req.send() {
                Ok(r) => r,
                Err(e) => {
                    last_error = Some(format!("{e}"));
                    continue;
                }
            };
            let status = resp.status();
            if !status.is_success() {
                last_error = Some(format!("HTTP {}", status.as_u16()));
                continue;
            }
            let etag = resp
                .headers()
                .get("etag")
                .and_then(|v| v.to_str().ok())
                .map(|s| s.to_string());
            let mut append = false;
            if resume && status.as_u16() == 206 {
                let matches_etag = match (&saved_etag, &etag) {
                    (Some(a), Some(b)) => a == b,
                    _ => false,
                };
                let total_ok = resp
                    .headers()
                    .get("content-range")
                    .and_then(|v| v.to_str().ok())
                    .and_then(|s| s.rsplit('/').next())
                    .and_then(|s| s.parse::<u64>().ok())
                    .map(|n| n == file.size)
                    .unwrap_or(false);
                append = matches_etag && total_ok;
            }
            let mut out = if append {
                std::fs::OpenOptions::new().append(true).open(&part_path)
            } else {
                std::fs::OpenOptions::new().create(true).write(true).truncate(true).open(&part_path)
            }
            .map_err(io_fault)?;
            if let Some(e) = &etag {
                let _ = std::fs::write(&etag_path, e);
            }
            let mut base = if append { existing } else { 0 };
            let mut reader = resp;
            let mut buf = vec![0u8; 256 * 1024];
            let mut last_update = Instant::now();
            loop {
                if cancel.load(Ordering::SeqCst) {
                    return Err(Fault::new(codes::CANCELLED, "下载已取消。"));
                }
                let n = reader.read(&mut buf).map_err(|e| Fault::new(codes::NETWORK, format!("下载中断：{e}")))?;
                if n == 0 {
                    break;
                }
                out.write_all(&buf[..n]).map_err(io_fault)?;
                base += n as u64;
                if last_update.elapsed() >= Duration::from_millis(500) {
                    update_progress(engine, def, completed_bytes + base, total, "downloading", None);
                    last_update = Instant::now();
                }
                if base > file.size + 1024 {
                    return Err(Fault::new(codes::HASH_MISMATCH, "下载文件大小超过预期，已停止。"));
                }
            }
            out.flush().map_err(io_fault)?;
            drop(out);
            if base != file.size {
                last_error = Some(format!("文件大小不符（{}/{}）", base, file.size));
                let _ = std::fs::remove_file(&part_path);
                continue;
            }
            update_progress(engine, def, completed_bytes + base, total, "verifying", None);
            let hash = asset_sha(&part_path)?;
            if !hash.eq_ignore_ascii_case(file.sha256) {
                let _ = std::fs::remove_file(&part_path);
                return Err(Fault::new(codes::HASH_MISMATCH, "模型校验失败，请重新下载。"));
            }
            std::fs::rename(&part_path, &final_path).map_err(io_fault)?;
            let _ = std::fs::remove_file(&etag_path);
            completed_bytes += file.size;
            update_progress(engine, def, completed_bytes, total, "downloading", None);
            downloaded = true;
            break;
        }
        if !downloaded {
            return Err(Fault::new(
                codes::NETWORK,
                format!("下载失败：{}", last_error.unwrap_or_else(|| "无法连接下载源".into())),
            )
            .retryable(true));
        }
    }
    engine.store.write(|conn| {
        conn.execute(
            "UPDATE assets SET state='installed', path=?1, manifest_hash=?2, installed_at=?3, reason=NULL, updated_at=?4, bytes=?5 WHERE id=?6",
            params![dir.to_string_lossy().to_string(), manifest_digest(def), domain::now_iso(), domain::now_iso(), total as i64, def.id],
        )
        .map_err(db_fault)?;
        Ok(())
    })?;
    let _ = engine.emit_event(
        "asset.progress",
        None,
        None,
        None,
        None,
        serde_json::json!({"id": def.id, "state": "installed", "bytes": total, "total": total}),
    );
    Ok(())
}

fn update_progress(engine: &Engine, def: &crate::resources::ModelAssetDef, bytes: u64, total: u64, state: &str, reason: Option<String>) {
    let _ = engine.store.write(|conn| {
        conn.execute(
            "UPDATE assets SET state=?1, bytes=?2, reason=?3, updated_at=?4 WHERE id=?5",
            params![state, bytes as i64, reason, domain::now_iso(), def.id],
        )
        .map_err(db_fault)?;
        Ok(())
    });
    let _ = engine.emit_event(
        "asset.progress",
        None,
        None,
        None,
        None,
        serde_json::json!({"id": def.id, "state": state, "bytes": bytes, "total": total}),
    );
}

fn default_data_root() -> std::path::PathBuf {
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        std::path::PathBuf::from(local).join("Shengji")
    } else {
        std::path::PathBuf::from("Shengji")
    }
}

/// Stable snapshot hash of everything a minutes run reads from the library:
/// target transcript (raw/display/manual/speaker/hidden flags), timeline
/// entries and the template body. Used to reject a stale retry (jobs.md §4.3).
pub(crate) fn minutes_input_hash(
    store: &shengji_store::Store,
    version_id: &str,
    template_id: &str,
) -> Result<String, Fault> {
    store.read(|conn| {
        let doc: Option<(String, i64, String)> = conn
            .query_row(
                "SELECT meeting_id,revision,input_hash FROM docs WHERE id=?1",
                params![version_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()
            .map_err(db_fault)?;
        let Some((meeting_id, doc_revision, doc_input_hash)) = doc else {
            return Err(Fault::new(
                codes::STALE_REVISION,
                "目标逐字稿版本已不可用，请重新生成纪要。",
            ));
        };
        let template: Option<String> = conn
            .query_row(
                "SELECT body FROM skills WHERE id=?1",
                params![template_id],
                |r| r.get(0),
            )
            .optional()
            .map_err(db_fault)?;
        let Some(template) = template else {
            return Err(Fault::new(
                codes::STALE_REVISION,
                "纪要模板已不可用，请重新选择模板后重试。",
            ));
        };
        let mut seg_stmt = conn
            .prepare(
                "SELECT id,ordinal,track,start_ms,end_ms,raw,
                        coalesce(manual_text,amount_text,glossary_text,raw),
                        speaker_id,duplicate,restored,possible_echo,needs_review,
                        manual_text IS NOT NULL,speaker_override
                 FROM segments WHERE doc_id=?1 ORDER BY ordinal",
            )
            .map_err(db_fault)?;
        let segments: Vec<serde_json::Value> = seg_stmt
            .query_map(params![version_id], |r| {
                Ok(serde_json::json!([
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, i64>(3)?,
                    r.get::<_, i64>(4)?,
                    r.get::<_, String>(5)?,
                    r.get::<_, String>(6)?,
                    r.get::<_, Option<String>>(7)?,
                    r.get::<_, i64>(8)?,
                    r.get::<_, i64>(9)?,
                    r.get::<_, i64>(10)?,
                    r.get::<_, i64>(11)?,
                    r.get::<_, i64>(12)?,
                    r.get::<_, i64>(13)?,
                ]))
            })
            .map_err(db_fault)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_fault)?;
        let mut entry_stmt = conn
            .prepare(
                "SELECT id,time_ms,kind,coalesce(body,''),coalesce(attachment_id,''),coalesce(removed_at,'')
                 FROM entries WHERE meeting_id=?1 ORDER BY time_ms, id",
            )
            .map_err(db_fault)?;
        let entries: Vec<serde_json::Value> = entry_stmt
            .query_map(params![meeting_id], |r| {
                Ok(serde_json::json!([
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, String>(5)?,
                ]))
            })
            .map_err(db_fault)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_fault)?;
        let mut speaker_stmt = conn
            .prepare("SELECT id,name,confirmed FROM speakers WHERE doc_id=?1 ORDER BY id")
            .map_err(db_fault)?;
        let speakers: Vec<serde_json::Value> = speaker_stmt
            .query_map(params![version_id], |r| {
                Ok(serde_json::json!([
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, i64>(2)?,
                ]))
            })
            .map_err(db_fault)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_fault)?;
        let payload = serde_json::json!({
            "versionId": version_id,
            "docRevision": doc_revision,
            "docInputHash": doc_input_hash,
            "templateId": template_id,
            "template": template,
            "segments": segments,
            "entries": entries,
            "speakers": speakers,
        });
        Ok(sha256_bytes(payload.to_string().as_bytes()))
    })
}

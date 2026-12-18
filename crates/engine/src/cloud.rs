use crate::intelligence::resolve_transcription_provider;
use crate::jobs;
use crate::service::Engine;
use crate::util::{sec_to_ms, sha256_bytes};
use regex::Regex;
use reqwest::blocking::{Client, RequestBuilder};
use reqwest::redirect::Policy;
use rusqlite::OptionalExtension;
use serde_json::{json, Value};
use shengji_domain::{codes, Fault, Meeting, Track};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const MODEL: &str = "qwen-audio-3.1-asr-flash-filetrans";

fn submit_timeout() -> Duration {
    // Production: bounded 90s. QA/debug tests may shorten this to keep
    // ambiguous-transport cases bounded and fast.
    #[cfg(debug_assertions)]
    if let Some(ms) = std::env::var("SHENGJI_QA_SUBMIT_TIMEOUT_MS")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .filter(|ms| *ms > 0 && *ms <= 90_000)
    {
        return Duration::from_millis(ms);
    }
    Duration::from_secs(90)
}

fn api_client() -> Result<Client, Fault> {
    Client::builder()
        .redirect(Policy::none())
        .connect_timeout(Duration::from_secs(20))
        .build()
        .map_err(|e| Fault::new(codes::NETWORK, format!("无法创建网络客户端：{e}")))
}

fn host_trusted(url: &str, require_aliyun: bool) -> bool {
    // QA/debug-only: the loopback mock origin explicitly pinned by
    // `SHENGJI_QA_CLOUD_ORIGIN` (see `intelligence::qa_cloud_url_allowed`).
    // Release builds compile this to `false`; the Bailian allow-list below is
    // unchanged.
    if crate::intelligence::qa_cloud_url_allowed(url) {
        return true;
    }
    // `url::Url` normalizes away an explicit default port (e.g. `:443`), so
    // reject any explicit port or userinfo in the raw authority as well.
    let authority = url
        .split_once("://")
        .map(|(_, rest)| rest.split('/').next().unwrap_or(""))
        .unwrap_or("");
    if authority.contains('@') || authority.contains(':') {
        return false;
    }
    let Ok(u) = url::Url::parse(url) else { return false };
    if u.scheme() != "https" || !u.username().is_empty() || u.password().is_some() || u.port().is_some() {
        return false;
    }
    let host = u.host_str().unwrap_or("");
    if require_aliyun {
        host.ends_with(".aliyuncs.com") || host.ends_with(".alibabacloud.com")
    } else {
        !host.is_empty()
    }
}

fn http_error(status: reqwest::StatusCode, body: &str) -> Fault {
    let code = body
        .parse::<Value>()
        .ok()
        .and_then(|v| {
            v.get("code")
                .or_else(|| v.pointer("/output/code"))
                .and_then(|c| c.as_str())
                .map(|s| s.to_string())
        })
        .filter(|c| Regex::new(r"^[A-Za-z0-9_.-]{1,80}$").unwrap().is_match(c))
        .map(|c| format!(" · {c}"))
        .unwrap_or_default();
    let status_code = status.as_u16();
    let fault_code = match status_code {
        401 | 403 => codes::AUTH_FAILED,
        429 => codes::RATE_LIMIT,
        _ => codes::NETWORK,
    };
    let mut fault = Fault::new(
        fault_code,
        format!("百炼请求失败（HTTP {status_code}{code}）。"),
    )
    .retryable(matches!(status_code, 429 | 500..=599));
    if matches!(status_code, 401 | 403) {
        fault.action = Some("settings:transcription".into());
    }
    fault
}

/// A Qwen submit POST reached the network but no explicit service outcome was
/// received. It must not be resent automatically (the task may exist and bill).
pub(crate) fn submit_confirmation_fault(detail: impl Into<String>) -> Fault {
    Fault::new(
        codes::NEEDS_CONFIRMATION,
        format!(
            "百炼提交请求已发出，但未得到明确结果（{}）。不会自动重提；请确认外发后带新的同意重试。",
            detail.into()
        ),
    )
    .retryable(true)
    .retained(&["request"])
    .action("consent")
}

fn ensure_current_attempt(engine: &Engine, job_id: &str, attempt: u32) -> Result<(), Fault> {
    if job_id.is_empty() {
        return Ok(());
    }
    let row: Option<(i64, String)> = engine.store.read(|conn| {
        conn.query_row(
            "SELECT attempt,stage FROM jobs WHERE id=?1",
            rusqlite::params![job_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .map_err(crate::util::db_fault)
    })?;
    match row {
        Some((current, stage))
            if current as u32 == attempt
                && !matches!(stage.as_str(), "complete" | "failed" | "cancelled") =>
        {
            Ok(())
        }
        _ => Err(Fault::new(
            "STALE_ATTEMPT",
            "任务已更新，旧尝试的结果已丢弃。",
        )),
    }
}

fn submit_intent_path(cloud_dir: &Path, track: &str, attempt: u32) -> PathBuf {
    cloud_dir.join(format!("{track}-submit-a{attempt}.json"))
}

fn write_json_atomic(path: &Path, value: &Value) -> Result<(), Fault> {
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, serde_json::to_vec(value).unwrap_or_default())
        .map_err(crate::util::io_fault)?;
    std::fs::rename(&tmp, path).map_err(crate::util::io_fault)
}

fn read_submit_intents(cloud_dir: &Path, track: &str) -> Vec<(u32, PathBuf, Value)> {
    let prefix = format!("{track}-submit-a");
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(cloud_dir) else {
        return out;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if !name.starts_with(&prefix) || !name.ends_with(".json") {
            continue;
        }
        let Some(attempt) = name[prefix.len()..name.len() - 5].parse::<u32>().ok() else {
            continue;
        };
        let Ok(raw) = std::fs::read_to_string(entry.path()) else {
            continue;
        };
        if let Ok(value) = serde_json::from_str::<Value>(&raw) {
            out.push((attempt, entry.path(), value));
        }
    }
    out.sort_by_key(|(attempt, _, _)| *attempt);
    out
}

fn audit_submit(
    engine: &Engine,
    job_id: &str,
    attempt: u32,
    track: &str,
    state: &str,
    extra: Value,
) {
    let mut metadata = json!({
        "jobId": job_id,
        "attempt": attempt,
        "track": track,
        "state": state,
    });
    if let (Some(dst), Some(src)) = (metadata.as_object_mut(), extra.as_object()) {
        for (k, v) in src {
            dst.insert(k.clone(), v.clone());
        }
    }
    let _ = engine.store.tx(|tx| {
        tx.execute(
            "INSERT INTO journal(id,op,state,metadata_json,created_at) VALUES(?1,'cloud_submit',?2,?3,?4)",
            rusqlite::params![
                shengji_domain::new_id(),
                state,
                metadata.to_string(),
                shengji_domain::now_iso()
            ],
        )
        .map_err(crate::util::db_fault)?;
        Ok(())
    });
}

fn mark_accepted_intents_failed(cloud_dir: &Path, track: &str) {
    for (_attempt, path, mut value) in read_submit_intents(cloud_dir, track) {
        if value.get("state").and_then(|v| v.as_str()) == Some("accepted") {
            if let Some(obj) = value.as_object_mut() {
                obj.insert("state".into(), json!("failed"));
                obj.insert("updatedAt".into(), json!(shengji_domain::now_iso()));
            }
            let _ = write_json_atomic(&path, &value);
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SubmitRecovery {
    None,
    Accepted { task_id: String, origin: String },
    Unknown,
    Rejected,
}

/// Boot/restart scan for one Job's Qwen submit intents. Accepted intents from
/// any attempt win (and their receipt is restored); an ambiguous intent for the
/// current attempt requires confirmation; rejected intents are ordinary
/// failures. Accepted/unknown details are read from cloud_dir files written
/// before the submit POST. This is read-only apart from restoring the receipt.
pub fn scan_submit_intents(
    store: &shengji_store::Store,
    meeting_id: &str,
    job_id: &str,
    attempt: u32,
) -> SubmitRecovery {
    let cloud_dir = store.meeting_dir(meeting_id).join("Qwen原始转写");
    let Ok(entries) = std::fs::read_dir(&cloud_dir) else {
        return SubmitRecovery::None;
    };
    let mut accepted: Option<(u32, String, String, String)> = None; // attempt, track, task, origin
    let mut current_unknown = false;
    let mut current_rejected = false;
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        let Some((track, _)) = name.split_once("-submit-a") else {
            continue;
        };
        if !name.ends_with(".json") {
            continue;
        }
        let Ok(raw) = std::fs::read_to_string(entry.path()) else {
            continue;
        };
        let Ok(v) = serde_json::from_str::<Value>(&raw) else {
            continue;
        };
        if v.get("jobId").and_then(|x| x.as_str()) != Some(job_id) {
            continue;
        }
        let saved_attempt = v.get("attempt").and_then(|x| x.as_u64()).unwrap_or(0) as u32;
        let state = v.get("state").and_then(|x| x.as_str()).unwrap_or("");
        if state == "accepted" {
            let task = v.get("taskID").and_then(|x| x.as_str()).unwrap_or("");
            let origin = v.get("origin").and_then(|x| x.as_str()).unwrap_or("");
            if Regex::new(r"^[A-Za-z0-9-]{1,128}$").unwrap().is_match(task)
                && !origin.is_empty()
                && accepted.as_ref().map(|(a, _, _, _)| saved_attempt >= *a).unwrap_or(true)
            {
                accepted = Some((saved_attempt, track.to_string(), task.to_string(), origin.to_string()));
            }
        } else if saved_attempt == attempt {
            match state {
                "unknown" | "prepared" => current_unknown = true,
                "rejected" => current_rejected = true,
                _ => {}
            }
        }
    }
    if let Some((_, track, task_id, origin)) = accepted {
        // Restore the Mac-compatible receipt if the crash happened between the
        // accepted intent and the receipt write.
        let receipt_path = cloud_dir.join(format!("{track}-task.json"));
        if !receipt_path.exists() {
            let _ = write_json_atomic(
                &receipt_path,
                &json!({"origin": origin, "taskID": task_id}),
            );
        }
        return SubmitRecovery::Accepted { task_id, origin };
    }
    if current_unknown {
        SubmitRecovery::Unknown
    } else if current_rejected {
        SubmitRecovery::Rejected
    } else {
        SubmitRecovery::None
    }
}

fn acquire_lock(lock_path: &Path) -> Result<(), Fault> {
    let open = |path: &Path| {
        std::fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(path)
    };
    match open(lock_path) {
        Ok(mut file) => {
            let _ = file.write_all(std::process::id().to_string().as_bytes());
            Ok(())
        }
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            let pid = std::fs::read_to_string(lock_path)
                .ok()
                .and_then(|s| s.trim().parse::<u32>().ok());
            let stale = match pid {
                Some(pid) => shengji_platform::system::process_by_pid(pid).is_none(),
                None => std::fs::metadata(lock_path)
                    .and_then(|m| m.modified())
                    .ok()
                    .and_then(|t| t.elapsed().ok())
                    .map(|d| d.as_secs() > 15)
                    .unwrap_or(false),
            };
            if !stale {
                return Err(Fault::new(codes::BUSY, "这场录音已有 Qwen 转写任务在运行。"));
            }
            let _ = std::fs::remove_file(lock_path);
            match open(lock_path) {
                Ok(mut file) => {
                    let _ = file.write_all(std::process::id().to_string().as_bytes());
                    Ok(())
                }
                Err(_) => Err(Fault::new(codes::BUSY, "这场录音已有 Qwen 转写任务在运行。")),
            }
        }
        Err(e) => Err(Fault::new(
            codes::PERMISSION_DENIED,
            format!("无法创建 Qwen 转写锁：{e}"),
        )),
    }
}

fn check_cancel(cancel: &dyn Fn() -> Result<(), Fault>) -> Result<(), Fault> {
    cancel()
}

fn write_wav_from_pcm(pcm: &Path, wav: &Path) -> Result<u64, Fault> {
    let meta = std::fs::metadata(pcm).map_err(|_| Fault::new(codes::ASSET_MISSING, "没有可转写的录音。"))?;
    let size = meta.len();
    if size == 0 || size % 2 != 0 || size > 2_000_000_000 - 44 {
        return Err(Fault::new(
            codes::UNSUPPORTED_MEDIA,
            "音轨长度或文件格式超出百炼可转写范围。",
        ));
    }
    let mut src = std::fs::File::open(pcm).map_err(crate::util::io_fault)?;
    let mut dst = std::fs::File::create(wav).map_err(crate::util::io_fault)?;
    let data_len = size as u32;
    let mut header = Vec::with_capacity(44);
    header.extend_from_slice(b"RIFF");
    header.extend_from_slice(&(data_len + 36).to_le_bytes());
    header.extend_from_slice(b"WAVE");
    header.extend_from_slice(b"fmt ");
    header.extend_from_slice(&16u32.to_le_bytes());
    header.extend_from_slice(&1u16.to_le_bytes());
    header.extend_from_slice(&1u16.to_le_bytes());
    header.extend_from_slice(&48000u32.to_le_bytes());
    header.extend_from_slice(&96000u32.to_le_bytes());
    header.extend_from_slice(&2u16.to_le_bytes());
    header.extend_from_slice(&16u16.to_le_bytes());
    header.extend_from_slice(b"data");
    header.extend_from_slice(&data_len.to_le_bytes());
    dst.write_all(&header).map_err(crate::util::io_fault)?;
    let mut buf = vec![0u8; 1024 * 1024];
    let mut copied = 0u64;
    loop {
        let n = src.read(&mut buf).map_err(crate::util::io_fault)?;
        if n == 0 {
            break;
        }
        dst.write_all(&buf[..n]).map_err(crate::util::io_fault)?;
        copied += n as u64;
    }
    if copied != size {
        return Err(Fault::new(
            codes::INVALID_REQUEST,
            "录音文件大小发生变化，请确认录音已保存。",
        ));
    }
    dst.flush().map_err(crate::util::io_fault)?;
    Ok(copied)
}

fn parse_policy(body: &Value) -> Result<Value, Fault> {
    let data = body.get("data").cloned().unwrap_or(Value::Null);
    let acl = data.get("x_oss_object_acl").and_then(|v| v.as_str()).unwrap_or("");
    let host = data.get("upload_host").and_then(|v| v.as_str()).unwrap_or("");
    if acl != "private" || !host_trusted(host, true) {
        return Err(Fault::new(
            codes::INVALID_REQUEST,
            "百炼未提供有效的私有临时上传地址。",
        ));
    }
    Ok(data)
}

fn upload_wav(
    client: &Client,
    policy: &Value,
    wav: &Path,
    object: &str,
    cancel: &dyn Fn() -> Result<(), Fault>,
) -> Result<(), Fault> {
    check_cancel(cancel)?;
    let host = policy.get("upload_host").and_then(|v| v.as_str()).unwrap_or("");
    let mut form = reqwest::blocking::multipart::Form::new();
    let get = |key: &str| -> String {
        match policy.get(key) {
            Some(Value::String(s)) => s.clone(),
            Some(Value::Number(n)) => n.to_string(),
            _ => String::new(),
        }
    };
    form = form
        .text("OSSAccessKeyId", get("oss_access_key_id"))
        .text("Signature", get("signature"))
        .text("policy", get("policy"))
        .text("key", object.to_string())
        .text("x-oss-object-acl", get("x_oss_object_acl"))
        .text(
            "x-oss-forbid-overwrite",
            policy
                .get("x_oss_forbid_overwrite")
                .and_then(|v| v.as_bool())
                .unwrap_or(true)
                .to_string(),
        )
        .text("success_action_status", "200");
    let file = std::fs::File::open(wav).map_err(crate::util::io_fault)?;
    let len = file.metadata().map(|m| m.len()).unwrap_or(0);
    let file_name = object.rsplit('/').next().unwrap_or("recording.wav").to_string();
    let part = reqwest::blocking::multipart::Part::reader_with_length(file, len)
        .file_name(file_name)
        .mime_str("audio/wav")
        .map_err(|e| Fault::new(codes::INTERNAL, format!("上传文件类型无效：{e}")))?;
    form = form.part("file", part);
    let resp = client
        .post(host)
        .multipart(form)
        .timeout(Duration::from_secs(900))
        .send()
        .map_err(|e| Fault::new(codes::NETWORK, format!("百炼私有音频上传失败（{e}）。")).retryable(true))?;
    let status = resp.status();
    if !status.is_success() {
        return Err(Fault::new(
            codes::NETWORK,
            format!("百炼私有音频上传失败（HTTP {}）。", status.as_u16()),
        ));
    }
    Ok(())
}

fn submit_task(
    client: &Client,
    origin: &str,
    key: &str,
    object: &str,
    model: &str,
) -> Result<String, Fault> {
    let body = json!({
        "model": model,
        "input": {"file_urls": [format!("oss://{object}")]},
        "parameters": {}
    });
    let resp = client
        .post(format!("{origin}/api/v1/services/audio/asr/transcription"))
        .header("Authorization", format!("Bearer {key}"))
        .header("X-DashScope-Async", "enable")
        .header("X-DashScope-OssResourceResolve", "enable")
        .json(&body)
        .timeout(submit_timeout())
        .send()
        .map_err(|e| {
            if e.is_connect() {
                // Connection/DNS/TLS failure before the request could be sent.
                Fault::new(codes::NETWORK, format!("百炼请求失败（{e}）。")).retryable(true)
            } else {
                submit_confirmation_fault(format!("提交 POST 异常：{e}"))
            }
        })?;
    let status = resp.status();
    let text = resp
        .text()
        .map_err(|e| submit_confirmation_fault(format!("提交响应读取中断：{e}")))?;
    if !status.is_success() {
        if status.is_server_error() {
            return Err(submit_confirmation_fault(format!(
                "提交返回 HTTP {}",
                status.as_u16()
            )));
        }
        return Err(http_error(status, &text));
    }
    let v: Value = serde_json::from_str(&text).map_err(|e| {
        submit_confirmation_fault(format!("提交响应不是完整 JSON：{e}"))
    })?;
    let task_id = v
        .pointer("/output/task_id")
        .and_then(|x| x.as_str())
        .unwrap_or("");
    if !Regex::new(r"^[A-Za-z0-9-]{1,128}$").unwrap().is_match(task_id) {
        return Err(submit_confirmation_fault("提交响应缺少有效 task_id"));
    }
    Ok(task_id.to_string())
}

fn no_words(state: &Value) -> bool {
    let status = state.pointer("/output/task_status").and_then(|v| v.as_str()).unwrap_or("");
    let code = state
        .pointer("/output/results/0/code")
        .or_else(|| state.pointer("/output/code"))
        .and_then(|v| v.as_str())
        .unwrap_or("");
    if code != "ASR_RESPONSE_HAVE_NO_WORDS" {
        return false;
    }
    match status {
        "SUCCEEDED" => state
            .pointer("/output/results/0/subtask_status")
            .and_then(|v| v.as_str())
            == Some("FAILED"),
        "FAILED" => true,
        _ => false,
    }
}

/// Synchronously performs Qwen cloud transcription for one meeting (all tracks),
/// persisting per-track receipts and raw results. It never retries a submitted
/// task after an ambiguous response.
pub fn transcribe_qwen(
    engine: &Engine,
    meeting: &Meeting,
    temp_dir: &Path,
    cancel: &dyn Fn() -> Result<(), Fault>,
    job_id: &str,
    attempt: u32,
) -> Result<Vec<crate::asr::AsrSegment>, Fault> {
    ensure_current_attempt(engine, job_id, attempt)?;
    let provider = resolve_transcription_provider(&engine.store, engine.root())?;
    // The provider row stores the configured model (defaults to `MODEL`); the
    // policy query and submit body must use it instead of silently ignoring it.
    let model = if provider.model.trim().is_empty() {
        MODEL.to_string()
    } else {
        provider.model.clone()
    };
    let key = provider.api_key.ok_or_else(|| {
        Fault::new(
            codes::NO_CONSENT,
            "请在「转写与纪要」填写百炼工作空间专属 HTTPS 地址与 API Key，或切回本机转写。",
        )
    })?;
    let origin = provider.base_url;
    let client = api_client()?;
    let meeting_dir = engine.store.meeting_dir(&meeting.id);
    let cloud_dir = meeting_dir.join("Qwen原始转写");
    std::fs::create_dir_all(&cloud_dir).map_err(crate::util::io_fault)?;
    let lock_path = cloud_dir.join(".lock");
    acquire_lock(&lock_path)?;
    struct LockGuard(PathBuf);
    impl Drop for LockGuard {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }
    let _guard = LockGuard(lock_path);
    let tracks: Vec<(String, i64, String)> = engine.store.read(|conn| {
        let mut stmt = conn
            .prepare("SELECT track,frames,coalesce(sha256,'') FROM tracks WHERE meeting_id=?1 ORDER BY CASE track WHEN 'meeting' THEN 0 ELSE 1 END")
            .map_err(crate::util::db_fault)?;
        let rows = stmt
            .query_map(rusqlite::params![meeting.id], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })
            .map_err(crate::util::db_fault)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(crate::util::db_fault)?;
        Ok(rows)
    })?;
    if tracks.iter().all(|(_, f, _)| *f <= 0) {
        return Err(Fault::new(codes::ASSET_MISSING, "没有可转写的录音。"));
    }
    let mut all_segments = Vec::new();
    let mut empty_tracks: Vec<Track> = Vec::new();
    let mut any_cloud_result = false;
    for (track_name, frames, track_sha) in tracks {
        let Some(track) = Track::parse(&track_name) else { continue };
        if frames <= 0 {
            empty_tracks.push(track);
            continue;
        }
        let input_sha256 = if track_sha.is_empty() {
            crate::util::sha256_file(&engine.store.pcm_path(&meeting.id, track)).unwrap_or_default()
        } else {
            track_sha
        };
        let qwen_input_hash = sha256_bytes(
            format!(
                "qwen_result|{}|{}|{}|{}",
                track_name, input_sha256, model, origin
            )
            .as_bytes(),
        );
        let result_path = cloud_dir.join(format!("{track_name}.json"));
        let mut track_result: Option<Value> = None;
        let checkpoint_any = jobs::checkpoint_any(
            &engine.store,
            job_id,
            "qwen_result",
            &track_name,
            &qwen_input_hash,
        )?;
        if let Some(bytes) = jobs::checkpoint_load_bytes(
            &engine.store,
            job_id,
            "qwen_result",
            &track_name,
            &qwen_input_hash,
        )? {
            if let Ok(v) = serde_json::from_slice::<Value>(&bytes) {
                track_result = Some(v);
            }
        }
        // Legacy result files without any checkpoint row are adopted once and
        // hashed; a row that failed verification (tampered file) is never
        // silently re-adopted.
        if track_result.is_none() && checkpoint_any.is_none() && result_path.exists() {
            if let Ok(raw) = std::fs::read(&result_path) {
                if let Ok(v) = serde_json::from_slice::<Value>(&raw) {
                    jobs::checkpoint_put(
                        &engine.store,
                        job_id,
                        attempt,
                        "qwen_result",
                        &track_name,
                        &qwen_input_hash,
                        &raw,
                        Some(result_path.to_string_lossy().as_ref()),
                        None,
                    )?;
                    track_result = Some(v);
                }
            }
        }
        let mut usage: Option<Value> = None;
        if track_result.is_none() {
            let receipt_path = cloud_dir.join(format!("{track_name}-task.json"));
            let mut task_id = String::new();
            let mut already_submitted = false;
            if receipt_path.exists() {
                let v: Value = serde_json::from_str(
                    &std::fs::read_to_string(&receipt_path).map_err(crate::util::io_fault)?,
                )
                .map_err(|_| Fault::new(codes::INTERNAL, "百炼任务回执已损坏。"))?;
                let origin_saved = v.get("origin").and_then(|x| x.as_str()).unwrap_or("");
                if origin_saved != origin {
                    return Err(Fault::new(
                        codes::INVALID_REQUEST,
                        "请恢复提交任务时使用的百炼工作空间。",
                    ));
                }
                task_id = v.get("taskID").and_then(|x| x.as_str()).unwrap_or("").to_string();
                already_submitted = !task_id.is_empty();
            }
            // Crash after an accepted submit intent but before the receipt was
            // written: recover the task id instead of submitting a second task.
            if task_id.is_empty() {
                for (_saved_attempt, _path, v) in read_submit_intents(&cloud_dir, &track_name) {
                    if v.get("state").and_then(|x| x.as_str()) != Some("accepted") {
                        continue;
                    }
                    let saved_origin = v.get("origin").and_then(|x| x.as_str()).unwrap_or("");
                    let saved_task = v.get("taskID").and_then(|x| x.as_str()).unwrap_or("");
                    if saved_origin == origin
                        && Regex::new(r"^[A-Za-z0-9-]{1,128}$").unwrap().is_match(saved_task)
                    {
                        task_id = saved_task.to_string();
                        already_submitted = true;
                        write_json_atomic(
                            &receipt_path,
                            &json!({"origin": origin, "taskID": task_id}),
                        )?;
                        break;
                    }
                }
            }
            let task_id = if already_submitted {
                task_id
            } else {
                // This attempt already reached the submit boundary; without an
                // explicit service outcome it must not POST again.
                let current_intent = submit_intent_path(&cloud_dir, &track_name, attempt);
                if current_intent.exists() {
                    if let Ok(raw) = std::fs::read_to_string(&current_intent) {
                        if let Ok(v) = serde_json::from_str::<Value>(&raw) {
                            if matches!(
                                v.get("state").and_then(|x| x.as_str()),
                                Some("unknown") | Some("prepared")
                            ) {
                                return Err(submit_confirmation_fault(format!(
                                    "第 {attempt} 次尝试的 {track_name} 提交结果尚未确认"
                                )));
                            }
                        }
                    }
                }
                check_cancel(cancel)?;
                ensure_current_attempt(engine, job_id, attempt)?;
                let mut policy_url = url::Url::parse(&format!("{origin}/api/v1/uploads"))
                    .map_err(|_| Fault::new(codes::INVALID_REQUEST, "百炼工作空间地址无效。"))?;
                policy_url
                    .query_pairs_mut()
                    .append_pair("action", "getPolicy")
                    .append_pair("model", &model);
                let policy_resp = client
                    .get(policy_url)
                    .header("Authorization", format!("Bearer {key}"))
                    .timeout(Duration::from_secs(90))
                    .send()
                    .map_err(|e| Fault::new(codes::NETWORK, format!("百炼请求失败（{e}）。")).retryable(true))?;
                let status = policy_resp.status();
                let body = policy_resp.text().unwrap_or_default();
                if !status.is_success() {
                    return Err(http_error(status, &body));
                }
                let body: Value = serde_json::from_str(&body)
                    .map_err(|_| Fault::new(codes::INTERNAL, "百炼未提供有效的私有临时上传地址。"))?;
                let policy = parse_policy(&body)?;
                let upload_dir = policy.get("upload_dir").and_then(|v| v.as_str()).unwrap_or("");
                let uuid = uuid::Uuid::new_v4().to_string().to_uppercase();
                let object = format!("{upload_dir}/recording-{uuid}.wav");
                let wav = temp_dir.join(format!("upload-{track_name}.wav"));
                write_wav_from_pcm(&engine.store.pcm_path(&meeting.id, track), &wav)?;
                let up = upload_wav(&client, &policy, &wav, &object, cancel);
                let _ = std::fs::remove_file(&wav);
                up?;
                check_cancel(cancel)?;
                ensure_current_attempt(engine, job_id, attempt)?;
                let intent_path = submit_intent_path(&cloud_dir, &track_name, attempt);
                let now = shengji_domain::now_iso();
                let intent = json!({
                    "jobId": job_id,
                    "attempt": attempt,
                    "track": track_name,
                    "origin": origin,
                    "object": object,
                    "inputSha256": input_sha256,
                    "model": model,
                    "state": "unknown",
                    "createdAt": now,
                    "updatedAt": now,
                });
                write_json_atomic(&intent_path, &intent)?;
                audit_submit(
                    engine,
                    job_id,
                    attempt,
                    &track_name,
                    "unknown",
                    json!({
                        "origin": origin,
                        "object": object,
                        "inputSha256": input_sha256,
                        "model": model,
                    }),
                );
                match submit_task(&client, &origin, &key, &object, &model) {
                    Ok(task_id) => {
                        let receipt = json!({"origin": origin, "taskID": task_id});
                        write_json_atomic(&receipt_path, &receipt)?;
                        let mut accepted = intent.clone();
                        if let Some(obj) = accepted.as_object_mut() {
                            obj.insert("state".into(), json!("accepted"));
                            obj.insert("taskID".into(), json!(task_id));
                            obj.insert("updatedAt".into(), json!(shengji_domain::now_iso()));
                        }
                        write_json_atomic(&intent_path, &accepted)?;
                        audit_submit(
                            engine,
                            job_id,
                            attempt,
                            &track_name,
                            "accepted",
                            json!({
                                "origin": origin,
                                "taskID": task_id,
                                "inputSha256": input_sha256,
                            }),
                        );
                        task_id
                    }
                    Err(fault) => {
                        let state = if fault.code == codes::NEEDS_CONFIRMATION {
                            "unknown"
                        } else {
                            "rejected"
                        };
                        let mut updated = intent.clone();
                        if let Some(obj) = updated.as_object_mut() {
                            obj.insert("state".into(), json!(state));
                            obj.insert("errorCode".into(), json!(fault.code));
                            obj.insert("error".into(), json!(fault.message));
                            obj.insert("updatedAt".into(), json!(shengji_domain::now_iso()));
                        }
                        let _ = write_json_atomic(&intent_path, &updated);
                        audit_submit(
                            engine,
                            job_id,
                            attempt,
                            &track_name,
                            state,
                            json!({
                                "origin": origin,
                                "errorCode": fault.code,
                                "message": fault.message,
                            }),
                        );
                        return Err(fault);
                    }
                }
            };
            let deadline = Instant::now() + Duration::from_secs(720);
            let mut last_state: Option<Value> = None;
            loop {
                check_cancel(cancel)?;
                let resp = match client
                    .get(format!("{origin}/api/v1/tasks/{task_id}"))
                    .header("Authorization", format!("Bearer {key}"))
                    .timeout(Duration::from_secs(90))
                    .send()
                {
                    Ok(resp) => resp,
                    Err(e) => {
                        if Instant::now() >= deadline {
                            return Err(Fault::new(
                                codes::REMOTE_PENDING,
                                "百炼转写仍在处理中。继续时将查询同一个任务。",
                            )
                            .retryable(true));
                        }
                        if e.is_timeout() || e.is_connect() {
                            std::thread::sleep(Duration::from_secs(4));
                            continue;
                        }
                        return Err(http_error(
                            e.status().unwrap_or(reqwest::StatusCode::BAD_GATEWAY),
                            "",
                        ));
                    }
                };
                let status = resp.status();
                let body = resp.text().unwrap_or_default();
                if status == reqwest::StatusCode::TOO_MANY_REQUESTS || status.is_server_error() {
                    if Instant::now() >= deadline {
                        return Err(Fault::new(
                            codes::REMOTE_PENDING,
                            "百炼转写仍在处理中。继续时将查询同一个任务。",
                        )
                        .retryable(true));
                    }
                    std::thread::sleep(Duration::from_secs(4));
                    continue;
                }
                if !status.is_success() {
                    return Err(http_error(status, &body));
                }
                let state: Value = serde_json::from_str(&body)
                    .map_err(|_| Fault::new(codes::INTERNAL, "百炼任务暂不可查询。已保留任务编号，继续时会再次查询。"))?;
                usage = state.get("usage").cloned();
                let task_status = state
                    .pointer("/output/task_status")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                match task_status {
                    "PENDING" | "RUNNING" => {
                        if Instant::now() >= deadline {
                            return Err(Fault::new(
                                codes::REMOTE_PENDING,
                                "百炼转写仍在处理中。继续时将查询同一个任务。",
                            )
                            .retryable(true));
                        }
                        std::thread::sleep(Duration::from_secs(4));
                    }
                    "SUCCEEDED" | "FAILED" | "CANCELED" => {
                        last_state = Some(state);
                        break;
                    }
                    _ => {
                        return Err(Fault::new(
                            codes::INTERNAL,
                            "百炼任务暂不可查询。已保留任务编号，继续时会再次查询。",
                        ));
                    }
                }
            }
            let state = last_state.unwrap();
            if no_words(&state) {
                let raw = json!({"transcripts": [], "code": "ASR_RESPONSE_HAVE_NO_WORDS", "usage": usage});
                let tmp = result_path.with_extension("tmp");
                let bytes = serde_json::to_vec(&raw).unwrap();
                std::fs::write(&tmp, &bytes).map_err(crate::util::io_fault)?;
                std::fs::rename(&tmp, &result_path).map_err(crate::util::io_fault)?;
                jobs::checkpoint_put(
                    &engine.store,
                    job_id,
                    attempt,
                    "qwen_result",
                    &track_name,
                    &qwen_input_hash,
                    &bytes,
                    Some(result_path.to_string_lossy().as_ref()),
                    None,
                )?;
                track_result = Some(raw);
                any_cloud_result = true;
            } else {
                let task_status = state.pointer("/output/task_status").and_then(|v| v.as_str()).unwrap_or("");
                let result = state.pointer("/output/results/0").cloned().unwrap_or(Value::Null);
                let subtask_status = result.get("subtask_status").and_then(|v| v.as_str()).unwrap_or("");
                let code = result.get("code").and_then(|v| v.as_str()).unwrap_or("");
                if task_status != "SUCCEEDED" || subtask_status != "SUCCEEDED" {
                    let _ = std::fs::remove_file(&receipt_path);
                    mark_accepted_intents_failed(&cloud_dir, &track_name);
                    audit_submit(
                        engine,
                        job_id,
                        attempt,
                        &track_name,
                        "failed",
                        json!({"origin": origin, "taskID": task_id, "taskStatus": task_status}),
                    );
                    let suffix = if Regex::new(r"^[A-Za-z0-9_.-]{1,80}$").unwrap().is_match(code) && !code.is_empty() {
                        format!(" · {code}")
                    } else {
                        String::new()
                    };
                    return Err(Fault::new(
                        codes::INTERNAL,
                        format!("该音轨转写失败{suffix}，继续时可重试该轨。"),
                    )
                    .retryable(true));
                }
                let url = result.get("transcription_url").and_then(|v| v.as_str()).unwrap_or("");
                if !host_trusted(url, true) {
                    return Err(Fault::new(
                        codes::INTERNAL,
                        "百炼返回的转写文件地址不受信任。",
                    ));
                }
                let resp = client
                    .get(url)
                    .timeout(Duration::from_secs(900))
                    .send()
                    .map_err(|e| Fault::new(codes::NETWORK, format!("百炼请求失败（{e}）。")).retryable(true))?;
                let status = resp.status();
                let text = resp.text().unwrap_or_default();
                if !status.is_success() {
                    return Err(http_error(status, &text));
                }
                let mut raw: Value = serde_json::from_str(&text)
                    .map_err(|_| Fault::new(codes::INTERNAL, "百炼原始转写文件格式无效。"))?;
                if raw.get("transcripts").and_then(|v| v.as_array()).is_none() {
                    return Err(Fault::new(codes::INTERNAL, "百炼原始转写文件格式无效。"));
                }
                if let Some(obj) = raw.as_object_mut() {
                    obj.remove("file_url");
                    if let Some(u) = &usage {
                        obj.insert("usage".into(), u.clone());
                    }
                }
                let tmp = result_path.with_extension("tmp");
                let bytes = serde_json::to_vec(&raw).unwrap();
                std::fs::write(&tmp, &bytes).map_err(crate::util::io_fault)?;
                std::fs::rename(&tmp, &result_path).map_err(crate::util::io_fault)?;
                jobs::checkpoint_put(
                    &engine.store,
                    job_id,
                    attempt,
                    "qwen_result",
                    &track_name,
                    &qwen_input_hash,
                    &bytes,
                    Some(result_path.to_string_lossy().as_ref()),
                    None,
                )?;
                track_result = Some(raw);
                any_cloud_result = true;
            }
        } else {
            any_cloud_result = true;
        }
        if let Some(raw) = track_result {
            let empty = raw
                .get("transcripts")
                .and_then(|v| v.as_array())
                .map(|a| a.is_empty())
                .unwrap_or(true);
            if empty {
                empty_tracks.push(track);
                continue;
            }
            let duration_s = frames as f64 / 48000.0;
            for transcript in raw.get("transcripts").and_then(|v| v.as_array()).cloned().unwrap_or_default() {
                for sentence in transcript.get("sentences").and_then(|v| v.as_array()).cloned().unwrap_or_default() {
                    let begin = sentence.get("begin_time").and_then(|v| v.as_f64()).unwrap_or(-1.0);
                    let end = sentence.get("end_time").and_then(|v| v.as_f64()).unwrap_or(-1.0);
                    let text = sentence.get("text").and_then(|v| v.as_str()).unwrap_or("").to_string();
                    let start_s = begin / 1000.0;
                    let end_s = (end / 1000.0).min(duration_s);
                    if !start_s.is_finite() || !end_s.is_finite() || start_s < 0.0 || end_s <= start_s || text.trim().is_empty() {
                        continue;
                    }
                    all_segments.push(crate::asr::AsrSegment {
                        track,
                        start_ms: sec_to_ms(start_s),
                        end_ms: sec_to_ms(end_s).max(sec_to_ms(start_s) + 1),
                        text,
                    });
                }
            }
        }
    }
    // Empty cloud tracks are checked locally with SenseVoice, as in build 66.
    for track in empty_tracks {
        let pcm = engine.store.pcm_path(&meeting.id, track);
        if let Ok(segments) = crate::asr::transcribe_track(
            track,
            &pcm,
            shengji_domain::Model::SenseVoice,
            &engine.resources,
            &engine.models_root(),
            temp_dir,
            4,
        ) {
            all_segments.extend(segments);
        }
    }
    if all_segments.is_empty() {
        return Err(Fault::new(
            if any_cloud_result { codes::NO_SPEECH } else { codes::NO_SPEECH },
            "未检测到可转写的语音。",
        ));
    }
    all_segments.sort_by(|a, b| {
        a.start_ms.cmp(&b.start_ms).then_with(|| {
            let ta = if a.track == Track::Meeting { 0 } else { 1 };
            let tb = if b.track == Track::Meeting { 0 } else { 1 };
            ta.cmp(&tb)
        })
    });
    Ok(all_segments)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trusted_hosts_forbid_plain_http_ports_and_userinfo() {
        assert!(host_trusted("https://oss-cn-beijing.aliyuncs.com", true));
        assert!(host_trusted("https://dashscope.aliyuncs.com/a/b?x=1", true));
        assert!(host_trusted("https://foo.alibabacloud.com", true));
        assert!(!host_trusted("http://oss-cn-beijing.aliyuncs.com", true));
        assert!(!host_trusted("https://oss-cn-beijing.aliyuncs.com:443", true));
        assert!(!host_trusted("https://user:pw@oss-cn-beijing.aliyuncs.com", true));
        assert!(!host_trusted("https://evil.example.com", true));
        assert!(!host_trusted("https://aliyuncs.com.evil.example", true));
    }

    #[test]
    fn policy_requires_private_acl_and_trusted_upload_host() {
        let ok = serde_json::json!({"data": {
            "x_oss_object_acl": "private",
            "upload_host": "https://oss-cn-beijing.aliyuncs.com",
            "upload_dir": "dir",
            "oss_access_key_id": "id",
            "signature": "sig",
            "policy": "pol"
        }});
        assert!(parse_policy(&ok).is_ok());
        let mut bad = ok.clone();
        bad["data"]["x_oss_object_acl"] = serde_json::json!("public-read");
        assert!(parse_policy(&bad).is_err());
        let mut bad_host = ok;
        bad_host["data"]["upload_host"] = serde_json::json!("http://oss-cn-beijing.aliyuncs.com");
        assert!(parse_policy(&bad_host).is_err());
    }

    #[test]
    fn no_words_only_accepts_the_documented_empty_terminal_states() {
        let succeeded_failed = serde_json::json!({"output": {
            "task_status": "SUCCEEDED",
            "results": [{"subtask_status": "FAILED", "code": "ASR_RESPONSE_HAVE_NO_WORDS"}]
        }});
        assert!(no_words(&succeeded_failed));
        let failed = serde_json::json!({"output": {
            "task_status": "FAILED",
            "code": "ASR_RESPONSE_HAVE_NO_WORDS"
        }});
        assert!(no_words(&failed));
        let canceled = serde_json::json!({"output": {
            "task_status": "CANCELED",
            "code": "ASR_RESPONSE_HAVE_NO_WORDS"
        }});
        assert!(!no_words(&canceled));
        let other = serde_json::json!({"output": {
            "task_status": "FAILED",
            "code": "ASR_RESULT_EMPTY"
        }});
        assert!(!no_words(&other));
    }

    #[test]
    fn wav_writer_validates_size_and_writes_header() {
        let dir = tempfile::tempdir().unwrap();
        let pcm = dir.path().join("a.pcm");
        std::fs::write(&pcm, vec![1u8, 0u8, 2u8, 0u8]).unwrap();
        let wav = dir.path().join("a.wav");
        let n = write_wav_from_pcm(&pcm, &wav).unwrap();
        assert_eq!(n, 4);
        let bytes = std::fs::read(&wav).unwrap();
        assert_eq!(&bytes[0..4], b"RIFF");
        assert_eq!(&bytes[8..12], b"WAVE");
        assert_eq!(u32::from_le_bytes(bytes[4..8].try_into().unwrap()), 40);
        assert_eq!(u32::from_le_bytes(bytes[24..28].try_into().unwrap()), 48000);
        assert_eq!(u32::from_le_bytes(bytes[40..44].try_into().unwrap()), 4);
        std::fs::write(&pcm, vec![1u8]).unwrap();
        assert!(write_wav_from_pcm(&pcm, &wav).is_err());
        std::fs::write(&pcm, Vec::<u8>::new()).unwrap();
        assert!(write_wav_from_pcm(&pcm, &wav).is_err());
    }

    #[test]
    fn stale_cloud_lock_is_recovered_but_live_lock_blocks() {
        let dir = tempfile::tempdir().unwrap();
        let lock = dir.path().join(".lock");
        std::fs::write(&lock, std::process::id().to_string()).unwrap();
        assert_eq!(acquire_lock(&lock).unwrap_err().code, codes::BUSY);
        std::fs::write(&lock, "99999999").unwrap();
        acquire_lock(&lock).unwrap();
        assert_eq!(
            std::fs::read_to_string(&lock).unwrap().trim(),
            std::process::id().to_string()
        );
    }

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
            match &self.previous {
                Some(value) => std::env::set_var(self.key, value),
                None => std::env::remove_var(self.key),
            }
        }
    }

    #[test]
    fn qa_loopback_hook_is_debug_only_and_opt_in() {
        // Without the env opt-in, loopback origins/hosts stay rejected even in
        // debug builds. With it, only the pinned loopback origin (same port) is
        // accepted; release builds must reject it regardless of the env var.
        let loopback = "http://127.0.0.1:51515";
        std::env::remove_var("SHENGJI_QA_CLOUD_ORIGIN");
        assert!(crate::intelligence::workspace_origin(loopback).is_err());
        assert!(!host_trusted("http://127.0.0.1:51515/upload", true));

        let _env = EnvGuard::set("SHENGJI_QA_CLOUD_ORIGIN", loopback);
        let workspace = crate::intelligence::workspace_origin(loopback);
        assert!(host_trusted("https://oss-cn-beijing.aliyuncs.com", true));
        if cfg!(debug_assertions) {
            assert_eq!(workspace.expect("debug QA hook accepts the pinned origin"), loopback);
            assert_eq!(
                crate::intelligence::workspace_origin("http://localhost:51515/").unwrap(),
                "http://localhost:51515"
            );
            assert!(crate::intelligence::workspace_origin("http://127.0.0.1:51516").is_err());
            assert!(crate::intelligence::workspace_origin("http://127.0.0.1:51515/path").is_err());
            assert!(crate::intelligence::workspace_origin("https://127.0.0.1:51515").is_err());
            assert!(crate::intelligence::workspace_origin("http://user:pw@127.0.0.1:51515").is_err());
            assert!(crate::intelligence::workspace_origin("https://llm-test.cn-beijing.maas.aliyuncs.com").is_ok());
            assert!(host_trusted("http://127.0.0.1:51515", true));
            assert!(host_trusted("http://127.0.0.1:51515/upload", true));
            assert!(host_trusted("http://127.0.0.1:51515/result/meeting.json", true));
            assert!(host_trusted("http://localhost:51515/upload", true));
            assert!(!host_trusted("http://127.0.0.1:51516/upload", true));
            assert!(!host_trusted("http://user:pw@127.0.0.1:51515/upload", true));
            assert!(!host_trusted("https://evil.example.com", true));
        } else {
            assert!(workspace.is_err(), "release builds must ignore the QA hook");
            assert!(!host_trusted("http://127.0.0.1:51515/upload", true));
            assert!(crate::intelligence::workspace_origin("https://llm-test.cn-beijing.maas.aliyuncs.com").is_ok());
        }
        assert!(crate::intelligence::workspace_origin("https://evil.example.com").is_err());
    }
}

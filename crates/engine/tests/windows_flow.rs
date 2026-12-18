//! Real QA flows used while developing the Windows build. These tests run on
//! the actual bundled SenseVoice/Speaker/llama resources and fixtures.
use serde_json::{json, Value};
use shengji_domain::Fault;
use shengji_engine::dispatch::dispatch;
use shengji_engine::service::{Engine, EngineConfig};
use shengji_engine::worker;
use std::path::PathBuf;
use std::sync::Arc;

fn workspace() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn resources() -> PathBuf {
    workspace().join("resources")
}

fn fixtures() -> PathBuf {
    workspace().join("fixtures")
}

fn make_engine(name: &str) -> (Arc<Engine>, PathBuf) {
    let lab = workspace().join("_qa_labs").join(name);
    let _ = std::fs::remove_dir_all(&lab);
    std::fs::create_dir_all(&lab).unwrap();
    let engine = Engine::new(EngineConfig {
        data_root: lab.clone(),
        resources_dir: Some(resources()),
        exe_path: std::env::current_exe().unwrap(),
        qa: true,
        main_instance: true,
        enable_scheduler: false,
    })
    .expect("engine");
    (engine, lab)
}

fn call(engine: &Arc<Engine>, command: &str, payload: Value, request: &str) -> Value {
    dispatch(
        engine,
        &json!({
            "apiVersion": 1,
            "command": command,
            "requestId": request,
            "payload": payload,
        }),
    )
}

fn data(v: &Value) -> &Value {
    if v.get("ok").and_then(|x| x.as_bool()) != Some(true) {
        panic!("dispatch failed: {v}");
    }
    v.get("data").unwrap()
}

fn run_job_now(engine: &Arc<Engine>, job_id: &str) {
    worker::run_job(engine, job_id).expect("worker");
}

fn install_local_models(engine: &Arc<Engine>) {
    let cache = PathBuf::from(
        std::env::var("SHENGJI_MODEL_CACHE").unwrap_or_else(|_| r"D:\tools\_dl\models".into()),
    );
    let models = engine.models_root();
    for (id, file) in [
        ("text", "Qwen3VL-2B-Instruct-Q4_K_M.gguf"),
        ("vision", "mmproj-Qwen3VL-2B-Instruct-Q8_0.gguf"),
    ] {
        let def = shengji_engine::resources::asset_def(id).unwrap();
        let dir = shengji_engine::resources::asset_dir(&models, def);
        std::fs::create_dir_all(&dir).unwrap();
        let target = dir.join(file);
        if !target.exists() {
            let source = cache.join(file);
            if std::fs::hard_link(&source, &target).is_err() {
                std::fs::copy(&source, &target).unwrap();
            }
        }
        assert!(target.exists(), "missing model {}", target.display());
    }
}

fn latest_job(engine: &Arc<Engine>, meeting_id: &str) -> Value {
    let v = call(engine, "jobs.get", json!({"meetingId": meeting_id}), &format!("job-{}", uuid::Uuid::new_v4()));
    data(&v).clone()
}

#[test]
fn mac_fixture_import_read_and_idempotency() {
    let (engine, _lab) = make_engine("import-read");
    let source = fixtures().join("Mac-Example");
    let grant = engine.register_grant(&source, "migration");
    let preview = data(&call(
        &engine,
        "migration.run",
        json!({"folderGrant": grant, "preview": true}),
        "mig-preview",
    ))
    .clone();
    assert!(
        preview["conflicts"].as_array().map(|a| a.is_empty()).unwrap_or(false),
        "unexpected conflicts: {preview}"
    );
    assert!(!preview["token"].as_str().unwrap().is_empty());
    let confirmed = data(&call(
        &engine,
        "migration.run",
        json!({"folderGrant": grant, "preview": false, "token": preview["token"]}),
        "mig-confirm",
    ))
    .clone();
    assert!(confirmed["created"].as_array().map(|a| !a.is_empty()).unwrap_or(false), "nothing imported: {confirmed}");

    let list = data(&call(&engine, "meeting.list", json!({"offset": 0, "limit": 25}), "list-1")).clone();
    let meetings = list["items"].as_array().unwrap();
    assert_eq!(meetings.len(), 1, "meeting list: {list}");
    let meeting_id = meetings[0]["id"].as_str().unwrap().to_string();
    let detail = data(&call(&engine, "meeting.open", json!({"meetingId": meeting_id}), "open-1")).clone();
    let version = detail["activeDoc"]["id"].as_str().unwrap_or("").to_string();
    assert!(!version.is_empty(), "no active doc: {detail}");
    let page = data(&call(
        &engine,
        "text.range",
        json!({"versionId": version, "offset": 0, "limit": 50}),
        "range-1",
    ))
    .clone();
    let segs = page["items"].as_array().cloned().unwrap_or_default();
    assert_eq!(segs.len(), 8, "fixture segments: {detail}");
    assert!(segs.iter().any(|s| s["display"].as_str().unwrap_or("").contains("许宁")));
    let speakers: Vec<String> = detail["activeDoc"]["speakers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["name"].as_str().unwrap_or("").to_string())
        .collect();
    assert!(speakers.iter().any(|s| s == "林晨"), "speakers: {speakers:?}");
    let read = data(&call(
        &engine,
        "minutes.read",
        json!({"meetingId": meeting_id}),
        "minutes-1",
    ))
    .clone();
    assert!(read.get("markdown").is_some(), "minutes: {read}");

    // A write with the same request id replays the original response and does
    // not apply the rename a second time.
    let req = json!({
        "apiVersion": 1,
        "command": "meeting.rename",
        "requestId": "rename-once",
        "payload": {"meetingId": meeting_id, "title": "周会改名"},
    });
    let first = dispatch(&engine, &req);
    let second = dispatch(&engine, &req);
    assert_eq!(first, second, "idempotent replay mismatch");
    let open = data(&call(&engine, "meeting.open", json!({"meetingId": meeting_id}), "open-2")).clone();
    assert_eq!(open["meeting"]["title"], "周会改名");
    let opened_again = data(&call(&engine, "meeting.open", json!({"meetingId": meeting_id}), "open-3")).clone();
    assert_eq!(opened_again["meeting"]["revision"], open["meeting"]["revision"]);
}

#[test]
#[ignore = "runs the real SenseVoice + Speaker models on fixtures/review.wav"]
fn review_wav_import_real_asr_and_speakers() {
    let (engine, lab) = make_engine("review-asr");
    let grant = engine.register_grant(&fixtures().join("review.wav"), "audio");
    let job = data(&call(
        &engine,
        "meeting.import",
        json!({"fileGrant": grant, "mode": "transcript"}),
        "import-1",
    ))
    .clone();
    let job_id = job["id"].as_str().unwrap().to_string();
    let meeting_id = job["meetingId"].as_str().unwrap().to_string();
    eprintln!("import job_id={job_id} meeting_id={meeting_id}");
    run_job_now(&engine, &job_id);
    let got = latest_job(&engine, &meeting_id);
    eprintln!("jobs after run: {got}");
    let got_job = got.as_array().and_then(|a| a.first());
    assert!(got_job.is_some(), "job missing: {got}");
    assert_eq!(got_job.unwrap()["stage"], "complete", "job: {got}");
    let detail = data(&call(&engine, "meeting.open", json!({"meetingId": meeting_id}), "open")).clone();
    let version = detail["activeDoc"]["id"].as_str().unwrap_or("").to_string();
    assert!(!version.is_empty(), "no active doc: {detail}");
    let page = data(&call(
        &engine,
        "text.range",
        json!({"versionId": version, "offset": 0, "limit": 50}),
        "range-1",
    ))
    .clone();
    let segs = page["items"].as_array().cloned().unwrap_or_default();
    eprintln!("ASR segments: {}", serde_json::to_string_pretty(&segs).unwrap());
    assert_eq!(segs.len(), 8, "expected 8 segments from review.wav");
    let all_text = segs
        .iter()
        .map(|s| s["display"].as_str().unwrap_or("").to_string())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(all_text.contains("许宁") && all_text.contains("周五寄出"), "text: {all_text}");
    assert!(all_text.contains("确认一下地址"), "text: {all_text}");
    assert!(all_text.contains("外壳就定暖白色"), "text: {all_text}");
    let speakers: Vec<String> = detail["activeDoc"]["speakers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["name"].as_str().unwrap_or("").to_string())
        .collect();
    eprintln!("speakers: {speakers:?}");
    assert!(speakers.len() >= 2, "expected diarized speakers: {speakers:?}");
    assert!(lab.join("Meetings").exists());
}

#[test]
#[ignore = "runs the real SenseVoice model on fixtures/review.wav; exercises asr_track checkpoint reuse and tamper"]
fn review_wav_asr_track_checkpoint_reuse_and_tamper() {
    let (engine, lab) = make_engine("review-asr-checkpoint");
    let log1 = lab.join("asr-calls-1.log");
    let log2 = lab.join("asr-calls-2.log");
    let read_log = |path: &std::path::Path| -> Vec<String> {
        std::fs::read_to_string(path)
            .unwrap_or_default()
            .lines()
            .map(|l| l.trim().to_string())
            .filter(|l| !l.is_empty())
            .collect()
    };
    let find_job = |meeting_id: &str, job_id: &str| -> Value {
        let jobs = data(&call(
            &engine,
            "jobs.get",
            json!({"meetingId": meeting_id}),
            &format!("jobs-{}", uuid::Uuid::new_v4()),
        ))
        .clone();
        jobs.as_array()
            .unwrap()
            .iter()
            .find(|j| j["id"].as_str() == Some(job_id))
            .cloned()
            .unwrap_or_else(|| panic!("job {job_id} missing: {jobs}"))
    };
    let import_job = |grant: &str, request: &str| -> (String, String) {
        let job = data(&call(
            &engine,
            "meeting.import",
            json!({"fileGrant": grant, "mode": "transcript"}),
            request,
        ))
        .clone();
        (
            job["id"].as_str().unwrap().to_string(),
            job["meetingId"].as_str().unwrap().to_string(),
        )
    };
    let read_checkpoint = |job_id: &str| -> (i64, String, String) {
        engine
            .store
            .read(|conn| {
                conn.query_row(
                    "SELECT verified,coalesce(data_json,''),output_sha256 FROM job_checkpoints WHERE job_id=?1 AND step='asr_track' AND part_key='microphone' ORDER BY attempt DESC LIMIT 1",
                    rusqlite::params![job_id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .map_err(|e| Fault::new("DB", e.to_string()))
            })
            .unwrap()
    };

    std::env::set_var("SHENGJI_QA_ASR_CALL_LOG", &log1);
    std::env::set_var("SHENGJI_QA_ASR_FAIL_AFTER_TRACKS", "1");

    // Case 1: first track is checkpointed, then the worker fails; retry reuses
    // the verified checkpoint without another model call.
    let grant1 = engine.register_grant(&fixtures().join("review.wav"), "audio");
    let (job1, meeting1) = import_job(&grant1, "asr-cp-1");
    run_job_now(&engine, &job1);
    let failed1 = find_job(&meeting1, &job1);
    assert_eq!(failed1["stage"], "failed", "first run: {failed1}");
    assert_eq!(failed1["error"]["code"], "NETWORK", "qa hook failure: {failed1}");
    assert_eq!(read_log(&log1), vec!["microphone"], "first run must call ASR once");
    let (verified1, data1, sha1) = read_checkpoint(&job1);
    assert_eq!(verified1, 1, "first track checkpoint must be verified");
    assert!(!data1.is_empty());
    assert_eq!(
        shengji_engine::util::sha256_bytes(data1.as_bytes()),
        sha1,
        "stored asr_track payload SHA"
    );
    std::env::remove_var("SHENGJI_QA_ASR_FAIL_AFTER_TRACKS");
    let retried1 = data(&call(
        &engine,
        "jobs.retry",
        json!({"jobId": job1}),
        "asr-cp-retry-1",
    ))
    .clone();
    assert_eq!(retried1["stage"], "queued", "retry: {retried1}");
    assert_eq!(retried1["attempt"], 2);
    run_job_now(&engine, &job1);
    let done1 = find_job(&meeting1, &job1);
    assert_eq!(done1["stage"], "complete", "retry completed: {done1}");
    assert_eq!(
        read_log(&log1),
        vec!["microphone"],
        "retry must hit the verified asr_track checkpoint (no second model call)"
    );
    let detail1 = data(&call(
        &engine,
        "meeting.open",
        json!({"meetingId": meeting1}),
        "asr-cp-open-1",
    ))
    .clone();
    assert!(!detail1["activeDoc"].is_null(), "retry must publish transcript: {detail1}");

    // Case 2: tamper with the checkpoint payload; the retry must invalidate it
    // and recompute that track (one new ASR call), then complete.
    let tampered = r#"[{"track":"microphone","start_ms":0,"end_ms":1000,"text":"TAMPERED"}]"#;
    std::env::set_var("SHENGJI_QA_ASR_CALL_LOG", &log2);
    std::env::set_var("SHENGJI_QA_ASR_FAIL_AFTER_TRACKS", "1");
    let grant2 = engine.register_grant(&fixtures().join("review.wav"), "audio");
    let (job2, meeting2) = import_job(&grant2, "asr-cp-2");
    run_job_now(&engine, &job2);
    let failed2 = find_job(&meeting2, &job2);
    assert_eq!(failed2["stage"], "failed");
    assert_eq!(read_log(&log2), vec!["microphone"]);
    engine
        .store
        .write(|conn| {
            conn.execute(
                "UPDATE job_checkpoints SET data_json=?1 WHERE job_id=?2 AND step='asr_track' AND part_key='microphone'",
                rusqlite::params![tampered, job2],
            )
            .map_err(|e| Fault::new("DB", e.to_string()))?;
            Ok(())
        })
        .unwrap();
    std::env::remove_var("SHENGJI_QA_ASR_FAIL_AFTER_TRACKS");
    let retried2 = data(&call(
        &engine,
        "jobs.retry",
        json!({"jobId": job2}),
        "asr-cp-retry-2",
    ))
    .clone();
    assert_eq!(retried2["stage"], "queued", "retry after tamper: {retried2}");
    run_job_now(&engine, &job2);
    let done2 = find_job(&meeting2, &job2);
    assert_eq!(done2["stage"], "complete", "tampered checkpoint retry: {done2}");
    assert_eq!(
        read_log(&log2),
        vec!["microphone", "microphone"],
        "tampered checkpoint must be recomputed with a new ASR call"
    );
    let (verified2, data2, sha2) = read_checkpoint(&job2);
    assert_eq!(verified2, 1);
    assert!(!data2.contains("TAMPERED"), "tampered payload must not be reused: {data2}");
    assert_eq!(shengji_engine::util::sha256_bytes(data2.as_bytes()), sha2);
    let detail2 = data(&call(
        &engine,
        "meeting.open",
        json!({"meetingId": meeting2}),
        "asr-cp-open-2",
    ))
    .clone();
    let version2 = detail2["activeDoc"]["id"].as_str().unwrap_or("").to_string();
    assert!(!version2.is_empty(), "no active doc after tamper retry: {detail2}");
    let page = data(&call(
        &engine,
        "text.range",
        json!({"versionId": version2, "offset": 0, "limit": 50}),
        "asr-cp-range-2",
    ))
    .clone();
    let text = page["items"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .map(|s| s["display"].as_str().unwrap_or("").to_string())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(!text.contains("TAMPERED"), "final transcript must be real ASR output");
    assert!(text.contains("确认一下地址"), "final transcript content: {text}");
    std::env::remove_var("SHENGJI_QA_ASR_CALL_LOG");
    eprintln!(
        "[JOB-06 asr_track] first run: 1 ASR call + verified checkpoint then simulated failure; retry reused checkpoint -> still 1 ASR call, job complete; tampered checkpoint invalidated -> retry made a second ASR call and published real transcript (2 calls total)"
    );
}

#[test]
#[ignore = "runs the real llama.cpp Qwen3-VL model; requires models in the lab"]
fn review_wav_minutes_local_model() {
    let (engine, _lab) = make_engine("review-minutes");
    // Models can be installed by a previous local test setup step.
    install_local_models(&engine);
    assert!(shengji_engine::resources::qwen_files(&engine.models_root()).is_some());
    let grant = engine.register_grant(&fixtures().join("review.wav"), "audio");
    let job = data(&call(
        &engine,
        "meeting.import",
        json!({"fileGrant": grant, "mode": "transcript"}),
        "import-1",
    ))
    .clone();
    let job_id = job["id"].as_str().unwrap().to_string();
    let meeting_id = job["meetingId"].as_str().unwrap().to_string();
    run_job_now(&engine, &job_id);
    let detail = data(&call(&engine, "meeting.open", json!({"meetingId": meeting_id}), "open")).clone();
    let version = detail["activeDoc"]["id"].as_str().unwrap().to_string();
    let skills = data(&call(&engine, "skill.list", json!({}), "skills")).clone();
    let template = skills
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["id"].as_str() == Some("00000000-0000-4000-8000-000000000002"))
        .or_else(|| skills.as_array().unwrap().iter().find(|t| t["active"] == true))
        .or_else(|| skills.as_array().unwrap().first())
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let generated = data(&call(
        &engine,
        "minutes.generate",
        json!({"meetingId": meeting_id, "versionId": version, "templateId": template}),
        "minutes-gen",
    ))
    .clone();
    let job_id = generated["id"].as_str().unwrap().to_string();
    eprintln!("minutes job={job_id} template={template}");
    run_job_now(&engine, &job_id);
    let after = latest_job(&engine, &meeting_id);
    let job = after
        .as_array()
        .unwrap()
        .iter()
        .find(|j| j["id"].as_str() == Some(job_id.as_str()))
        .unwrap();
    if job["stage"] != "complete" {
        eprintln!("job: {}", serde_json::to_string_pretty(job).unwrap());
        panic!("minutes job did not complete");
    }
    let read = data(&call(&engine, "minutes.read", json!({"meetingId": meeting_id}), "read-min")).clone();
    eprintln!("minutes: {}", serde_json::to_string_pretty(&read).unwrap());
    let md = read["markdown"].as_str().unwrap_or("");
    assert!(md.contains("## "), "minutes body: {md}");
    // Local audit runs through the GBNF grammar passed to llama-server: the
    // three-line format/refs are structurally valid, so the real local model
    // must complete the audit window (no failed window/rejected refs).
    assert!(
        md.contains("核对了 8 段发言。独立 AI 复核完成 1/1 组。"),
        "local grammar audit must succeed: {md}"
    );
    assert!(!md.contains("复核未完成"), "local audit reported a failed window: {md}");
    let cov = read["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|f| f["reason"].as_str())
        .find_map(|r| r.strip_prefix("审计覆盖："))
        .expect("structured audit coverage missing");
    let cov: Value = serde_json::from_str(cov).unwrap();
    assert_eq!(cov["auditCoverage"]["windows"], 1, "{cov}");
    assert_eq!(cov["auditCoverage"]["failedWindows"], 0, "{cov}");
    assert_eq!(cov["auditCoverage"]["turns"], 8, "{cov}");
    assert_eq!(cov["auditCoverage"]["coveredTurns"], 8, "{cov}");
    assert_eq!(cov["auditCoverage"]["rejected"], 0, "{cov}");
}

#[test]
#[ignore = "requires the built tone_player.exe helper and an audio output device"]
fn engine_dual_track_recording_isolates_target_process() {
    let (engine, _lab) = make_engine("dual-track");
    let tone = workspace().join("Temp").join("tone-target.exe");
    if !tone.exists() {
        panic!("missing tone helper: {}", tone.display());
    }
    std::env::set_var("SHENGJI_TEST_AUDIO_TARGET", "tone-target.exe");
    let mut child = std::process::Command::new(&tone)
        .args(["440", "8"])
        .spawn()
        .expect("spawn tone helper");
    std::thread::sleep(std::time::Duration::from_millis(500));
    let session = engine.record_start(Some("双轨隔离实验")).expect("record start");
    std::thread::sleep(std::time::Duration::from_secs(4));
    let stopped = engine.record_stop(&session.id).expect("record stop");
    let _ = child.kill();
    let _ = child.wait();
    std::env::remove_var("SHENGJI_TEST_AUDIO_TARGET");
    eprintln!("stopped session: {}", serde_json::to_string_pretty(&stopped).unwrap());
    let tracks: Vec<(String, i64)> = engine
        .store
        .read(|conn| {
            let mut stmt = conn
                .prepare("SELECT track,frames FROM tracks WHERE meeting_id=?1 ORDER BY track")
                .map_err(|e| Fault::new("DB", e.to_string()))?;
            let rows = stmt
                .query_map([session.meeting_id.as_str()], |r| Ok((r.get(0)?, r.get(1)?)))
                .map_err(|e| Fault::new("DB", e.to_string()))?
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| Fault::new("DB", e.to_string()))?;
            Ok(rows)
        })
        .unwrap();
    eprintln!("tracks: {tracks:?}");
    assert!(tracks.iter().any(|(t, f)| t == "microphone" && *f > 0));
    let meeting_frames = tracks
        .iter()
        .find(|(t, _)| t == "meeting")
        .map(|(_, f)| *f)
        .unwrap_or(0);
    assert!(meeting_frames > 0, "target-process track missing: {tracks:?}");
    assert!((meeting_frames - tracks.iter().find(|(t, _)| t == "microphone").unwrap().1).abs() <= 48);
}

#[test]
#[ignore = "requires the built tone_player.exe helper and an audio output device"]
fn engine_target_leave_and_return_records_waiting_incident_and_reconnect() {
    use shengji_domain::Track;
    let (engine, _lab) = make_engine("target-leave");
    let tone = workspace().join("Temp").join("tone-target.exe");
    if !tone.exists() {
        panic!("missing tone helper: {}", tone.display());
    }
    std::env::set_var("SHENGJI_TEST_AUDIO_TARGET", "tone-target.exe");

    // First target run: the target process leaves while recording is active.
    let mut first = std::process::Command::new(&tone)
        .args(["440", "3"])
        .spawn()
        .expect("spawn first tone helper");
    std::thread::sleep(std::time::Duration::from_millis(400));
    let session = engine.record_start(Some("离会再入实验")).expect("record start");
    let mut saw_waiting = false;
    for _ in 0..30 {
        std::thread::sleep(std::time::Duration::from_millis(250));
        let snap = engine.record_watch(&session.id).expect("record watch");
        if let Some(meeting) = snap.streams.iter().find(|s| s.track == Track::Meeting) {
            if meeting.state == "waiting" {
                saw_waiting = true;
                break;
            }
        }
    }
    let _ = first.wait();
    assert!(saw_waiting, "meeting track should report waiting after target leaves");

    // Manual reconnect while the target is absent is accepted; the track waits
    // for the target process tree to return and reuses the same PCM file.
    let ack = engine
        .record_reconnect(&session.id, Track::Meeting)
        .expect("manual reconnect accepted");
    assert!(ack.accepted);

    let mut second = std::process::Command::new(&tone)
        .args(["440", "3"])
        .spawn()
        .expect("spawn second tone helper");
    let mut saw_return = false;
    for _ in 0..30 {
        std::thread::sleep(std::time::Duration::from_millis(250));
        let snap = engine.record_watch(&session.id).expect("record watch after return");
        if let Some(meeting) = snap.streams.iter().find(|s| s.track == Track::Meeting) {
            if meeting.state == "live" || meeting.state == "silent" {
                saw_return = true;
                break;
            }
        }
    }
    assert!(saw_return, "meeting track should resume after target returns");
    std::thread::sleep(std::time::Duration::from_millis(1200));
    let stopped = engine.record_stop(&session.id).expect("record stop");
    let _ = second.kill();
    let _ = second.wait();
    std::env::remove_var("SHENGJI_TEST_AUDIO_TARGET");

    let tracks: Vec<(String, i64)> = engine
        .store
        .read(|conn| {
            let mut stmt = conn
                .prepare("SELECT track,frames FROM tracks WHERE meeting_id=?1 ORDER BY track")
                .map_err(|e| Fault::new("DB", e.to_string()))?;
            let rows = stmt
                .query_map([stopped.id.as_str()], |r| Ok((r.get(0)?, r.get(1)?)))
                .map_err(|e| Fault::new("DB", e.to_string()))?
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| Fault::new("DB", e.to_string()))?;
            Ok(rows)
        })
        .unwrap();
    let incidents: Vec<(String, String)> = engine
        .store
        .read(|conn| {
            let mut stmt = conn
                .prepare("SELECT track,reason FROM incidents WHERE meeting_id=?1 ORDER BY start_ms")
                .map_err(|e| Fault::new("DB", e.to_string()))?;
            let rows = stmt
                .query_map([stopped.id.as_str()], |r| Ok((r.get(0)?, r.get(1)?)))
                .map_err(|e| Fault::new("DB", e.to_string()))?
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| Fault::new("DB", e.to_string()))?;
            Ok(rows)
        })
        .unwrap();
    eprintln!("tracks after leave/return: {tracks:?}");
    eprintln!("incidents after leave/return: {incidents:?}");
    assert!(
        tracks.iter().any(|(track, frames)| track == "meeting" && *frames > 0),
        "meeting track missing after leave/return: {tracks:?}"
    );
    assert!(
        tracks.iter().any(|(track, frames)| track == "microphone" && *frames > 0),
        "microphone track missing: {tracks:?}"
    );
    assert!(
        incidents.iter().any(|(track, reason)| track == "meeting"
            && (reason.contains("会议进程离开") || reason.contains("会议声音流中断"))),
        "leave incident not recorded: {incidents:?}"
    );
}

#[test]
#[ignore = "uses the Windows OCR language pack"]
fn windows_ocr_reads_fixture_screenshot() {
    shengji_platform::system::init_com_mta();
    let png = fixtures().join(
        "Mac-Example/05F3AD37-55B5-483B-ABD9-233DEE026541/Timeline/2FADA4FD-CBF8-439C-9303-C9EA856215A1/screenshot.png",
    );
    let bytes = std::fs::read(&png).unwrap();
    let text = shengji_platform::ocr::ocr_image_bytes(&bytes).expect("ocr");
    eprintln!("OCR:\n{text}");
    assert!(text.contains("随行音箱"), "OCR did not find headline: {text}");
    assert!(text.contains("配色提案"), "OCR did not find subtitle: {text}");
}

#[test]
#[ignore = "captures the live desktop"]
fn gdi_display_capture_returns_valid_png() {
    let displays = shengji_platform::system::displays();
    assert!(!displays.is_empty(), "no displays");
    let cap = shengji_platform::screen::capture_display(&displays[0].id).expect("capture");
    assert!(cap.png.len() > 10_000, "png too small: {}", cap.png.len());
    let (w, h) = shengji_platform::screen::validate_png(&cap.png).expect("valid png");
    assert_eq!(w, displays[0].width as u32);
    assert_eq!(h, displays[0].height as u32);
    let thumb = shengji_platform::screen::make_thumbnail(&cap.png, 320).expect("thumb");
    assert!(!thumb.is_empty());
    eprintln!(
        "captured {}x{} png={} bytes display={}",
        w,
        h,
        cap.png.len(),
        displays[0].id
    );
}

#[test]
fn text_replace_undo_and_speaker_mutations_commit_through_dispatch() {
    let (engine, _lab) = make_engine("text-speaker");
    let grant = engine.register_grant(&fixtures().join("Mac-Example"), "migration");
    let preview = data(&call(
        &engine,
        "migration.run",
        json!({"folderGrant": grant, "preview": true}),
        "ts-preview",
    ))
    .clone();
    let _ = data(&call(
        &engine,
        "migration.run",
        json!({"folderGrant": grant, "preview": false, "token": preview["token"]}),
        "ts-confirm",
    ));
    let list = data(&call(&engine, "meeting.list", json!({"offset": 0, "limit": 10}), "ts-list")).clone();
    let meeting_id = list["items"][0]["id"].as_str().unwrap().to_string();
    let detail = data(&call(&engine, "meeting.open", json!({"meetingId": meeting_id}), "ts-open")).clone();
    let doc_id = detail["activeDoc"]["id"].as_str().unwrap().to_string();
    let doc_rev = detail["activeDoc"]["revision"].as_u64().unwrap();

    let preview = data(&call(
        &engine,
        "text.preview",
        json!({
            "versionId": doc_id, "search": "周五", "replacement": "周四",
            "caseSensitive": false, "wholeWords": false
        }),
        "ts-replace-preview",
    ))
    .clone();
    assert_eq!(preview["count"], 1, "preview: {preview}");
    assert_eq!(preview["segmentCount"], 1);
    let token = preview["token"].as_str().unwrap().to_string();
    let applied = data(&call(
        &engine,
        "text.apply",
        json!({"versionId": doc_id, "token": token, "confirm": true}),
        "ts-replace-apply",
    ))
    .clone();
    let edit_id = applied["editId"]
        .as_str()
        .unwrap_or_else(|| panic!("text.apply must return editId for undo: {applied}"))
        .to_string();
    let page = data(&call(
        &engine,
        "text.range",
        json!({"versionId": doc_id, "offset": 0, "limit": 50}),
        "ts-range-after",
    ))
    .clone();
    let changed = page["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["display"].as_str().unwrap_or("").contains("周四"))
        .unwrap_or_else(|| panic!("replacement not visible: {page}"));
    assert_eq!(changed["raw"].as_str().unwrap(), "这批样机，许宁负责，周五寄出。");
    let undone = data(&call(
        &engine,
        "text.undo",
        json!({"versionId": doc_id, "editId": edit_id}),
        "ts-replace-undo",
    ))
    .clone();
    assert!(undone["revision"].as_u64().unwrap() > doc_rev);
    let page = data(&call(
        &engine,
        "text.range",
        json!({"versionId": doc_id, "offset": 0, "limit": 50}),
        "ts-range-undone",
    ))
    .clone();
    assert!(page["items"]
        .as_array()
        .unwrap()
        .iter()
        .any(|s| s["display"].as_str().unwrap_or("").contains("周五")));

    let after_undo = data(&call(&engine, "meeting.open", json!({"meetingId": meeting_id}), "ts-open-2")).clone();
    let doc_rev = after_undo["activeDoc"]["revision"].as_u64().unwrap();
    let speakers = after_undo["activeDoc"]["speakers"].as_array().unwrap().clone();
    let first = speakers[0]["id"].as_str().unwrap().to_string();
    let second = speakers[1]["id"].as_str().unwrap().to_string();
    let renamed = data(&call(
        &engine,
        "speaker.save",
        json!({"versionId": doc_id, "speakerId": first, "name": "林晨（主持）"}),
        "ts-speaker-save",
    ))
    .clone();
    assert!(renamed["speakers"]
        .as_array()
        .unwrap()
        .iter()
        .any(|s| s["name"].as_str() == Some("林晨（主持）")));
    let page = data(&call(
        &engine,
        "text.range",
        json!({"versionId": doc_id, "offset": 0, "limit": 50}),
        "ts-range-speakers",
    ))
    .clone();
    let seg = page["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["speakerId"].as_str() == Some(first.as_str()))
        .cloned()
        .unwrap();
    let seg_id = seg["id"].as_str().unwrap().to_string();
    let _ = doc_rev;
    data(&call(
        &engine,
        "speaker.assign",
        json!({"versionId": doc_id, "segmentIds": [seg_id], "speakerId": second}),
        "ts-speaker-assign",
    ));
    let page = data(&call(
        &engine,
        "text.range",
        json!({"versionId": doc_id, "offset": 0, "limit": 50}),
        "ts-range-assigned",
    ))
    .clone();
    let updated = page["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["id"].as_str() == seg["id"].as_str())
        .unwrap();
    assert_eq!(updated["speakerId"].as_str(), Some(second.as_str()));
    assert_eq!(updated["speakerOverride"], true);
}

#[test]
#[ignore = "loads the real speaker embedding DLL and reads fixture audio"]
fn voice_learn_and_bind_on_mac_fixture() {
    let (engine, _lab) = make_engine("voice-learn");
    let grant = engine.register_grant(&fixtures().join("Mac-Example"), "migration");
    let preview = data(&call(
        &engine,
        "migration.run",
        json!({"folderGrant": grant, "preview": true}),
        "vl-preview",
    ))
    .clone();
    let _ = data(&call(
        &engine,
        "migration.run",
        json!({"folderGrant": grant, "preview": false, "token": preview["token"]}),
        "vl-confirm",
    ));
    let list = data(&call(&engine, "meeting.list", json!({"offset": 0, "limit": 10}), "vl-list")).clone();
    let meeting_id = list["items"][0]["id"].as_str().unwrap().to_string();
    let detail = data(&call(&engine, "meeting.open", json!({"meetingId": meeting_id}), "vl-open")).clone();
    let doc_id = detail["activeDoc"]["id"].as_str().unwrap().to_string();
    let speakers = detail["activeDoc"]["speakers"].as_array().unwrap().clone();
    let lin = speakers
        .iter()
        .find(|s| s["name"].as_str() == Some("林晨"))
        .unwrap_or_else(|| panic!("speaker 林晨 missing: {speakers:?}"))
        .clone();
    let speaker_id = lin["id"].as_str().unwrap().to_string();
    let consent = data(&call(
        &engine,
        "consent.issue",
        json!({"purpose": "voice", "target": "voiceprint", "scope": "本地声纹与本人采样"}),
        "vl-consent",
    ))
    .clone();
    let consent_id = consent.as_str().unwrap().to_string();
    let profile = data(&call(
        &engine,
        "voice.learn",
        json!({"versionId": doc_id, "speakerId": speaker_id, "consentId": consent_id}),
        "vl-learn",
    ))
    .clone();
    eprintln!("learned profile: {}", serde_json::to_string_pretty(&profile).unwrap());
    let profile_id = profile["id"].as_str().unwrap().to_string();
    assert!(profile["sampleCount"].as_u64().unwrap_or(0) >= 1, "profile: {profile}");
    let profiles = data(&call(&engine, "voice.list", json!({}), "vl-voices")).clone();
    assert!(profiles
        .as_array()
        .unwrap()
        .iter()
        .any(|p| p["id"].as_str() == Some(profile_id.as_str())));
    let page = data(&call(
        &engine,
        "text.range",
        json!({"versionId": doc_id, "offset": 0, "limit": 50}),
        "vl-range",
    ))
    .clone();
    let seg = page["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["speakerId"].as_str() == Some(speaker_id.as_str()))
        .cloned()
        .unwrap();
    let bound = data(&call(
        &engine,
        "voice.bind",
        json!({
            "versionId": doc_id,
            "segmentIds": [seg["id"]],
            "profileId": profile_id,
            "consentId": consent_id
        }),
        "vl-bind",
    ))
    .clone();
    let speakers = bound["speakers"].as_array().unwrap();
    assert!(speakers
        .iter()
        .any(|s| s["id"].as_str() == Some(speaker_id.as_str()) && s["confirmed"] == true));
    data(&call(
        &engine,
        "voice.forget",
        json!({"profileId": profile_id, "confirm": true}),
        "vl-forget",
    ));
    let profiles = data(&call(&engine, "voice.list", json!({}), "vl-voices-2")).clone();
    assert!(profiles.as_array().unwrap().is_empty(), "profiles left: {profiles}");
}

#[test]
#[ignore = "runs real Windows OCR and the real local Qwen3-VL vision model on the Mac fixture"]
fn mac_fixture_minutes_worker_ocr_and_vision_integration() {
    let (engine, _lab) = make_engine("mac-minutes");
    let grant = engine.register_grant(&fixtures().join("Mac-Example"), "migration");
    let preview = data(&call(
        &engine,
        "migration.run",
        json!({"folderGrant": grant, "preview": true}),
        "mm-preview",
    ))
    .clone();
    let _ = data(&call(
        &engine,
        "migration.run",
        json!({"folderGrant": grant, "preview": false, "token": preview["token"]}),
        "mm-confirm",
    ));
    install_local_models(&engine);
    let list = data(&call(&engine, "meeting.list", json!({"offset": 0, "limit": 10}), "mm-list")).clone();
    let meeting_id = list["items"][0]["id"].as_str().unwrap().to_string();
    let detail = data(&call(&engine, "meeting.open", json!({"meetingId": meeting_id}), "mm-open")).clone();
    let doc_id = detail["activeDoc"]["id"].as_str().unwrap().to_string();
    let skills = data(&call(&engine, "skill.list", json!({}), "mm-skills")).clone();
    let template_id = skills
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["active"] == true)
        .or_else(|| skills.as_array().unwrap().first())
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let job = data(&call(
        &engine,
        "minutes.generate",
        json!({"meetingId": meeting_id, "versionId": doc_id, "templateId": template_id}),
        "mm-generate",
    ))
    .clone();
    let job_id = job["id"].as_str().unwrap().to_string();
    worker::run_job(&engine, &job_id).expect("worker");
    let jobs = latest_job(&engine, &meeting_id);
    let job = jobs
        .as_array()
        .unwrap()
        .iter()
        .find(|j| j["id"].as_str() == Some(job_id.as_str()))
        .unwrap();
    eprintln!("minutes job: {}", serde_json::to_string_pretty(job).unwrap());
    assert_eq!(job["stage"], "complete", "job: {job}");
    let attachments: Vec<(Option<String>, Option<String>, Option<String>)> = engine
        .store
        .read(|conn| {
            let mut stmt = conn
                .prepare("SELECT ocr,description,engine FROM attachments WHERE meeting_id=?1")
                .map_err(|e| Fault::new("DB", e.to_string()))?;
            let rows = stmt
                .query_map([meeting_id.as_str()], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
                .map_err(|e| Fault::new("DB", e.to_string()))?
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| Fault::new("DB", e.to_string()))?;
            Ok(rows)
        })
        .unwrap();
    eprintln!("attachments analysis: {attachments:?}");
    let ocr = attachments[0].0.clone().unwrap_or_default();
    assert!(
        ocr.contains("随行音箱") || ocr.contains("配色提案"),
        "worker OCR missing: {ocr}"
    );
    let read = data(&call(&engine, "minutes.read", json!({"meetingId": meeting_id}), "mm-read")).clone();
    let md = read["markdown"].as_str().unwrap_or("");
    eprintln!("generated minutes markdown:\n{md}");
    assert!(md.contains("## "), "minutes body empty");
    assert!(
        md.contains("随行音箱") || md.contains("截图"),
        "generated minutes should include screenshot material"
    );
}

fn spawn_openai_mock(
    content: String,
) -> (u16, Arc<std::sync::Mutex<Vec<String>>>, Arc<std::sync::atomic::AtomicUsize>) {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Mutex;

    let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock");
    let port = listener.local_addr().unwrap().port();
    let requests = Arc::new(Mutex::new(Vec::new()));
    let count = Arc::new(AtomicUsize::new(0));
    let reqs = requests.clone();
    let cnt = count.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(10)));
            let mut raw = Vec::new();
            let mut buf = [0u8; 4096];
            let body_start = loop {
                match stream.read(&mut buf) {
                    Ok(0) => break None,
                    Ok(n) => {
                        raw.extend_from_slice(&buf[..n]);
                        if let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                            break Some(pos + 4);
                        }
                    }
                    Err(_) => break None,
                }
            };
            let Some(body_start) = body_start else { continue };
            let header = String::from_utf8_lossy(&raw[..body_start]).to_string();
            let content_length = header
                .lines()
                .find_map(|l| {
                    l.to_ascii_lowercase()
                        .strip_prefix("content-length:")
                        .and_then(|v| v.trim().parse::<usize>().ok())
                })
                .unwrap_or(0);
            while raw.len() < body_start + content_length {
                match stream.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => raw.extend_from_slice(&buf[..n]),
                    Err(_) => break,
                }
            }
            let body = String::from_utf8_lossy(&raw[body_start..]).to_string();
            // The audit window asks for three plain-text lines; answer it
            // cleanly so the remote-mock minutes test exercises a successful
            // audit (extraction requests keep the configured JSON payload).
            let content = if body.contains("仅挑选明确有依据的少量关键句") {
                "行动项|无\n决议|无\n待确认|无".to_string()
            } else {
                content.clone()
            };
            cnt.fetch_add(1, Ordering::SeqCst);
            if let Ok(mut list) = reqs.lock() {
                list.push(format!("{header}\n{body}"));
            }
            let response = serde_json::json!({
                "id": "chatcmpl-mock",
                "object": "chat.completion",
                "choices": [{
                    "index": 0,
                    "message": {"role": "assistant", "content": content},
                    "finish_reason": "stop"
                }],
                "usage": {"prompt_tokens": 10, "completion_tokens": 20, "total_tokens": 30}
            })
            .to_string();
            let reply = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                response.len(),
                response
            );
            let _ = stream.write_all(reply.as_bytes());
            let _ = stream.flush();
        }
    });
    (port, requests, count)
}

#[test]
#[ignore = "starts a local OpenAI-compatible mock server and runs the real worker OCR path"]
fn remote_summary_provider_minutes_end_to_end() {
    shengji_platform::system::init_com_mta();
    let (engine, _lab) = make_engine("remote-minutes");
    let extraction = serde_json::json!({
        "tasks": [{"action": "安排样机寄送", "executor": "许宁", "dueText": "周五", "refs": ["T5"]}],
        "decisions": [
            {"text": "外壳定为暖白色", "refs": ["T7"]},
            {"text": "夜间亮度降低一半", "refs": ["T8"]}
        ],
        "pending": [{"text": "确认寄送地址", "refs": ["T6"]}],
        "points": [{"text": "讨论了三款配色", "refs": ["T1"]}],
        "summary": "会议讨论了随行音箱配色和夜间模式。"
    })
    .to_string();
    let (port, requests, count) = spawn_openai_mock(extraction);
    let config = json!({
        "preset": "other",
        "baseUrl": format!("http://127.0.0.1:{port}/v1"),
        "model": "mock-model",
        "sendsImages": false
    });
    let saved = data(&call(
        &engine,
        "provider.save",
        json!({
            "config": config,
            "keyAction": "replace",
            "secret": "sk-test-mock-key"
        }),
        "rm-provider-save",
    ))
    .clone();
    assert_eq!(saved["summary"]["preset"], "other", "provider not saved: {saved}");
    let grant = engine.register_grant(&fixtures().join("Mac-Example"), "migration");
    let preview = data(&call(
        &engine,
        "migration.run",
        json!({"folderGrant": grant, "preview": true}),
        "rm-preview",
    ))
    .clone();
    let _ = data(&call(
        &engine,
        "migration.run",
        json!({"folderGrant": grant, "preview": false, "token": preview["token"]}),
        "rm-confirm",
    ));
    let list = data(&call(&engine, "meeting.list", json!({"offset": 0, "limit": 10}), "rm-list")).clone();
    let meeting_id = list["items"][0]["id"].as_str().unwrap().to_string();
    let detail = data(&call(&engine, "meeting.open", json!({"meetingId": meeting_id}), "rm-open")).clone();
    let doc_id = detail["activeDoc"]["id"].as_str().unwrap().to_string();
    let skills = data(&call(&engine, "skill.list", json!({}), "rm-skills")).clone();
    let template_id = skills
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["active"] == true)
        .or_else(|| skills.as_array().unwrap().first())
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let job = data(&call(
        &engine,
        "minutes.generate",
        json!({"meetingId": meeting_id, "versionId": doc_id, "templateId": template_id}),
        "rm-generate",
    ))
    .clone();
    let job_id = job["id"].as_str().unwrap().to_string();
    worker::run_job(&engine, &job_id).expect("worker");
    let jobs = latest_job(&engine, &meeting_id);
    let job = jobs
        .as_array()
        .unwrap()
        .iter()
        .find(|j| j["id"].as_str() == Some(job_id.as_str()))
        .unwrap();
    eprintln!("remote minutes job: {}", serde_json::to_string_pretty(job).unwrap());
    assert_eq!(job["stage"], "complete", "job: {job}");
    assert!(count.load(std::sync::atomic::Ordering::SeqCst) >= 1, "mock was not called");
    let captured = requests.lock().unwrap().clone();
    assert!(
        captured[0].contains("Bearer sk-test-mock-key"),
        "authorization missing: {}",
        captured[0].chars().take(400).collect::<String>()
    );
    let read = data(&call(&engine, "minutes.read", json!({"meetingId": meeting_id}), "rm-read")).clone();
    let md = read["markdown"].as_str().unwrap_or("");
    eprintln!("remote-generated minutes:\n{md}");
    assert!(md.contains("安排样机寄送"), "markdown: {md}");
    assert!(md.contains("外壳定为暖白色"), "markdown: {md}");
    assert!(md.contains("夜间亮度降低一半"), "markdown: {md}");
    assert!(md.contains("确认寄送地址"), "markdown: {md}");
    let refs: Vec<&str> = read["references"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|r| r["ordinal"].as_i64().map(|_| r["kind"].as_str().unwrap_or("")))
        .collect();
    assert!(!refs.is_empty(), "no references: {read}");
}

#[test]
#[ignore = "downloads the real FireRedASR2 model over the network"]
fn assets_download_firered_verifies_hashes() {
    let (engine, _lab) = make_engine("asset-download");
    let started = data(&call(
        &engine,
        "assets.install",
        json!({"assetId": "fireRed", "action": "download"}),
        "asset-download-start",
    ))
    .clone();
    assert_eq!(started["state"], "downloading", "start: {started}");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(1200);
    let state = loop {
        std::thread::sleep(std::time::Duration::from_secs(5));
        let state: (String, i64, Option<String>) = engine
            .store
            .read(|conn| {
                conn.query_row(
                    "SELECT state,bytes,reason FROM assets WHERE id='fireRed'",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .map_err(|e| Fault::new("DB", e.to_string()))
            })
            .unwrap_or_else(|_| ("missing".into(), 0, None));
        eprintln!("asset state: {} {} {:?}", state.0, state.1, state.2);
        if matches!(state.0.as_str(), "installed" | "failed" | "cancelled") {
            break state;
        }
        if std::time::Instant::now() >= deadline {
            panic!("asset download timed out");
        }
    };
    assert_eq!(state.0, "installed", "download failed: {:?}", state.2);
    let scan = data(&call(&engine, "assets.scan", json!({}), "asset-scan")).clone();
    let fire = scan
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["id"] == "fireRed")
        .unwrap()
        .clone();
    eprintln!("scan result: {fire}");
    assert_eq!(fire["state"], "installed");
    assert_eq!(fire["bytes"], fire["total"]);
}

#[test]
#[ignore = "runs the real local Qwen3-VL model for AI title generation"]
fn ai_title_job_uses_local_model() {
    let (engine, _lab) = make_engine("title-job");
    install_local_models(&engine);
    let grant = engine.register_grant(&fixtures().join("Mac-Example"), "migration");
    let preview = data(&call(
        &engine,
        "migration.run",
        json!({"folderGrant": grant, "preview": true}),
        "title-preview",
    ))
    .clone();
    let _ = data(&call(
        &engine,
        "migration.run",
        json!({"folderGrant": grant, "preview": false, "token": preview["token"]}),
        "title-confirm",
    ));
    let list = data(&call(&engine, "meeting.list", json!({"offset": 0, "limit": 10}), "title-list")).clone();
    let meeting = list["items"][0].clone();
    let meeting_id = meeting["id"].as_str().unwrap().to_string();
    let before = meeting["title"].as_str().unwrap().to_string();
    let job = data(&call(
        &engine,
        "meeting.title",
        json!({"meetingId": meeting_id, "allowOverwrite": true}),
        "title-job",
    ))
    .clone();
    let job_id = job["id"].as_str().unwrap().to_string();
    worker::run_job(&engine, &job_id).expect("worker");
    let jobs = latest_job(&engine, &meeting_id);
    let job = jobs
        .as_array()
        .unwrap()
        .iter()
        .find(|j| j["id"].as_str() == Some(job_id.as_str()))
        .unwrap();
    eprintln!("title job: {}", serde_json::to_string_pretty(job).unwrap());
    assert_eq!(job["stage"], "complete", "job: {job}");
    let open = data(&call(&engine, "meeting.open", json!({"meetingId": meeting_id}), "title-open")).clone();
    let after = open["meeting"]["title"].as_str().unwrap().to_string();
    eprintln!("title before={before:?} after={after:?}");
    assert!(!after.trim().is_empty());
    assert_ne!(after, before, "AI title did not change the meeting title");
    assert!(after.chars().count() <= 80, "title too long: {after}");
}

#[test]
fn minutes_edit_owner_audit_and_archive_dispatch() {
    let (engine, lab) = make_engine("minutes-admin");
    let grant = engine.register_grant(&fixtures().join("Mac-Example"), "migration");
    let preview = data(&call(
        &engine,
        "migration.run",
        json!({"folderGrant": grant, "preview": true}),
        "ma-preview",
    ))
    .clone();
    let _ = data(&call(
        &engine,
        "migration.run",
        json!({"folderGrant": grant, "preview": false, "token": preview["token"]}),
        "ma-confirm",
    ));
    let list = data(&call(&engine, "meeting.list", json!({"offset": 0, "limit": 10}), "ma-list")).clone();
    let meeting_id = list["items"][0]["id"].as_str().unwrap().to_string();
    let detail = data(&call(&engine, "meeting.open", json!({"meetingId": meeting_id}), "ma-open")).clone();
    let minutes = detail["minutes"].clone();
    let summary_id = minutes["id"].as_str().unwrap().to_string();
    let doc_id = detail["activeDoc"]["id"].as_str().unwrap().to_string();
    let rev = minutes["revision"].as_u64().unwrap();
    let task_id = minutes["tasks"][0]["id"].as_str().unwrap().to_string();
    let speaker_id = detail["activeDoc"]["speakers"][0]["id"].as_str().unwrap().to_string();

    let edited = data(&call(
        &engine,
        "minutes.edit",
        json!({"summaryId": summary_id, "manualText": "人工补充：周五前完成寄出。", "expectedRevision": rev}),
        "ma-edit",
    ))
    .clone();
    assert!(edited["markdown"]
        .as_str()
        .unwrap_or("")
        .contains("人工补充：周五前完成寄出。"));
    let rev = edited["revision"].as_u64().unwrap();
    assert!(rev > minutes["revision"].as_u64().unwrap());
    let edited_id = edited["id"].as_str().unwrap().to_string();

    let owned = data(&call(
        &engine,
        "minutes.owner",
        json!({
            "summaryId": edited_id,
            "changes": [{"taskId": task_id, "operation": "set", "speakerIds": [speaker_id]}],
            "expectedRevision": rev
        }),
        "ma-owner",
    ))
    .clone();
    let task = owned["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["id"].as_str() == Some(task_id.as_str()))
        .unwrap()
        .clone();
    assert_eq!(task["ownerState"], "manual", "task: {task}");
    assert_eq!(task["owners"][0], "林晨", "task: {task}");
    assert!(owned["markdown"].as_str().unwrap_or("").contains("林晨"));
    let owned_id = owned["id"].as_str().unwrap().to_string();
    let findings = data(&call(
        &engine,
        "minutes.audit",
        json!({"summaryId": owned_id}),
        "ma-audit",
    ))
    .clone();
    assert!(findings.is_array(), "audit must be an array: {findings}");

    // Archive a copy and verify the managed Markdown is produced through the
    // same dispatch paths used by the settings UI.
    let archive_dir = lab.join("archive-out");
    std::fs::create_dir_all(&archive_dir).unwrap();
    let archive_grant = engine.register_grant(&archive_dir, "archive");
    let archived = data(&call(
        &engine,
        "archive.folder",
        json!({"folderGrant": archive_grant, "syncMeetingId": meeting_id}),
        "ma-archive-folder",
    ))
    .clone();
    eprintln!("archive.folder result: {}", serde_json::to_string_pretty(&archived).unwrap());
    assert_eq!(archived["status"], "synced", "archive result: {archived}");
    let files: Vec<_> = std::fs::read_dir(&archive_dir)
        .unwrap()
        .filter_map(|e| e.ok())
        .collect();
    assert!(files.iter().any(|f| f.file_name().to_string_lossy().ends_with(".md")));
    let synced = data(&call(
        &engine,
        "archive.sync",
        json!({"meetingId": meeting_id, "versionId": doc_id}),
        "ma-archive-sync",
    ))
    .clone();
    assert_eq!(synced["status"], "synced", "archive sync: {synced}");

    // Diagnostics bundle: only version/stage/error/anonymous counts, never
    // meeting titles, speaker names, transcript text, or paths.
    let diag_dir = lab.join("diagnostics-out");
    std::fs::create_dir_all(&diag_dir).unwrap();
    let diag_grant = engine.register_grant(&diag_dir, "diagnostics");
    let ack = data(&call(
        &engine,
        "diagnostics.export",
        json!({"folderGrant": diag_grant}),
        "ma-diagnostics",
    ))
    .clone();
    assert_eq!(ack["accepted"], true);
    let zip_path = std::fs::read_dir(&diag_dir)
        .unwrap()
        .filter_map(|e| e.ok())
        .find(|e| e.file_name().to_string_lossy().ends_with(".zip"))
        .expect("diagnostics zip");
    let file = std::fs::File::open(zip_path.path()).unwrap();
    let mut archive = zip::ZipArchive::new(file).unwrap();
    let mut names: Vec<String> = (0..archive.len())
        .map(|i| archive.by_index(i).unwrap().name().to_string())
        .collect();
    names.sort();
    assert_eq!(names, vec!["README.txt", "diagnostics.json"]);
    let mut content = String::new();
    use std::io::Read as _;
    archive
        .by_name("diagnostics.json")
        .unwrap()
        .read_to_string(&mut content)
        .unwrap();
    let parsed: Value = serde_json::from_str(&content).unwrap();
    assert_eq!(parsed["app"], "声迹");
    assert!(parsed["meetingCountsByStatus"].is_array());
    assert!(parsed["jobSummary"].is_array());
    for forbidden in ["新品设计评审", "林晨", "许宁", "随行音箱", "D:\\\\", "\\\\shengji"] {
        assert!(!content.contains(forbidden), "diagnostics leaked {forbidden}: {content}");
        assert!(
            !std::fs::read_to_string(diag_dir.join("README.txt")).unwrap_or_default().contains(forbidden)
        );
    }
}

#[test]
fn timeline_speaker_skill_and_mcp_config_dispatch() {
    let (engine, _lab) = make_engine("admin-ops");
    let grant = engine.register_grant(&fixtures().join("Mac-Example"), "migration");
    let preview = data(&call(
        &engine,
        "migration.run",
        json!({"folderGrant": grant, "preview": true}),
        "ao-preview",
    ))
    .clone();
    let _ = data(&call(
        &engine,
        "migration.run",
        json!({"folderGrant": grant, "preview": false, "token": preview["token"]}),
        "ao-confirm",
    ));
    let list = data(&call(&engine, "meeting.list", json!({"offset": 0, "limit": 10}), "ao-list")).clone();
    let meeting_id = list["items"][0]["id"].as_str().unwrap().to_string();
    let detail = data(&call(&engine, "meeting.open", json!({"meetingId": meeting_id}), "ao-open")).clone();
    let doc_id = detail["activeDoc"]["id"].as_str().unwrap().to_string();
    let doc_rev = detail["activeDoc"]["revision"].as_u64().unwrap();
    let entries = detail["timeline"].as_array().unwrap().clone();
    let note = entries.iter().find(|e| e["kind"] == "note").unwrap().clone();
    let note_id = note["id"].as_str().unwrap().to_string();
    let edited = data(&call(
        &engine,
        "timeline.edit",
        json!({"meetingId": meeting_id, "entryId": note_id, "text": "编辑后的笔记", "expectedRevision": note["revision"]}),
        "ao-note-edit",
    ))
    .clone();
    assert_eq!(edited["text"], "编辑后的笔记");
    assert!(edited["revision"].as_u64().unwrap() > note["revision"].as_u64().unwrap());
    let highlight = entries.iter().find(|e| e["kind"] == "highlight").unwrap().clone();
    let highlight_id = highlight["id"].as_str().unwrap().to_string();
    let removed = data(&call(
        &engine,
        "timeline.remove",
        json!({"meetingId": meeting_id, "entryId": highlight_id, "expectedRevision": highlight["revision"]}),
        "ao-hl-remove",
    ))
    .clone();
    assert!(removed["token"].is_string(), "undo: {removed}");
    let restored = data(&call(
        &engine,
        "timeline.undo",
        json!({"meetingId": meeting_id, "token": removed["token"]}),
        "ao-hl-undo",
    ))
    .clone();
    assert_eq!(restored["id"], highlight_id);
    let timeline = data(&call(&engine, "timeline.list", json!({"meetingId": meeting_id}), "ao-timeline")).clone();
    assert!(timeline
        .as_array()
        .unwrap()
        .iter()
        .any(|e| e["id"].as_str() == Some(highlight_id.as_str())));

    let speakers = detail["activeDoc"]["speakers"].as_array().unwrap().clone();
    let speaker_a = speakers[0]["id"].as_str().unwrap().to_string();
    let speaker_b = speakers[1]["id"].as_str().unwrap().to_string();
    let with_new = data(&call(
        &engine,
        "speaker.save",
        json!({"versionId": doc_id, "name": "新说话人", "expectedRevision": doc_rev}),
        "ao-speaker-new",
    ))
    .clone();
    let new_speaker = with_new["speakers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["name"] == "新说话人")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let after_remove = data(&call(
        &engine,
        "speaker.remove",
        json!({"versionId": doc_id, "speakerId": new_speaker}),
        "ao-speaker-remove",
    ))
    .clone();
    assert!(!after_remove["speakers"]
        .as_array()
        .unwrap()
        .iter()
        .any(|s| s["id"] == new_speaker));
    let merged = data(&call(
        &engine,
        "speaker.merge",
        json!({"versionId": doc_id, "from": speaker_b, "to": speaker_a, "confirm": true}),
        "ao-speaker-merge",
    ))
    .clone();
    let merged_speakers = merged["speakers"].as_array().unwrap();
    assert_eq!(merged_speakers.len(), 1, "speakers: {merged_speakers:?}");
    let after = data(&call(&engine, "meeting.open", json!({"meetingId": meeting_id}), "ao-open-2")).clone();
    let seg_count = after["timeline"].as_array().unwrap().len();
    assert!(seg_count >= 3);

    let skills = data(&call(&engine, "skill.list", json!({}), "ao-skills")).clone();
    let builtin_id = skills.as_array().unwrap()[0]["id"].as_str().unwrap().to_string();
    let saved = data(&call(
        &engine,
        "skill.save",
        json!({"name": "测试模板", "body": "## 会议目标\n\n- 测试"}),
        "ao-skill-save",
    ))
    .clone();
    let new_skill = saved["id"].as_str().unwrap().to_string();
    let activated = data(&call(&engine, "skill.activate", json!({"templateId": new_skill}), "ao-skill-activate")).clone();
    assert_eq!(activated["active"], true, "activate: {activated}");
    let _ = data(&call(&engine, "skill.activate", json!({"templateId": builtin_id}), "ao-skill-activate-2"));
    let removed_skill = data(&call(
        &engine,
        "skill.remove",
        json!({"templateId": new_skill, "confirm": true}),
        "ao-skill-remove",
    ))
    .clone();
    eprintln!("skill remove: {removed_skill}");
    let skills_after = data(&call(&engine, "skill.list", json!({}), "ao-skills-2")).clone();
    assert!(!skills_after.as_array().unwrap().iter().any(|s| s["id"] == new_skill));

    for (mode, server, flag) in [
        ("write", "shengji", "--meeting-mcp"),
        ("readonly", "shengji", "--read-only"),
        ("glossary", "shengji-glossary", "--glossary-mcp"),
    ] {
        let config = data(&call(&engine, "mcp.config", json!({"mode": mode}), "ao-mcp")).clone();
        let parsed: Value = serde_json::from_str(config.as_str().unwrap()).unwrap();
        let entry = &parsed["mcpServers"][server];
        assert!(!entry["command"].as_str().unwrap_or("").is_empty());
        assert!(entry["args"].as_array().unwrap().iter().any(|a| a == "--meeting-mcp") || mode == "glossary");
        assert!(entry["args"].as_array().unwrap().iter().any(|a| a == flag));
        assert!(!config.as_str().unwrap().contains("sk-"));
    }
}

#[test]
fn glossary_stage_review_and_learn_dispatch() {
    let (engine, lab) = make_engine("glossary-ops");
    let path = lab.join("terms.json");
    std::fs::write(
        &path,
        r#"[{"standard":"随行音箱","variants":["随行印象"],"aliases":["随行"],"category":"行业专业术语","policy":"review","note":"产品名"}]"#,
    )
    .unwrap();
    let grant = engine.register_grant(&path, "glossary");
    let batch = data(&call(&engine, "glossary.stage", json!({"fileGrant": grant}), "gl-stage")).clone();
    assert_eq!(batch["count"], 1, "batch: {batch}");
    let batch_id = batch["id"].as_str().unwrap().to_string();
    let applied = data(&call(
        &engine,
        "glossary.review",
        json!({"batchId": batch_id, "apply": true}),
        "gl-apply",
    ))
    .clone();
    let term = applied["terms"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["standard"] == "随行音箱")
        .unwrap_or_else(|| panic!("term not applied: {applied}"))
        .clone();
    let term_id = term["id"].as_str().unwrap().to_string();
    assert!(term["variants"].as_array().unwrap().iter().any(|v| v == "随行印象"));
    let learned = data(&call(
        &engine,
        "glossary.learn",
        json!({"termId": term_id, "alias": "随行", "confirmed": true}),
        "gl-learn",
    ))
    .clone();
    let term = learned["terms"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["id"].as_str() == Some(term_id.as_str()))
        .unwrap()
        .clone();
    assert!(
        term["confirmedAliases"].as_array().unwrap().iter().any(|a| a == "随行"),
        "term: {term}"
    );
    // A second review of the same batch must be rejected (idempotence guard).
    let again = call(
        &engine,
        "glossary.review",
        json!({"batchId": batch_id, "apply": true}),
        "gl-again",
    );
    assert!(!again["ok"].as_bool().unwrap(), "batch applied twice: {again}");
}

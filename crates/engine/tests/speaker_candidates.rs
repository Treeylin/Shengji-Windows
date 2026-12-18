//! SPK-08 voiceprint candidates: real speaker-embedding re-identification,
//! candidate review state, same-meeting sample exclusion and profile
//! uniqueness. The real-model tests are `#[ignore]`; run them with:
//!   scripts\cargo.cmd test -p shengji-engine --test speaker_candidates -- --ignored --test-threads=1 --nocapture
//!
//! Pure scoring/threshold/track-penalty/uniqueness rules are unit-tested in
//! `crates/engine/src/ops_voice.rs` (`voice_candidate_unit_tests`).

use rusqlite::params;
use serde_json::{json, Value};
use shengji_domain::Fault;
use shengji_domain::Track;
use shengji_engine::dispatch::dispatch;
use shengji_engine::ops_voice::{
    model_version, protect_vector, speaker_is_voice_candidate, SpeakerVoiceDecision,
};
use shengji_engine::service::{Engine, EngineConfig};
use shengji_engine::util::{any_active_doc, load_doc, load_meeting, load_segments, load_speakers};
use shengji_engine::worker;
use std::collections::HashMap;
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

fn call(engine: &Arc<Engine>, command: &str, payload: Value) -> Value {
    dispatch(
        engine,
        &json!({
            "apiVersion": 1,
            "command": command,
            "requestId": uuid::Uuid::new_v4().to_string(),
            "payload": payload,
        }),
    )
}

fn ok(v: &Value) -> &Value {
    if v.get("ok").and_then(|x| x.as_bool()) != Some(true) {
        panic!("dispatch failed: {v}");
    }
    v.get("data").unwrap()
}

fn import_mac(engine: &Arc<Engine>) -> String {
    let source = fixtures().join("Mac-Example");
    let grant = engine.register_grant(&source, "migration");
    let preview = ok(&call(
        engine,
        "migration.run",
        json!({"folderGrant": grant, "preview": true}),
    ))
    .clone();
    let _ = ok(&call(
        engine,
        "migration.run",
        json!({"folderGrant": grant, "preview": false, "token": preview["token"]}),
    ))
    .clone();
    let list = ok(&call(engine, "meeting.list", json!({"offset": 0, "limit": 25}))).clone();
    list["items"][0]["id"].as_str().unwrap().to_string()
}

fn open_meeting(engine: &Arc<Engine>, meeting_id: &str) -> Value {
    ok(&call(engine, "meeting.open", json!({"meetingId": meeting_id}))).clone()
}

fn active_doc(engine: &Arc<Engine>, meeting_id: &str) -> Value {
    open_meeting(engine, meeting_id)["activeDoc"].clone()
}

fn speakers(engine: &Arc<Engine>, meeting_id: &str) -> Vec<Value> {
    active_doc(engine, meeting_id)["speakers"]
        .as_array()
        .cloned()
        .unwrap_or_default()
}

fn segment_rows(engine: &Arc<Engine>, doc_id: &str) -> Vec<shengji_domain::Segment> {
    engine
        .store
        .read(|conn| load_segments(conn, doc_id))
        .unwrap()
}

fn segments(engine: &Arc<Engine>, version_id: &str) -> Vec<Value> {
    let page = ok(&call(
        engine,
        "text.range",
        json!({"versionId": version_id, "offset": 0, "limit": 500}),
    ))
    .clone();
    page["items"].as_array().cloned().unwrap_or_default()
}

fn sample_count(engine: &Arc<Engine>, profile_id: &str) -> i64 {
    engine
        .store
        .read(|conn| {
            conn.query_row(
                "SELECT count(*) FROM samples WHERE profile_id=?1",
                params![profile_id],
                |r| r.get(0),
            )
            .map_err(|e| Fault::new("DB", e.to_string()))
        })
        .unwrap()
}

fn profile_count(engine: &Arc<Engine>) -> i64 {
    engine
        .store
        .read(|conn| {
            conn.query_row("SELECT count(*) FROM profiles", [], |r| r.get(0))
                .map_err(|e| Fault::new("DB", e.to_string()))
        })
        .unwrap()
}

fn profile_model_version(engine: &Arc<Engine>, profile_id: &str) -> String {
    engine
        .store
        .read(|conn| {
            conn.query_row(
                "SELECT model_version FROM profiles WHERE id=?1",
                params![profile_id],
                |r| r.get(0),
            )
            .map_err(|e| Fault::new("DB", e.to_string()))
        })
        .unwrap()
}

fn insert_meeting_row(
    engine: &Arc<Engine>,
    id: &str,
    title: &str,
    source: &str,
    status: &str,
) {
    let now = shengji_domain::now_iso();
    engine
        .store
        .write(|conn| {
            conn.execute(
                "INSERT INTO meetings(id,title,manual_title,source,started_at,duration_ms,status,revision,extra_json)
                 VALUES(?1,?2,1,?3,?4,28000,?5,1,'{}')",
                params![id, title, source, now, status],
            )
            .map_err(|e| Fault::new("DB", e.to_string()))?;
            Ok(())
        })
        .unwrap();
}

/// Clones a meeting's audio and transcript into a new meeting whose speakers
/// are unconfirmed generic placeholders ("说话人 N"), keeping the original
/// speaker → voice assignment. Used to exercise candidates for a real voice
/// without reusing the same meeting's profile samples.
fn clone_meeting_generic(engine: &Arc<Engine>, source_meeting: &str) -> (String, String) {
    let (meeting, doc, source_speakers, source_segments) = engine
        .store
        .read(|conn| {
            let meeting = load_meeting(conn, source_meeting)?
                .ok_or_else(|| Fault::new("NOT_FOUND", "source meeting missing"))?;
            let (doc_id, _) = any_active_doc(conn, source_meeting)?
                .ok_or_else(|| Fault::new("NOT_FOUND", "source doc missing"))?;
            let doc = load_doc(conn, &doc_id)?
                .ok_or_else(|| Fault::new("NOT_FOUND", "source doc missing"))?;
            let speakers = load_speakers(conn, &doc_id)?;
            let segments = load_segments(conn, &doc_id)?;
            Ok((meeting, doc, speakers, segments))
        })
        .unwrap();
    let new_id = uuid::Uuid::new_v4().to_string();
    let doc_id = uuid::Uuid::new_v4().to_string();
    let dir = engine.store.meeting_dir(&new_id);
    std::fs::create_dir_all(&dir).unwrap();
    let mut track_rows: Vec<(String, i64)> = Vec::new();
    for track in ["microphone", "meeting"] {
        let parsed = Track::parse(track).unwrap();
        let source = engine.store.pcm_path(source_meeting, parsed);
        if source.exists() {
            let bytes = std::fs::read(&source).unwrap();
            std::fs::write(engine.store.pcm_path(&new_id, parsed), &bytes).unwrap();
            track_rows.push((track.to_string(), (bytes.len() / 2) as i64));
        }
    }
    let mut speaker_map: HashMap<String, String> = HashMap::new();
    let mut new_speakers: Vec<(String, String)> = Vec::new();
    for (index, speaker) in source_speakers.iter().enumerate() {
        let new_speaker = format!("sp-{}", index + 1);
        speaker_map.insert(speaker.id.clone(), new_speaker.clone());
        new_speakers.push((new_speaker, format!("说话人 {}", index + 1)));
    }
    let now = shengji_domain::now_iso();
    let title = format!("候选测试-{}", &new_id[..8]);
    engine
        .store
        .tx(|tx| {
            tx.execute(
                "INSERT INTO meetings(id,title,manual_title,source,started_at,duration_ms,status,revision,extra_json)
                 VALUES(?1,?2,1,'imported',?3,?4,'complete',1,'{}')",
                params![new_id, title, now, meeting.duration_ms],
            )
            .map_err(|e| Fault::new("DB", e.to_string()))?;
            for (track, frames) in &track_rows {
                tx.execute(
                    "INSERT INTO tracks(meeting_id,track,path,sample_rate,channels,frames,sha256,origin_offset)
                     VALUES(?1,?2,?3,48000,1,?4,NULL,0)",
                    params![new_id, track, format!("Meetings/{new_id}/{track}.pcm"), frames],
                )
                .map_err(|e| Fault::new("DB", e.to_string()))?;
            }
            tx.execute(
                "INSERT INTO docs(id,meeting_id,model,revision,created_at,parent_id,active,input_hash)
                 VALUES(?1,?2,?3,1,?4,NULL,1,?5)",
                params![
                    doc_id,
                    new_id,
                    doc.model.as_str(),
                    now,
                    format!("candidate-clone-{}", &new_id[..8])
                ],
            )
            .map_err(|e| Fault::new("DB", e.to_string()))?;
            for (id, name) in &new_speakers {
                tx.execute(
                    "INSERT INTO speakers(doc_id,id,name,confirmed,match_state,profile_id)
                     VALUES(?1,?2,?3,0,NULL,NULL)",
                    params![doc_id, id, name],
                )
                .map_err(|e| Fault::new("DB", e.to_string()))?;
            }
            for seg in &source_segments {
                let mapped = seg
                    .speaker_id
                    .as_ref()
                    .and_then(|id| speaker_map.get(id))
                    .cloned();
                tx.execute(
                    "INSERT INTO segments(doc_id,id,ordinal,track,start_ms,end_ms,raw,speaker_id,manual_text,speaker_override,needs_review,possible_echo,duplicate,restored,details_json)
                     VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,'{}')",
                    params![
                        doc_id,
                        seg.id,
                        seg.ordinal,
                        seg.track.as_str(),
                        seg.start_ms,
                        seg.end_ms,
                        seg.raw,
                        mapped,
                        seg.manual_text,
                        seg.speaker_override as i64,
                        seg.needs_review as i64,
                        seg.possible_echo as i64,
                        seg.hidden_echo as i64,
                        seg.restored as i64
                    ],
                )
                .map_err(|e| Fault::new("DB", e.to_string()))?;
            }
            Ok(())
        })
        .expect("clone meeting");
    (new_id, doc_id)
}

fn learn_profile(engine: &Arc<Engine>, version_id: &str, speaker_id: &str) -> String {
    let consent = ok(&call(
        engine,
        "consent.issue",
        json!({"purpose": "voice", "target": "voiceprint", "scope": "voice candidate test"}),
    ))
    .clone();
    let consent_id = consent.as_str().unwrap().to_string();
    let profile = ok(&call(
        engine,
        "voice.learn",
        json!({"versionId": version_id, "speakerId": speaker_id, "consentId": consent_id}),
    ))
    .clone();
    assert!(
        profile["sampleCount"].as_u64().unwrap_or(0) >= 1,
        "voice.learn returned no samples: {profile}"
    );
    profile["id"].as_str().unwrap().to_string()
}

fn reidentify(engine: &Arc<Engine>, meeting_id: &str, doc_id: &str) -> Value {
    let job = ok(&call(
        engine,
        "speaker.reidentify",
        json!({"meetingId": meeting_id, "versionId": doc_id}),
    ))
    .clone();
    let job_id = job["id"].as_str().unwrap().to_string();
    worker::run_job(engine, &job_id).expect("reidentify worker");
    let jobs = ok(&call(engine, "jobs.get", json!({"meetingId": meeting_id}))).clone();
    let done = jobs
        .as_array()
        .unwrap()
        .iter()
        .find(|j| j["id"] == job_id)
        .unwrap_or_else(|| panic!("reidentify job missing: {jobs}"))
        .clone();
    assert_eq!(done["stage"], "complete", "reidentify job: {done}");
    done
}

fn import_audio(engine: &Arc<Engine>, path: &PathBuf, mode: &str) -> (String, String) {
    let grant = engine.register_grant(path, "audio");
    let job = ok(&call(
        engine,
        "meeting.import",
        json!({"fileGrant": grant, "mode": mode}),
    ))
    .clone();
    let meeting_id = job["meetingId"].as_str().unwrap().to_string();
    let job_id = job["id"].as_str().unwrap().to_string();
    worker::run_job(engine, &job_id).expect("import worker");
    let jobs = ok(&call(engine, "jobs.get", json!({"meetingId": meeting_id}))).clone();
    let done = jobs
        .as_array()
        .unwrap()
        .iter()
        .find(|j| j["id"] == job_id)
        .unwrap_or_else(|| panic!("import job missing: {jobs}"))
        .clone();
    assert_eq!(done["stage"], "complete", "import job: {done}");
    (meeting_id, job_id)
}

fn candidate_speakers(engine: &Arc<Engine>, meeting_id: &str) -> Vec<Value> {
    speakers(engine, meeting_id)
        .into_iter()
        .filter(|s| s["match"] == "candidate")
        .collect()
}

fn speaker_of_text(engine: &Arc<Engine>, doc_id: &str, needle: &str) -> (String, String) {
    let seg = segments(engine, doc_id)
        .into_iter()
        .find(|s| s["raw"].as_str().unwrap_or("").contains(needle))
        .unwrap_or_else(|| panic!("segment containing {needle} not found"));
    (
        seg["speakerId"].as_str().unwrap_or("").to_string(),
        seg["id"].as_str().unwrap_or("").to_string(),
    )
}

/// Keeps only the segments whose raw text contains the given needles, marks
/// them as manual speaker overrides (so re-diarization preserves the
/// assignment) and assigns the requested speaker. This lets tests build
/// deterministic voice/variant layouts from the real fixture audio.
fn keep_overrides(engine: &Arc<Engine>, doc_id: &str, assignments: &[(&str, &str)]) {
    let all = segments(engine, doc_id);
    engine
        .store
        .write(|conn| {
            for seg in &all {
                let id = seg["id"].as_str().unwrap();
                let raw = seg["raw"].as_str().unwrap_or("");
                if let Some((_, speaker_id)) = assignments
                    .iter()
                    .find(|(needle, _)| raw.contains(needle))
                {
                    conn.execute(
                        "UPDATE segments SET speaker_id=?1, speaker_override=1 WHERE doc_id=?2 AND id=?3",
                        params![speaker_id, doc_id, id],
                    )
                    .map_err(|e| Fault::new("DB", e.to_string()))?;
                } else {
                    conn.execute(
                        "DELETE FROM segments WHERE doc_id=?1 AND id=?2",
                        params![doc_id, id],
                    )
                    .map_err(|e| Fault::new("DB", e.to_string()))?;
                }
            }
            Ok(())
        })
        .expect("keep overrides");
}

fn decision_for<'a>(
    decisions: &'a [SpeakerVoiceDecision],
    speaker_id: &str,
) -> &'a SpeakerVoiceDecision {
    decisions
        .iter()
        .find(|d| d.speaker_id == speaker_id)
        .unwrap_or_else(|| panic!("no decision for {speaker_id}: {decisions:?}"))
}

fn print_decisions(decisions: &[SpeakerVoiceDecision]) {
    for d in decisions {
        match (&d.top, &d.candidate) {
            (Some(top), Some(c)) => eprintln!(
                "candidate decision: speaker={} queries={} top_profile={} avg={:.4} min={:.4} lead={:.4} => CANDIDATE {}",
                d.speaker_id, d.query_count, top.profile_id, top.average, top.min_query, top.lead, c.profile_id
            ),
            (Some(top), None) => eprintln!(
                "candidate decision: speaker={} queries={} top_profile={} avg={:.4} min={:.4} lead={:.4} => no candidate",
                d.speaker_id, d.query_count, top.profile_id, top.average, top.min_query, top.lead
            ),
            (None, _) => eprintln!(
                "candidate decision: speaker={} queries={} => no profile evidence (same-meeting samples excluded or no compatible profile)",
                d.speaker_id, d.query_count
            ),
        }
    }
}

fn insert_profile_copy(
    engine: &Arc<Engine>,
    source_profile: &str,
    new_id: &str,
    new_name: &str,
    new_origin: &str,
    override_model_version: Option<&str>,
) {
    let model = override_model_version
        .map(|s| s.to_string())
        .unwrap_or_else(|| profile_model_version(engine, source_profile));
    let now = shengji_domain::now_iso();
    engine
        .store
        .write(|conn| {
            conn.execute(
                "INSERT INTO profiles(id,name,model_version,verified,consent_at) VALUES(?1,?2,?3,0,?4)",
                params![new_id, new_name, model, now],
            )
            .map_err(|e| Fault::new("DB", e.to_string()))?;
            conn.execute(
                "INSERT INTO samples(id,profile_id,origin_id,track,start_frame,end_frame,protected_vector,quality)
                 SELECT 'copy-' || lower(hex(randomblob(16))),?1,?2,track,start_frame,end_frame,protected_vector,quality
                 FROM samples WHERE profile_id=?3",
                params![new_id, new_origin, source_profile],
            )
            .map_err(|e| Fault::new("DB", e.to_string()))?;
            Ok(())
        })
        .expect("insert profile copy");
}

// ---------------------------------------------------------------------------
// Fast tests (no real embedding model needed)
// ---------------------------------------------------------------------------

/// Engine helper: stale candidate rows are clearable without loading the model
/// when no profile is compatible; confirmed/manual/rejected speakers are never
/// returned as eligible decisions.
#[test]
fn voice_candidate_decisions_clear_stale_candidates_without_compatible_profiles() {
    let (engine, _lab) = make_engine("voice-candidates-fast");
    let meeting_id = uuid::Uuid::new_v4().to_string();
    let doc_id = uuid::Uuid::new_v4().to_string();
    insert_meeting_row(&engine, &meeting_id, "候选快测", "room", "complete");
    let now = shengji_domain::now_iso();
    engine
        .store
        .write(|conn| {
            conn.execute(
                "INSERT INTO docs(id,meeting_id,model,revision,created_at,parent_id,active,input_hash) VALUES(?1,?2,'senseVoice',1,?3,NULL,1,'fast')",
                params![doc_id, meeting_id, now],
            )
            .map_err(|e| Fault::new("DB", e.to_string()))?;
            for (id, name, confirmed, state, profile) in [
                ("sp-1", "说话人 1", 0i64, Some("candidate"), Some("ghost-profile")),
                ("sp-2", "林晨", 1, Some("manual"), Some("p-manual")),
                ("sp-3", "说话人 3", 0, Some("rejected"), None),
                ("sp-4", "说话人 4", 0, None, None),
            ] {
                conn.execute(
                    "INSERT INTO speakers(doc_id,id,name,confirmed,match_state,profile_id) VALUES(?1,?2,?3,?4,?5,?6)",
                    params![doc_id, id, name, confirmed, state, profile],
                )
                .map_err(|e| Fault::new("DB", e.to_string()))?;
            }
            // A profile recorded with another embedding model must be ignored.
            conn.execute(
                "INSERT INTO profiles(id,name,model_version,verified,consent_at) VALUES('p-old','旧模型',?1,0,?2)",
                params!["not-the-current-model", now],
            )
            .map_err(|e| Fault::new("DB", e.to_string()))?;
            conn.execute(
                "INSERT INTO samples(id,profile_id,origin_id,track,start_frame,end_frame,protected_vector,quality) VALUES('s-old','p-old','other', 'meeting',0,1000,X'0102',0.0)",
                [],
            )
            .map_err(|e| Fault::new("DB", e.to_string()))?;
            Ok(())
        })
        .unwrap();
    let speakers = speaker_rows(&engine, &doc_id);
    let decisions = engine
        .voice_candidate_decisions(&meeting_id, &speakers, &[])
        .expect("decisions");
    let ids: Vec<&str> = decisions.iter().map(|d| d.speaker_id.as_str()).collect();
    assert_eq!(ids, vec!["sp-1", "sp-4"], "only unconfirmed/non-rejected/non-manual speakers are eligible");
    for decision in &decisions {
        assert!(decision.candidate.is_none(), "no compatible profile: {decision:?}");
        assert!(decision.top.is_none());
        assert_eq!(decision.query_count, 0);
    }
    // Eligibility helper mirrors the SQL state above.
    for speaker in &speakers {
        let expected = !speaker.confirmed
            && matches!(speaker.r#match.as_deref(), None | Some("candidate"));
        assert_eq!(speaker_is_voice_candidate(speaker), expected, "{speaker:?}");
    }
    eprintln!("fast candidate evidence: eligible={ids:?}; stale candidate gets None decision; old-model profile ignored without loading the model");
}

fn speaker_rows(engine: &Arc<Engine>, doc_id: &str) -> Vec<shengji_domain::Speaker> {
    engine
        .store
        .read(|conn| load_speakers(conn, doc_id))
        .unwrap()
}

// ---------------------------------------------------------------------------
// Real-model tests (ignored)
// ---------------------------------------------------------------------------

/// End-to-end: a profile learned from meeting A yields exactly one candidate in
/// the cloned meeting B (cross-meeting evidence), without renaming or
/// confirming; reruns keep it, rejection survives reruns, and removing the
/// profile clears the stale candidate.
#[test]
#[ignore = "runs the real speaker embedding/diarization models on the Mac fixture"]
fn voice_candidates_cross_meeting_match_rerun_and_reject() {
    let (engine, _lab) = make_engine("voice-candidates-e2e");
    let meeting_a = import_mac(&engine);
    let detail_a = open_meeting(&engine, &meeting_a);
    let doc_a = detail_a["activeDoc"]["id"].as_str().unwrap().to_string();
    let lin_a = detail_a["activeDoc"]["speakers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["name"] == "林晨")
        .expect("林晨 speaker")["id"]
        .as_str()
        .unwrap()
        .to_string();
    let (meeting_b, doc_b) = clone_meeting_generic(&engine, &meeting_a);
    assert_ne!(meeting_b, meeting_a);
    assert!(active_doc(&engine, &meeting_b)["speakers"]
        .as_array()
        .unwrap()
        .iter()
        .all(|s| s["confirmed"] == false && s["match"].is_null()));

    // No profiles yet: re-identification must not invent candidates.
    reidentify(&engine, &meeting_b, &doc_b);
    assert!(
        candidate_speakers(&engine, &meeting_b).is_empty(),
        "no profile exists yet: {:?}",
        speakers(&engine, &meeting_b)
    );

    // Learn 林晨's voiceprint from meeting A (samples are tagged origin=A).
    let profile_lin = learn_profile(&engine, &doc_a, &lin_a);
    let samples_before = sample_count(&engine, &profile_lin);
    let profiles_before = profile_count(&engine);
    assert!(samples_before >= 2, "fixture 林晨 should yield >=2 clips, got {samples_before}");

    // Adding an incompatible-model profile and a wrong-dimension profile must
    // not disturb matching (they would otherwise tie with the real 林晨 profile).
    insert_profile_copy(
        &engine,
        &profile_lin,
        "p-old-model",
        "旧模型林晨",
        &meeting_a,
        Some("deadbeef-old-model"),
    );
    let wrong_dim = protect_vector(&[1.0f32, 0.0, 0.0, 0.0]).unwrap();
    engine
        .store
        .write(|conn| {
            conn.execute(
                "INSERT INTO profiles(id,name,model_version,verified,consent_at) VALUES('p-wrong-dim','错误维度',?1,0,?2)",
                params![model_version(&engine.resources), shengji_domain::now_iso()],
            )
            .map_err(|e| Fault::new("DB", e.to_string()))?;
            conn.execute(
                "INSERT INTO samples(id,profile_id,origin_id,track,start_frame,end_frame,protected_vector,quality) VALUES('s-wrong-dim','p-wrong-dim',?1,'meeting',0,48000,?2,0.0)",
                params![meeting_a, wrong_dim],
            )
            .map_err(|e| Fault::new("DB", e.to_string()))?;
            Ok(())
        })
        .unwrap();

    // Re-identify B: the 林晨-voice speaker must become a candidate for the
    // real profile (not for the incompatible copies), with the generic name
    // and confirmed=false preserved.
    reidentify(&engine, &meeting_b, &doc_b);
    let found = candidate_speakers(&engine, &meeting_b);
    assert_eq!(found.len(), 1, "expected one candidate: {found:?}");
    let candidate = &found[0];
    let candidate_id = candidate["id"].as_str().unwrap().to_string();
    assert_eq!(candidate["profileId"], profile_lin, "candidate profile: {candidate}");
    assert_eq!(candidate["confirmed"], false, "candidate must stay unconfirmed: {candidate}");
    assert!(
        candidate["name"].as_str().unwrap_or("").starts_with("说话人 "),
        "candidate must keep the generic name: {candidate}"
    );
    let (lin_voice_speaker, _) = speaker_of_text(&engine, &doc_b, "这批样机，许宁负责，周五寄出。");
    assert_eq!(
        lin_voice_speaker, candidate_id,
        "the candidate must be the speaker holding 林晨's voice"
    );
    let (xu_voice_speaker, _) = speaker_of_text(&engine, &doc_b, "好，我先确认一下地址。");
    assert_ne!(xu_voice_speaker, candidate_id, "许宁's voice must not be the 林晨 candidate");
    assert_eq!(sample_count(&engine, &profile_lin), samples_before, "matching must not learn samples");
    assert_eq!(profile_count(&engine), profiles_before + 2, "only test-inserted profiles were added");

    // Diagnostics: actual similarity/threshold values for the candidate speaker.
    let active = active_doc(&engine, &meeting_b);
    let active_speakers = speaker_rows(&engine, &doc_b);
    let active_segments = segment_rows(&engine, &doc_b);
    let decisions = engine
        .voice_candidate_decisions(&meeting_b, &active_speakers, &active_segments)
        .expect("decisions");
    print_decisions(&decisions);
    let decision = decision_for(&decisions, &candidate_id);
    let top = decision.top.as_ref().expect("top score for candidate");
    assert_eq!(top.profile_id, profile_lin, "top profile: {top:?}");
    assert!(top.average >= 0.66, "average below candidate gate: {top:?}");
    assert!(top.min_query >= 0.60, "min query below gate: {top:?}");
    assert!(top.lead >= 0.06, "lead below gate: {top:?}");
    assert!(decision.query_count >= 1, "candidate queries: {decision:?}");
    let _ = active;

    // Rerun: candidate is updated (not duplicated) and still points at the
    // same profile; samples unchanged.
    reidentify(&engine, &meeting_b, &doc_b);
    let again = candidate_speakers(&engine, &meeting_b);
    assert_eq!(again.len(), 1, "rerun candidates: {again:?}");
    assert_eq!(again[0]["profileId"], profile_lin);
    assert_eq!(sample_count(&engine, &profile_lin), samples_before);

    // Reject the candidate: name/generic and confirmed stay, match becomes
    // rejected and profileId is cleared.
    let reviewed = ok(&call(
        &engine,
        "voice.review",
        json!({
            "versionId": doc_b,
            "speakerId": candidate_id,
            "profileId": profile_lin,
            "accept": false
        }),
    ))
    .clone();
    assert!(!reviewed["speakers"].is_null());
    let rejected = speakers(&engine, &meeting_b)
        .into_iter()
        .find(|s| s["id"] == candidate_id)
        .unwrap();
    assert_eq!(rejected["match"], "rejected", "rejected speaker: {rejected}");
    assert!(rejected["profileId"].is_null());
    assert_eq!(rejected["confirmed"], false);
    assert!(rejected["name"].as_str().unwrap_or("").starts_with("说话人 "));

    // Re-running reidentify must not overwrite the rejected state.
    reidentify(&engine, &meeting_b, &doc_b);
    let after_reject = speakers(&engine, &meeting_b)
        .into_iter()
        .find(|s| s["id"] == candidate_id)
        .unwrap();
    assert_eq!(after_reject["match"], "rejected", "rejected must survive rerun: {after_reject}");
    assert!(after_reject["profileId"].is_null());
    assert!(
        candidate_speakers(&engine, &meeting_b).is_empty(),
        "no candidate should be re-added after rejection: {:?}",
        speakers(&engine, &meeting_b)
    );
    assert_eq!(sample_count(&engine, &profile_lin), samples_before);

    // Forgetting the profile clears a stale candidate on the next rerun.
    let (meeting_c, doc_c) = clone_meeting_generic(&engine, &meeting_a);
    reidentify(&engine, &meeting_c, &doc_c);
    let c_candidate = candidate_speakers(&engine, &meeting_c);
    assert_eq!(c_candidate.len(), 1);
    let c_candidate_id = c_candidate[0]["id"].as_str().unwrap().to_string();
    let _ = ok(&call(
        &engine,
        "voice.forget",
        json!({"profileId": profile_lin, "confirm": true}),
    ))
    .clone();
    reidentify(&engine, &meeting_c, &doc_c);
    let cleared = speakers(&engine, &meeting_c)
        .into_iter()
        .find(|s| s["id"] == c_candidate_id)
        .unwrap();
    assert!(
        cleared["match"].is_null(),
        "stale candidate must be cleared when its profile is gone: {cleared}"
    );
    assert!(cleared["profileId"].is_null(), "{cleared}");
    assert!(candidate_speakers(&engine, &meeting_c).is_empty());
    eprintln!("SPK-08 e2e evidence: candidate profile={profile_lin} avg/min/lead above gates; rerun updates; reject preserved; forgotten profile clears stale candidate; no samples learned");
}

/// Confirmation via `voice.review(accept=true)` keeps the existing identity
/// behaviour (name/confirmed/manual/profile_id), adds no samples, and a rerun
/// never turns the confirmed speaker back into a candidate.
#[test]
#[ignore = "runs the real speaker embedding/diarization models on the Mac fixture"]
fn voice_candidates_confirm_keeps_identity_and_does_not_learn_samples() {
    let (engine, _lab) = make_engine("voice-candidates-confirm");
    let meeting_a = import_mac(&engine);
    let detail_a = open_meeting(&engine, &meeting_a);
    let doc_a = detail_a["activeDoc"]["id"].as_str().unwrap().to_string();
    let lin_a = detail_a["activeDoc"]["speakers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["name"] == "林晨")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let profile_lin = learn_profile(&engine, &doc_a, &lin_a);
    let samples_before = sample_count(&engine, &profile_lin);
    let (meeting_b, doc_b) = clone_meeting_generic(&engine, &meeting_a);
    reidentify(&engine, &meeting_b, &doc_b);
    let candidates = candidate_speakers(&engine, &meeting_b);
    assert_eq!(candidates.len(), 1, "candidates: {candidates:?}");
    let candidate_id = candidates[0]["id"].as_str().unwrap().to_string();
    assert_eq!(candidates[0]["profileId"], profile_lin);

    let confirmed = ok(&call(
        &engine,
        "voice.review",
        json!({
            "versionId": doc_b,
            "speakerId": candidate_id,
            "profileId": profile_lin,
            "accept": true
        }),
    ))
    .clone();
    assert_eq!(confirmed["id"], doc_b);
    let row = speakers(&engine, &meeting_b)
        .into_iter()
        .find(|s| s["id"] == candidate_id)
        .unwrap();
    assert_eq!(row["name"], "林晨", "confirmed name: {row}");
    assert_eq!(row["confirmed"], true, "confirmed flag: {row}");
    assert_eq!(row["match"], "manual", "confirmed match state: {row}");
    assert_eq!(row["profileId"], profile_lin, "confirmed profile: {row}");
    assert_eq!(
        sample_count(&engine, &profile_lin),
        samples_before,
        "voice.review must not write samples without a consent-backed learn"
    );

    // A manual single-segment reassignment must also survive re-identification.
    let (_, xu_voice_seg) = speaker_of_text(&engine, &doc_b, "好，我先确认一下地址。");
    let target_speaker = speaker_of_text(&engine, &doc_b, "中间这款，看着更柔和。").0;
    let _ = ok(&call(
        &engine,
        "speaker.assign",
        json!({"versionId": doc_b, "segmentIds": [xu_voice_seg], "speakerId": target_speaker}),
    ))
    .clone();
    let assigned = segments(&engine, &doc_b)
        .into_iter()
        .find(|s| s["raw"].as_str().unwrap_or("").contains("好，我先确认一下地址。"))
        .unwrap();
    assert_eq!(assigned["speakerId"], target_speaker);
    assert_eq!(assigned["speakerOverride"], true);

    // Rerun: confirmed identity preserved, manual override preserved, no
    // candidate for the confirmed speaker, no new samples.
    reidentify(&engine, &meeting_b, &doc_b);
    let after = speakers(&engine, &meeting_b)
        .into_iter()
        .find(|s| s["id"] == candidate_id)
        .unwrap();
    assert_eq!(after["name"], "林晨", "confirmed name after rerun: {after}");
    assert_eq!(after["confirmed"], true);
    assert_eq!(after["match"], "manual");
    assert_eq!(after["profileId"], profile_lin);
    assert!(
        !candidate_speakers(&engine, &meeting_b)
            .iter()
            .any(|s| s["id"] == candidate_id),
        "confirmed speaker must not become a candidate again: {after}"
    );
    let override_after = segments(&engine, &doc_b)
        .into_iter()
        .find(|s| s["raw"].as_str().unwrap_or("").contains("好，我先确认一下地址。"))
        .unwrap();
    assert_eq!(
        override_after["speakerId"], target_speaker,
        "manual speaker override must survive re-identification"
    );
    assert_eq!(sample_count(&engine, &profile_lin), samples_before);
    eprintln!("SPK-08 confirm evidence: voice.review accept -> name/confirmed/manual/profile kept, no samples added, rerun preserves confirmed + manual override");
}

/// Same-meeting self-proof exclusion: a profile learned inside meeting D is
/// ignored for questions from D, while a copy with the same vectors but a
/// different origin matches (positive control).
#[test]
#[ignore = "runs the real speaker embedding/diarization models on the Mac fixture"]
fn voice_candidates_exclude_same_meeting_samples() {
    let (engine, _lab) = make_engine("voice-candidates-same-meeting");
    let meeting_a = import_mac(&engine);
    let (meeting_d, doc_d) = clone_meeting_generic(&engine, &meeting_a);
    // Keep only 林晨's three eligible utterances: two on generic sp-1, one on
    // generic sp-2. Speaker overrides make re-diarization keep this layout.
    keep_overrides(
        &engine,
        &doc_d,
        &[
            ("夜间模式下，指示灯亮度降低一半。", "sp-1"),
            ("这批样机，许宁负责，周五寄出。", "sp-1"),
            ("大家一致同意，夜间亮度降低一半。", "sp-2"),
        ],
    );
    // Confirm sp-1 (so voice.learn is allowed) and learn from D itself.
    let _ = ok(&call(
        &engine,
        "speaker.save",
        json!({"versionId": doc_d, "speakerId": "sp-1", "name": "林晨"}),
    ))
    .clone();
    let profile_d = learn_profile(&engine, &doc_d, "sp-1");
    let origin: String = engine
        .store
        .read(|conn| {
            conn.query_row(
                "SELECT origin_id FROM samples WHERE profile_id=?1 LIMIT 1",
                params![profile_d],
                |r| r.get(0),
            )
            .map_err(|e| Fault::new("DB", e.to_string()))
        })
        .unwrap();
    assert_eq!(origin, meeting_d, "learned samples belong to meeting D");
    let samples_before = sample_count(&engine, &profile_d);

    // sp-2 is unconfirmed and holds 林晨's voice, but every sample of
    // profile_d comes from D -> no candidate.
    reidentify(&engine, &meeting_d, &doc_d);
    let sp2 = speakers(&engine, &meeting_d)
        .into_iter()
        .find(|s| s["id"] == "sp-2")
        .unwrap();
    assert!(sp2["match"].is_null(), "same-meeting samples must not self-prove: {sp2}");
    assert!(sp2["profileId"].is_null(), "{sp2}");
    let active_speakers = speaker_rows(&engine, &doc_d);
    let active_segments = segment_rows(&engine, &doc_d);
    let decisions = engine
        .voice_candidate_decisions(&meeting_d, &active_speakers, &active_segments)
        .expect("decisions");
    print_decisions(&decisions);
    let sp2_decision = decision_for(&decisions, "sp-2");
    assert!(
        sp2_decision.top.is_none() && sp2_decision.candidate.is_none(),
        "no cross-meeting evidence should remain: {sp2_decision:?}"
    );

    // Positive control: the same vectors under another origin are eligible and
    // make sp-2 a candidate.
    insert_profile_copy(
        &engine,
        &profile_d,
        "p-other-origin",
        "外部林晨",
        "another-meeting",
        None,
    );
    reidentify(&engine, &meeting_d, &doc_d);
    let sp2 = speakers(&engine, &meeting_d)
        .into_iter()
        .find(|s| s["id"] == "sp-2")
        .unwrap();
    assert_eq!(sp2["match"], "candidate", "positive control candidate: {sp2}");
    assert_eq!(sp2["profileId"], "p-other-origin", "positive control profile: {sp2}");
    assert_eq!(sp2["confirmed"], false);
    assert!(sp2["name"].as_str().unwrap_or("").starts_with("说话人 "));
    assert_eq!(sample_count(&engine, &profile_d), samples_before);
    eprintln!("SPK-08 same-meeting evidence: same-meeting samples excluded (top=None); other-origin copy yields candidate p-other-origin");
}

/// Two candidate speakers matching the same profile are both dropped; once
/// only one voice remains, the single unique hit is accepted. Incompatible
/// profiles are skipped and do not create a tie.
#[test]
#[ignore = "runs the real speaker embedding/diarization models on the Mac fixture"]
fn voice_candidates_drop_duplicate_profile_hits() {
    let (engine, _lab) = make_engine("voice-candidates-unique");
    let meeting_a = import_mac(&engine);
    let detail_a = open_meeting(&engine, &meeting_a);
    let doc_a = detail_a["activeDoc"]["id"].as_str().unwrap().to_string();
    let lin_a = detail_a["activeDoc"]["speakers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["name"] == "林晨")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let profile_lin = learn_profile(&engine, &doc_a, &lin_a);
    let (meeting_e, doc_e) = clone_meeting_generic(&engine, &meeting_a);
    // Both generic speakers hold 林晨's voice (2 clips on sp-1, 1 clip on sp-2).
    keep_overrides(
        &engine,
        &doc_e,
        &[
            ("夜间模式下，指示灯亮度降低一半。", "sp-1"),
            ("这批样机，许宁负责，周五寄出。", "sp-1"),
            ("大家一致同意，夜间亮度降低一半。", "sp-2"),
        ],
    );
    insert_profile_copy(
        &engine,
        &profile_lin,
        "p-old-model",
        "旧模型林晨",
        &meeting_a,
        Some("deadbeef-old-model"),
    );
    let wrong_dim = protect_vector(&[1.0f32, 0.0, 0.0, 0.0]).unwrap();
    engine
        .store
        .write(|conn| {
            conn.execute(
                "INSERT INTO profiles(id,name,model_version,verified,consent_at) VALUES('p-wrong-dim','错误维度',?1,0,?2)",
                params![model_version(&engine.resources), shengji_domain::now_iso()],
            )
            .map_err(|e| Fault::new("DB", e.to_string()))?;
            conn.execute(
                "INSERT INTO samples(id,profile_id,origin_id,track,start_frame,end_frame,protected_vector,quality) VALUES('s-wrong-dim','p-wrong-dim',?1,'meeting',0,48000,?2,0.0)",
                params![meeting_a, wrong_dim],
            )
            .map_err(|e| Fault::new("DB", e.to_string()))?;
            Ok(())
        })
        .unwrap();
    reidentify(&engine, &meeting_e, &doc_e);
    assert!(
        candidate_speakers(&engine, &meeting_e).is_empty(),
        "two speakers hitting one profile must both be dropped: {:?}",
        speakers(&engine, &meeting_e)
    );
    let active_speakers = speaker_rows(&engine, &doc_e);
    let active_segments = segment_rows(&engine, &doc_e);
    let decisions = engine
        .voice_candidate_decisions(&meeting_e, &active_speakers, &active_segments)
        .expect("decisions");
    print_decisions(&decisions);
    for speaker_id in ["sp-1", "sp-2"] {
        let decision = decision_for(&decisions, speaker_id);
        let top = decision.top.as_ref().unwrap_or_else(|| panic!("no top score for {speaker_id}: {decision:?}"));
        assert_eq!(top.profile_id, profile_lin, "top profile for {speaker_id}: {top:?}");
        assert!(top.average >= 0.66, "score should comfortably pass: {top:?}");
        assert!(top.min_query >= 0.60, "{top:?}");
        assert!(top.lead >= 0.06, "{top:?}");
        assert!(
            decision.candidate.is_none(),
            "unique-profile rule must drop {speaker_id}: {decision:?}"
        );
    }

    // Positive control: remove the second copy's only utterance; now sp-1 is
    // the unique hit and becomes a candidate for the real profile.
    engine
        .store
        .write(|conn| {
            conn.execute(
                "DELETE FROM segments WHERE doc_id=?1 AND speaker_id='sp-2'",
                params![doc_e],
            )
            .map_err(|e| Fault::new("DB", e.to_string()))?;
            Ok(())
        })
        .unwrap();
    reidentify(&engine, &meeting_e, &doc_e);
    let found = candidate_speakers(&engine, &meeting_e);
    assert_eq!(found.len(), 1, "unique hit should become candidate: {found:?}");
    assert_eq!(found[0]["id"], "sp-1", "candidate: {found:?}");
    assert_eq!(found[0]["profileId"], profile_lin, "candidate profile: {found:?}");
    eprintln!("SPK-08 unique evidence: both speakers matched {profile_lin} and were dropped; single remaining voice becomes candidate; incompatible copies skipped");
}

/// Initial transcription path: importing `fixtures/review.wav` with a profile
/// learned from the Mac fixture must produce a candidate during the
/// localSpeakers stage (after echo/diarization, same helper as reidentify).
/// The query clips come from a mixed microphone track while the profile samples
/// are meeting-track clips, so this also exercises the 0.05 cross-track
/// penalty and yields non-trivial (non-1.0) similarity.
#[test]
#[ignore = "runs real SenseVoice + speaker models on fixtures/review.wav"]
fn voice_candidates_initial_transcription_matches_cross_meeting_profile() {
    let (engine, _lab) = make_engine("voice-candidates-initial");
    let meeting_a = import_mac(&engine);
    let detail_a = open_meeting(&engine, &meeting_a);
    let doc_a = detail_a["activeDoc"]["id"].as_str().unwrap().to_string();
    let lin_a = detail_a["activeDoc"]["speakers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["name"] == "林晨")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let profile_lin = learn_profile(&engine, &doc_a, &lin_a);
    let samples_before = sample_count(&engine, &profile_lin);
    let profiles_before = profile_count(&engine);

    let (meeting_r, _job) = import_audio(&engine, &fixtures().join("review.wav"), "transcript");
    let detail_r = open_meeting(&engine, &meeting_r);
    let doc_r = detail_r["activeDoc"]["id"].as_str().unwrap().to_string();
    assert_eq!(
        detail_r["meeting"]["tracks"],
        json!(["microphone"]),
        "review.wav is a single mixed track: {}",
        detail_r["meeting"]
    );
    let candidates = candidate_speakers(&engine, &meeting_r);
    let r_speakers = speaker_rows(&engine, &doc_r);
    let r_segments = segment_rows(&engine, &doc_r);
    let decisions = engine
        .voice_candidate_decisions(&meeting_r, &r_speakers, &r_segments)
        .expect("decisions");
    eprintln!("review.wav speakers: {:?}", speakers(&engine, &meeting_r));
    print_decisions(&decisions);
    assert_eq!(
        candidates.len(),
        1,
        "initial transcription should create one candidate: {candidates:?}"
    );
    let candidate = &candidates[0];
    let candidate_id = candidate["id"].as_str().unwrap().to_string();
    assert_eq!(candidate["profileId"], profile_lin, "candidate: {candidate}");
    assert_eq!(candidate["confirmed"], false);
    assert!(candidate["name"].as_str().unwrap_or("").starts_with("说话人 "));
    let lin_seg = segments(&engine, &doc_r)
        .into_iter()
        .find(|s| s["raw"].as_str().unwrap_or("").contains("许宁"))
        .expect("林晨 sentence containing 许宁 should be in review.wav transcript");
    assert_eq!(
        lin_seg["speakerId"], candidate_id,
        "candidate must be the speaker holding 林晨's sentence: {lin_seg}"
    );
    let decision = decision_for(&decisions, &candidate_id);
    let top = decision.top.as_ref().expect("top score");
    assert_eq!(top.profile_id, profile_lin, "{top:?}");
    assert!(top.average >= 0.66, "average below gate: {top:?}");
    assert!(top.min_query >= 0.60, "min query below gate: {top:?}");
    assert!(top.lead >= 0.06, "lead below gate: {top:?}");
    assert!(
        top.average < 1.0,
        "review.wav is a different mixed recording, score should not be a perfect clone: {top:?}"
    );
    assert_eq!(sample_count(&engine, &profile_lin), samples_before, "initial matching must not add samples");
    assert_eq!(profile_count(&engine), profiles_before, "initial matching must not add profiles");
    eprintln!(
        "SPK-08 initial-path evidence: review.wav candidate profile={profile_lin} queries={} avg={:.4} min={:.4} lead={:.4} (mix/track penalty applied)",
        decision.query_count, top.average, top.min_query, top.lead
    );
}

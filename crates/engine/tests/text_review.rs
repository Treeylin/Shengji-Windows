//! TXT-16 / `text.review` acceptance tests.
//!
//! Everything runs through the real Engine, dispatch and worker code paths with
//! an in-process SQLite library; no network and no ASR models are used. Proof
//! jobs are created through `text.proof` and executed by `worker::run_job`.
//!
//! Run:
//!   scripts\cargo.cmd test -p shengji-engine --test text_review -- --nocapture

use rusqlite::params;
use serde_json::{json, Value};
use shengji_domain::types::Term;
use shengji_domain::Fault;
use shengji_engine::dispatch::dispatch;
use shengji_engine::glossary;
use shengji_engine::service::{Engine, EngineConfig};
use shengji_engine::worker;
use std::path::PathBuf;
use std::sync::Arc;

// ---------------------------------------------------------------------------
// Harness
// ---------------------------------------------------------------------------

fn workspace() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn make_engine(name: &str) -> (Arc<Engine>, PathBuf) {
    let lab = workspace().join("_qa_labs").join(name);
    let _ = std::fs::remove_dir_all(&lab);
    std::fs::create_dir_all(&lab).unwrap();
    let engine = Engine::new(EngineConfig {
        data_root: lab.clone(),
        resources_dir: Some(workspace().join("resources")),
        exe_path: std::env::current_exe().unwrap(),
        qa: true,
        main_instance: true,
        enable_scheduler: false,
    })
    .expect("engine");
    (engine, lab)
}

fn db_err(e: rusqlite::Error) -> Fault {
    Fault::new("DB", e.to_string())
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

fn err_code(v: &Value) -> String {
    v.pointer("/error/code")
        .and_then(|x| x.as_str())
        .unwrap_or_else(|| panic!("expected a fault, got: {v}"))
        .to_string()
}

fn run_proof(engine: &Arc<Engine>, version_id: &str) -> String {
    let job = ok(&call(engine, "text.proof", json!({"versionId": version_id}))).clone();
    let job_id = job["id"].as_str().expect("proof job id").to_string();
    worker::run_job(engine, &job_id).expect("proof job");
    job_id
}

fn review_call(
    engine: &Arc<Engine>,
    version_id: &str,
    segment_id: &str,
    review_id: &str,
    choice: &str,
    text: Option<&str>,
) -> Value {
    let mut payload = json!({
        "versionId": version_id,
        "segmentId": segment_id,
        "reviewId": review_id,
        "choice": choice,
    });
    if let Some(text) = text {
        payload["text"] = json!(text);
    }
    call(engine, "text.review", payload)
}

fn segments(engine: &Arc<Engine>, version_id: &str) -> Vec<Value> {
    let page = ok(&call(
        engine,
        "text.range",
        json!({"versionId": version_id, "offset": 0, "limit": 200}),
    ))
    .clone();
    page["items"].as_array().expect("items").clone()
}

fn by_ordinal<'a>(segs: &'a [Value], ordinal: i64) -> &'a Value {
    segs.iter()
        .find(|s| s["ordinal"].as_i64() == Some(ordinal))
        .unwrap_or_else(|| panic!("missing ordinal {ordinal}"))
}

fn display(seg: &Value) -> &str {
    seg["display"].as_str().unwrap_or("")
}

fn raw(seg: &Value) -> &str {
    seg["raw"].as_str().unwrap_or("")
}

fn seg_reviews(seg: &Value) -> Vec<Value> {
    seg["reviews"].as_array().cloned().unwrap_or_default()
}

fn term_review_id(seg: &Value) -> String {
    seg_reviews(seg)
        .into_iter()
        .find(|r| r["kind"].as_str() == Some("term"))
        .unwrap_or_else(|| panic!("no term review: {seg}"))
        ["id"]
        .as_str()
        .unwrap()
        .to_string()
}

// ---------------------------------------------------------------------------
// Seeds / queries
// ---------------------------------------------------------------------------

#[derive(Clone, Copy)]
struct SegSeed {
    raw: &'static str,
    track: &'static str,
    manual: Option<&'static str>,
    duplicate: bool,
}

impl SegSeed {
    fn new(raw: &'static str, track: &'static str) -> Self {
        Self {
            raw,
            track,
            manual: None,
            duplicate: false,
        }
    }

    fn manual(mut self, value: &'static str) -> Self {
        self.manual = Some(value);
        self
    }

    fn duplicate(mut self) -> Self {
        self.duplicate = true;
        self
    }
}

fn seed_meeting(engine: &Arc<Engine>, title: &str, segs: &[SegSeed]) -> (String, String) {
    let meeting_id = uuid::Uuid::new_v4().to_string();
    let doc_id = uuid::Uuid::new_v4().to_string();
    let now = shengji_domain::now_iso();
    engine
        .store
        .tx(|tx| {
            tx.execute(
                "INSERT INTO meetings(id,title,manual_title,source,started_at,duration_ms,status,revision,extra_json) VALUES(?1,?2,1,'imported','2026-12-15T02:00:00Z',60000,'complete',1,'{}')",
                params![meeting_id, title],
            )
            .map_err(db_err)?;
            tx.execute(
                "INSERT INTO docs(id,meeting_id,model,revision,created_at,parent_id,active,input_hash) VALUES(?1,?2,'senseVoice',1,?3,NULL,1,?4)",
                params![doc_id, meeting_id, now, format!("input-{doc_id}")],
            )
            .map_err(db_err)?;
            tx.execute(
                "INSERT INTO speakers(doc_id,id,name,confirmed,match_state,profile_id) VALUES(?1,'sp-1','许宁',1,NULL,NULL)",
                params![doc_id],
            )
            .map_err(db_err)?;
            for (index, seg) in segs.iter().enumerate() {
                let ordinal = (index + 1) as i64;
                tx.execute(
                    "INSERT INTO segments(doc_id,id,ordinal,track,start_ms,end_ms,raw,speaker_id,glossary_text,amount_text,manual_text,speaker_override,needs_review,possible_echo,duplicate,restored,details_json)
                     VALUES(?1,?2,?3,?4,?5,?6,?7,'sp-1',NULL,NULL,?8,0,0,0,?9,0,'{}')",
                    params![
                        doc_id,
                        format!("seg-{ordinal}"),
                        ordinal,
                        seg.track,
                        ordinal * 1000 + 100,
                        ordinal * 1000 + 900,
                        seg.raw,
                        seg.manual,
                        seg.duplicate as i64,
                    ],
                )
                .map_err(db_err)?;
            }
            Ok(())
        })
        .expect("seed meeting");
    (meeting_id, doc_id)
}

fn insert_term(
    engine: &Arc<Engine>,
    standard: &str,
    policy: &str,
    variants: &[&str],
    aliases: &[&str],
    confirmed: &[&str],
) -> String {
    let id = uuid::Uuid::new_v4().to_string();
    engine
        .store
        .write(|conn| {
            conn.execute(
                "INSERT INTO terms(id,category_id,standard,policy,variants_json,aliases_json,confirmed_json,note) VALUES(?1,'builtin-行业专业术语',?2,?3,?4,?5,?6,'')",
                params![
                    id,
                    standard,
                    policy,
                    serde_json::to_string(variants).unwrap(),
                    serde_json::to_string(aliases).unwrap(),
                    serde_json::to_string(confirmed).unwrap(),
                ],
            )
            .map_err(db_err)?;
            Ok(())
        })
        .unwrap();
    id
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct TermRow {
    standard: String,
    policy: String,
    variants: Vec<String>,
    aliases: Vec<String>,
    confirmed: Vec<String>,
    category: String,
}

fn term_rows(engine: &Arc<Engine>) -> Vec<TermRow> {
    engine
        .store
        .read(|conn| {
            let mut stmt = conn
                .prepare(
                    "SELECT t.standard,t.policy,t.variants_json,t.aliases_json,t.confirmed_json,coalesce(c.name,'')
                     FROM terms t LEFT JOIN categories c ON c.id=t.category_id ORDER BY t.standard",
                )
                .map_err(db_err)?;
            let rows = stmt
                .query_map([], |r| {
                    let variants: String = r.get(2)?;
                    let aliases: String = r.get(3)?;
                    let confirmed: String = r.get(4)?;
                    Ok(TermRow {
                        standard: r.get(0)?,
                        policy: r.get(1)?,
                        variants: serde_json::from_str(&variants).unwrap_or_default(),
                        aliases: serde_json::from_str(&aliases).unwrap_or_default(),
                        confirmed: serde_json::from_str(&confirmed).unwrap_or_default(),
                        category: r.get(5)?,
                    })
                })
                .map_err(db_err)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(db_err)?;
            Ok(rows)
        })
        .unwrap()
}

fn pending_reviews(engine: &Arc<Engine>, version_id: &str, kind: &str) -> Vec<(String, String)> {
    engine
        .store
        .read(|conn| {
            let mut stmt = conn
                .prepare(
                    "SELECT segment_id,original FROM text_reviews WHERE doc_id=?1 AND kind=?2 AND choice='pending' ORDER BY rowid",
                )
                .map_err(db_err)?;
            let rows = stmt
                .query_map(params![version_id, kind], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
                })
                .map_err(db_err)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(db_err)?;
            Ok(rows)
        })
        .unwrap()
}

fn doc_revision(engine: &Arc<Engine>, version_id: &str) -> u64 {
    engine
        .store
        .read(|conn| {
            conn.query_row(
                "SELECT revision FROM docs WHERE id=?1",
                params![version_id],
                |r| r.get::<_, i64>(0),
            )
            .map_err(db_err)
        })
        .unwrap() as u64
}

/// `(glossary_text, amount_text, manual_text)`
fn segment_layers(
    engine: &Arc<Engine>,
    version_id: &str,
    segment_id: &str,
) -> (Option<String>, Option<String>, Option<String>) {
    engine
        .store
        .read(|conn| {
            conn.query_row(
                "SELECT glossary_text,amount_text,manual_text FROM segments WHERE doc_id=?1 AND id=?2",
                params![version_id, segment_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .map_err(db_err)
        })
        .unwrap()
}

fn unit_term(standard: &str, policy: &str, variants: &[&str]) -> Term {
    Term {
        id: None,
        category: "行业专业术语".to_string(),
        standard: standard.to_string(),
        variants: variants.iter().map(|v| v.to_string()).collect(),
        aliases: Vec::new(),
        confirmed_aliases: Vec::new(),
        policy: policy.to_string(),
        note: String::new(),
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[test]
fn accept_replaces_full_sentence_unifies_meeting_and_persists_library() {
    let (engine, _lab) = make_engine("txt16-accept");
    insert_term(&engine, "暖白色", "review", &["暖白"], &[], &[]);
    let (_meeting_id, version_id) = seed_meeting(
        &engine,
        "TXT-16 accept",
        &[
            SegSeed::new("外壳就用这款暖白。", "meeting"),
            SegSeed::new("好，外壳就定暖白。", "microphone"),
            SegSeed::new("暖白和暖白都要。", "meeting"),
            SegSeed::new("外壳就用这款暖白色。", "meeting"),
        ],
    );
    run_proof(&engine, &version_id);

    let before = segments(&engine, &version_id);
    // A raw segment that already contains the standard spelling is not flagged
    // (the old code matched the contained variant "暖白" inside "暖白色").
    assert_eq!(display(by_ordinal(&before, 4)), "外壳就用这款暖白色。");
    assert!(
        seg_reviews(by_ordinal(&before, 4)).is_empty(),
        "standard spelling must not be flagged: {}",
        by_ordinal(&before, 4)
    );
    // The three segments with the variant are pending, across both tracks.
    let pending_before = pending_reviews(&engine, &version_id, "term");
    assert_eq!(pending_before.len(), 3, "pending: {pending_before:?}");
    assert!(pending_before.iter().all(|(_, original)| original == "暖白"));
    for ordinal in 1..=3 {
        assert_eq!(display(by_ordinal(&before, ordinal)), raw(by_ordinal(&before, ordinal)));
    }

    let review_id = term_review_id(by_ordinal(&before, 1));
    let response = review_call(
        &engine,
        &version_id,
        "seg-1",
        &review_id,
        "accept",
        Some("暖白色"),
    );
    let doc = ok(&response).clone();
    assert!(doc["revision"].as_u64().unwrap() >= 2, "doc revision: {doc}");

    let after = segments(&engine, &version_id);
    assert_eq!(
        display(by_ordinal(&after, 1)),
        "外壳就用这款暖白色。",
        "accept must replace only the original word and keep the whole sentence"
    );
    assert_eq!(display(by_ordinal(&after, 2)), "好，外壳就定暖白色。");
    assert_eq!(display(by_ordinal(&after, 3)), "暖白色和暖白色都要。");
    assert_eq!(display(by_ordinal(&after, 4)), "外壳就用这款暖白色。");
    // raw is immutable
    assert_eq!(raw(by_ordinal(&after, 1)), "外壳就用这款暖白。");
    assert_eq!(raw(by_ordinal(&after, 2)), "好，外壳就定暖白。");
    assert_eq!(raw(by_ordinal(&after, 3)), "暖白和暖白都要。");
    assert_eq!(raw(by_ordinal(&after, 4)), "外壳就用这款暖白色。");
    // every pending prompt for that original is cleared
    assert!(pending_reviews(&engine, &version_id, "term").is_empty());
    for ordinal in 1..=4 {
        assert!(
            seg_reviews(by_ordinal(&after, ordinal)).is_empty(),
            "ordinal {ordinal} still has reviews"
        );
    }
    // no manualText was invented; the glossary layer carries the display text
    assert_eq!(
        segment_layers(&engine, &version_id, "seg-1"),
        (Some("外壳就用这款暖白色。".to_string()), None, None)
    );
    assert_eq!(segment_layers(&engine, &version_id, "seg-4"), (None, None, None));

    // term library: existing standard entry gained the confirmed alias
    let rows = term_rows(&engine);
    assert_eq!(rows.len(), 1, "rows: {rows:?}");
    assert_eq!(rows[0].standard, "暖白色");
    assert_eq!(rows[0].confirmed, vec!["暖白".to_string()]);
    assert_eq!(rows[0].variants, vec!["暖白".to_string()]);
    assert_eq!(rows[0].policy, "review");
    let catalog = ok(&call(&engine, "glossary.list", json!({}))).clone();
    assert_eq!(catalog["terms"][0]["confirmedAliases"], json!(["暖白"]));

    // re-proof stays quiet and keeps the unified text; raw stays original
    run_proof(&engine, &version_id);
    let reproof = segments(&engine, &version_id);
    assert!(
        pending_reviews(&engine, &version_id, "term").is_empty(),
        "re-proof must not re-prompt a confirmed spelling"
    );
    assert_eq!(display(by_ordinal(&reproof, 1)), "外壳就用这款暖白色。");
    assert_eq!(display(by_ordinal(&reproof, 2)), "好，外壳就定暖白色。");
    assert_eq!(raw(by_ordinal(&reproof, 1)), "外壳就用这款暖白。");
    assert_eq!(term_rows(&engine), rows);
    eprintln!(
        "[TXT-16 accept] 3 segments across 2 tracks unified from one accept; full sentences kept; library confirmedAliases=[暖白]; re-proof quiet"
    );
}

#[test]
fn second_accept_is_idempotent() {
    let (engine, _lab) = make_engine("txt16-idempotent");
    insert_term(&engine, "暖白色", "review", &["暖白"], &[], &[]);
    let (_meeting_id, version_id) = seed_meeting(
        &engine,
        "TXT-16 idempotent",
        &[SegSeed::new("暖白款更耐看。", "meeting")],
    );
    run_proof(&engine, &version_id);
    let before = segments(&engine, &version_id);
    let review_id = term_review_id(by_ordinal(&before, 1));

    let first = ok(&review_call(
        &engine,
        &version_id,
        "seg-1",
        &review_id,
        "accept",
        Some("暖白色"),
    ))
    .clone();
    let revision_after_first = first["revision"].as_u64().unwrap();
    let library_after_first = term_rows(&engine);
    let catalog_revision = ok(&call(&engine, "glossary.list", json!({})))["revision"]
        .as_u64()
        .unwrap();

    let response = review_call(
        &engine,
        &version_id,
        "seg-1",
        &review_id,
        "accept",
        Some("暖白色"),
    );
    let second = ok(&response).clone();
    assert_eq!(
        second["revision"].as_u64().unwrap(),
        revision_after_first,
        "second accept must not bump the document revision (0 segments changed)"
    );
    let after = segments(&engine, &version_id);
    assert_eq!(display(by_ordinal(&after, 1)), "暖白色款更耐看。");
    assert_eq!(raw(by_ordinal(&after, 1)), "暖白款更耐看。");
    assert_eq!(
        term_rows(&engine),
        library_after_first,
        "second accept must not change the term library"
    );
    let catalog_revision_after = ok(&call(&engine, "glossary.list", json!({})))["revision"]
        .as_u64()
        .unwrap();
    assert_eq!(
        catalog_revision_after, catalog_revision,
        "second accept must not bump the glossary revision"
    );
    assert!(pending_reviews(&engine, &version_id, "term").is_empty());
    eprintln!("[TXT-16 idempotent] second accept -> same doc revision, same library terms, 0 changes");
}

#[test]
fn manual_custom_spelling_goes_through_library_and_unifies_meeting() {
    let (engine, _lab) = make_engine("txt16-manual");
    insert_term(&engine, "暖白色", "review", &["暖白"], &[], &[]);
    let (_meeting_id, version_id) = seed_meeting(
        &engine,
        "TXT-16 manual",
        &[
            SegSeed::new("外壳就用这款暖白。", "meeting"),
            SegSeed::new("暖白款更耐看。", "microphone"),
        ],
    );
    run_proof(&engine, &version_id);
    let before = segments(&engine, &version_id);
    let review_id = term_review_id(by_ordinal(&before, 1));

    let response = review_call(
        &engine,
        &version_id,
        "seg-1",
        &review_id,
        "manual",
        Some("暖白热"),
    );
    let _ = ok(&response);

    let after = segments(&engine, &version_id);
    assert_eq!(display(by_ordinal(&after, 1)), "外壳就用这款暖白热。");
    assert_eq!(display(by_ordinal(&after, 2)), "暖白热款更耐看。");
    assert_eq!(raw(by_ordinal(&after, 1)), "外壳就用这款暖白。");
    assert!(pending_reviews(&engine, &version_id, "term").is_empty());

    let rows = term_rows(&engine);
    let created = rows
        .iter()
        .find(|r| r.standard == "暖白热")
        .unwrap_or_else(|| panic!("custom standard was not created: {rows:?}"));
    assert_eq!(created.confirmed, vec!["暖白".to_string()]);
    assert_eq!(created.category, "行业专业术语");
    assert_eq!(created.policy, "review");
    let old = rows.iter().find(|r| r.standard == "暖白色").unwrap();
    assert!(
        old.variants.is_empty(),
        "conflicting variant on another entry should be dropped: {old:?}"
    );

    // re-proof uses the new standard and does not re-prompt
    run_proof(&engine, &version_id);
    let reproof = segments(&engine, &version_id);
    assert!(pending_reviews(&engine, &version_id, "term").is_empty());
    assert_eq!(display(by_ordinal(&reproof, 1)), "外壳就用这款暖白热。");
    assert_eq!(raw(by_ordinal(&reproof, 1)), "外壳就用这款暖白。");
    eprintln!(
        "[TXT-16 manual] custom 暖白热 created with confirmedAliases=[暖白]; both segments unified; re-proof quiet"
    );
}

#[test]
fn reject_persists_original_standard_and_next_proof_is_quiet() {
    let (engine, _lab) = make_engine("txt16-reject");
    insert_term(&engine, "暖白色", "review", &["暖白"], &[], &[]);
    let (_meeting_id, version_id) = seed_meeting(
        &engine,
        "TXT-16 reject",
        &[
            SegSeed::new("暖白款和暖白色款。", "meeting"),
            SegSeed::new("暖白也要。", "microphone"),
        ],
    );
    run_proof(&engine, &version_id);
    let before = segments(&engine, &version_id);
    let pending = pending_reviews(&engine, &version_id, "term");
    assert_eq!(pending.len(), 2, "pending: {pending:?}");
    assert!(pending.iter().all(|(_, original)| original == "暖白"));
    let review_id = term_review_id(by_ordinal(&before, 1));

    let response = review_call(&engine, &version_id, "seg-1", &review_id, "reject", None);
    let first = ok(&response).clone();

    let after = segments(&engine, &version_id);
    assert_eq!(
        display(by_ordinal(&after, 1)),
        "暖白款和暖白色款。",
        "reject must not rewrite the text"
    );
    assert_eq!(display(by_ordinal(&after, 2)), "暖白也要。");
    assert_eq!(raw(by_ordinal(&after, 1)), "暖白款和暖白色款。");
    assert!(pending_reviews(&engine, &version_id, "term").is_empty());

    // Mac 74: "keep original" is a local meeting choice, not a shared-library
    // entry and not a global "keep original" standard.
    let rows = term_rows(&engine);
    assert!(
        rows.iter().all(|r| r.standard != "暖白"),
        "reject must not add a global term: {rows:?}"
    );
    assert_eq!(rows.len(), 1, "shared term library is unchanged by local reject");
    let local_choice: String = engine
        .store
        .read(|conn| {
            conn.query_row(
                "SELECT target FROM term_choices WHERE meeting_id=?1 AND key='暖白'",
                params![_meeting_id],
                |r| r.get(0),
            )
            .map_err(db_err)
        })
        .unwrap();
    assert_eq!(local_choice, "暖白");

    // next proof does not prompt again and keeps the original text
    run_proof(&engine, &version_id);
    let reproof = segments(&engine, &version_id);
    assert!(
        pending_reviews(&engine, &version_id, "term").is_empty(),
        "next proof must not re-prompt after reject"
    );
    assert_eq!(display(by_ordinal(&reproof, 1)), "暖白款和暖白色款。");
    assert_eq!(display(by_ordinal(&reproof, 2)), "暖白也要。");
    assert_eq!(raw(by_ordinal(&reproof, 1)), "暖白款和暖白色款。");

    // a second reject is a no-op (the re-proof above bumped the doc revision,
    // so compare against the revision right before this call)
    let revision = doc_revision(&engine, &version_id);
    assert!(
        first["revision"].as_u64().unwrap() <= revision,
        "doc revision should not move backwards"
    );
    let response = review_call(&engine, &version_id, "seg-1", &review_id, "reject", None);
    let second = ok(&response).clone();
    assert_eq!(
        second["revision"].as_u64().unwrap(),
        revision,
        "second reject must not bump the document revision"
    );
    assert_eq!(doc_revision(&engine, &version_id), revision);
    eprintln!(
        "[TXT-16 reject] local choice [暖白]; shared library unchanged; text unchanged; next proof produced 0 prompts; second reject no-op"
    );
}

#[test]
fn accept_uses_the_single_chosen_candidate_and_resolves_ambiguity() {
    let (engine, _lab) = make_engine("txt16-candidates");
    insert_term(&engine, "暖白色", "review", &["暖白"], &[], &[]);
    insert_term(&engine, "暖白热", "review", &["暖白"], &[], &[]);
    let (_meeting_id, version_id) = seed_meeting(
        &engine,
        "TXT-16 candidates",
        &[SegSeed::new("暖白款更耐看。", "meeting")],
    );
    run_proof(&engine, &version_id);
    let before = segments(&engine, &version_id);
    let review = seg_reviews(by_ordinal(&before, 1))
        .into_iter()
        .find(|r| r["kind"].as_str() == Some("term"))
        .expect("term review");
    let candidates = review["candidates"].as_array().unwrap();
    assert_eq!(candidates.len(), 2, "two standards compete: {review}");
    let review_id = review["id"].as_str().unwrap().to_string();

    // accept without `text` is ambiguous: only one candidate may be chosen
    let ambiguous = review_call(&engine, &version_id, "seg-1", &review_id, "accept", None);
    assert_eq!(
        err_code(&ambiguous),
        "INVALID_REQUEST",
        "ambiguous accept: {ambiguous}"
    );

    let response = review_call(
        &engine,
        &version_id,
        "seg-1",
        &review_id,
        "accept",
        Some("暖白色"),
    );
    let _ = ok(&response);
    let after = segments(&engine, &version_id);
    assert_eq!(display(by_ordinal(&after, 1)), "暖白色款更耐看。");
    assert_eq!(raw(by_ordinal(&after, 1)), "暖白款更耐看。");
    assert!(pending_reviews(&engine, &version_id, "term").is_empty());

    let rows = term_rows(&engine);
    let chosen = rows.iter().find(|r| r.standard == "暖白色").unwrap();
    assert_eq!(chosen.confirmed, vec!["暖白".to_string()]);
    let other = rows.iter().find(|r| r.standard == "暖白热").unwrap();
    assert!(
        other.variants.is_empty(),
        "losing variant should be dropped: {other:?}"
    );

    run_proof(&engine, &version_id);
    assert!(pending_reviews(&engine, &version_id, "term").is_empty());
    let reproof = segments(&engine, &version_id);
    assert_eq!(display(by_ordinal(&reproof, 1)), "暖白色款更耐看。");
    eprintln!(
        "[TXT-16 multi-candidate] accept without text -> INVALID_REQUEST; chosen 暖白色 saved and unified; ambiguity gone"
    );
}

#[test]
fn accept_rewrites_manual_text_and_preserves_the_rest_of_the_sentence() {
    let (engine, _lab) = make_engine("txt16-manual-sync");
    insert_term(&engine, "暖白色", "review", &["暖白"], &[], &[]);
    let (_meeting_id, version_id) = seed_meeting(
        &engine,
        "TXT-16 manual sync",
        &[
            SegSeed::new("暖白款", "meeting").manual("人工改句：外壳用暖白，保留这句。"),
            SegSeed::new("暖白款", "meeting").manual("完全改掉，没有原词。"),
            SegSeed::new("暖白款", "microphone"),
        ],
    );
    run_proof(&engine, &version_id);
    let before = segments(&engine, &version_id);
    assert_eq!(pending_reviews(&engine, &version_id, "term").len(), 3);
    // manualText wins over the raw/glossary layer for display
    assert_eq!(display(by_ordinal(&before, 1)), "人工改句：外壳用暖白，保留这句。");
    assert_eq!(display(by_ordinal(&before, 2)), "完全改掉，没有原词。");
    let review_id = term_review_id(by_ordinal(&before, 1));

    let response = review_call(
        &engine,
        &version_id,
        "seg-1",
        &review_id,
        "accept",
        Some("暖白色"),
    );
    let _ = ok(&response);

    let after = segments(&engine, &version_id);
    assert_eq!(
        display(by_ordinal(&after, 1)),
        "人工改句：外壳用暖白色，保留这句。",
        "manualText must be rewritten in place"
    );
    assert_eq!(
        display(by_ordinal(&after, 2)),
        "完全改掉，没有原词。",
        "manualText without the original must be kept"
    );
    assert_eq!(
        display(by_ordinal(&after, 3)),
        "暖白色款",
        "glossary layer is updated when there is no manualText"
    );
    for ordinal in 1..=3 {
        assert_eq!(raw(by_ordinal(&after, ordinal)), "暖白款");
    }
    assert_eq!(
        segment_layers(&engine, &version_id, "seg-1"),
        (None, None, Some("人工改句：外壳用暖白色，保留这句。".to_string()))
    );
    assert_eq!(
        segment_layers(&engine, &version_id, "seg-2"),
        (None, None, Some("完全改掉，没有原词。".to_string()))
    );
    assert_eq!(
        segment_layers(&engine, &version_id, "seg-3"),
        (Some("暖白色款".to_string()), None, None)
    );
    assert!(pending_reviews(&engine, &version_id, "term").is_empty());

    // proof never touches manualText
    run_proof(&engine, &version_id);
    let reproof = segments(&engine, &version_id);
    assert_eq!(display(by_ordinal(&reproof, 1)), "人工改句：外壳用暖白色，保留这句。");
    assert_eq!(display(by_ordinal(&reproof, 2)), "完全改掉，没有原词。");
    assert_eq!(display(by_ordinal(&reproof, 3)), "暖白色款");
    assert!(pending_reviews(&engine, &version_id, "term").is_empty());
    eprintln!(
        "[TXT-16 manualText] manual sentence rewritten in place and preserved; manualText without original untouched; glossary layer used for the rest"
    );
}

#[test]
fn hidden_echo_stays_hidden_and_unreviewed_after_confirm() {
    let (engine, _lab) = make_engine("txt16-hidden");
    insert_term(&engine, "暖白色", "review", &["暖白"], &[], &[]);
    let (_meeting_id, version_id) = seed_meeting(
        &engine,
        "TXT-16 hidden echo",
        &[
            SegSeed::new("外壳就用这款暖白。", "meeting"),
            SegSeed::new("外壳就用这款暖白。", "microphone").duplicate(),
        ],
    );
    run_proof(&engine, &version_id);
    let before = segments(&engine, &version_id);
    assert_eq!(
        by_ordinal(&before, 2)["hiddenEcho"],
        json!(true),
        "fixture row should be hidden: {}",
        by_ordinal(&before, 2)
    );
    // The visible pending count excludes the hidden echo row.
    let visible_pending = segments(&engine, &version_id)
        .iter()
        .filter(|s| !s["hiddenEcho"].as_bool().unwrap_or(false) && !seg_reviews(s).is_empty())
        .count();
    assert_eq!(visible_pending, 1, "hidden echo must not be counted as pending");

    let review_id = term_review_id(by_ordinal(&before, 1));
    let response = review_call(
        &engine,
        &version_id,
        "seg-1",
        &review_id,
        "accept",
        Some("暖白色"),
    );
    let _ = ok(&response);

    let after = segments(&engine, &version_id);
    assert_eq!(display(by_ordinal(&after, 1)), "外壳就用这款暖白色。");
    let hidden = by_ordinal(&after, 2);
    assert_eq!(
        hidden["hiddenEcho"],
        json!(true),
        "confirming a term must not unhide the echo row: {hidden}"
    );
    assert!(
        hidden.get("manualText").is_none(),
        "no manualText may be written for the hidden row: {hidden}"
    );
    assert_eq!(display(hidden), "外壳就用这款暖白色。");
    assert_eq!(raw(hidden), "外壳就用这款暖白。");
    assert!(seg_reviews(hidden).is_empty());
    assert_eq!(
        segment_layers(&engine, &version_id, "seg-2"),
        (Some("外壳就用这款暖白色。".to_string()), None, None)
    );
    assert!(pending_reviews(&engine, &version_id, "term").is_empty());

    // Still hidden and still excluded from the visible pending count afterwards.
    let visible_after = segments(&engine, &version_id)
        .iter()
        .filter(|s| !s["hiddenEcho"].as_bool().unwrap_or(false) && !seg_reviews(s).is_empty())
        .count();
    assert_eq!(visible_after, 0);
    run_proof(&engine, &version_id);
    assert!(pending_reviews(&engine, &version_id, "term").is_empty());
    assert_eq!(by_ordinal(&segments(&engine, &version_id), 2)["hiddenEcho"], json!(true));
    eprintln!(
        "[TXT-16 hidden echo] hidden row stayed hidden (manualText NULL) while its glossary layer updated; visible pending count never included it"
    );
}

#[test]
fn multiple_reviews_in_one_segment_and_amount_reviews_are_kept() {
    let (engine, _lab) = make_engine("txt16-multi-review");
    insert_term(&engine, "暖白色", "review", &["暖白"], &[], &[]);
    insert_term(&engine, "雾灰色", "review", &["雾灰"], &[], &[]);
    let (_meeting_id, version_id) = seed_meeting(
        &engine,
        "TXT-16 multi review",
        &[SegSeed::new("暖白和雾灰，预算300元。", "meeting")],
    );
    engine
        .store
        .write(|conn| {
            conn.execute(
                "INSERT INTO text_reviews(id,doc_id,segment_id,kind,original,candidate,choice,payload_json,created_at) VALUES('amount-1',?1,'seg-1','amount','300元','','pending','[]',?2)",
                params![version_id, shengji_domain::now_iso()],
            )
            .map_err(db_err)?;
            Ok(())
        })
        .unwrap();
    run_proof(&engine, &version_id);
    assert_eq!(
        pending_reviews(&engine, &version_id, "amount").len(),
        1,
        "proof must not delete amount prompts"
    );
    let before = segments(&engine, &version_id);
    let reviews = seg_reviews(by_ordinal(&before, 1));
    let term_reviews: Vec<&Value> = reviews
        .iter()
        .filter(|r| r["kind"].as_str() == Some("term"))
        .collect();
    assert_eq!(term_reviews.len(), 2, "same segment, two term prompts: {reviews:?}");
    let warm = term_reviews
        .iter()
        .find(|r| r["original"] == "暖白")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let gray = term_reviews
        .iter()
        .find(|r| r["original"] == "雾灰")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();

    // Accept the first prompt: only its original clears, the sentence stays
    // whole, and the other term prompt + amount prompt remain.
    let response = review_call(&engine, &version_id, "seg-1", &warm, "accept", Some("暖白色"));
    let _ = ok(&response);
    let after = segments(&engine, &version_id);
    assert_eq!(display(by_ordinal(&after, 1)), "暖白色和雾灰，预算300元。");
    let pending = pending_reviews(&engine, &version_id, "term");
    assert_eq!(pending.len(), 1, "only the other original stays pending: {pending:?}");
    assert_eq!(pending[0].1, "雾灰");
    assert_eq!(
        pending_reviews(&engine, &version_id, "amount").len(),
        1,
        "amount prompt must survive a term confirm"
    );

    // Accept the second prompt: unified, amount prompt still there.
    let response = review_call(&engine, &version_id, "seg-1", &gray, "accept", Some("雾灰色"));
    let _ = ok(&response);
    let after2 = segments(&engine, &version_id);
    assert_eq!(display(by_ordinal(&after2, 1)), "暖白色和雾灰色，预算300元。");
    assert_eq!(raw(by_ordinal(&after2, 1)), "暖白和雾灰，预算300元。");
    assert!(pending_reviews(&engine, &version_id, "term").is_empty());
    assert_eq!(pending_reviews(&engine, &version_id, "amount").len(), 1);
    let amount = seg_reviews(by_ordinal(&after2, 1))
        .into_iter()
        .find(|r| r["kind"].as_str() == Some("amount"))
        .unwrap();
    assert_eq!(amount["original"], "300元");
    assert_eq!(
        segment_layers(&engine, &version_id, "seg-1"),
        (Some("暖白色和雾灰色，预算300元。".to_string()), None, None)
    );

    // The amount prompt is still actionable: rejecting it keeps the text and
    // the term library (existing amount behaviour; persistent marker is out of
    // this round's scope).
    let amount_id = amount["id"].as_str().unwrap().to_string();
    let terms_before = term_rows(&engine);
    let response = review_call(&engine, &version_id, "seg-1", &amount_id, "reject", None);
    let _ = ok(&response);
    let after3 = segments(&engine, &version_id);
    assert_eq!(display(by_ordinal(&after3, 1)), "暖白色和雾灰色，预算300元。");
    assert_eq!(
        segment_layers(&engine, &version_id, "seg-1"),
        (Some("暖白色和雾灰色，预算300元。".to_string()), None, None)
    );
    assert_eq!(term_rows(&engine), terms_before, "amount reject must not touch the term library");
    assert!(pending_reviews(&engine, &version_id, "amount").is_empty());
    eprintln!(
        "[TXT-16 multi-review] same-segment 2 term prompts handled independently; amount prompt untouched by term confirms and still actionable"
    );
}

#[test]
fn standard_words_are_not_flagged_by_contained_variants() {
    // review policy: variant inside a standard word is invisible
    let review_term = unit_term("暖白色", "review", &["暖白", "白色"]);
    let hit = glossary::apply_to_text("外壳就用这款暖白色。", &[review_term.clone()]);
    assert_eq!(hit.text, "外壳就用这款暖白色。");
    assert!(
        hit.reviews.is_empty(),
        "contained variant must not flag a standard word: {:?}",
        hit.reviews
    );
    assert_eq!(hit.replacements, 0);

    // ...but the variant still flags when it really is the word in the text
    let real = glossary::apply_to_text("外壳就用这款暖白。", &[review_term]);
    assert_eq!(
        real.reviews,
        vec![("暖白".to_string(), vec!["暖白色".to_string()])]
    );

    // suffix variant inside standard: protected too
    let suffix = glossary::apply_to_text(
        "外壳就用这款暖白色。",
        &[unit_term("暖白色", "automatic", &["白色"])],
    );
    assert_eq!(suffix.text, "外壳就用这款暖白色。");
    assert_eq!(suffix.replacements, 0);

    // automatic variants replace outside standard occurrences only
    let auto = glossary::apply_to_text(
        "暖白和暖白色都要。",
        &[unit_term("暖白色", "automatic", &["暖白"])],
    );
    assert_eq!(auto.text, "暖白色和暖白色都要。");
    assert_eq!(auto.replacements, 1);
    assert!(auto.reviews.is_empty());

    // the standard word alone is untouched
    let alone = glossary::apply_to_text(
        "暖白色",
        &[unit_term("暖白色", "automatic", &["暖白"])],
    );
    assert_eq!(alone.text, "暖白色");
    assert_eq!(alone.replacements, 0);

    // longest match at a position wins: a longer variant still beats a shorter
    // standard spelling
    let longer = glossary::apply_to_text(
        "暖白色",
        &[unit_term("暖白", "automatic", &["暖白色"])],
    );
    assert_eq!(longer.text, "暖白");
    assert_eq!(longer.replacements, 1);
    eprintln!(
        "[TXT-16 false-positive] 暖白 inside 暖白色/白色 inside 暖白色 produce 0 reviews and 0 replacements; standalone variant still reviewed"
    );
}

#[test]
fn replacement_undo_marks_previously_synced_archive_pending() {
    // W74-10: replace -> undo must leave the archive needing an update, just
    // like replacement itself. Otherwise a later archive pass can miss the
    // restored wording.
    let (engine, lab) = make_engine("text-undo-archive");
    let (meeting_id, doc_id) = seed_meeting(
        &engine,
        "替换撤销与归档",
        &[SegSeed::new("这批样机，许宁负责，周五寄出。", "microphone")],
    );
    engine
        .store
        .write(|conn| {
            conn.execute(
                "INSERT INTO archives(meeting_id,path,block_hash,synced_rev,status) VALUES(?1,?2,'block',1,'synced')",
                params![meeting_id, format!("{meeting_id}.md")],
            )
            .map_err(db_err)?;
            Ok(())
        })
        .expect("seed archive");
    let preview = ok(&call(
        &engine,
        "text.preview",
        json!({"versionId": doc_id, "search": "周五", "replacement": "周四", "caseSensitive": false, "wholeWords": false}),
    ))
    .clone();
    assert_eq!(preview["count"], 1);
    let token = preview["token"].as_str().unwrap().to_string();
    let applied = ok(&call(
        &engine,
        "text.apply",
        json!({"versionId": doc_id, "token": token, "confirm": true}),
    ))
    .clone();
    let edit_id = applied["editId"].as_str().expect("editId").to_string();
    let pending_after_apply: String = engine
        .store
        .read(|conn| {
            conn.query_row(
                "SELECT status FROM archives WHERE meeting_id=?1",
                params![meeting_id],
                |r| r.get(0),
            )
            .map_err(db_err)
        })
        .unwrap();
    assert_eq!(pending_after_apply, "pending", "text.apply must invalidate archive");
    // Simulate the archive being successfully brought up to date again.
    engine
        .store
        .write(|conn| {
            conn.execute(
                "UPDATE archives SET status='synced' WHERE meeting_id=?1",
                params![meeting_id],
            )
            .map_err(db_err)?;
            Ok(())
        })
        .unwrap();
    ok(&call(
        &engine,
        "text.undo",
        json!({"versionId": doc_id, "editId": edit_id}),
    ));
    let status_after_undo: String = engine
        .store
        .read(|conn| {
            conn.query_row(
                "SELECT status FROM archives WHERE meeting_id=?1",
                params![meeting_id],
                |r| r.get(0),
            )
            .map_err(db_err)
        })
        .unwrap();
    assert_eq!(status_after_undo, "pending", "undo must invalidate the archive too");
    let page = ok(&call(
        &engine,
        "text.range",
        json!({"versionId": doc_id, "offset": 0, "limit": 20}),
    ))
    .clone();
    assert!(page["items"]
        .as_array()
        .unwrap()
        .iter()
        .any(|s| s["display"].as_str().unwrap_or("").contains("周五")));
    let _ = std::fs::remove_dir_all(lab);
}

#[test]
fn echo_review_columns_round_trip_as_stable_ids_and_derived_indices() {
    // S1 (W74-14..17): DB persists stable ids; the API derives 74-shaped
    // pairedIndex / echoExcerpt.original indices and exposes sharedEdge /
    // echoReviewed.
    let (engine, lab) = make_engine("echo-excerpt-roundtrip");
    let (_meeting_id, doc_id) = seed_meeting(
        &engine,
        "74 字段往返",
        &[
            SegSeed::new("甲轨𠮷原句", "microphone"),
            SegSeed::new("A𠮷B", "meeting"),
        ],
    );
    engine
        .store
        .write(|conn| {
            conn.execute(
                "UPDATE segments SET paired_segment_id='seg-1', echo_reviewed=0, shared_edge=1, \
                 echo_excerpt_original_id='seg-1', echo_excerpt_start=1, echo_excerpt_end=3, \
                 echo_excerpt_source_ms=1100 WHERE doc_id=?1 AND id='seg-2'",
                params![doc_id],
            )
            .map_err(db_err)?;
            Ok(())
        })
        .unwrap();
    let page = ok(&call(
        &engine,
        "text.range",
        json!({"versionId": doc_id, "offset": 0, "limit": 10}),
    ))
    .clone();
    let items = page["items"].as_array().unwrap();
    let meeting = items
        .iter()
        .find(|s| s["id"].as_str() == Some("seg-2"))
        .unwrap();
    assert_eq!(meeting["pairedIndex"], 0, "pairedSegmentId='seg-1' derives index 0");
    assert_eq!(meeting["sharedEdge"], true);
    assert_eq!(meeting["echoReviewed"], false);
    assert_eq!(meeting["echoExcerpt"]["original"], 0);
    assert_eq!(meeting["echoExcerpt"]["start"], 1);
    assert_eq!(meeting["echoExcerpt"]["end"], 3);
    assert_eq!(meeting["echoExcerpt"]["sourceTimeMs"], 1100);
    let mic = items
        .iter()
        .find(|s| s["id"].as_str() == Some("seg-1"))
        .unwrap();
    assert!(mic.get("echoExcerpt").is_none());
    assert!(mic.get("pairedIndex").is_none());
    let _ = std::fs::remove_dir_all(lab);
}

#[test]
fn restoring_hidden_echo_clears_excerpt_review_flag_and_reverse_pair() {
    // S2 (W74-17): restoring a hidden row clears its excerpt/reviewed flag and
    // any earlier row's paired pointer to it; the restored row stays visible.
    let (engine, lab) = make_engine("echo-restore-cleanup");
    let (meeting_id, doc_id) = seed_meeting(
        &engine,
        "恢复清理",
        &[
            SegSeed::new("甲轨原句", "microphone"),
            SegSeed::new("A𠮷B", "meeting"),
        ],
    );
    engine
        .store
        .write(|conn| {
            conn.execute(
                "UPDATE segments SET possible_echo=1, duplicate=1, echo_reviewed=1, \
                 echo_excerpt_original_id='seg-1', echo_excerpt_start=1, echo_excerpt_end=3, \
                 echo_excerpt_source_ms=1100 WHERE doc_id=?1 AND id='seg-2'",
                params![doc_id],
            )
            .map_err(db_err)?;
            conn.execute(
                "UPDATE segments SET paired_segment_id='seg-2' WHERE doc_id=?1 AND id='seg-1'",
                params![doc_id],
            )
            .map_err(db_err)?;
            Ok(())
        })
        .unwrap();
    ok(&call(
        &engine,
        "transcript.echo",
        json!({"meetingId": meeting_id, "versionId": doc_id, "segmentId": "seg-2", "restore": true}),
    ));
    let page = ok(&call(
        &engine,
        "text.range",
        json!({"versionId": doc_id, "offset": 0, "limit": 10}),
    ))
    .clone();
    let items = page["items"].as_array().unwrap();
    let restored = items
        .iter()
        .find(|s| s["id"].as_str() == Some("seg-2"))
        .unwrap();
    assert_eq!(restored["restored"], true);
    assert_eq!(restored["hiddenEcho"], false);
    assert!(restored.get("echoExcerpt").is_none(), "restore clears excerpt");
    assert!(
        restored.get("echoReviewed").is_none(),
        "restore clears echoReviewed so the row can be reviewed again"
    );
    let mic = items
        .iter()
        .find(|s| s["id"].as_str() == Some("seg-1"))
        .unwrap();
    assert!(
        mic.get("pairedIndex").is_none(),
        "reverse paired pointer must be cleared on restore"
    );
    let _ = std::fs::remove_dir_all(lab);
}

#[test]
fn dedupe_rerun_persists_reviewed_flag_and_clears_derived_excerpt() {
    // S2: a rerun through the real dedupe job clears echoExcerpt/pairedIndex
    // in SQLite, keeps a reviewed row hidden, and clears an unreviewed stale
    // auto-hide (missing audio fails closed after the reset).
    let (engine, lab) = make_engine("echo-rerun-storage");
    let (_meeting_id, doc_id) = seed_meeting(
        &engine,
        "重跑持久化",
        &[
            SegSeed::new("甲轨原句", "microphone"),
            SegSeed::new("A𠮷B", "meeting"),
        ],
    );
    engine
        .store
        .write(|conn| {
            conn.execute(
                "UPDATE segments SET possible_echo=1, duplicate=1, echo_reviewed=1, \
                 echo_excerpt_original_id='seg-1', echo_excerpt_start=1, echo_excerpt_end=3, \
                 echo_excerpt_source_ms=1100 WHERE doc_id=?1 AND id='seg-2'",
                params![doc_id],
            )
            .map_err(db_err)?;
            conn.execute(
                "UPDATE segments SET paired_segment_id='seg-2' WHERE doc_id=?1 AND id='seg-1'",
                params![doc_id],
            )
            .map_err(db_err)?;
            Ok(())
        })
        .unwrap();
    let job = ok(&call(
        &engine,
        "transcript.dedupe",
        json!({"meetingId": _meeting_id, "versionId": doc_id}),
    ))
    .clone();
    let job_id = job["id"].as_str().expect("dedupe job id").to_string();
    worker::run_job(&engine, &job_id).expect("dedupe job");
    let page = ok(&call(
        &engine,
        "text.range",
        json!({"versionId": doc_id, "offset": 0, "limit": 10}),
    ))
    .clone();
    let items = page["items"].as_array().unwrap();
    let reviewed = items
        .iter()
        .find(|s| s["id"].as_str() == Some("seg-2"))
        .unwrap();
    assert_eq!(reviewed["hiddenEcho"], true, "reviewed hidden row survives rerun");
    assert_eq!(reviewed["echoReviewed"], true);
    assert!(reviewed.get("echoExcerpt").is_none(), "rerun clears excerpt in SQLite");
    let mic = items
        .iter()
        .find(|s| s["id"].as_str() == Some("seg-1"))
        .unwrap();
    assert!(mic.get("pairedIndex").is_none(), "rerun clears paired pointer in SQLite");

    // Unreviewed stale auto-hide is cleared by the same rerun.
    engine
        .store
        .write(|conn| {
            conn.execute(
                "UPDATE segments SET echo_reviewed=NULL, duplicate=1, restored=0 WHERE doc_id=?1 AND id='seg-2'",
                params![doc_id],
            )
            .map_err(db_err)?;
            Ok(())
        })
        .unwrap();
    let job = ok(&call(
        &engine,
        "transcript.dedupe",
        json!({"meetingId": _meeting_id, "versionId": doc_id}),
    ))
    .clone();
    let job_id = job["id"].as_str().unwrap().to_string();
    worker::run_job(&engine, &job_id).expect("dedupe job 2");
    let page = ok(&call(
        &engine,
        "text.range",
        json!({"versionId": doc_id, "offset": 0, "limit": 10}),
    ))
    .clone();
    let row = page["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["id"].as_str() == Some("seg-2"))
        .unwrap();
    assert_eq!(row["hiddenEcho"], false, "unreviewed stale hide clears on rerun");
    let _ = std::fs::remove_dir_all(lab);
}

#[test]
fn invalid_excerpt_literal_is_dropped_by_validate_on_load() {
    // S2 validateEchoExcerpts: the literal must still exist in the immutable
    // source row; otherwise the derived excerpt is cleared.
    let (engine, lab) = make_engine("echo-excerpt-validate");
    let (_meeting_id, doc_id) = seed_meeting(
        &engine,
        "无效摘录",
        &[
            SegSeed::new("甲轨原句", "microphone"),
            SegSeed::new("A𠮷B", "meeting"),
        ],
    );
    engine
        .store
        .write(|conn| {
            conn.execute(
                "UPDATE segments SET echo_excerpt_original_id='seg-1', echo_excerpt_start=1, \
                 echo_excerpt_end=3, echo_excerpt_source_ms=1100 WHERE doc_id=?1 AND id='seg-2'",
                params![doc_id],
            )
            .map_err(db_err)?;
            Ok(())
        })
        .unwrap();
    let page = ok(&call(
        &engine,
        "text.range",
        json!({"versionId": doc_id, "offset": 0, "limit": 10}),
    ))
    .clone();
    let row = page["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["id"].as_str() == Some("seg-2"))
        .unwrap();
    assert!(
        row.get("echoExcerpt").is_none(),
        "source row does not contain the literal, so the excerpt must be cleared"
    );
    let _ = std::fs::remove_dir_all(lab);
}

#[test]
fn a2b_code_standard_recognizes_spoken_forms() {
    // Mac 74 MeetingGlossary: `D2V（…）` accepts D to V / D 2 V / D2V and
    // normalizes to the stem without the parenthetical note.
    let term = unit_term("D2V（D to V 方案）", "automatic", &["D to V"]);
    let hit = glossary::apply_to_text("我们决定 D to V 和 D 2 V，以及 D2V。", &[term.clone()]);
    assert_eq!(hit.text, "我们决定 D2V 和 D2V，以及 D2V。");
    assert_eq!(hit.replacements, 2, "the bare D2V stem needs no textual replacement");
    assert!(hit.reviews.is_empty());

    // Existing unrelated text and the long standard spelling are untouched.
    let plain = glossary::apply_to_text("这里没有代码。", &[term.clone()]);
    assert_eq!(plain.text, "这里没有代码。");
    assert_eq!(plain.replacements, 0);

    // A review-policy term does not auto-normalize the spoken code form.
    let review = unit_term("D2V（D to V 方案）", "review", &["D to V"]);
    let hit = glossary::apply_to_text("D to V 仍在讨论。", &[review]);
    assert_eq!(hit.text, "D to V 仍在讨论。");
    assert_eq!(hit.replacements, 0);
    assert_eq!(hit.reviews.len(), 1);
}

#[test]
fn echo_resolve_fold_then_keep_updates_review_flags_and_archive() {
    // S3b: explicit double-track review decisions (fold / keep) never edit
    // text or PCM; fold sets echoReviewed, keep restores both rows.
    let (engine, lab) = make_engine("echo-resolve");
    let (meeting_id, doc_id) = seed_meeting(
        &engine,
        "双轨复核动作",
        &[
            SegSeed::new("这批样机许宁负责周五寄出下周一确认收货时间", "microphone"),
            SegSeed::new("这批样机许宁负责周五寄出下周一确认收货时间", "meeting"),
        ],
    );
    engine
        .store
        .write(|conn| {
            conn.execute(
                "UPDATE segments SET start_ms=12240,end_ms=15140 WHERE doc_id=?1 AND id='seg-1'",
                params![doc_id],
            )
            .map_err(db_err)?;
            conn.execute(
                "UPDATE segments SET start_ms=12000,end_ms=14900 WHERE doc_id=?1 AND id='seg-2'",
                params![doc_id],
            )
            .map_err(db_err)?;
            conn.execute(
                "INSERT INTO archives(meeting_id,path,block_hash,synced_rev,status) VALUES(?1,?2,'block',1,'synced')",
                params![meeting_id, format!("{meeting_id}.md")],
            )
            .map_err(db_err)?;
            Ok(())
        })
        .unwrap();
    let folded = ok(&call(
        &engine,
        "transcript.echoResolve",
        json!({"meetingId": meeting_id, "versionId": doc_id, "id": 0, "remote": 1, "fold": true, "keepMic": false}),
    ))
    .clone();
    assert!(folded["revision"].as_u64().unwrap() > 0);
    let page = ok(&call(
        &engine,
        "text.range",
        json!({"versionId": doc_id, "offset": 0, "limit": 10}),
    ))
    .clone();
    let items = page["items"].as_array().unwrap();
    let mic = items.iter().find(|s| s["id"] == "seg-1").unwrap();
    let meeting = items.iter().find(|s| s["id"] == "seg-2").unwrap();
    assert_eq!(mic["hiddenEcho"], true);
    assert_eq!(mic["echoReviewed"], true);
    assert_eq!(meeting["hiddenEcho"], false);
    assert!(meeting.get("echoReviewed").is_none());
    let status: String = engine
        .store
        .read(|conn| {
            conn.query_row(
                "SELECT status FROM archives WHERE meeting_id=?1",
                params![meeting_id],
                |r| r.get(0),
            )
            .map_err(db_err)
        })
        .unwrap();
    assert_eq!(status, "pending");
    // Reset to a visible pair and exercise "keep both".
    engine
        .store
        .write(|conn| {
            conn.execute(
                "UPDATE segments SET duplicate=0, restored=0, echo_reviewed=NULL, possible_echo=0 WHERE doc_id=?1",
                params![doc_id],
            )
            .map_err(db_err)?;
            Ok(())
        })
        .unwrap();
    let kept = ok(&call(
        &engine,
        "transcript.echoResolve",
        json!({"meetingId": meeting_id, "versionId": doc_id, "id": 0, "remote": 1, "fold": false, "keepMic": false}),
    ))
    .clone();
    assert!(kept["revision"].as_u64().unwrap() > 0);
    let page = ok(&call(
        &engine,
        "text.range",
        json!({"versionId": doc_id, "offset": 0, "limit": 10}),
    ))
    .clone();
    for s in page["items"].as_array().unwrap() {
        assert_eq!(s["hiddenEcho"], false, "keep both leaves every row visible");
        assert_eq!(s["restored"], true);
        assert!(s.get("echoReviewed").is_none());
    }
    let _ = std::fs::remove_dir_all(lab);
}

#[test]
fn keep_original_is_local_to_one_meeting_and_does_not_leak_to_another() {
    // W74-09: a local "keep original" choice reopens quiet in this meeting,
    // but another meeting with the same ambiguous spelling still prompts.
    let (engine, lab) = make_engine("txt16-local-choice-scope");
    insert_term(&engine, "暖白色", "review", &["暖白"], &[], &[]);
    let (meeting_a, doc_a) = seed_meeting(
        &engine,
        "本场保留原文 A",
        &[SegSeed::new("暖白款先做。", "meeting")],
    );
    let (_meeting_b, doc_b) = seed_meeting(
        &engine,
        "其他会议 B",
        &[SegSeed::new("暖白款先做。", "meeting")],
    );
    run_proof(&engine, &doc_a);
    let pending_a = pending_reviews(&engine, &doc_a, "term");
    assert_eq!(pending_a.len(), 1);
    let review_id = term_review_id(&by_ordinal(&segments(&engine, &doc_a), 1));
    review_call(&engine, &doc_a, "seg-1", &review_id, "reject", None);
    assert!(pending_reviews(&engine, &doc_a, "term").is_empty());
    run_proof(&engine, &doc_a);
    assert!(
        pending_reviews(&engine, &doc_a, "term").is_empty(),
        "re-proof in the same meeting is quiet"
    );
    assert_eq!(
        display(&by_ordinal(&segments(&engine, &doc_a), 1)),
        "暖白款先做。"
    );
    // Another meeting is unaffected by the local choice.
    run_proof(&engine, &doc_b);
    assert_eq!(
        pending_reviews(&engine, &doc_b, "term").len(),
        1,
        "a choice in meeting A must not silence meeting B"
    );
    let rows = term_rows(&engine);
    assert_eq!(rows.len(), 1, "shared glossary is untouched: {rows:?}");
    assert!(rows.iter().all(|r| r.standard != "暖白"));
    let _ = (meeting_a, lab);
}

#[test]
fn compact_excerpt_can_be_restored_without_a_duplicate_row_flag() {
    // W74-17: compactEcho is restorable even though the row was never hidden
    // as a duplicate (possible=0, duplicate=0); restore clears the excerpt.
    let (engine, lab) = make_engine("echo-excerpt-restore");
    let (meeting_id, doc_id) = seed_meeting(
        &engine,
        "摘录展开",
        &[
            SegSeed::new("甲轨𠮷原句", "microphone"),
            SegSeed::new("A𠮷B", "meeting"),
        ],
    );
    engine
        .store
        .write(|conn| {
            conn.execute(
                "UPDATE segments SET echo_excerpt_original_id='seg-1', echo_excerpt_start=1, \
                 echo_excerpt_end=3, echo_excerpt_source_ms=1100, possible_echo=0, duplicate=0, restored=0 \
                 WHERE doc_id=?1 AND id='seg-2'",
                params![doc_id],
            )
            .map_err(db_err)?;
            Ok(())
        })
        .unwrap();
    let before = ok(&call(
        &engine,
        "text.range",
        json!({"versionId": doc_id, "offset": 0, "limit": 10}),
    ))
    .clone();
    assert!(
        before["items"][1].get("echoExcerpt").is_some(),
        "fixture should expose a compact excerpt before restore"
    );
    ok(&call(
        &engine,
        "transcript.echo",
        json!({"meetingId": meeting_id, "versionId": doc_id, "segmentId": "seg-2", "restore": true}),
    ));
    let page = ok(&call(
        &engine,
        "text.range",
        json!({"versionId": doc_id, "offset": 0, "limit": 10}),
    ))
    .clone();
    let row = &page["items"][1];
    assert_eq!(row["restored"], true);
    assert!(row.get("echoExcerpt").is_none(), "restore must clear the excerpt");
    let _ = std::fs::remove_dir_all(lab);
}

#[test]
fn meeting_open_refreshes_old_display_from_current_terms_without_proof() {
    // W74-08 read-time refresh: raw stays immutable, the derived glossary
    // layer picks up the current library, no proof/pending prompt is created.
    let (engine, lab) = make_engine("read-refresh-glossary");
    let (meeting_id, doc_id) = seed_meeting(
        &engine,
        "旧稿自动归一",
        &[
            SegSeed::new("暖白板今天讨论", "microphone"),
            SegSeed {
                manual: Some("暖白板手动改"),
                ..SegSeed::new("暖白板手动原文", "meeting")
            },
        ],
    );
    insert_term(&engine, "暖白色", "automatic", &["暖白"], &[], &[]);
    let detail = ok(&call(
        &engine,
        "meeting.open",
        json!({"meetingId": meeting_id}),
    ))
    .clone();
    assert_eq!(detail["activeDoc"]["revision"], 1, "display refresh must not bump revision");
    let rows = segments(&engine, &doc_id);
    assert_eq!(display(by_ordinal(&rows, 1)), "暖白色板今天讨论");
    let row = by_ordinal(&rows, 1);
    assert_eq!(row["raw"], "暖白板今天讨论", "raw source must stay immutable");
    let manual_row = by_ordinal(&rows, 2);
    assert_eq!(
        display(manual_row),
        "暖白板手动改",
        "manual override is displayed as-is and must not be rewritten by read refresh"
    );
    assert_eq!(manual_row["raw"], "暖白板手动原文");
    assert!(pending_reviews(&engine, &doc_id, "term").is_empty());
    let _ = std::fs::remove_dir_all(lab);
}

#[test]
fn transcript_select_refreshes_old_display_too() {
    // Model/history switch is another read path; it must get the same derived
    // refresh as meeting.open.
    let (engine, lab) = make_engine("select-refresh-glossary");
    let (meeting_id, doc_id) = seed_meeting(
        &engine,
        "切换旧稿自动归一",
        &[SegSeed::new("暖白板今天讨论", "microphone")],
    );
    insert_term(&engine, "暖白色", "automatic", &["暖白"], &[], &[]);
    ok(&call(
        &engine,
        "transcript.select",
        json!({"meetingId": meeting_id, "model": "senseVoice", "versionId": doc_id}),
    ));
    let rows = segments(&engine, &doc_id);
    assert_eq!(display(by_ordinal(&rows, 1)), "暖白色板今天讨论");
    let _ = std::fs::remove_dir_all(lab);
}

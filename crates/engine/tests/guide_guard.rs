//! W74-19: Mac 74 `GuideLaunch.consume` must not re-show the first-run tour
//! for an existing library whose guide flag is missing/false.
use shengji_domain::Fault;
use shengji_engine::service::{Engine, EngineConfig};
use std::path::PathBuf;
use std::sync::Arc;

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

#[test]
fn fresh_library_shows_guide_once() {
    let (engine, lab) = make_engine("guide-guard-fresh");
    let first = engine.app_bootstrap_with(true).expect("bootstrap");
    assert!(first.guide, "empty first-run library should show the guide");
    assert!(engine.guide_seen().expect("guide_seen"));
    let again = engine.app_bootstrap_with(true).expect("bootstrap");
    assert!(!again.guide, "guide must be consumed on presentation");
    let _ = std::fs::remove_dir_all(lab);
}

#[test]
fn existing_history_does_not_show_first_run_guide() {
    let (engine, lab) = make_engine("guide-guard-history");
    // Simulate a pre-existing library on a database whose guide flag is still
    // the default `false` (older Windows installs / restored libraries).
    engine
        .store
        .write(|conn| {
            conn.execute(
                "INSERT INTO meetings(id,title,source,started_at,duration_ms,status) \
                 VALUES('m-prior','旧会议','room','2026-12-15T10:00:00+08:00',1000,'complete')",
                [],
            )
            .map_err(|e| Fault::new("INTERNAL", e.to_string()))?;
            Ok(())
        })
        .expect("seed meeting");
    let snap = engine.app_bootstrap_with(true).expect("bootstrap");
    assert!(!snap.guide, "an old library with history must not get first-run tour");
    assert!(engine.guide_seen().expect("guide_seen"), "flag is consumed even when not shown");
    let _ = std::fs::remove_dir_all(lab);
}

#[test]
fn saved_summary_configuration_counts_as_prior_use() {
    let (engine, lab) = make_engine("guide-guard-summary-config");
    engine
        .store
        .write(|conn| {
            conn.execute(
                "UPDATE providers SET preset='qwen', base_url='https://example.invalid', model='qwen-plus' WHERE id='summary'",
                [],
            )
            .map_err(|e| Fault::new("INTERNAL", e.to_string()))?;
            Ok(())
        })
        .unwrap();
    let snap = engine.app_bootstrap_with(true).expect("bootstrap");
    assert!(
        !snap.guide,
        "a saved summary configuration is Mac 74 prior use even with no recordings"
    );
    let _ = std::fs::remove_dir_all(lab);
}

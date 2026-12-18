//! Mac 库级导入：Glossary / Inbox / Voiceprints 与 `migration.run` options 契约。
//!
//! 全部使用临时目录中的 Mac 导出副本与真实 SQLite；不依赖外部服务。

use serde_json::{json, Value};
use shengji_engine::dispatch::dispatch;
use shengji_engine::import::{
    import_with_token_with_options, preview_source_with_options, ImportOptions,
};
use shengji_engine::service::{Engine, EngineConfig};
use shengji_store::Store;
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tempfile::TempDir;

const MID: &str = "05F3AD37-55B5-483B-ABD9-233DEE026541";
const MID2: &str = "0B7E2D3C-1111-4222-8333-444444444444";
const UNIMPORTED: &str = "99999999-9999-4999-8999-999999999999";

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

fn workspace() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn fixture_meeting() -> PathBuf {
    workspace().join("fixtures/Mac-Example").join(MID)
}

fn copy_dir_all(src: &Path, dst: &Path) {
    fs::create_dir_all(dst).unwrap();
    for entry in fs::read_dir(src).unwrap() {
        let entry = entry.unwrap();
        let ty = entry.file_type().unwrap();
        if ty.is_dir() {
            copy_dir_all(&entry.path(), &dst.join(entry.file_name()));
        } else {
            fs::copy(entry.path(), dst.join(entry.file_name())).unwrap();
        }
    }
}

fn copy_fixture(temp: &TempDir) -> PathBuf {
    let source = temp.path().join("source").join("Mac-Example");
    copy_dir_all(&fixture_meeting(), &source.join(MID));
    source
}

fn open_store(temp: &TempDir) -> Arc<Store> {
    Store::open(&temp.path().join("store"), true).unwrap()
}

fn read_json(path: &Path) -> Value {
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

fn write_json(path: &Path, value: &Value) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, serde_json::to_vec(value).unwrap()).unwrap();
}

fn count(store: &Store, table: &str) -> i64 {
    let sql = format!("SELECT count(*) FROM {table}");
    store
        .read(|c| Ok(c.query_row(&sql, [], |r| r.get::<_, i64>(0)).unwrap()))
        .unwrap()
}

fn default_options() -> ImportOptions {
    ImportOptions::default()
}

fn code_of(err: &shengji_domain::Fault) -> &str {
    &err.code
}

fn term_by_standard(store: &Store, standard: &str) -> (String, String, String, String, String, String, String) {
    store
        .read(|c| {
            Ok(c.query_row(
                "SELECT id,category_id,policy,variants_json,aliases_json,confirmed_json,coalesce(note,'') FROM terms WHERE standard=?1",
                [standard],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                        r.get::<_, String>(4)?,
                        r.get::<_, String>(5)?,
                        r.get::<_, String>(6)?,
                    ))
                },
            )
            .unwrap())
        })
        .unwrap()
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

fn ok_data(v: &Value) -> &Value {
    if v.get("ok").and_then(|x| x.as_bool()) != Some(true) {
        panic!("dispatch failed: {v}");
    }
    v.get("data").unwrap()
}

fn make_engine(temp: &TempDir) -> Arc<Engine> {
    let root = temp.path().join("engine-data");
    fs::create_dir_all(&root).unwrap();
    Engine::new(EngineConfig {
        data_root: root,
        resources_dir: Some(workspace().join("resources")),
        exe_path: std::env::current_exe().unwrap(),
        qa: true,
        main_instance: true,
        enable_scheduler: false,
    })
    .unwrap()
}

/// 第二场会议：从第一场复制，改 meeting.id / job.id / 目录名。
fn add_second_meeting(source: &Path) {
    let dst = source.join(MID2);
    copy_dir_all(&source.join(MID), &dst);
    let mut meeting = read_json(&dst.join("meeting.json"));
    meeting["id"] = json!(MID2);
    meeting["title"] = json!("第二场测试");
    write_json(&dst.join("meeting.json"), &meeting);
    let mut job = read_json(&dst.join("post-meeting-job.json"));
    job["id"] = json!(MID2);
    write_json(&dst.join("post-meeting-job.json"), &job);
    // entries/attachments 的主键是全局的；第二场去掉 Timeline，避免与第一场事件 ID 撞主键。
    let _ = fs::remove_dir_all(dst.join("Timeline"));
}

/// 第一场：T4 标为可能回声，b（许宁）改为未确认。
fn mark_echo_and_unconfirmed_second_speaker(source: &Path) {
    let path = source.join(MID).join("transcript-senseVoice.json");
    let mut tr = read_json(&path);
    tr["segments"][3]["possibleEcho"] = json!(true);
    tr["speakers"][1]["confirmedByUser"] = json!(false);
    write_json(&path, &tr);
}

fn sample_json(
    meeting: &str,
    track: &str,
    start_frame: i64,
    end_frame: i64,
    source: Option<(&str, &str, &str, &str)>,
) -> Value {
    let mut sample = json!({
        "meetingID": meeting,
        "track": track,
        "startFrame": start_frame,
        "endFrame": end_frame,
        "vector": [0.8, 0.6, 0.0]
    });
    if let Some((mid, model, speaker_id, confirmed_name)) = source {
        sample["source"] = json!({
            "meetingID": mid,
            "model": model,
            "speakerID": speaker_id,
            "confirmedName": confirmed_name
        });
    }
    sample
}

// ---------------------------------------------------------------------------
// 1. 默认术语库导入：分类、合并、不覆盖、幂等；默认不导 Inbox
// ---------------------------------------------------------------------------

#[test]
fn glossary_default_import_merges_without_overwrite_and_is_idempotent() {
    let temp = TempDir::new().unwrap();
    let source = copy_fixture(&temp);
    let store = open_store(&temp);
    let glossary = source.join("Glossary");
    fs::create_dir_all(glossary.join("Inbox")).unwrap();
    write_json(
        &glossary.join("categories.json"),
        &json!(["项目", "客户", "产品", "渠道", "项目"]),
    );
    write_json(
        &glossary.join("entries.json"),
        &json!([
            {
                "id": "11111111-1111-4111-8111-111111111111",
                "standard": "暖白色",
                "variants": ["暖白", "暖白 "],
                "note": "",
                "policy": "automatic",
                "category": "项目",
                "aliases": ["暖白"],
                "confirmedAliases": ["暖白"],
                "confirmedStandard": true
            },
            {
                "id": "22222222-2222-4222-8222-222222222222",
                "standard": "AURA",
                "variants": ["奥拉"],
                "note": "产品名",
                "policy": "review",
                "category": "客户",
                "aliases": ["新别名"],
                "confirmedStandard": false
            },
            {
                "id": "33333333-3333-4333-8333-333333333333",
                "standard": "暖白色",
                "variants": ["暖白2"],
                "note": "补充",
                "policy": "review",
                "category": "客户",
                "aliases": ["暖白2别名"]
            },
            {
                "id": "44444444-4444-4444-8444-444444444444",
                "standard": "渠道术语",
                "variants": [],
                "note": "",
                "policy": "review",
                "category": "渠道"
            },
            {
                "id": "55555555-5555-4555-8555-555555555555",
                "standard": "人名术语",
                "variants": [],
                "note": "",
                "policy": "conservative",
                "category": "人名"
            }
        ]),
    );
    write_json(
        &glossary.join("Inbox").join("66666666-6666-4666-8666-666666666666.json"),
        &json!({
            "id": "66666666-6666-4666-8666-666666666666",
            "entries": [{
                "id": "77777777-7777-4777-8777-777777777777",
                "standard": "待审术语",
                "variants": [],
                "note": "",
                "policy": "review"
            }],
            "createdAt": 818999000.0
        }),
    );
    // 预置一条已有术语：AURA 已是 automatic、别名「旧别名」、分类人名、空说明。
    store
        .write(|c| {
            c.execute(
                "INSERT INTO terms(id,category_id,standard,policy,variants_json,aliases_json,confirmed_json,note) VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",
                (
                    "AAAAAAAA-0000-4000-8000-000000000001",
                    "builtin-人名",
                    "AURA",
                    "automatic",
                    "[\"AURA\"]",
                    "[\"旧别名\"]",
                    "[]",
                    "",
                ),
            )
            .unwrap();
            Ok(())
        })
        .unwrap();

    // 预检：默认选术语库、不选 Inbox、不选声纹；不写库。
    let pre = preview_source_with_options(&store, &source, &default_options()).unwrap();
    assert_eq!(pre.migration.created, vec![MID.to_string()]);
    let library = pre.migration.library.as_ref().unwrap();
    assert_eq!(library["glossary"]["present"], true);
    assert_eq!(library["glossary"]["included"], true);
    assert_eq!(library["glossary"]["includeInbox"], false);
    assert_eq!(library["glossary"]["entries"], 5);
    assert_eq!(library["glossary"]["inbox"], 1);
    assert_eq!(library["glossary"]["importable"], 4);
    assert_eq!(library["glossary"]["importableCategories"], 3);
    assert_eq!(library["glossary"]["importableBatches"], 0);
    assert_eq!(library["glossary"]["created"], 0);
    assert_eq!(library["glossary"]["imported"], false);
    assert_eq!(library["glossary"]["confirmedStandard"].as_array().unwrap().len(), 2);
    let conflicts = library["glossary"]["conflicts"].as_array().unwrap();
    assert!(conflicts.iter().any(|c| c.as_str().unwrap().contains("上限 6")));
    assert!(conflicts.iter().any(|c| c.as_str().unwrap().contains("渠道")));
    assert!(conflicts.iter().any(|c| c.as_str().unwrap().contains("策略冲突")));
    assert!(conflicts.iter().any(|c| c.as_str().unwrap().contains("分类冲突")));
    assert_eq!(pre.report["options"]["includeGlossary"], true);
    assert_eq!(pre.report["options"]["includeInbox"], false);
    assert_eq!(pre.report["options"]["includeVoiceprints"], false);
    // 预览与确认使用同一形状：Migration.library 与报告 library 相同。
    assert_eq!(pre.migration.library.as_ref().unwrap(), &pre.report["library"]);
    // 预检不写正式库。
    assert_eq!(count(&store, "terms"), 1);
    assert_eq!(count(&store, "categories"), 3);
    assert_eq!(count(&store, "term_batches"), 0);
    assert_eq!(count(&store, "profiles"), 0);

    let migration = import_with_token_with_options(&store, &source, &pre.token, &default_options()).unwrap();
    assert_eq!(migration.created, vec![MID.to_string()]);
    let done = migration.library.as_ref().unwrap();
    assert_eq!(done["glossary"]["imported"], true);
    assert_eq!(done["glossary"]["created"], 2);
    assert_eq!(done["glossary"]["updated"], 2);
    assert_eq!(done["glossary"]["skipped"], 1);
    assert_eq!(done["glossary"]["createdCategories"], 3);
    assert_eq!(done["glossary"]["createdBatches"], 0);
    let report = read_json(&store.jobs_dir().join("imports").join(&pre.token).join("report.json"));
    assert_eq!(migration.library.as_ref().unwrap(), &report["library"]);
    let preview_lib = pre.migration.library.as_ref().unwrap();
    let done_lib = migration.library.as_ref().unwrap();
    let keys = |v: &Value| -> BTreeSet<String> {
        v.as_object().unwrap().keys().cloned().collect()
    };
    assert_eq!(keys(preview_lib), keys(done_lib), "library 顶层 key 必须一致");
    for section in ["glossary", "voiceprints", "summarySettings"] {
        assert_eq!(
            keys(&preview_lib[section]),
            keys(&done_lib[section]),
            "{section} 的 key 在 preview/confirm 必须一致"
        );
    }
    assert_eq!(preview_lib["glossary"]["present"], done_lib["glossary"]["present"]);
    assert_eq!(preview_lib["glossary"]["entries"], done_lib["glossary"]["entries"]);
    assert_eq!(preview_lib["glossary"]["inbox"], done_lib["glossary"]["inbox"]);
    assert_eq!(preview_lib["glossary"]["included"], done_lib["glossary"]["included"]);
    assert_eq!(preview_lib["glossary"]["created"], 0);
    assert_eq!(done_lib["glossary"]["created"], 2);
    assert_eq!(preview_lib["voiceprints"]["compatible"], done_lib["voiceprints"]["compatible"]);
    assert_eq!(preview_lib["voiceprints"]["present"], done_lib["voiceprints"]["present"]);

    // 分类：内置 3 + 项目/客户/产品 = 6；渠道超限未建；重复项不重复。
    assert_eq!(count(&store, "categories"), 6);
    let names: Vec<String> = store
        .read(|c| {
            let mut stmt = c.prepare("SELECT name FROM categories ORDER BY name").unwrap();
            let rows = stmt.query_map([], |r| r.get::<_, String>(0)).unwrap().collect::<Result<Vec<_>, _>>().unwrap();
            Ok(rows)
        })
        .unwrap();
    assert!(names.contains(&"项目".to_string()));
    assert!(names.contains(&"客户".to_string()));
    assert!(names.contains(&"产品".to_string()));
    assert!(!names.contains(&"渠道".to_string()));
    let project_cat: String = store
        .read(|c| Ok(c.query_row("SELECT id FROM categories WHERE name='项目'", [], |r| r.get::<_, String>(0)).unwrap()))
        .unwrap();

    // 已有 AURA：保留 id/policy/分类；只补 variants/aliases/空说明，冲突写报告。
    let aura = term_by_standard(&store, "AURA");
    assert_eq!(aura.0, "AAAAAAAA-0000-4000-8000-000000000001");
    assert_eq!(aura.1, "builtin-人名");
    assert_eq!(aura.2, "automatic");
    assert_eq!(aura.3, "[\"AURA\",\"奥拉\"]");
    assert_eq!(aura.4, "[\"旧别名\",\"新别名\"]");
    assert_eq!(aura.6, "产品名");
    // 暖白色：源内两条同标准合并；保留首条 policy/分类，补说明与第二条误写。
    let warm = term_by_standard(&store, "暖白色");
    assert_eq!(warm.0, "11111111-1111-4111-8111-111111111111");
    assert_eq!(warm.1, project_cat);
    assert_eq!(warm.2, "automatic");
    assert_eq!(warm.3, "[\"暖白\",\"暖白2\"]");
    assert_eq!(warm.4, "[\"暖白2别名\"]");
    assert_eq!(warm.5, "[\"暖白\"]");
    assert_eq!(warm.6, "补充");
    let human = term_by_standard(&store, "人名术语");
    assert_eq!(human.1, "builtin-人名");
    assert_eq!(human.2, "conservative");
    assert_eq!(count(&store, "terms"), 3);
    // Inbox 默认不导入。
    assert_eq!(count(&store, "term_batches"), 0);
    assert_eq!(
        store
            .read(|c| Ok(c.query_row("SELECT count(*) FROM terms WHERE standard='待审术语'", [], |r| r.get::<_, i64>(0)).unwrap()))
            .unwrap(),
        0
    );

    // raw 快照保留术语源文件；默认未选 Inbox，Inbox 原件不复制。
    let raw_library = store.jobs_dir().join("imports").join(&pre.token).join("raw").join("library");
    assert!(raw_library.join("Glossary").join("entries.json").is_file());
    assert!(raw_library.join("Glossary").join("categories.json").is_file());
    assert!(!raw_library.join("Glossary").join("Inbox").exists());

    // 二次预检/确认：不重复、不覆盖。
    let pre2 = preview_source_with_options(&store, &source, &default_options()).unwrap();
    let lib2 = pre2.migration.library.as_ref().unwrap();
    assert_eq!(lib2["glossary"]["importable"], 0);
    assert_eq!(lib2["glossary"]["created"], 0);
    let migration2 = import_with_token_with_options(&store, &source, &pre2.token, &default_options()).unwrap();
    assert!(migration2.created.is_empty());
    assert_eq!(migration2.library.as_ref().unwrap()["glossary"]["created"], 0);
    assert_eq!(migration2.library.as_ref().unwrap()["glossary"]["updated"], 0);
    assert_eq!(count(&store, "terms"), 3);
    assert_eq!(count(&store, "categories"), 6);
    assert_eq!(count(&store, "term_batches"), 0);
    assert_eq!(term_by_standard(&store, "AURA").0, "AAAAAAAA-0000-4000-8000-000000000001");
}

// ---------------------------------------------------------------------------
// 7. 库级项纳入事务回滚：术语插入失败时会议/分类/raw 全部回滚
// ---------------------------------------------------------------------------

#[test]
fn library_failure_rolls_back_meeting_and_library_items() {
    let temp = TempDir::new().unwrap();
    let source = copy_fixture(&temp);
    let store = open_store(&temp);
    write_json(
        &source.join("Glossary").join("entries.json"),
        &json!([{
            "id": "11111111-1111-4111-8111-111111111111",
            "standard": "暖白色",
            "variants": ["暖白"],
            "note": "",
            "policy": "automatic",
            "category": "项目"
        }]),
    );
    write_json(
        &source.join("Glossary").join("categories.json"),
        &json!(["项目"]),
    );
    // 注入库级写入失败：术语 INSERT 触发 ABORT。
    store
        .write(|c| {
            c.execute_batch(
                "CREATE TRIGGER fail_terms BEFORE INSERT ON terms BEGIN SELECT RAISE(ABORT, 'simulated library failure'); END;",
            )
            .unwrap();
            Ok(())
        })
        .unwrap();
    let pre = preview_source_with_options(&store, &source, &default_options()).unwrap();
    assert_eq!(pre.migration.created, vec![MID.to_string()]);
    let err = import_with_token_with_options(&store, &source, &pre.token, &default_options()).unwrap_err();
    assert_eq!(err.code, "INTERNAL", "{}", err.message);
    // 会议、分类、术语、批次、文件、raw library 全部回滚。
    assert_eq!(count(&store, "meetings"), 0);
    assert_eq!(count(&store, "categories"), 3);
    assert_eq!(count(&store, "terms"), 0);
    assert_eq!(count(&store, "term_batches"), 0);
    assert_eq!(count(&store, "tracks"), 0);
    assert!(!store.meeting_dir(MID).exists());
    assert!(!store
        .jobs_dir()
        .join("imports")
        .join(&pre.token)
        .join("raw")
        .exists());
    assert!(!store.temp_dir().join(format!("import-{}", pre.token)).exists());
    let journal_states: Vec<String> = store
        .read(|c| {
            let mut stmt = c.prepare("SELECT state FROM journal WHERE id=?1").unwrap();
            let rows = stmt
                .query_map([pre.token.as_str()], |r| r.get::<_, String>(0))
                .unwrap()
                .collect::<Result<Vec<_>, _>>()
                .unwrap();
            Ok(rows)
        })
        .unwrap();
    assert_eq!(journal_states, vec!["failed".to_string()]);
    // 失败不消费预检 token；源文件未被改动、预置数据未受影响。
    assert_eq!(
        store
            .read(|c| Ok(c.query_row("SELECT count(*) FROM import_previews", [], |r| r.get::<_, i64>(0)).unwrap()))
            .unwrap(),
        1
    );
    assert_eq!(
        read_json(&source.join("Glossary").join("entries.json"))[0]["standard"],
        "暖白色"
    );
}

// ---------------------------------------------------------------------------
// 2. Inbox 勾选：只建 pending 批次，不自动应用；options 不一致拒绝
// ---------------------------------------------------------------------------

#[test]
fn inbox_selected_only_stages_pending_batches_and_options_must_match() {
    let temp = TempDir::new().unwrap();
    let source = copy_fixture(&temp);
    let store = open_store(&temp);
    let inbox = source.join("Glossary").join("Inbox");
    fs::create_dir_all(&inbox).unwrap();
    fs::create_dir_all(source.join("Glossary")).unwrap();
    let batch_id = "66666666-6666-4666-8666-666666666666";
    write_json(
        &inbox.join(format!("{batch_id}.json")),
        &json!({
            "id": batch_id,
            "entries": [
                {
                    "id": "77777777-7777-4777-8777-777777777777",
                    "standard": "待审术语",
                    "variants": ["待审"],
                    "note": "从 Mac 待审批次导入",
                    "policy": "review",
                    "category": "项目"
                },
                {
                    "id": "88888888-8888-4888-8888-888888888888",
                    "standard": "第二条",
                    "variants": [],
                    "note": "",
                    "policy": "automatic"
                }
            ],
            "createdAt": 818999000.0
        }),
    );
    let opts = ImportOptions {
        include_glossary: false,
        include_inbox: true,
        ..Default::default()
    };
    // 默认预检：Inbox 不可导入。
    let default_pre = preview_source_with_options(&store, &source, &default_options()).unwrap();
    assert_eq!(default_pre.migration.library.as_ref().unwrap()["glossary"]["inbox"], 1);
    assert_eq!(default_pre.migration.library.as_ref().unwrap()["glossary"]["importableBatches"], 0);

    let pre = preview_source_with_options(&store, &source, &opts).unwrap();
    let library = pre.migration.library.as_ref().unwrap();
    assert_eq!(library["glossary"]["includeInbox"], true);
    assert_eq!(library["glossary"]["importableBatches"], 1);
    assert_eq!(library["glossary"]["importable"], 0);
    assert_eq!(count(&store, "term_batches"), 0);
    assert_eq!(count(&store, "terms"), 0);

    // 确认必须带同一组选择项：把 includeInbox 改回默认 → STALE_REVISION。
    let mismatch = import_with_token_with_options(&store, &source, &pre.token, &default_options()).unwrap_err();
    assert_eq!(code_of(&mismatch), "STALE_REVISION");
    assert_eq!(count(&store, "term_batches"), 0);
    assert_eq!(count(&store, "terms"), 0);

    let migration = import_with_token_with_options(&store, &source, &pre.token, &opts).unwrap();
    assert_eq!(migration.created, vec![MID.to_string()]);
    let done = migration.library.as_ref().unwrap();
    assert_eq!(done["glossary"]["createdBatches"], 1);
    assert_eq!(done["glossary"]["created"], 0);
    assert_eq!(done["glossary"]["included"], false);
    assert_eq!(count(&store, "terms"), 0);
    assert_eq!(count(&store, "categories"), 3);
    assert_eq!(count(&store, "term_batches"), 1);
    let (state, created_at, payload_json): (String, String, String) = store
        .read(|c| Ok(c.query_row("SELECT state,created_at,payload_json FROM term_batches WHERE id=?1", [batch_id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?))).unwrap()))
        .unwrap();
    assert_eq!(state, "pending");
    assert_eq!(created_at, "2026-12-15T03:43:20Z");
    let payload: Value = serde_json::from_str(&payload_json).unwrap();
    assert_eq!(payload["source"], "mac-inbox");
    assert_eq!(payload["proposalId"], batch_id);
    assert_eq!(payload["entries"].as_array().unwrap().len(), 2);
    assert_eq!(payload["entries"][0]["standard"], "待审术语");
    assert_eq!(payload["entries"][0]["category"], "项目");
    // catalog 可见 pending 批次，但术语未应用。
    let catalog = store
        .read(|c| shengji_engine::glossary::catalog(c))
        .unwrap();
    assert_eq!(catalog.pending.len(), 1);
    assert_eq!(catalog.pending[0].id, batch_id);
    assert_eq!(catalog.pending[0].count, 2);
    assert!(catalog.terms.is_empty());

    // 二次导入：按 Proposal.id 幂等，不重复建批次。
    let pre2 = preview_source_with_options(&store, &source, &opts).unwrap();
    assert_eq!(pre2.migration.library.as_ref().unwrap()["glossary"]["importableBatches"], 0);
    let migration2 = import_with_token_with_options(&store, &source, &pre2.token, &opts).unwrap();
    assert_eq!(migration2.library.as_ref().unwrap()["glossary"]["createdBatches"], 0);
    assert_eq!(migration2.library.as_ref().unwrap()["glossary"]["skippedBatches"], 1);
    assert_eq!(count(&store, "term_batches"), 1);
    assert_eq!(count(&store, "terms"), 0);
}

// ---------------------------------------------------------------------------
// 3. 声纹：需同意、样本过滤、跨会 verified、consent 记录、二次不重复
// ---------------------------------------------------------------------------

#[test]
fn voiceprints_require_consent_filter_samples_and_record_consent() {
    let temp = TempDir::new().unwrap();
    let source = copy_fixture(&temp);
    let store = open_store(&temp);
    mark_echo_and_unconfirmed_second_speaker(&source);
    add_second_meeting(&source);
    let profile_a = "AAAAAAAA-AAAA-4AAA-8AAA-AAAAAAAAAAAA";
    let profile_b = "BBBBBBBB-BBBB-4BBB-8BBB-BBBBBBBBBBBB";
    write_json(
        &source.join("Voiceprints").join("profiles.json"),
        &json!({
            "version": 1,
            "profiles": [
                {
                    "id": profile_a,
                    "name": "林晨",
                    "isOwner": true,
                    "samples": [
                        sample_json(MID, "meeting", 4800, 48000, Some((MID, "senseVoice", "a", "林晨"))),
                        sample_json(MID, "meeting", 250000, 300000, Some((MID, "senseVoice", "a", "林晨"))),
                        sample_json(MID, "meeting", 400000, 450000, Some((MID, "senseVoice", "a", "林晨"))),
                        sample_json(UNIMPORTED, "meeting", 4800, 48000, Some((UNIMPORTED, "senseVoice", "a", "林晨"))),
                        sample_json(MID, "meeting", 1_300_000, 1_400_000, Some((MID, "senseVoice", "a", "林晨"))),
                        sample_json(MID, "microphone", 120000, 170000, Some((MID, "senseVoice", "b", "许宁"))),
                        sample_json(MID, "meeting", 4800, 48000, Some((MID, "senseVoice", "a", "林晨"))),
                        sample_json(MID, "meeting", 500000, 550000, None),
                        sample_json(MID2, "meeting", 4800, 48000, Some((MID2, "senseVoice", "a", "林晨"))),
                        sample_json(MID2, "meeting", 250000, 300000, Some((MID2, "senseVoice", "a", "林晨")))
                    ]
                },
                {
                    "id": profile_b,
                    "name": "许宁",
                    "samples": [
                        sample_json(MID, "microphone", 120000, 170000, Some((MID, "senseVoice", "b", "许宁")))
                    ]
                }
            ]
        }),
    );
    let mut opts = ImportOptions {
        include_glossary: false,
        include_inbox: false,
        include_voiceprints: true,
        voice_consent: false,
        voice_model_version: Some("test-model-v1".to_string()),
        voice_dimension: Some(3),
        ..Default::default()
    };

    let pre = preview_source_with_options(&store, &source, &opts).unwrap();
    assert_eq!(pre.migration.created, vec![MID.to_string(), MID2.to_string()]);
    let vp = &pre.migration.library.as_ref().unwrap()["voiceprints"];
    assert_eq!(vp["present"], true);
    assert_eq!(vp["included"], true);
    assert_eq!(vp["compatible"], true);
    assert_eq!(vp["profiles"], 2);
    assert_eq!(vp["samples"], 11);
    assert_eq!(vp["importableProfiles"], 1);
    assert_eq!(vp["importableSamples"], 4);
    assert_eq!(vp["createdProfiles"], 0);
    assert_eq!(vp["createdSamples"], 0);
    assert_eq!(vp["skippedProfiles"], 1);
    assert_eq!(vp["skippedSamples"], 1);
    assert_eq!(vp["verifiedProfiles"], 1);
    assert_eq!(vp["consentSatisfied"], false);
    assert_eq!(vp["ownerProfiles"].as_array().unwrap().len(), 1);
    let dropped = vp["droppedSamples"].as_array().unwrap();
    assert_eq!(dropped.len(), 6);
    let reasons: Vec<&str> = dropped.iter().map(|d| d["reason"].as_str().unwrap()).collect();
    assert!(reasons.contains(&"source_not_imported"));
    assert!(reasons.contains(&"echo_segment"));
    assert!(reasons.contains(&"frame_out_of_range"));
    assert!(reasons.contains(&"speaker_not_confirmed"));
    assert!(reasons.contains(&"missing_source"));
    // 预检不写声纹/会议。
    assert_eq!(count(&store, "profiles"), 0);
    assert_eq!(count(&store, "samples"), 0);
    assert_eq!(count(&store, "consents"), 0);
    assert_eq!(count(&store, "meetings"), 0);

    // 未同意：确认返回 NO_CONSENT，且无写入。
    let no_consent = import_with_token_with_options(&store, &source, &pre.token, &opts).unwrap_err();
    assert_eq!(code_of(&no_consent), "NO_CONSENT");
    assert_eq!(count(&store, "meetings"), 0);
    assert_eq!(count(&store, "profiles"), 0);
    assert_eq!(count(&store, "samples"), 0);
    assert_eq!(count(&store, "consents"), 0);

    // 同意（selection 不变，voiceConsent 不参与 token 绑定）→ 导入。
    opts.voice_consent = true;
    let migration = import_with_token_with_options(&store, &source, &pre.token, &opts).unwrap();
    assert_eq!(migration.created, vec![MID.to_string(), MID2.to_string()]);
    let done_vp = &migration.library.as_ref().unwrap()["voiceprints"];
    assert_eq!(done_vp["imported"], true);
    assert_eq!(done_vp["createdProfiles"], 1);
    assert_eq!(done_vp["createdSamples"], 4);
    assert_eq!(done_vp["consents"], 1);
    assert_eq!(done_vp["verifiedProfiles"], 1);
    assert_eq!(count(&store, "profiles"), 1);
    assert_eq!(count(&store, "samples"), 4);
    assert_eq!(count(&store, "consents"), 1);
    assert_eq!(count(&store, "terms"), 0);

    let (name, model_version, verified, consent_at): (String, String, i64, String) = store
        .read(|c| Ok(c.query_row("SELECT name,model_version,verified,consent_at FROM profiles WHERE id=?1", [profile_a], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?, r.get::<_, String>(3)?))).unwrap()))
        .unwrap();
    assert_eq!(name, "林晨");
    assert_eq!(model_version, "test-model-v1");
    assert_eq!(verified, 1);
    assert!(!consent_at.is_empty());
    // 同一 meeting/track 的 4 个样本均来自已确认、非回声、区间合法段。
    let origins: Vec<(String, String, i64)> = store
        .read(|c| {
            let mut stmt = c.prepare("SELECT origin_id,track,start_frame FROM samples WHERE profile_id=?1 ORDER BY origin_id,start_frame").unwrap();
            let rows = stmt.query_map([profile_a], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?))).unwrap().collect::<Result<Vec<_>, _>>().unwrap();
            Ok(rows)
        })
        .unwrap();
    assert_eq!(
        origins,
        vec![
            (MID.to_string(), "meeting".to_string(), 4800),
            (MID.to_string(), "meeting".to_string(), 250000),
            (MID2.to_string(), "meeting".to_string(), 4800),
            (MID2.to_string(), "meeting".to_string(), 250000)
        ]
    );
    // 向量以 DPAPI 保护存储，可解出并归一化。
    let protected: Vec<u8> = store
        .read(|c| Ok(c.query_row("SELECT protected_vector FROM samples WHERE profile_id=?1 LIMIT 1", [profile_a], |r| r.get::<_, Vec<u8>>(0)).unwrap()))
        .unwrap();
    let vector = shengji_engine::ops_voice::unprotect_vector(&protected).unwrap();
    assert_eq!(vector.len(), 3);
    assert!((vector[0] - 0.8).abs() < 1e-3 && (vector[1] - 0.6).abs() < 1e-3);
    // consents 记录：purpose=voice, target=档案 ID, scope=mac-import。
    let (purpose, target, scope): (String, String, String) = store
        .read(|c| Ok(c.query_row("SELECT purpose,target,scope FROM consents", [], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?))).unwrap()))
        .unwrap();
    assert_eq!(purpose, "voice");
    assert_eq!(target, profile_a);
    assert_eq!(scope, "mac-import");
    // 仅授权同一份 profiles.json 进 raw 快照。
    let raw_library = store
        .jobs_dir()
        .join("imports")
        .join(&pre.token)
        .join("raw")
        .join("library");
    assert!(raw_library.join("Voiceprints").join("profiles.json").is_file());
    assert!(!raw_library.join("Glossary").exists());

    // 二次导入：会议已存在，样本来源不在本次新导入内，不重复创建。
    opts.voice_consent = false;
    let pre2 = preview_source_with_options(&store, &source, &opts).unwrap();
    assert!(pre2.migration.created.is_empty());
    assert_eq!(pre2.migration.library.as_ref().unwrap()["voiceprints"]["importableProfiles"], 0);
    opts.voice_consent = true;
    let migration2 = import_with_token_with_options(&store, &source, &pre2.token, &opts).unwrap();
    assert!(migration2.created.is_empty());
    assert_eq!(migration2.library.as_ref().unwrap()["voiceprints"]["createdProfiles"], 0);
    assert_eq!(migration2.library.as_ref().unwrap()["voiceprints"]["createdSamples"], 0);
    assert_eq!(count(&store, "profiles"), 1);
    assert_eq!(count(&store, "samples"), 4);
    assert_eq!(count(&store, "consents"), 1);
    assert_eq!(count(&store, "meetings"), 2);
}

// ---------------------------------------------------------------------------
// 4. 声纹版本/维度不兼容：整库隔离跳过，不建档案/样本/consent
// ---------------------------------------------------------------------------

#[test]
fn incompatible_voiceprints_are_isolated_and_skipped() {
    for (label, version, vector) in [
        ("version", 2i64, vec![0.8, 0.6, 0.0]),
        ("dimension", 1i64, vec![0.8, 0.6, 0.0, 0.0]),
    ] {
        let temp = TempDir::new().unwrap();
        let source = copy_fixture(&temp);
        let store = open_store(&temp);
        write_json(
            &source.join("Voiceprints").join("profiles.json"),
            &json!({
                "version": version,
                "profiles": [{
                    "id": "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa",
                    "name": "林晨",
                    "samples": [{
                        "meetingID": MID,
                        "track": "meeting",
                        "startFrame": 4800,
                        "endFrame": 48000,
                        "vector": vector,
                        "source": {"meetingID": MID, "model": "senseVoice", "speakerID": "a", "confirmedName": "林晨"}
                    }]
                }]
            }),
        );
        let opts = ImportOptions {
            include_voiceprints: true,
            voice_consent: true,
            voice_model_version: Some("test-model-v1".to_string()),
            voice_dimension: Some(3),
            ..Default::default()
        };
        let pre = preview_source_with_options(&store, &source, &opts).unwrap();
        let vp = &pre.migration.library.as_ref().unwrap()["voiceprints"];
        assert_eq!(vp["compatible"], false, "{label} 应不兼容");
        assert_eq!(vp["createdProfiles"], 0, "{label}");
        assert_eq!(vp["importableProfiles"], 0, "{label}");
        assert!(!vp["conflicts"].as_array().unwrap().is_empty(), "{label}");
        let migration = import_with_token_with_options(&store, &source, &pre.token, &opts).unwrap();
        assert_eq!(migration.created, vec![MID.to_string()]);
        assert_eq!(migration.library.as_ref().unwrap()["voiceprints"]["compatible"], false);
        assert_eq!(migration.library.as_ref().unwrap()["voiceprints"]["imported"], false);
        assert_eq!(migration.library.as_ref().unwrap()["voiceprints"]["createdProfiles"], 0);
        assert_eq!(count(&store, "profiles"), 0, "{label}");
        assert_eq!(count(&store, "samples"), 0, "{label}");
        assert_eq!(count(&store, "consents"), 0, "{label}");
        // 会议与默认术语库流程不被声纹不兼容拖垮。
        assert_eq!(count(&store, "meetings"), 1, "{label}");
        // 声纹未导入：即使勾选也不写 raw library 之外的业务数据；raw 保留原件供审计。
        assert!(store
            .jobs_dir()
            .join("imports")
            .join(&pre.token)
            .join("raw")
            .join("library")
            .join("Voiceprints")
            .join("profiles.json")
            .is_file());
    }
}

// ---------------------------------------------------------------------------
// 5. 声纹档案 ID / 样本唯一键幂等：已有档案只补新样本，不重复
// ---------------------------------------------------------------------------

#[test]
fn existing_voiceprint_profile_and_sample_key_are_not_overwritten() {
    let temp = TempDir::new().unwrap();
    let source = copy_fixture(&temp);
    let store = open_store(&temp);
    let profile_id = "AAAAAAAA-AAAA-4AAA-8AAA-AAAAAAAAAAAA";
    write_json(
        &source.join("Voiceprints").join("profiles.json"),
        &json!({
            "version": 1,
            "profiles": [{
                "id": profile_id,
                "name": "林晨",
                "samples": [
                    sample_json(MID, "meeting", 4800, 48000, Some((MID, "senseVoice", "a", "林晨"))),
                    sample_json(MID, "meeting", 250000, 300000, Some((MID, "senseVoice", "a", "林晨")))
                ]
            }]
        }),
    );
    // 预置已有档案与一个相同唯一键的样本。
    let protected = shengji_engine::ops_voice::protect_vector(&[0.8, 0.6, 0.0]).unwrap();
    store
        .write(|c| {
            c.execute(
                "INSERT INTO profiles(id,name,model_version,verified,consent_at) VALUES(?1,?2,?3,0,?4)",
                (profile_id, "林晨（Windows 已编辑）", "test-model-v1", "2026-01-01T00:00:00Z"),
            )
            .unwrap();
            c.execute(
                "INSERT INTO samples(id,profile_id,origin_id,track,start_frame,end_frame,protected_vector,quality) VALUES(?1,?2,?3,'meeting',4800,48000,?4,NULL)",
                ("existing-sample", profile_id, MID, protected.as_slice()),
            )
            .unwrap();
            Ok(())
        })
        .unwrap();
    let opts = ImportOptions {
        include_voiceprints: true,
        voice_consent: true,
        voice_model_version: Some("test-model-v1".to_string()),
        voice_dimension: Some(3),
        ..Default::default()
    };
    let pre = preview_source_with_options(&store, &source, &opts).unwrap();
    let vp = &pre.migration.library.as_ref().unwrap()["voiceprints"];
    // 名称不同：保留已有档案，不向已有档案追加样本。
    assert_eq!(vp["createdProfiles"], 0);
    assert_eq!(vp["createdSamples"], 0);
    assert_eq!(vp["skippedProfiles"], 1);
    assert!(vp["conflicts"].as_array().unwrap().iter().any(|c| c.as_str().unwrap().contains("名称不同")));
    let migration = import_with_token_with_options(&store, &source, &pre.token, &opts).unwrap();
    assert_eq!(migration.created, vec![MID.to_string()]);
    assert_eq!(count(&store, "profiles"), 1);
    assert_eq!(count(&store, "samples"), 1);
    let name: String = store
        .read(|c| Ok(c.query_row("SELECT name FROM profiles WHERE id=?1", [profile_id], |r| r.get::<_, String>(0)).unwrap()))
        .unwrap();
    assert_eq!(name, "林晨（Windows 已编辑）");
    assert_eq!(count(&store, "consents"), 0);
}

// ---------------------------------------------------------------------------
// 6. migration.run options、旧调用兼容、预览不写库、库级 only 导入、NO_CONSENT
// ---------------------------------------------------------------------------

#[test]
fn migration_run_options_and_old_callers_work_through_dispatch() {
    let temp = TempDir::new().unwrap();
    let source = copy_fixture(&temp);
    let glossary = source.join("Glossary");
    fs::create_dir_all(glossary.join("Inbox")).unwrap();
    write_json(&glossary.join("categories.json"), &json!(["项目"]));
    write_json(
        &glossary.join("entries.json"),
        &json!([{
            "id": "11111111-1111-4111-8111-111111111111",
            "standard": "暖白色",
            "variants": ["暖白"],
            "note": "",
            "policy": "automatic",
            "category": "项目"
        }]),
    );
    let batch_id = "66666666-6666-4666-8666-666666666666";
    write_json(
        &glossary.join("Inbox").join(format!("{batch_id}.json")),
        &json!({
            "id": batch_id,
            "entries": [{
                "id": "77777777-7777-4777-8777-777777777777",
                "standard": "待审术语",
                "variants": [],
                "note": "",
                "policy": "review"
            }],
            "createdAt": 818999000.0
        }),
    );
    let engine = make_engine(&temp);
    let grant = engine.register_grant(&source, "migration");

    // 旧调用：无 options，默认导入术语、不导 Inbox。
    let preview = ok_data(&call(
        &engine,
        "migration.run",
        json!({"folderGrant": grant, "preview": true}),
        "lib-preview",
    ))
    .clone();
    assert_eq!(preview["created"], json!([MID]));
    assert_eq!(preview["library"]["glossary"]["present"], true);
    assert_eq!(preview["library"]["glossary"]["included"], true);
    assert_eq!(preview["library"]["glossary"]["includeInbox"], false);
    assert_eq!(preview["library"]["glossary"]["inbox"], 1);
    assert_eq!(preview["library"]["glossary"]["importableBatches"], 0);
    assert_eq!(count(&engine.store, "terms"), 0, "预览不得写术语");
    assert_eq!(count(&engine.store, "meetings"), 0, "预览不得写会议");
    assert_eq!(count(&engine.store, "term_batches"), 0);

    let confirmed = ok_data(&call(
        &engine,
        "migration.run",
        json!({"folderGrant": grant, "preview": false, "token": preview["token"]}),
        "lib-confirm",
    ))
    .clone();
    assert_eq!(confirmed["created"], json!([MID]));
    assert_eq!(confirmed["library"]["glossary"]["created"], 1);
    assert_eq!(confirmed["library"]["glossary"]["createdBatches"], 0);
    assert_eq!(count(&engine.store, "terms"), 1);
    assert_eq!(count(&engine.store, "term_batches"), 0);

    // 会议已存在，再勾选 Inbox：库级 only 确认也写 pending 批次。
    let preview_inbox = ok_data(&call(
        &engine,
        "migration.run",
        json!({"folderGrant": grant, "preview": true, "includeInbox": true}),
        "lib-inbox-preview",
    ))
    .clone();
    assert_eq!(preview_inbox["created"], json!([]));
    assert_eq!(preview_inbox["library"]["glossary"]["includeInbox"], true);
    assert_eq!(preview_inbox["library"]["glossary"]["importableBatches"], 1);
    let confirmed_inbox = ok_data(&call(
        &engine,
        "migration.run",
        json!({"folderGrant": grant, "preview": false, "token": preview_inbox["token"], "includeInbox": true}),
        "lib-inbox-confirm",
    ))
    .clone();
    assert_eq!(confirmed_inbox["created"], json!([]));
    assert_eq!(confirmed_inbox["library"]["glossary"]["createdBatches"], 1);
    assert_eq!(count(&engine.store, "term_batches"), 1);
    assert_eq!(count(&engine.store, "terms"), 1);

    // 声纹：预览不带同意；确认必须 voiceConsent=true，否则 NO_CONSENT。
    let temp2 = TempDir::new().unwrap();
    let source2 = copy_fixture(&temp2);
    let engine2 = make_engine(&temp2);
    write_json(
        &source2.join("Voiceprints").join("profiles.json"),
        &json!({
            "version": 1,
            "profiles": [{
                "id": "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa",
                "name": "林晨",
                "samples": [sample_json(MID, "meeting", 4800, 48000, Some((MID, "senseVoice", "a", "林晨")))]
            }]
        }),
    );
    let grant2 = engine2.register_grant(&source2, "migration");
    let opts_no_consent = ImportOptions {
        include_glossary: true,
        include_inbox: false,
        include_voiceprints: true,
        voice_consent: false,
        voice_model_version: Some("test-model-v1".to_string()),
        voice_dimension: Some(3),
        ..Default::default()
    };
    let pre_vp = preview_source_with_options(engine2.store.as_ref(), &source2, &opts_no_consent).unwrap();
    assert_eq!(pre_vp.migration.library.as_ref().unwrap()["voiceprints"]["importableProfiles"], 1);
    assert_eq!(count(&engine2.store, "profiles"), 0);
    let no_consent = call(
        &engine2,
        "migration.run",
        json!({
            "folderGrant": grant2,
            "preview": false,
            "token": pre_vp.token,
            "includeGlossary": true,
            "includeInbox": false,
            "includeVoiceprints": true,
            "voiceConsent": false
        }),
        "lib-vp-no-consent",
    );
    assert_eq!(no_consent["ok"], false, "缺少 voiceConsent 应失败: {no_consent}");
    assert_eq!(no_consent["error"]["code"], "NO_CONSENT");
    assert_eq!(count(&engine2.store, "profiles"), 0);
    assert_eq!(count(&engine2.store, "samples"), 0);
    assert_eq!(count(&engine2.store, "consents"), 0);
    // 同一 token 加上 voiceConsent=true 后可确认（selection 不变）。
    // 这里用测试注入的 Windows 模型信息直接确认；Engine 的真实模型维度由生产路径填充。
    let mut opts_consent = opts_no_consent.clone();
    opts_consent.voice_consent = true;
    let with_consent = import_with_token_with_options(
        engine2.store.as_ref(),
        &source2,
        &pre_vp.token,
        &opts_consent,
    )
    .unwrap();
    assert_eq!(with_consent.created, vec![MID.to_string()]);
    assert_eq!(with_consent.library.as_ref().unwrap()["voiceprints"]["createdProfiles"], 1);
    assert_eq!(count(&engine2.store, "profiles"), 1);
    assert_eq!(count(&engine2.store, "samples"), 1);
    assert_eq!(count(&engine2.store, "consents"), 1);
}

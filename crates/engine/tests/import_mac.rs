//! Mac 资料导入集成测试。
//!
//! 所有测试都先把 `fixtures/Mac-Example` 复制到临时目录，绝不修改 fixtures 原目录；
//! 每个测试使用独立的临时资料库（`Store::open(tempdir, true)`）。

use serde_json::Value;
use sha2::{Digest, Sha256};
use shengji_engine::import::{
    import_with_token, preview_and_import, preview_report, preview_source, run,
};
use shengji_store::Store;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use tempfile::TempDir;

const MID: &str = "05F3AD37-55B5-483B-ABD9-233DEE026541";
const SHOT_ID: &str = "2FADA4FD-CBF8-439C-9303-C9EA856215A1";
const NOTE_ID: &str = "CEBFEE78-B145-4BFD-803D-F855388FC3ED";
const HL_ID: &str = "CD3F6962-B2FC-4BC0-A87C-BC6A41B816E2";
const MIC_SHA: &str = "bfd3d0ff23f57125cb46622f803a18fad6b60ff599e42cba36de11722895687b";
const MEETING_PCM_SHA: &str = "8c1c89e5f4a7031ca1870be881a979b907c1a194703f3a3777cebbd00c7fd5a6";
const SHOT_SHA: &str = "35428b24ba3974ff82c6a1aef8dde4d7fe503b11e60fcd846771c78cee8eaccf";
const TRANSCRIPT_SHA: &str = "b3fec0773e6239618f6b9031613ce79b5a92390cbd4030710c1cb8c03b482c5f";
const ANALYSIS_INPUT_REV: &str =
    "f1a62a5d152f4614539d775f9265a44694a48166f93eadb7ed8d77836ef33595";
const SKILL_GENERAL_ID: &str = "00000000-0000-0000-0000-000000000003";

// ---------------------------------------------------------------------------
// Fixtures & helpers
// ---------------------------------------------------------------------------

fn fixture_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/Mac-Example")
}

fn fixture_meeting() -> PathBuf {
    fixture_root().join(MID)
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

/// 复制一份 `Mac-Example` 到临时目录；`with_nested` 模拟整目录嵌套复制。
///
/// 嵌套副本由测试自己从直接会议目录构造，不依赖 fixtures 里是否残留
/// `Mac-Example/Mac-Example/<UUID>` 这份整目录复制产物。
fn copy_fixture(temp: &TempDir, with_nested: bool) -> PathBuf {
    let source = temp.path().join("source").join("Mac-Example");
    copy_dir_all(&fixture_meeting(), &source.join(MID));
    if with_nested {
        copy_dir_all(&fixture_meeting(), &source.join("Mac-Example").join(MID));
    }
    source
}

fn open_store(temp: &TempDir) -> std::sync::Arc<Store> {
    Store::open(&temp.path().join("store"), true).unwrap()
}

fn sha_file(path: &Path) -> String {
    let bytes = fs::read(path).unwrap();
    hex::encode(Sha256::digest(&bytes))
}

fn tree(root: &Path) -> BTreeMap<String, (u64, String)> {
    fn walk(root: &Path, dir: &Path, out: &mut BTreeMap<String, (u64, String)>) {
        let Ok(rd) = fs::read_dir(dir) else { return };
        for entry in rd.flatten() {
            let path = entry.path();
            let rel = path
                .strip_prefix(root)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            if path.is_dir() {
                walk(root, &path, out);
            } else {
                let bytes = fs::read(&path).unwrap();
                out.insert(rel, (bytes.len() as u64, hex::encode(Sha256::digest(&bytes))));
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(root, root, &mut out);
    out
}

fn read_json(path: &Path) -> Value {
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

fn write_json(path: &Path, value: &Value) {
    fs::write(path, serde_json::to_vec(value).unwrap()).unwrap();
}

fn count(store: &Store, table: &str) -> i64 {
    let sql = format!("SELECT count(*) FROM {table}");
    store
        .read(|conn| Ok(conn.query_row(&sql, [], |r| r.get::<_, i64>(0)).unwrap()))
        .unwrap()
}

fn meeting_count(store: &Store) -> i64 {
    count(store, "meetings")
}

// ---------------------------------------------------------------------------
// T01 金标：预检不写正式库；确认导入后字段与样例一致
// ---------------------------------------------------------------------------

#[test]
fn imports_mac_example_and_matches_golden_fields() {
    let temp = TempDir::new().unwrap();
    let source = copy_fixture(&temp, true);
    let store = open_store(&temp);
    let source_before = tree(&source);

    // 预检：只扫描，不写会议；嵌套副本不递归。
    let pre = preview_source(&store, &source).unwrap();
    assert_eq!(pre.migration.token, pre.token);
    assert_eq!(pre.migration.created, vec![MID.to_string()]);
    assert!(pre.migration.skipped.is_empty(), "{:?}", pre.migration.skipped);
    assert!(pre.migration.conflicts.is_empty(), "{:?}", pre.migration.conflicts);
    assert_eq!(meeting_count(&store), 0);
    assert!(!store.meeting_dir(MID).exists());
    assert_eq!(count(&store, "tracks"), 0);
    assert_eq!(count(&store, "entries"), 0);
    assert_eq!(count(&store, "docs"), 0);
    assert_eq!(count(&store, "imports"), 0);
    assert_eq!(
        store
            .read(|c| Ok(c.query_row("SELECT count(*) FROM import_previews", [], |r| r.get::<_, i64>(0)).unwrap()))
            .unwrap(),
        1
    );
    let report = &pre.report;
    assert_eq!(report["phase"], "preview");
    assert_eq!(report["sourceFingerprint"].as_str().unwrap().len(), 64);
    assert_eq!(report["summary"]["importable"], 1);
    assert_eq!(report["summary"]["total"], 1);
    let items = report["items"].as_array().unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["state"], "importable");
    let plan = &items[0]["plan"];
    assert_eq!(plan["title"], "新品设计评审");
    assert_eq!(plan["startedAt"], "2026-12-15T02:14:35.611347Z");
    assert_eq!(plan["durationMs"], 28000);
    assert_eq!(plan["tracks"].as_array().unwrap().len(), 2);
    assert_eq!(plan["entries"].as_array().unwrap().len(), 3);
    assert_eq!(plan["docs"].as_array().unwrap().len(), 1);
    assert_eq!(plan["docs"][0]["segments"], 8);
    assert_eq!(plan["minutes"].as_array().unwrap().len(), 1);
    assert_eq!(plan["job"]["stage"], "complete");
    assert_eq!(source_before, tree(&source), "预检不得改动源目录");
    let stored_report = preview_report(&store, &pre.token).unwrap();
    assert_eq!(
        stored_report["sourceFingerprint"],
        pre.report["sourceFingerprint"]
    );
    assert_eq!(stored_report["items"][0]["state"], "importable");

    // 确认：token 可用，且预检令牌被消费。
    let migration = import_with_token(&store, &source, &pre.token).unwrap();
    assert_eq!(migration.token, pre.token);
    assert_eq!(migration.created, vec![MID.to_string()]);
    assert!(migration.skipped.is_empty());
    assert!(migration.conflicts.is_empty());
    assert_eq!(
        store
            .read(|c| Ok(c.query_row("SELECT count(*) FROM import_previews", [], |r| r.get::<_, i64>(0)).unwrap()))
            .unwrap(),
        0
    );

    // ---- meeting ----
    let (title, manual_title, source_col, started_at, duration_ms, status, revision, extra_json): (
        String,
        i64,
        String,
        String,
        i64,
        String,
        i64,
        String,
    ) = store
        .read(|c| {
            let row = c
                .query_row(
                    "SELECT title,manual_title,source,started_at,duration_ms,status,revision,extra_json FROM meetings WHERE id=?1",
                    [MID],
                    |r| {
                        Ok((
                            r.get::<_, String>(0)?,
                            r.get::<_, i64>(1)?,
                            r.get::<_, String>(2)?,
                            r.get::<_, String>(3)?,
                            r.get::<_, i64>(4)?,
                            r.get::<_, String>(5)?,
                            r.get::<_, i64>(6)?,
                            r.get::<_, String>(7)?,
                        ))
                    },
                )
                .unwrap();
            Ok(row)
        })
        .unwrap();
    assert_eq!(title, "新品设计评审");
    assert_eq!(manual_title, 1);
    assert_eq!(source_col, "feishu");
    assert_eq!(started_at, "2026-12-15T02:14:35.611347Z");
    assert_eq!(duration_ms, 28000);
    assert_eq!(status, "complete");
    assert_eq!(revision, 1);
    let extra: Value = serde_json::from_str(&extra_json).unwrap();
    assert_eq!(extra["sourceMode"], "feishu");
    assert_eq!(extra["sourceStatus"], "complete");
    assert_eq!(extra["importMarkers"]["missingTracks"].as_array().unwrap().len(), 0);
    assert_eq!(extra["importMarkers"]["skippedEntries"].as_array().unwrap().len(), 0);
    assert_eq!(extra["importMarkers"]["sourceStatus"], "complete");
    assert!(extra.get("archiveStatusIgnored").is_none());

    // ---- tracks ----
    let tracks: Vec<(String, String, i64, i64, i64, String, i64)> = store
        .read(|c| {
            let mut stmt = c
                .prepare("SELECT track,path,sample_rate,channels,frames,sha256,origin_offset FROM tracks WHERE meeting_id=?1 ORDER BY track")
                .unwrap();
            let rows = stmt
                .query_map([MID], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, i64>(2)?,
                        r.get::<_, i64>(3)?,
                        r.get::<_, i64>(4)?,
                        r.get::<_, String>(5)?,
                        r.get::<_, i64>(6)?,
                    ))
                })
                .unwrap()
                .collect::<Result<Vec<_>, _>>()
                .unwrap();
            Ok(rows)
        })
        .unwrap();
    assert_eq!(tracks.len(), 2);
    assert_eq!(
        tracks[0],
        (
            "meeting".to_string(),
            format!("Meetings/{MID}/meeting.pcm"),
            48000,
            1,
            1_344_000,
            MEETING_PCM_SHA.to_string(),
            0
        )
    );
    assert_eq!(
        tracks[1],
        (
            "microphone".to_string(),
            format!("Meetings/{MID}/microphone.pcm"),
            48000,
            1,
            1_344_000,
            MIC_SHA.to_string(),
            0
        )
    );
    let mic_path = store.meeting_dir(MID).join("microphone.pcm");
    let meeting_pcm_path = store.meeting_dir(MID).join("meeting.pcm");
    assert_eq!(fs::metadata(&mic_path).unwrap().len(), 2_688_000);
    assert_eq!(sha_file(&mic_path), MIC_SHA);
    assert_eq!(fs::metadata(&meeting_pcm_path).unwrap().len(), 2_688_000);
    assert_eq!(sha_file(&meeting_pcm_path), MEETING_PCM_SHA);

    // ---- incidents / entries / attachments ----
    assert_eq!(count(&store, "incidents"), 0);
    let entries: Vec<(String, i64, String, Option<String>, Option<String>, i64)> = store
        .read(|c| {
            let mut stmt = c
                .prepare("SELECT id,time_ms,kind,body,attachment_id,ord FROM entries WHERE meeting_id=?1 ORDER BY ord")
                .unwrap();
            let rows = stmt
                .query_map([MID], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, i64>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, Option<String>>(3)?,
                        r.get::<_, Option<String>>(4)?,
                        r.get::<_, i64>(5)?,
                    ))
                })
                .unwrap()
                .collect::<Result<Vec<_>, _>>()
                .unwrap();
            Ok(rows)
        })
        .unwrap();
    assert_eq!(entries.len(), 3);
    assert_eq!(
        entries[0],
        (SHOT_ID.to_string(), 5000, "screenshot".to_string(), None, Some(SHOT_ID.to_string()), 0)
    );
    assert_eq!(
        entries[1],
        (
            NOTE_ID.to_string(),
            8000,
            "note".to_string(),
            Some("夜间亮度降低 50%".to_string()),
            None,
            1
        )
    );
    assert_eq!(
        entries[2],
        (
            HL_ID.to_string(),
            12000,
            "highlight".to_string(),
            Some("重点标记".to_string()),
            None,
            2
        )
    );
    let (att_id, att_path, att_sha, att_bytes, att_mime): (String, String, String, i64, String) = store
        .read(|c| {
            Ok(c.query_row(
                "SELECT id,path,sha256,bytes,mime FROM attachments WHERE meeting_id=?1",
                [MID],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, i64>(3)?,
                        r.get::<_, String>(4)?,
                    ))
                },
            )
            .unwrap())
        })
        .unwrap();
    assert_eq!(att_id, SHOT_ID);
    assert_eq!(att_path, format!("Meetings/{MID}/Timeline/{SHOT_ID}/screenshot.png"));
    assert_eq!(att_sha, SHOT_SHA);
    assert_eq!(att_bytes, 2_966_695);
    assert_eq!(att_mime, "image/png");
    let target_png = store.meeting_dir(MID).join("Timeline").join(SHOT_ID).join("screenshot.png");
    assert_eq!(fs::read(&target_png).unwrap(), fs::read(fixture_meeting().join("Timeline").join(SHOT_ID).join("screenshot.png")).unwrap());
    assert_eq!(sha_file(&target_png), SHOT_SHA);
    // 目标目录保留 entry.json 且未知键不丢（本用例原文件没有未知键）。
    let target_entry = read_json(&store.meeting_dir(MID).join("Timeline").join(SHOT_ID).join("entry.json"));
    assert_eq!(target_entry["id"], SHOT_ID);
    assert_eq!(target_entry["kind"], "screenshot");
    let target_meeting = read_json(&store.meeting_dir(MID).join("meeting.json"));
    assert_eq!(target_meeting["id"], MID);
    assert_eq!(target_meeting["title"], "新品设计评审");

    // ---- docs / speakers / segments ----
    let docs: Vec<(String, String, i64, i64, Option<String>, String)> = store
        .read(|c| {
            let mut stmt = c
                .prepare("SELECT id,model,revision,active,parent_id,input_hash FROM docs WHERE meeting_id=?1 ORDER BY revision")
                .unwrap();
            let rows = stmt
                .query_map([MID], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, i64>(2)?,
                        r.get::<_, i64>(3)?,
                        r.get::<_, Option<String>>(4)?,
                        r.get::<_, String>(5)?,
                    ))
                })
                .unwrap()
                .collect::<Result<Vec<_>, _>>()
                .unwrap();
            Ok(rows)
        })
        .unwrap();
    assert_eq!(docs.len(), 1);
    let doc_id = docs[0].0.clone();
    assert_eq!(docs[0].1, "senseVoice");
    assert_eq!(docs[0].2, 1);
    assert_eq!(docs[0].3, 1);
    assert!(docs[0].4.is_none());
    assert_eq!(docs[0].5, TRANSCRIPT_SHA);
    assert_eq!(sha_file(&fixture_meeting().join("transcript-senseVoice.json")), TRANSCRIPT_SHA);

    let speakers: Vec<(String, String, i64, Option<String>, Option<String>)> = store
        .read(|c| {
            let mut stmt = c
                .prepare("SELECT id,name,confirmed,match_state,profile_id FROM speakers WHERE doc_id=?1 ORDER BY id")
                .unwrap();
            let rows = stmt
                .query_map([doc_id.as_str()], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, i64>(2)?,
                        r.get::<_, Option<String>>(3)?,
                        r.get::<_, Option<String>>(4)?,
                    ))
                })
                .unwrap()
                .collect::<Result<Vec<_>, _>>()
                .unwrap();
            Ok(rows)
        })
        .unwrap();
    assert_eq!(
        speakers,
        vec![
            ("a".to_string(), "林晨".to_string(), 1, Some("manual".to_string()), None),
            ("b".to_string(), "许宁".to_string(), 1, Some("manual".to_string()), None),
        ]
    );

    let segments: Vec<(String, i64, String, i64, i64, String, Option<String>, Option<String>, Option<String>, Option<String>, i64, i64, i64, i64, i64)> = store
        .read(|c| {
            let mut stmt = c
                .prepare("SELECT id,ordinal,track,start_ms,end_ms,raw,speaker_id,manual_text,glossary_text,amount_text,speaker_override,needs_review,possible_echo,duplicate,restored FROM segments WHERE doc_id=?1 ORDER BY ordinal")
                .unwrap();
            let rows = stmt
                .query_map([doc_id.as_str()], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, i64>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, i64>(3)?,
                        r.get::<_, i64>(4)?,
                        r.get::<_, String>(5)?,
                        r.get::<_, Option<String>>(6)?,
                        r.get::<_, Option<String>>(7)?,
                        r.get::<_, Option<String>>(8)?,
                        r.get::<_, Option<String>>(9)?,
                        r.get::<_, i64>(10)?,
                        r.get::<_, i64>(11)?,
                        r.get::<_, i64>(12)?,
                        r.get::<_, i64>(13)?,
                        r.get::<_, i64>(14)?,
                    ))
                })
                .unwrap()
                .collect::<Result<Vec<_>, _>>()
                .unwrap();
            Ok(rows)
        })
        .unwrap();
    assert_eq!(segments.len(), 8);
    let expected = [
        ("seg-1", "meeting", 0, 2250, "先看一下音箱的三款配色。", "a"),
        ("seg-2", "microphone", 2450, 4400, "中间这款，看着更柔和。", "b"),
        ("seg-3", "meeting", 5000, 7360, "外壳就用这款暖白色。", "a"),
        ("seg-4", "meeting", 8000, 11340, "夜间模式下，指示灯亮度降低一半。", "a"),
        ("seg-5", "meeting", 12000, 14900, "这批样机，许宁负责，周五寄出。", "a"),
        ("seg-6", "microphone", 15400, 17400, "好，我先确认一下地址。", "b"),
        ("seg-7", "meeting", 18400, 20400, "好，外壳就定暖白色。", "a"),
        ("seg-8", "meeting", 21000, 23920, "大家一致同意，夜间亮度降低一半。", "a"),
    ];
    for (i, (id, track, start, end, raw, speaker)) in expected.iter().enumerate() {
        let row = &segments[i];
        assert_eq!(row.0, *id, "segment id");
        assert_eq!(row.1, (i + 1) as i64);
        assert_eq!(row.2, *track);
        assert_eq!(row.3, *start);
        assert_eq!(row.4, *end);
        assert_eq!(row.5, *raw);
        assert_eq!(row.6.as_deref(), Some(*speaker));
        assert!(row.7.is_none());
        assert!(row.8.is_none());
        assert!(row.9.is_none());
        assert_eq!(row.10, 0);
        assert_eq!(row.11, 0);
        assert_eq!(row.12, 0);
        assert_eq!(row.13, 0);
        assert_eq!(row.14, 0);
    }
    let details: Value = store
        .read(|c| {
            Ok(c.query_row("SELECT details_json FROM segments WHERE doc_id=?1 AND id='seg-1'", [doc_id.as_str()], |r| r.get::<_, String>(0)).unwrap())
        })
        .unwrap()
        .parse()
        .unwrap();
    assert!(details["priorEditsNeedReview"].is_null());
    assert!(details["unknown"].as_object().unwrap().is_empty());
    assert_eq!(details["manualLayer"]["previous"], false);
    let hidden: Vec<(String, i64)> = store
        .read(|c| {
            let mut stmt = c.prepare("SELECT id,hidden FROM display_segments WHERE doc_id=?1 ORDER BY ordinal").unwrap();
            let rows = stmt.query_map([doc_id.as_str()], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))).unwrap().collect::<Result<Vec<_>, _>>().unwrap();
            Ok(rows)
        })
        .unwrap();
    assert!(hidden.iter().all(|(_, h)| *h == 0));
    assert_eq!(count(&store, "text_reviews"), 0);

    // ---- minutes / results / evidence ----
    let minutes: Vec<(String, String, i64, String, String, String, String, Option<String>, String, i64, String, Option<String>, Option<String>, String)> = store
        .read(|c| {
            let mut stmt = c
                .prepare("SELECT id,doc_id,revision,generated_at,provider,skill_snapshot,input_hash,manual_text,findings_json,active,source_hash,skill_id,template_name,body FROM minutes WHERE meeting_id=?1 ORDER BY revision")
                .unwrap();
            let rows = stmt
                .query_map([MID], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, i64>(2)?,
                        r.get::<_, String>(3)?,
                        r.get::<_, String>(4)?,
                        r.get::<_, String>(5)?,
                        r.get::<_, String>(6)?,
                        r.get::<_, Option<String>>(7)?,
                        r.get::<_, String>(8)?,
                        r.get::<_, i64>(9)?,
                        r.get::<_, String>(10)?,
                        r.get::<_, Option<String>>(11)?,
                        r.get::<_, Option<String>>(12)?,
                        r.get::<_, String>(13)?,
                    ))
                })
                .unwrap()
                .collect::<Result<Vec<_>, _>>()
                .unwrap();
            Ok(rows)
        })
        .unwrap();
    assert_eq!(minutes.len(), 1);
    let m = &minutes[0];
    assert_eq!(m.1, doc_id);
    assert_eq!(m.2, 1);
    assert_eq!(m.3, "2026-12-15T03:53:45.733049Z");
    assert_eq!(m.4, "mac-import");
    assert!(m.7.is_none());
    assert_eq!(m.9, 1);
    assert_eq!(m.10, sha_file(&fixture_meeting().join("analysis-senseVoice.json")));
    assert_eq!(m.11.as_deref(), Some(SKILL_GENERAL_ID));
    assert_eq!(m.12.as_deref(), Some("通用"));
    let analysis = read_json(&fixture_meeting().join("analysis-senseVoice.json"));
    assert_eq!(m.13, analysis["markdown"].as_str().unwrap());
    assert_eq!(m.6, ANALYSIS_INPUT_REV);
    let skill_snapshot: Value = serde_json::from_str(&m.5).unwrap();
    assert_eq!(skill_snapshot["skillVersion"], 6);
    assert_eq!(skill_snapshot["summaryStyle"], "general");
    assert_eq!(skill_snapshot["source"], "mac");
    assert_eq!(skill_snapshot["skill_id"], SKILL_GENERAL_ID);
    assert_eq!(skill_snapshot["taskBody"], analysis["taskBody"]);
    let findings: Value = serde_json::from_str(&m.8).unwrap();
    assert_eq!(findings["inputRevision"], ANALYSIS_INPUT_REV);
    assert_eq!(findings["transcriptSegments"], 8);
    assert_eq!(findings["screenshots"], 1);
    assert_eq!(findings["notes"], 1);
    assert_eq!(findings["legacy"], true);
    assert!(findings["ownerEdit"].is_null());
    let summary_id = m.0.clone();

    // 与既有 minutes 读取器联调：任务/负责人/截止/证据均可从 store 读出。
    let loaded_minutes = store
        .read(|c| shengji_engine::minutes::read_minutes(c, MID, None))
        .unwrap()
        .expect("导入后应能读取当前纪要");
    assert!(loaded_minutes.current);
    assert_eq!(loaded_minutes.revision, 1);
    assert_eq!(loaded_minutes.markdown, analysis["markdown"].as_str().unwrap());
    assert_eq!(loaded_minutes.tasks.len(), 1);
    let loaded_task = &loaded_minutes.tasks[0];
    assert_eq!(loaded_task.id, "task-0");
    assert_eq!(loaded_task.text, "寄出");
    assert_eq!(loaded_task.owners, vec!["许宁".to_string()]);
    assert_eq!(loaded_task.owner_state, "explicit");
    assert_eq!(loaded_task.due_text.as_deref(), Some("周五"));
    assert!(!loaded_task.checked);
    assert_eq!(loaded_task.evidence.len(), 1);
    let citation = &loaded_task.evidence[0];
    assert_eq!(citation.kind, "T");
    assert_eq!(citation.ordinal, 5);
    assert_eq!(citation.time_ms, 12_000);
    assert_eq!(citation.target_id, "seg-5");
    assert_eq!(citation.quote, "这批样机，许宁负责，周五寄出。");
    assert_eq!(citation.status, "valid");
    assert_eq!(citation.track, Some(shengji_domain::Track::Meeting));
    assert_eq!(loaded_minutes.references.len(), 1);

    let results: Vec<(String, String, String, String, Option<String>, Option<String>, i64)> = store
        .read(|c| {
            let mut stmt = c
                .prepare("SELECT id,kind,body,owners_json,owner_state,due_text,checked FROM results WHERE summary_id=?1")
                .unwrap();
            let rows = stmt
                .query_map([summary_id.as_str()], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                        r.get::<_, Option<String>>(4)?,
                        r.get::<_, Option<String>>(5)?,
                        r.get::<_, i64>(6)?,
                    ))
                })
                .unwrap()
                .collect::<Result<Vec<_>, _>>()
                .unwrap();
            Ok(rows)
        })
        .unwrap();
    assert_eq!(results.len(), 1);
    assert_eq!(
        results[0],
        (
            "task-0".to_string(),
            "task".to_string(),
            "寄出".to_string(),
            "[\"许宁\"]".to_string(),
            Some("explicit".to_string()),
            Some("周五".to_string()),
            0
        )
    );
    let manual_json: Value = store
        .read(|c| {
            Ok(c.query_row("SELECT manual_json FROM results WHERE summary_id=?1 AND id='task-0'", [summary_id.as_str()], |r| r.get::<_, String>(0)).unwrap())
        })
        .unwrap()
        .parse()
        .unwrap();
    assert_eq!(manual_json["original"], "- 寄出，负责人：许宁，截止：周五 [00:12 T5]");
    assert_eq!(manual_json["sourceOwner"], "许宁");
    assert_eq!(manual_json["candidate"], false);
    assert_eq!(manual_json["explicitlyUnknown"], false);
    assert_eq!(manual_json["aiRelation"], "SELF");
    assert_eq!(manual_json["aiEvidence"], 5);
    assert_eq!(manual_json["support"], serde_json::json!([]));
    assert!(manual_json["speakerID"].is_null());
    assert!(manual_json["human"].is_null());

    let evidence: Vec<(String, String, String, String, String, String, i64, String, String, String, i64)> = store
        .read(|c| {
            let mut stmt = c
                .prepare("SELECT summary_id,item_id,ref,meeting_id,doc_id,target_id,time_ms,track,quote,status,ordinal FROM evidence WHERE meeting_id=?1")
                .unwrap();
            let rows = stmt
                .query_map([MID], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                        r.get::<_, String>(4)?,
                        r.get::<_, String>(5)?,
                        r.get::<_, i64>(6)?,
                        r.get::<_, String>(7)?,
                        r.get::<_, String>(8)?,
                        r.get::<_, String>(9)?,
                        r.get::<_, i64>(10)?,
                    ))
                })
                .unwrap()
                .collect::<Result<Vec<_>, _>>()
                .unwrap();
            Ok(rows)
        })
        .unwrap();
    assert_eq!(evidence.len(), 1);
    assert_eq!(
        evidence[0],
        (
            summary_id.clone(),
            "task-0".to_string(),
            "T5".to_string(),
            MID.to_string(),
            doc_id.clone(),
            "seg-5".to_string(),
            12_000,
            "meeting".to_string(),
            "这批样机，许宁负责，周五寄出。".to_string(),
            "valid".to_string(),
            5
        )
    );

    // ---- jobs / imports / journal / outbox ----
    let jobs: Vec<(String, String, String, String, String, String, i64, i64, String, i64, Option<String>, Option<f64>, Option<String>, i64, Option<String>)> = store
        .read(|c| {
            let mut stmt = c
                .prepare("SELECT id,meeting_id,kind,mode,model,stage,attempt,base_rev,params_json,cancel_requested,error_code,progress,error_json,can_cancel,base_doc_id FROM jobs WHERE meeting_id=?1")
                .unwrap();
            let rows = stmt
                .query_map([MID], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                        r.get::<_, String>(4)?,
                        r.get::<_, String>(5)?,
                        r.get::<_, i64>(6)?,
                        r.get::<_, i64>(7)?,
                        r.get::<_, String>(8)?,
                        r.get::<_, i64>(9)?,
                        r.get::<_, Option<String>>(10)?,
                        r.get::<_, Option<f64>>(11)?,
                        r.get::<_, Option<String>>(12)?,
                        r.get::<_, i64>(13)?,
                        r.get::<_, Option<String>>(14)?,
                    ))
                })
                .unwrap()
                .collect::<Result<Vec<_>, _>>()
                .unwrap();
            Ok(rows)
        })
        .unwrap();
    assert_eq!(jobs.len(), 1);
    let j = &jobs[0];
    assert_eq!(j.0, MID);
    assert_eq!(j.1, MID);
    assert_eq!(j.2, "post_meeting");
    assert_eq!(j.3, "transcriptAndSummary");
    assert_eq!(j.4, "senseVoice");
    assert_eq!(j.5, "complete");
    assert_eq!(j.6, 1);
    assert_eq!(j.7, 1);
    assert_eq!(j.9, 0);
    assert!(j.10.is_none());
    assert_eq!(j.11, Some(1.0));
    assert!(j.12.is_none());
    assert_eq!(j.13, 0);
    assert_eq!(j.14.as_deref(), Some(doc_id.as_str()));
    let params: Value = serde_json::from_str(&j.8).unwrap();
    assert_eq!(params["imported"], true);
    assert_eq!(params["sourceStage"], "complete");
    assert_eq!(params["sourceMode"], "transcriptAndSummary");
    assert_eq!(params["sourceModel"], "senseVoice");
    // 终态任务不进入 live 队列。
    store
        .read(|c| {
            let live: i64 = c
                .query_row("SELECT count(*) FROM jobs WHERE stage NOT IN ('failed','cancelled','complete')", [], |r| r.get(0))
                .unwrap();
            assert_eq!(live, 0);
            Ok(())
        })
        .unwrap();

    let imported: Vec<(String, String, String)> = store
        .read(|c| {
            let mut stmt = c.prepare("SELECT source_id,source_hash,meeting_id FROM imports WHERE source_id=?1").unwrap();
            let rows = stmt.query_map([MID], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?))).unwrap().collect::<Result<Vec<_>, _>>().unwrap();
            Ok(rows)
        })
        .unwrap();
    assert_eq!(imported.len(), 1);
    assert_eq!(imported[0].0, MID);
    assert_eq!(imported[0].1.len(), 64);
    assert_eq!(imported[0].2, MID);
    let import_report: Value = store
        .read(|c| Ok(c.query_row("SELECT report_json FROM imports WHERE source_id=?1", [MID], |r| r.get::<_, String>(0)).unwrap()))
        .unwrap()
        .parse()
        .unwrap();
    assert_eq!(import_report["state"], "imported");
    assert_eq!(import_report["plan"]["title"], "新品设计评审");

    let journal_state: String = store
        .read(|c| Ok(c.query_row("SELECT state FROM journal WHERE id=?1", [pre.token.as_str()], |r| r.get::<_, String>(0)).unwrap()))
        .unwrap();
    assert_eq!(journal_state, "done");
    let outbox: i64 = store
        .read(|c| Ok(c.query_row("SELECT count(*) FROM outbox WHERE type='migration.changed'", [], |r| r.get::<_, i64>(0)).unwrap()))
        .unwrap();
    assert_eq!(outbox, 1);

    // ---- raw 快照与报告 ----
    let raw_dir = store.jobs_dir().join("imports").join(&pre.token).join("raw").join(MID);
    assert!(raw_dir.join("meeting.json").is_file());
    assert!(raw_dir.join("transcript-senseVoice.json").is_file());
    assert!(raw_dir.join("analysis-senseVoice.json").is_file());
    assert!(raw_dir.join("post-meeting-job.json").is_file());
    assert!(raw_dir.join("Timeline").join(SHOT_ID).join("entry.json").is_file());
    assert_eq!(
        sha_file(&raw_dir.join("transcript-senseVoice.json")),
        TRANSCRIPT_SHA
    );
    // 已复制到目标布局的音轨与截图不再重复进 raw。
    assert!(!raw_dir.join("microphone.pcm").exists());
    assert!(!raw_dir.join("Timeline").join(SHOT_ID).join("screenshot.png").exists());
    let report_path = store.jobs_dir().join("imports").join(&pre.token).join("report.json");
    assert!(report_path.is_file());
    let done_report = read_json(&report_path);
    assert_eq!(done_report["phase"], "done");
    assert_eq!(done_report["created"], serde_json::json!([MID]));
    assert_eq!(done_report["items"][0]["state"], "imported");
    assert_eq!(done_report["items"][0]["plan"]["tracks"].as_array().unwrap().len(), 2);

    // ---- 归档/密钥未继承，源目录未改动 ----
    assert_eq!(count(&store, "archives"), 0);
    assert_eq!(count(&store, "profiles"), 0);
    assert_eq!(count(&store, "terms"), 0);
    assert_eq!(source_before, tree(&source), "导入不得改动源目录");
}

// ---------------------------------------------------------------------------
// T02 重复导入：existing/skipped，不复制文件、不新增行
// ---------------------------------------------------------------------------

#[test]
fn reimport_is_skipped_and_does_not_copy_files() {
    let temp = TempDir::new().unwrap();
    let source = copy_fixture(&temp, false);
    let store = open_store(&temp);

    // preview=true 走 service 使用的 run 入口，不写正式库。
    let preview_migration = run(&store, &source, true, None).unwrap();
    assert_eq!(preview_migration.created, vec![MID.to_string()]);
    assert!(preview_migration.skipped.is_empty());
    assert_eq!(meeting_count(&store), 0);
    assert!(!store.meeting_dir(MID).exists());

    let first = preview_and_import(&store, &source, false).unwrap();
    assert_eq!(first.created, vec![MID.to_string()]);
    assert!(first.skipped.is_empty());
    assert!(first.conflicts.is_empty());

    let meetings_root = store.root().join("Meetings");
    let meetings_before = tree(&meetings_root);
    let source_before = tree(&source);
    let tables = [
        "meetings", "tracks", "incidents", "entries", "attachments", "docs", "speakers",
        "segments", "minutes", "results", "evidence", "jobs", "imports", "text_reviews",
    ];
    let counts_before: Vec<i64> = tables.iter().map(|t| count(&store, t)).collect();

    // 预检识别为 existing。
    let pre = preview_source(&store, &source).unwrap();
    assert!(pre.migration.created.is_empty());
    assert_eq!(pre.migration.skipped, vec![MID.to_string()]);
    assert!(pre.migration.conflicts.is_empty());
    assert_eq!(pre.report["items"][0]["state"], "existing");
    assert_eq!(meeting_count(&store), 1);
    assert_eq!(tree(&meetings_root), meetings_before, "预检不得复制会议文件");

    // 用 token 走 run 确认：skipped，不写会议目录。
    let second = run(&store, &source, false, Some(&pre.token)).unwrap();
    assert!(second.created.is_empty());
    assert_eq!(second.skipped, vec![MID.to_string()]);
    assert!(second.conflicts.is_empty());
    assert_eq!(tree(&meetings_root), meetings_before, "确认已存在项不得复制文件");
    assert_eq!(
        tables.iter().map(|t| count(&store, t)).collect::<Vec<_>>(),
        counts_before,
        "重复导入不得新增业务行"
    );
    assert_eq!(source_before, tree(&source));

    // 换一个副本路径再导入：仍按 source_id/source_hash 识别为 existing。
    let source2 = temp.path().join("source2").join("Mac-Example");
    copy_dir_all(&source, &source2);
    let third = preview_and_import(&store, &source2, false).unwrap();
    assert!(third.created.is_empty());
    assert_eq!(third.skipped, vec![MID.to_string()]);
    assert_eq!(tree(&meetings_root), meetings_before);
    assert_eq!(
        tables.iter().map(|t| count(&store, t)).collect::<Vec<_>>(),
        counts_before
    );
    assert_eq!(tree(&source), tree(&source2));
}

// ---------------------------------------------------------------------------
// T03 同 UUID 不同内容：conflict；预检后改源：STALE_REVISION
// ---------------------------------------------------------------------------

#[test]
fn same_uuid_different_content_is_conflict_and_stale_token_is_rejected() {
    let temp = TempDir::new().unwrap();
    let source = copy_fixture(&temp, false);
    let store = open_store(&temp);
    let first = preview_and_import(&store, &source, false).unwrap();
    assert_eq!(first.created, vec![MID.to_string()]);

    let meetings_root = store.root().join("Meetings");
    let meetings_before = tree(&meetings_root);
    let source_before = tree(&source);

    // 先预检一次（内容未变 → existing），随后修改临时副本的 meeting.json。
    let pre = preview_source(&store, &source).unwrap();
    assert_eq!(pre.migration.skipped, vec![MID.to_string()]);
    let meeting_json = source.join(MID).join("meeting.json");
    let mut value = read_json(&meeting_json);
    value["title"] = serde_json::json!("新品设计评审（改动）");
    write_json(&meeting_json, &value);

    // 源目录已变化：旧 token 必须被拒绝，且不产生任何写入。
    let err = import_with_token(&store, &source, &pre.token).unwrap_err();
    assert_eq!(err.code, "STALE_REVISION");
    assert_eq!(meeting_count(&store), 1);
    assert_eq!(tree(&meetings_root), meetings_before);

    // 重新预检：同 UUID 内容不同 → conflict。
    let pre2 = preview_source(&store, &source).unwrap();
    assert!(pre2.migration.created.is_empty());
    assert!(pre2.migration.skipped.is_empty());
    assert_eq!(pre2.migration.conflicts, vec![MID.to_string()]);
    assert_eq!(pre2.report["items"][0]["state"], "conflict");
    assert!(pre2.report["items"][0]["reason"]
        .as_str()
        .unwrap()
        .contains("内容不同"));

    let direct = preview_and_import(&store, &source, false).unwrap();
    assert!(direct.created.is_empty());
    assert_eq!(direct.conflicts, vec![MID.to_string()]);

    // 数据库与既有文件保持不变。
    let title: String = store
        .read(|c| Ok(c.query_row("SELECT title FROM meetings WHERE id=?1", [MID], |r| r.get::<_, String>(0)).unwrap()))
        .unwrap();
    assert_eq!(title, "新品设计评审");
    assert_eq!(tree(&meetings_root), meetings_before);
    assert_eq!(count(&store, "imports"), 1);
    // 源目录只被测试自身改动，fixtures 原目录不受影响。
    assert_ne!(source_before, tree(&source));
    assert_eq!(
        read_json(&fixture_meeting().join("meeting.json"))["title"],
        "新品设计评审"
    );
}

// ---------------------------------------------------------------------------
// T04 PCM 截断/损坏：确认前截断被拒绝；非普通文件在预检阻断
// ---------------------------------------------------------------------------

#[test]
fn pcm_truncation_and_corruption_are_rejected_without_partial_meeting() {
    // A) 预检后截断 PCM，确认令牌必须失败且无半成品。
    let temp = TempDir::new().unwrap();
    let source = copy_fixture(&temp, false);
    let store = open_store(&temp);
    let pre = preview_source(&store, &source).unwrap();
    assert_eq!(pre.migration.created, vec![MID.to_string()]);
    let pcm = source.join(MID).join("microphone.pcm");
    let file = fs::OpenOptions::new().write(true).open(&pcm).unwrap();
    file.set_len(1_000_000).unwrap();
    drop(file);
    let err = import_with_token(&store, &source, &pre.token).unwrap_err();
    assert_eq!(err.code, "STALE_REVISION");
    assert_eq!(meeting_count(&store), 0);
    assert!(!store.meeting_dir(MID).exists());
    for table in ["tracks", "entries", "docs", "segments", "minutes", "jobs", "imports", "journal"] {
        assert_eq!(count(&store, table), 0, "{table} 不应有半成品行");
    }
    assert!(!store.temp_dir().join(format!("import-{}", pre.token)).exists());
    assert!(!store
        .jobs_dir()
        .join("imports")
        .join(&pre.token)
        .join("raw")
        .exists());

    // B) PCM 被损坏为非普通文件（目录）：预检直接阻断，不建会议。
    let temp2 = TempDir::new().unwrap();
    let source2 = copy_fixture(&temp2, false);
    let store2 = open_store(&temp2);
    let pcm2 = source2.join(MID).join("meeting.pcm");
    fs::remove_file(&pcm2).unwrap();
    fs::create_dir(&pcm2).unwrap();
    let pre_bad = preview_source(&store2, &source2).unwrap();
    assert!(pre_bad.migration.created.is_empty());
    assert_eq!(pre_bad.migration.conflicts, vec![MID.to_string()]);
    assert_eq!(pre_bad.report["items"][0]["state"], "blocked");
    let direct = preview_and_import(&store2, &source2, false).unwrap();
    assert!(direct.created.is_empty());
    assert_eq!(direct.conflicts, vec![MID.to_string()]);
    assert_eq!(meeting_count(&store2), 0);
    assert!(!store2.meeting_dir(MID).exists());
    for table in ["tracks", "entries", "docs", "minutes", "jobs", "imports"] {
        assert_eq!(count(&store2, table), 0, "{table} 不应有半成品行");
    }
}

// ---------------------------------------------------------------------------
// T04b spec 1.2：预检时即存在的 PCM 时长差/奇数尾字节是 warning，仍可导入
// ---------------------------------------------------------------------------

#[test]
fn pcm_duration_mismatch_and_odd_tail_at_preflight_are_warnings_per_spec() {
    let temp = TempDir::new().unwrap();
    let source = copy_fixture(&temp, false);
    let store = open_store(&temp);
    let pcm = source.join(MID).join("microphone.pcm");
    // 10 秒 + 1 个不完整样本字节（960001 字节）。
    let file = fs::OpenOptions::new().write(true).open(&pcm).unwrap();
    file.set_len(960_001).unwrap();
    drop(file);
    let truncated_sha = sha_file(&pcm);

    let pre = preview_source(&store, &source).unwrap();
    assert_eq!(pre.migration.created, vec![MID.to_string()]);
    let issues = pre.report["items"][0]["issues"].as_array().unwrap();
    assert!(issues.iter().any(|i| i["code"] == "duration_mismatch"));
    assert!(issues.iter().any(|i| i["code"] == "odd_pcm_length"));
    let plan_tracks = pre.report["items"][0]["plan"]["tracks"].as_array().unwrap();
    let mic = plan_tracks
        .iter()
        .find(|t| t["track"] == "microphone")
        .unwrap();
    assert_eq!(mic["frames"], 480_000);
    assert_eq!(mic["bytes"], 960_001);
    assert_eq!(mic["oddTail"], true);

    let migration = import_with_token(&store, &source, &pre.token).unwrap();
    assert_eq!(migration.created, vec![MID.to_string()]);
    // preview/confirm 的 library 形状一致（含 summarySettings 的 createdSkills 槽位）。
    let preview_lib = pre.migration.library.as_ref().unwrap();
    let done_lib = migration.library.as_ref().unwrap();
    let keys = |v: &Value| -> BTreeSet<String> {
        v.as_object()
            .map(|o| o.keys().cloned().collect())
            .unwrap_or_default()
    };
    assert_eq!(keys(preview_lib), keys(done_lib));
    for section in ["glossary", "voiceprints", "summarySettings"] {
        assert_eq!(
            keys(&preview_lib[section]),
            keys(&done_lib[section]),
            "{section} key 不一致"
        );
    }
    let done_report = read_json(&store.jobs_dir().join("imports").join(&pre.token).join("report.json"));
    assert_eq!(done_lib, &done_report["library"]);
    let frames: i64 = store
        .read(|c| Ok(c.query_row("SELECT frames FROM tracks WHERE meeting_id=?1 AND track='microphone'", [MID], |r| r.get::<_, i64>(0)).unwrap()))
        .unwrap();
    assert_eq!(frames, 480_000);
    let (duration_ms, extra_json): (i64, String) = store
        .read(|c| Ok(c.query_row("SELECT duration_ms,extra_json FROM meetings WHERE id=?1", [MID], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))).unwrap()))
        .unwrap();
    assert_eq!(duration_ms, 28_000, "声明时长保留，不用音轨覆盖");
    let extra: Value = serde_json::from_str(&extra_json).unwrap();
    assert_eq!(extra["importMarkers"]["durationMismatch"], serde_json::json!(["microphone"]));
    assert_eq!(extra["importMarkers"]["missingTracks"].as_array().unwrap().len(), 0);
    // 原样保留奇数尾字节，不补零不裁剪。
    let target = store.meeting_dir(MID).join("microphone.pcm");
    assert_eq!(fs::metadata(&target).unwrap().len(), 960_001);
    assert_eq!(sha_file(&target), truncated_sha);
    assert_eq!(
        sha_file(&store.meeting_dir(MID).join("meeting.pcm")),
        MEETING_PCM_SHA
    );
}

// ---------------------------------------------------------------------------
// T05 附件字节/hash 一致；entry.json 未知键保留
// ---------------------------------------------------------------------------

#[test]
fn attachment_bytes_and_entry_unknown_keys_are_preserved() {
    let temp = TempDir::new().unwrap();
    let source = copy_fixture(&temp, false);
    let store = open_store(&temp);
    let entry_path = source
        .join(MID)
        .join("Timeline")
        .join(SHOT_ID)
        .join("entry.json");
    let mut entry = read_json(&entry_path);
    entry["xEntry"] = serde_json::json!({"keep": "yes", "n": 1});
    write_json(&entry_path, &entry);
    let fixture_png = fs::read(fixture_meeting().join("Timeline").join(SHOT_ID).join("screenshot.png")).unwrap();
    let source_before = tree(&source);

    let migration = preview_and_import(&store, &source, false).unwrap();
    assert_eq!(migration.created, vec![MID.to_string()]);
    let target_png = store
        .meeting_dir(MID)
        .join("Timeline")
        .join(SHOT_ID)
        .join("screenshot.png");
    assert_eq!(fs::read(&target_png).unwrap(), fixture_png);
    assert_eq!(sha_file(&target_png), SHOT_SHA);
    let (sha, bytes): (String, i64) = store
        .read(|c| Ok(c.query_row("SELECT sha256,bytes FROM attachments WHERE id=?1", [SHOT_ID], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))).unwrap()))
        .unwrap();
    assert_eq!(sha, SHOT_SHA);
    assert_eq!(bytes, 2_966_695);

    let target_entry = read_json(
        &store
            .meeting_dir(MID)
            .join("Timeline")
            .join(SHOT_ID)
            .join("entry.json"),
    );
    assert_eq!(target_entry["id"], SHOT_ID);
    assert_eq!(target_entry["xEntry"]["keep"], "yes");
    assert_eq!(target_entry["xEntry"]["n"], 1);
    let raw_entry = read_json(
        &store
            .jobs_dir()
            .join("imports")
            .join(&migration.token)
            .join("raw")
            .join(MID)
            .join("Timeline")
            .join(SHOT_ID)
            .join("entry.json"),
    );
    assert_eq!(raw_entry["xEntry"]["keep"], "yes");
    assert_eq!(source_before, tree(&source));
}

// ---------------------------------------------------------------------------
// T07 写入阶段失败回滚：不产生半成品会议
// ---------------------------------------------------------------------------

#[test]
fn failure_during_database_commit_rolls_back_files_and_rows() {
    let temp = TempDir::new().unwrap();
    let source = copy_fixture(&temp, false);
    let store = open_store(&temp);
    let fake_id = "AAAAAAAA-AAAA-4AAA-8AAA-AAAAAAAAAAAA";
    // 预置一个占位会议，并用唯一 path 约束让本次音轨插入必然失败。
    store
        .write(|c| {
            c.execute(
                "INSERT INTO meetings(id,title,manual_title,source,started_at,duration_ms,status,revision,extra_json) VALUES(?1,?2,0,'feishu',?3,1000,'complete',1,'{}')",
                (fake_id, "占位会议", "2026-01-01T00:00:00Z"),
            )
            .unwrap();
            c.execute(
                "INSERT INTO tracks(meeting_id,track,path,sample_rate,channels,frames,sha256,origin_offset) VALUES(?1,'microphone',?2,48000,1,0,'x',0)",
                (fake_id, format!("Meetings/{MID}/microphone.pcm")),
            )
            .unwrap();
            Ok(())
        })
        .unwrap();
    let source_before = tree(&source);

    let err = preview_and_import(&store, &source, false).unwrap_err();
    assert_eq!(err.code, "INTERNAL", "约束失败应返回数据库错误：{}", err.message);
    // 目标目录、暂存、raw 均被清理。
    assert!(!store.meeting_dir(MID).exists());
    let temp_entries = fs::read_dir(store.temp_dir())
        .map(|rd| rd.filter_map(|e| e.ok()).count())
        .unwrap_or(0);
    assert_eq!(temp_entries, 0, "暂存目录应清理");
    // 仅占位会议存在，本次会议没有任何业务行。
    assert_eq!(meeting_count(&store), 1);
    for table in ["entries", "attachments", "docs", "speakers", "segments", "minutes", "results", "evidence", "jobs", "imports"] {
        assert_eq!(count(&store, table), 0, "{table} 不应有半成品行");
    }
    assert_eq!(
        store
            .read(|c| Ok(c.query_row("SELECT count(*) FROM tracks WHERE meeting_id=?1", [MID], |r| r.get::<_, i64>(0)).unwrap()))
            .unwrap(),
        0
    );
    let journal_states: Vec<String> = store
        .read(|c| {
            let mut stmt = c.prepare("SELECT state FROM journal").unwrap();
            let rows = stmt.query_map([], |r| r.get::<_, String>(0)).unwrap().collect::<Result<Vec<_>, _>>().unwrap();
            Ok(rows)
        })
        .unwrap();
    assert_eq!(journal_states, vec!["failed".to_string()]);
    assert_eq!(source_before, tree(&source));
    assert_eq!(
        store
            .read(|c| Ok(c.query_row("SELECT count(*) FROM jobs WHERE stage NOT IN ('failed','cancelled','complete')", [], |r| r.get::<_, i64>(0)).unwrap()))
            .unwrap(),
        0
    );
}

// ---------------------------------------------------------------------------
// T08 不继承 Mac 归档与密钥；默认导入术语库、声纹不兼容隔离
// ---------------------------------------------------------------------------

#[test]
fn archive_secrets_and_incompatible_voiceprints_are_not_inherited() {
    let temp = TempDir::new().unwrap();
    let source = copy_fixture(&temp, false);
    let store = open_store(&temp);
    let meeting_dir = source.join(MID);
    write_json(
        &meeting_dir.join("archive-status.json"),
        &serde_json::json!({"folder": "/Users/demo/Obsidian/声迹旧归档", "model": "senseVoice"}),
    );
    write_json(
        &source.join("summary-settings.json"),
        &serde_json::json!({
            "connection": {"remote": true, "endpoint": "https://api.example.com", "model": "deepseek", "sendsImages": true, "apiKey": "sk-mac-secret"},
            "active": "33333333-3333-4333-8333-333333333333",
            "custom": [{"id": "33333333-3333-4333-8333-333333333333", "name": "Mac 模板", "instructions": "按项目整理"}]
        }),
    );
    fs::create_dir_all(source.join("Voiceprints")).unwrap();
    write_json(
        &source.join("Voiceprints").join("profiles.json"),
        &serde_json::json!({
            "version": 99,
            "profiles": [{
                "id": "11111111-1111-4111-8111-111111111111",
                "name": "我",
                "isOwner": true,
                "samples": [{"meetingID": MID, "track": "microphone", "startFrame": 0, "endFrame": 48000, "vector": [0.1, 0.2, 0.3]}]
            }]
        }),
    );
    fs::create_dir_all(source.join("Glossary")).unwrap();
    write_json(
        &source.join("Glossary").join("entries.json"),
        &serde_json::json!([{"id": "22222222-2222-4222-8222-222222222222", "standard": "AURA", "variants": ["aura"], "note": "", "policy": "automatic"}]),
    );

    let pre = preview_source(&store, &source).unwrap();
    assert_eq!(pre.migration.created, vec![MID.to_string()]);
    let preview_text = pre.report.to_string();
    assert!(!preview_text.contains("sk-mac-secret"), "预检报告不得带出 Mac 密钥");
    assert!(!preview_text.contains("/Users/demo/Obsidian"), "预检报告不得带出旧归档路径");
    assert_eq!(pre.report["library"]["voiceprints"]["compatible"], false);
    assert_eq!(pre.report["library"]["voiceprints"]["imported"], false);
    assert_eq!(pre.report["library"]["summarySettings"]["hasConnection"], true);
    assert_eq!(pre.report["library"]["summarySettings"]["imported"], false);
    assert_eq!(pre.report["library"]["summarySettings"]["customSkills"], 1);
    assert_eq!(
        pre.report["library"]["summarySettings"]["plannedSkills"][0]["id"],
        "33333333-3333-4333-8333-333333333333"
    );
    assert_eq!(
        pre.report["library"]["summarySettings"]["plannedSkills"][0]["action"],
        "import"
    );
    assert_eq!(pre.report["library"]["glossary"]["present"], true);
    assert_eq!(pre.report["library"]["glossary"]["entries"], 1);
    assert_eq!(pre.report["library"]["glossary"]["imported"], false);
    assert_eq!(
        pre.report["items"][0]["plan"]["archiveStatusIgnored"],
        true
    );

    // archive-status.json 不参与 source_hash，改它不应导致 STALE_REVISION。
    write_json(
        &meeting_dir.join("archive-status.json"),
        &serde_json::json!({"folder": "/Users/demo/Obsidian/另一个目录"}),
    );
    let migration = import_with_token(&store, &source, &pre.token).unwrap();
    assert_eq!(migration.created, vec![MID.to_string()]);

    // 归档、声纹、Inbox 不导入；术语库按默认选择导入；密钥和旧路径不写入数据库。
    for table in ["archives", "profiles", "samples", "term_batches", "consents"] {
        assert_eq!(count(&store, table), 0, "{table} 不应被写入");
    }
    assert_eq!(count(&store, "terms"), 1);
    assert_eq!(count(&store, "categories"), 3);
    let term_row: (String, String, String, String, String, String, String, String) = store
        .read(|c| {
            Ok(c.query_row(
                "SELECT id,category_id,standard,policy,variants_json,aliases_json,confirmed_json,note FROM terms WHERE standard='AURA'",
                [],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                        r.get::<_, String>(4)?,
                        r.get::<_, String>(5)?,
                        r.get::<_, String>(6)?,
                        r.get::<_, String>(7)?,
                    ))
                },
            )
            .unwrap())
        })
        .unwrap();
    assert_eq!(term_row.0, "22222222-2222-4222-8222-222222222222");
    assert_eq!(term_row.1, "builtin-行业专业术语");
    assert_eq!(term_row.2, "AURA");
    assert_eq!(term_row.3, "automatic");
    assert_eq!(term_row.4, "[\"aura\"]");
    assert_eq!(term_row.5, "[]");
    assert_eq!(term_row.6, "[]");
    assert_eq!(term_row.7, "");
    assert_eq!(migration.library.as_ref().unwrap()["glossary"]["created"], 1);
    assert_eq!(migration.library.as_ref().unwrap()["glossary"]["imported"], true);
    assert_eq!(
        migration.library.as_ref().unwrap()["voiceprints"]["compatible"],
        false
    );
    assert_eq!(
        migration.library.as_ref().unwrap()["voiceprints"]["createdProfiles"],
        0
    );
    let settings: Vec<String> = store
        .read(|c| {
            let mut stmt = c.prepare("SELECT value_json FROM settings").unwrap();
            let rows = stmt.query_map([], |r| r.get::<_, String>(0)).unwrap().collect::<Result<Vec<_>, _>>().unwrap();
            Ok(rows)
        })
        .unwrap();
    for value in &settings {
        assert!(!value.contains("sk-mac-secret"));
        assert!(!value.contains("/Users/demo/Obsidian"));
    }
    let meeting_extra: String = store
        .read(|c| Ok(c.query_row("SELECT extra_json FROM meetings WHERE id=?1", [MID], |r| r.get::<_, String>(0)).unwrap()))
        .unwrap();
    assert!(!meeting_extra.contains("/Users/demo/Obsidian"));
    assert!(!meeting_extra.contains("sk-mac-secret"));
    let report_text = fs::read_to_string(store.jobs_dir().join("imports").join(&pre.token).join("report.json")).unwrap();
    assert!(!report_text.contains("sk-mac-secret"));
    assert!(!report_text.contains("/Users/demo/Obsidian"));
    // 自定义模板导入为未激活 Skill；当前模板不自动改写，仍保持默认通用。
    let prefs: String = store
        .read(|c| Ok(c.query_row("SELECT value_json FROM settings WHERE key='preferences'", [], |r| r.get::<_, String>(0)).unwrap()))
        .unwrap();
    assert!(prefs.contains("00000000-0000-0000-0000-000000000003"));
    assert!(!prefs.contains("33333333-3333-4333-8333-333333333333"));
    assert_eq!(count(&store, "skills"), 4);
    let imported_skill: (String, String, String, i64, i64, String) = store
        .read(|c| {
            Ok(c.query_row(
                "SELECT id,name,body,revision,active,origin FROM skills WHERE origin='mac-import'",
                [],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, i64>(3)?,
                        r.get::<_, i64>(4)?,
                        r.get::<_, String>(5)?,
                    ))
                },
            )
            .unwrap())
        })
        .unwrap();
    assert_eq!(
        imported_skill,
        (
            "33333333-3333-4333-8333-333333333333".to_string(),
            "Mac 模板".to_string(),
            "按项目整理".to_string(),
            1,
            0,
            "mac-import".to_string()
        )
    );
    let done_report = read_json(
        &store
            .jobs_dir()
            .join("imports")
            .join(&pre.token)
            .join("report.json"),
    );
    assert_eq!(done_report["skills"]["created"].as_array().unwrap().len(), 1);
    assert_eq!(
        done_report["skills"]["created"][0]["id"],
        "33333333-3333-4333-8333-333333333333"
    );
    assert_eq!(
        done_report["skills"]["active"]["windowsSkillId"],
        "33333333-3333-4333-8333-333333333333"
    );
    assert_eq!(done_report["skills"]["active"]["applied"], false);
    assert_eq!(done_report["library"]["summarySettings"]["imported"], true);
    assert_eq!(
        done_report["library"]["summarySettings"]["createdSkills"][0]["id"],
        "33333333-3333-4333-8333-333333333333"
    );
    // 旧归档文件只作为原件留在 raw 快照（审计用途），不进入业务表。
    let raw_archive = store
        .jobs_dir()
        .join("imports")
        .join(&pre.token)
        .join("raw")
        .join(MID)
        .join("archive-status.json");
    assert!(raw_archive.is_file());
    assert!(store
        .jobs_dir()
        .join("imports")
        .join(&pre.token)
        .join("raw")
        .join("library")
        .join("Glossary")
        .join("entries.json")
        .is_file());
    // 默认未选声纹：profiles.json 不进 raw 快照。
    assert!(!store
        .jobs_dir()
        .join("imports")
        .join(&pre.token)
        .join("raw")
        .join("library")
        .join("Voiceprints")
        .exists());
}

// ---------------------------------------------------------------------------
// T09 会后任务恢复为静态历史，不自动续跑
// ---------------------------------------------------------------------------

#[test]
fn post_meeting_job_becomes_static_history_and_never_resumes() {
    // A) 未完成阶段 → cancelled + IMPORTED_INCOMPLETE。
    let temp = TempDir::new().unwrap();
    let source = copy_fixture(&temp, false);
    let store = open_store(&temp);
    write_json(
        &source.join(MID).join("post-meeting-job.json"),
        &serde_json::json!({"id": MID, "model": "senseVoice", "mode": "transcriptAndSummary", "stage": "analyzing"}),
    );
    let migration = preview_and_import(&store, &source, false).unwrap();
    assert_eq!(migration.created, vec![MID.to_string()]);
    let (stage, error_code, error_json, can_cancel, params_json): (String, Option<String>, Option<String>, i64, String) = store
        .read(|c| {
            Ok(c.query_row(
                "SELECT stage,error_code,error_json,can_cancel,params_json FROM jobs WHERE meeting_id=?1",
                [MID],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?, r.get::<_, Option<String>>(2)?, r.get::<_, i64>(3)?, r.get::<_, String>(4)?)),
            ).unwrap())
        })
        .unwrap();
    assert_eq!(stage, "cancelled");
    assert_eq!(error_code.as_deref(), Some("IMPORTED_INCOMPLETE"));
    let error: Value = serde_json::from_str(error_json.as_deref().unwrap()).unwrap();
    assert_eq!(error["code"], "IMPORTED_INCOMPLETE");
    assert_eq!(can_cancel, 0);
    let params: Value = serde_json::from_str(&params_json).unwrap();
    assert_eq!(params["imported"], true);
    assert_eq!(params["sourceStage"], "analyzing");
    let live: i64 = store
        .read(|c| Ok(c.query_row("SELECT count(*) FROM jobs WHERE stage NOT IN ('failed','cancelled','complete')", [], |r| r.get::<_, i64>(0)).unwrap()))
        .unwrap();
    assert_eq!(live, 0, "导入任务不得进入 live 队列");
    let outbox: i64 = store
        .read(|c| Ok(c.query_row("SELECT count(*) FROM outbox", [], |r| r.get::<_, i64>(0)).unwrap()))
        .unwrap();
    assert_eq!(outbox, 1, "只允许 migration.changed，不应排任何云端请求");

    // B) Mac 端 failed → failed + MAC_JOB_FAILED，保留错误原文。
    let temp2 = TempDir::new().unwrap();
    let source2 = copy_fixture(&temp2, false);
    let store2 = open_store(&temp2);
    write_json(
        &source2.join(MID).join("post-meeting-job.json"),
        &serde_json::json!({"id": MID, "model": "senseVoice", "mode": "transcript", "stage": "failed", "error": "云端识别失败：演示错误"}),
    );
    let migration2 = preview_and_import(&store2, &source2, false).unwrap();
    assert_eq!(migration2.created, vec![MID.to_string()]);
    let (stage, error_code, error_json, params_json): (String, Option<String>, Option<String>, String) = store2
        .read(|c| {
            Ok(c.query_row(
                "SELECT stage,error_code,error_json,params_json FROM jobs WHERE meeting_id=?1",
                [MID],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?, r.get::<_, Option<String>>(2)?, r.get::<_, String>(3)?)),
            ).unwrap())
        })
        .unwrap();
    assert_eq!(stage, "failed");
    assert_eq!(error_code.as_deref(), Some("MAC_JOB_FAILED"));
    let error: Value = serde_json::from_str(error_json.as_deref().unwrap()).unwrap();
    assert_eq!(error["code"], "MAC_JOB_FAILED");
    assert_eq!(error["message"], "云端识别失败：演示错误");
    let params: Value = serde_json::from_str(&params_json).unwrap();
    assert_eq!(params["error"], "云端识别失败：演示错误");

    // C) complete 但缺少对应纪要 → failed + IMPORT_OUTPUT_MISSING。
    let temp3 = TempDir::new().unwrap();
    let source3 = copy_fixture(&temp3, false);
    let store3 = open_store(&temp3);
    fs::remove_file(source3.join(MID).join("analysis-senseVoice.json")).unwrap();
    let migration3 = preview_and_import(&store3, &source3, false).unwrap();
    assert_eq!(migration3.created, vec![MID.to_string()]);
    let (stage, error_code): (String, Option<String>) = store3
        .read(|c| Ok(c.query_row("SELECT stage,error_code FROM jobs WHERE meeting_id=?1", [MID], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?))).unwrap()))
        .unwrap();
    assert_eq!(stage, "failed");
    assert_eq!(error_code.as_deref(), Some("IMPORT_OUTPUT_MISSING"));
    let extra: String = store3
        .read(|c| Ok(c.query_row("SELECT extra_json FROM meetings WHERE id=?1", [MID], |r| r.get::<_, String>(0)).unwrap()))
        .unwrap();
    let extra: Value = serde_json::from_str(&extra).unwrap();
    assert_eq!(extra["importMarkers"]["missingMinutes"], serde_json::json!(["senseVoice"]));
    assert_eq!(count(&store3, "minutes"), 0);
    assert_eq!(count(&store3, "jobs"), 1);
}

// ---------------------------------------------------------------------------
// T06 人工层、旧稿、旧纪要、未知字段完整保留
// ---------------------------------------------------------------------------

#[test]
fn manual_layers_previous_history_and_unknown_fields_are_preserved() {
    let temp = TempDir::new().unwrap();
    let source = copy_fixture(&temp, false);
    let store = open_store(&temp);
    let meeting_dir = source.join(MID);
    let transcript_path = meeting_dir.join("transcript-senseVoice.json");

    // 未知字段：meeting / task / analysis / segment。
    let mut meeting = read_json(&meeting_dir.join("meeting.json"));
    meeting["xMeeting"] = serde_json::json!({"keep": "m"});
    write_json(&meeting_dir.join("meeting.json"), &meeting);
    let mut job = read_json(&meeting_dir.join("post-meeting-job.json"));
    job["refreshCloudDraft"] = serde_json::json!(true);
    job["xJob"] = serde_json::json!({"n": 7});
    write_json(&meeting_dir.join("post-meeting-job.json"), &job);
    let analysis_path = meeting_dir.join("analysis-senseVoice.json");
    let mut analysis = read_json(&analysis_path);
    analysis["xAnalysis"] = serde_json::json!({"note": "keep"});
    write_json(&analysis_path, &analysis);

    let original = read_json(&transcript_path);
    // 上一版逐字稿（非活动版本）。
    let mut previous = original.clone();
    previous["segments"][7]["text"] = serde_json::json!("大家一致同意，夜间亮度降低一半（旧稿）。");
    let previous_path = meeting_dir.join("transcript-senseVoice-previous.json");
    write_json(&previous_path, &previous);
    let previous_sha = sha_file(&previous_path);

    // 当前稿：原稿 manualText（会被 text-edits 覆盖）、回声复核标记、未知字段。
    let mut current = original.clone();
    current["segments"][0]["manualText"] = serde_json::json!("先看一下三款配色（旧人工稿）。");
    current["segments"][0]["xSeg"] = serde_json::json!("u0");
    current["segments"][1]["priorEditsNeedReview"] = serde_json::json!(true);
    current["segments"][5]["priorEditsNeedReview"] = serde_json::json!(true);
    write_json(&transcript_path, &current);
    let transcript_sha = sha_file(&transcript_path);

    // speakers 注解：revision 匹配；T2 回声隐藏，T3 人工改派 + 回声（可见）。
    let mut assignments = Vec::new();
    for i in 0..8 {
        let mut item = serde_json::json!({
            "speakerID": original["segments"][i]["speakerID"].clone(),
            "override": false,
            "possibleEcho": false,
            "echoDuplicate": false,
        });
        if i == 1 {
            item["possibleEcho"] = serde_json::json!(true);
            item["echoDuplicate"] = serde_json::json!(true);
        }
        if i == 2 {
            item["override"] = serde_json::json!(true);
            item["echoDuplicate"] = serde_json::json!(true);
        }
        assignments.push(item);
    }
    write_json(
        &meeting_dir.join("speakers-senseVoice.json"),
        &serde_json::json!({
            "revision": transcript_sha,
            "speakers": original["speakers"].clone(),
            "assignments": assignments,
        }),
    );

    // glossary 注解：T4 术语校正 + 待确认；T5 金额校正 + 待确认。
    let mut corrections = vec![serde_json::Value::Null; 8];
    corrections[3] = serde_json::json!({
        "correctedText": "夜间模式下，指示灯亮度降低一半。",
        "replacements": 1,
        "reviews": [{"original": "一半", "candidates": ["一半", "50%"]}]
    });
    let mut amounts = vec![serde_json::Value::Null; 8];
    amounts[4] = serde_json::json!({
        "correctedText": "这批样机，许宁负责，周五寄出。",
        "replacements": 0,
        "reviews": [{"original": "周五", "candidates": ["周五", "周五前"]}]
    });
    write_json(
        &meeting_dir.join("glossary-senseVoice.json"),
        &serde_json::json!({
            "revision": transcript_sha,
            "corrections": corrections,
            "amounts": amounts,
        }),
    );

    // text-edits：唯一候选但 revision 不匹配 → revision_unverified 应用；
    // current 覆盖原稿 manualText；confirmedTerms 应用“一半”→“50%”并消掉待确认术语。
    let text_edits_name = format!("text-edits-senseVoice-{}.json", "0".repeat(64));
    write_json(
        &meeting_dir.join(&text_edits_name),
        &serde_json::json!({
            "current": {"0": "先看一下音箱的三款配色。"},
            "confirmedTerms": {"一半": "50%"}
        }),
    );

    // SummaryHistory 旧版纪要。
    fs::create_dir_all(meeting_dir.join("SummaryHistory")).unwrap();
    let history_path = meeting_dir
        .join("SummaryHistory")
        .join("senseVoice-11111111-1111-4111-8111-111111111111.json");
    write_json(
        &history_path,
        &serde_json::json!({
            "markdown": "# 旧版纪要\n\n这是覆盖前的旧稿。",
            "createdAt": 818999000.0,
            "transcriptSegments": 8,
            "screenshots": 1,
            "notes": 1,
            "inputRevision": "old-input-revision",
            "skillVersion": 6,
            "summaryStyle": "general",
            "tasks": []
        }),
    );
    let source_before = tree(&source);

    let migration = preview_and_import(&store, &source, false).unwrap();
    assert_eq!(migration.created, vec![MID.to_string()]);

    // ---- docs：上一版 rev1 非活动，当前稿 rev2 活动，parent 指向上一版 ----
    let docs: Vec<(String, String, i64, i64, Option<String>, String)> = store
        .read(|c| {
            let mut stmt = c
                .prepare("SELECT id,model,revision,active,parent_id,input_hash FROM docs WHERE meeting_id=?1 ORDER BY revision")
                .unwrap();
            let rows = stmt
                .query_map([MID], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, i64>(2)?,
                        r.get::<_, i64>(3)?,
                        r.get::<_, Option<String>>(4)?,
                        r.get::<_, String>(5)?,
                    ))
                })
                .unwrap()
                .collect::<Result<Vec<_>, _>>()
                .unwrap();
            Ok(rows)
        })
        .unwrap();
    assert_eq!(docs.len(), 2, "应同时导入上一版与当前稿");
    let prev_doc = docs[0].0.clone();
    let cur_doc = docs[1].0.clone();
    assert_eq!(docs[0].1, "senseVoice");
    assert_eq!(docs[0].2, 1);
    assert_eq!(docs[0].3, 0);
    assert!(docs[0].4.is_none());
    assert_eq!(docs[0].5, previous_sha);
    assert_eq!(docs[1].1, "senseVoice");
    assert_eq!(docs[1].2, 2);
    assert_eq!(docs[1].3, 1);
    assert_eq!(docs[1].4.as_deref(), Some(prev_doc.as_str()));
    assert_eq!(docs[1].5, transcript_sha);

    // 上一版内容不丢失。
    let prev_seg8: (String, i64) = store
        .read(|c| Ok(c.query_row("SELECT raw,ordinal FROM segments WHERE doc_id=?1 AND id='seg-8'", [prev_doc.as_str()], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))).unwrap()))
        .unwrap();
    assert_eq!(prev_seg8.0, "大家一致同意，夜间亮度降低一半（旧稿）。");

    // ---- 当前稿人工层 ----
    let segs: Vec<(String, Option<String>, Option<String>, Option<String>, i64, i64, i64, i64, i64, String)> = store
        .read(|c| {
            let mut stmt = c
                .prepare("SELECT id,manual_text,glossary_text,amount_text,speaker_override,needs_review,possible_echo,duplicate,restored,details_json FROM segments WHERE doc_id=?1 ORDER BY ordinal")
                .unwrap();
            let rows = stmt
                .query_map([cur_doc.as_str()], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, Option<String>>(1)?,
                        r.get::<_, Option<String>>(2)?,
                        r.get::<_, Option<String>>(3)?,
                        r.get::<_, i64>(4)?,
                        r.get::<_, i64>(5)?,
                        r.get::<_, i64>(6)?,
                        r.get::<_, i64>(7)?,
                        r.get::<_, i64>(8)?,
                        r.get::<_, String>(9)?,
                    ))
                })
                .unwrap()
                .collect::<Result<Vec<_>, _>>()
                .unwrap();
            Ok(rows)
        })
        .unwrap();
    assert_eq!(segs.len(), 8);
    // T1：text-edits current 覆盖原稿 manualText；未知键留在 details_json。
    assert_eq!(segs[0].1.as_deref(), Some("先看一下音箱的三款配色。"));
    let d0: Value = serde_json::from_str(&segs[0].9).unwrap();
    assert_eq!(d0["unknown"]["xSeg"], "u0");
    assert_eq!(d0["original"]["manualText"], "先看一下三款配色（旧人工稿）。");
    // T2：回声隐藏；priorEditsNeedReview 留在 details，needs_review=0 以保持隐藏语义。
    assert_eq!(segs[1].4, 0);
    assert_eq!(segs[1].5, 0);
    assert_eq!(segs[1].6, 1);
    assert_eq!(segs[1].7, 1);
    assert_eq!(segs[1].8, 0);
    let d1: Value = serde_json::from_str(&segs[1].9).unwrap();
    assert_eq!(d1["priorEditsNeedReview"], true);
    // T3：人工改派 + 回声，override=1 时不隐藏。
    assert_eq!(segs[2].4, 1);
    assert_eq!(segs[2].5, 0);
    assert_eq!(segs[2].6, 0);
    assert_eq!(segs[2].7, 1);
    // T4：glossary 校正 + confirmedTerms 生效；待确认术语被消掉。
    assert_eq!(
        segs[3].2.as_deref(),
        Some("夜间模式下，指示灯亮度降低50%。")
    );
    assert!(segs[3].3.is_none());
    assert_eq!(segs[3].1, None);
    // T5：amount 校正保留；金额待确认行保留。
    assert_eq!(
        segs[4].3.as_deref(),
        Some("这批样机，许宁负责，周五寄出。")
    );
    assert!(segs[4].2.is_none());
    // T6：非回声段的 priorEditsNeedReview → needs_review=1。
    assert_eq!(segs[5].5, 1);
    assert_eq!(segs[5].7, 0);
    // T8：confirmedTerms 在无校正文的段上生成 glossary 校正。
    assert_eq!(
        segs[7].2.as_deref(),
        Some("大家一致同意，夜间亮度降低50%。")
    );
    assert!(segs[7].1.is_none());

    let hidden: Vec<(String, i64)> = store
        .read(|c| {
            let mut stmt = c.prepare("SELECT id,hidden FROM display_segments WHERE doc_id=?1 ORDER BY ordinal").unwrap();
            let rows = stmt.query_map([cur_doc.as_str()], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))).unwrap().collect::<Result<Vec<_>, _>>().unwrap();
            Ok(rows)
        })
        .unwrap();
    for (id, hidden) in &hidden {
        let expected = if id == "seg-2" { 1 } else { 0 };
        assert_eq!(*hidden, expected, "{id} 的隐藏状态");
    }

    // 说话人：注解匹配时整体替换，确认状态与 match 来源保留。
    let speakers: Vec<(String, String, i64, Option<String>)> = store
        .read(|c| {
            let mut stmt = c.prepare("SELECT id,name,confirmed,match_state FROM speakers WHERE doc_id=?1 ORDER BY id").unwrap();
            let rows = stmt.query_map([cur_doc.as_str()], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?, r.get::<_, Option<String>>(3)?))).unwrap().collect::<Result<Vec<_>, _>>().unwrap();
            Ok(rows)
        })
        .unwrap();
    assert_eq!(
        speakers,
        vec![
            ("a".to_string(), "林晨".to_string(), 1, Some("manual".to_string())),
            ("b".to_string(), "许宁".to_string(), 1, Some("manual".to_string())),
        ]
    );

    // 待确认行：只剩 T5 金额待确认（周五），术语待确认已被 confirmedTerms 消除。
    let reviews: Vec<(String, String, String, String, String, String)> = store
        .read(|c| {
            let mut stmt = c.prepare("SELECT segment_id,kind,original,candidate,choice,payload_json FROM text_reviews WHERE doc_id=?1 ORDER BY segment_id").unwrap();
            let rows = stmt.query_map([cur_doc.as_str()], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?, r.get::<_, String>(4)?, r.get::<_, String>(5)?))).unwrap().collect::<Result<Vec<_>, _>>().unwrap();
            Ok(rows)
        })
        .unwrap();
    assert_eq!(reviews.len(), 1);
    assert_eq!(reviews[0].0, "seg-5");
    assert_eq!(reviews[0].1, "amount");
    assert_eq!(reviews[0].2, "周五");
    assert_eq!(reviews[0].3, "周五");
    assert_eq!(reviews[0].4, "pending");
    let payload: Value = serde_json::from_str(&reviews[0].5).unwrap();
    assert_eq!(payload["candidates"], serde_json::json!(["周五", "周五前"]));

    // ---- 纪要旧版与当前版 ----
    let minutes: Vec<(String, i64, i64, String, String, Option<String>)> = store
        .read(|c| {
            let mut stmt = c.prepare("SELECT id,revision,active,generated_at,body,manual_text FROM minutes WHERE meeting_id=?1 ORDER BY revision").unwrap();
            let rows = stmt.query_map([MID], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?, r.get::<_, i64>(2)?, r.get::<_, String>(3)?, r.get::<_, String>(4)?, r.get::<_, Option<String>>(5)?))).unwrap().collect::<Result<Vec<_>, _>>().unwrap();
            Ok(rows)
        })
        .unwrap();
    assert_eq!(minutes.len(), 2, "SummaryHistory 应作为非活动历史版本导入");
    assert_eq!(minutes[0].1, 1);
    assert_eq!(minutes[0].2, 0);
    assert_eq!(minutes[0].3, "2026-12-15T03:43:20Z");
    assert_eq!(minutes[0].4, "# 旧版纪要\n\n这是覆盖前的旧稿。");
    assert_eq!(minutes[1].1, 2);
    assert_eq!(minutes[1].2, 1);
    assert_eq!(minutes[1].3, "2026-12-15T03:53:45.733049Z");
    assert_eq!(minutes[1].4, analysis["markdown"].as_str().unwrap());
    assert!(minutes[1].5.is_none());
    let current_minutes_id = minutes[1].0.clone();
    let findings: String = store
        .read(|c| Ok(c.query_row("SELECT findings_json FROM minutes WHERE id=?1", [current_minutes_id.as_str()], |r| r.get::<_, String>(0)).unwrap()))
        .unwrap();
    let findings: Value = serde_json::from_str(&findings).unwrap();
    assert_eq!(findings["unknown"]["xAnalysis"]["note"], "keep");
    assert_eq!(findings["legacy"], true);
    assert_eq!(count(&store, "results"), 1);
    assert_eq!(count(&store, "evidence"), 1);
    // 旧版纪要没有 tasks，不产生 results。
    assert_eq!(
        store
            .read(|c| Ok(c.query_row("SELECT count(*) FROM results WHERE summary_id=?1", [minutes[0].0.as_str()], |r| r.get::<_, i64>(0)).unwrap()))
            .unwrap(),
        0
    );

    // ---- 会后任务：静态 complete，base_rev 指向当前稿 rev2；未知字段保留 ----
    let (stage, base_rev, base_doc_id, params_json): (String, i64, Option<String>, String) = store
        .read(|c| Ok(c.query_row("SELECT stage,base_rev,base_doc_id,params_json FROM jobs WHERE meeting_id=?1", [MID], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?, r.get::<_, Option<String>>(2)?, r.get::<_, String>(3)?))).unwrap()))
        .unwrap();
    assert_eq!(stage, "complete");
    assert_eq!(base_rev, 2);
    assert_eq!(base_doc_id.as_deref(), Some(cur_doc.as_str()));
    let params: Value = serde_json::from_str(&params_json).unwrap();
    assert_eq!(params["refreshCloudDraft"], true);
    assert_eq!(params["unknown"]["xJob"]["n"], 7);
    let meeting_extra: String = store
        .read(|c| Ok(c.query_row("SELECT extra_json FROM meetings WHERE id=?1", [MID], |r| r.get::<_, String>(0)).unwrap()))
        .unwrap();
    let meeting_extra: Value = serde_json::from_str(&meeting_extra).unwrap();
    assert_eq!(meeting_extra["xMeeting"]["keep"], "m");

    // ---- 报告告警 + raw 快照保存全部原件 ----
    let report = read_json(&store.jobs_dir().join("imports").join(&migration.token).join("report.json"));
    let issues = report["items"][0]["issues"].as_array().unwrap();
    assert!(issues.iter().any(|i| i["code"] == "revision_unverified"));
    assert_eq!(
        report["items"][0]["plan"]["unmatchedManualLayer"],
        serde_json::json!([])
    );
    assert_eq!(report["items"][0]["plan"]["docs"][0]["hasPrevious"], true);
    assert_eq!(report["items"][0]["plan"]["docs"][0]["manualLayer"]["manualText"], 1);
    let raw_dir = store
        .jobs_dir()
        .join("imports")
        .join(&migration.token)
        .join("raw")
        .join(MID);
    assert_eq!(sha_file(&raw_dir.join("transcript-senseVoice.json")), transcript_sha);
    assert_eq!(sha_file(&raw_dir.join("transcript-senseVoice-previous.json")), previous_sha);
    assert!(raw_dir.join("speakers-senseVoice.json").is_file());
    assert!(raw_dir.join("glossary-senseVoice.json").is_file());
    assert!(raw_dir.join(&text_edits_name).is_file());
    assert!(raw_dir
        .join("SummaryHistory")
        .join("senseVoice-11111111-1111-4111-8111-111111111111.json")
        .is_file());
    assert_eq!(source_before, tree(&source), "导入不得改动源目录");
}

// ---------------------------------------------------------------------------
// T06b 人工层 revision 不匹配：忽略、告警、原件进 raw
// ---------------------------------------------------------------------------

#[test]
fn unmatched_manual_layers_are_ignored_reported_and_kept_in_raw() {
    let temp = TempDir::new().unwrap();
    let source = copy_fixture(&temp, false);
    let store = open_store(&temp);
    let meeting_dir = source.join(MID);
    let original = read_json(&meeting_dir.join("transcript-senseVoice.json"));
    // 错误 revision 的 speakers 注解（尝试改名）。
    let assignments: Vec<Value> = (0..8)
        .map(|i| {
            serde_json::json!({
                "speakerID": original["segments"][i]["speakerID"].clone(),
                "override": false,
                "possibleEcho": false,
                "echoDuplicate": false,
            })
        })
        .collect();
    write_json(
        &meeting_dir.join("speakers-senseVoice.json"),
        &serde_json::json!({
            "revision": "deadbeef",
            "speakers": [
                {"id": "a", "name": "王五", "confirmedByUser": true},
                {"id": "b", "name": "赵六", "confirmedByUser": true}
            ],
            "assignments": assignments,
        }),
    );
    // 错误 revision 的 glossary 注解。
    let corrections: Vec<Value> = (0..8)
        .map(|_| {
            serde_json::json!({
                "correctedText": "不应应用的校正",
                "replacements": 0,
                "reviews": []
            })
        })
        .collect();
    write_json(
        &meeting_dir.join("glossary-senseVoice.json"),
        &serde_json::json!({"revision": "bad-revision", "corrections": corrections}),
    );
    // 两个 text-edits 候选且都不匹配 → 不猜、不应用。
    let te1 = format!("text-edits-senseVoice-{}.json", "1".repeat(64));
    let te2 = format!("text-edits-senseVoice-{}.json", "2".repeat(64));
    write_json(
        &meeting_dir.join(&te1),
        &serde_json::json!({"current": {"0": "不应应用 A"}}),
    );
    write_json(
        &meeting_dir.join(&te2),
        &serde_json::json!({"current": {"0": "不应应用 B"}}),
    );
    let source_before = tree(&source);

    let migration = preview_and_import(&store, &source, false).unwrap();
    assert_eq!(migration.created, vec![MID.to_string()]);

    // 说话人、文本、待确认保持原始稿。
    let doc_id: String = store
        .read(|c| Ok(c.query_row("SELECT id FROM docs WHERE meeting_id=?1 AND active=1", [MID], |r| r.get::<_, String>(0)).unwrap()))
        .unwrap();
    let speakers: Vec<(String, String, i64)> = store
        .read(|c| {
            let mut stmt = c.prepare("SELECT id,name,confirmed FROM speakers WHERE doc_id=?1 ORDER BY id").unwrap();
            let rows = stmt.query_map([doc_id.as_str()], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?))).unwrap().collect::<Result<Vec<_>, _>>().unwrap();
            Ok(rows)
        })
        .unwrap();
    assert_eq!(
        speakers,
        vec![
            ("a".to_string(), "林晨".to_string(), 1),
            ("b".to_string(), "许宁".to_string(), 1)
        ]
    );
    let (manual, glossary, amount): (Option<String>, Option<String>, Option<String>) = store
        .read(|c| Ok(c.query_row("SELECT manual_text,glossary_text,amount_text FROM segments WHERE doc_id=?1 AND id='seg-1'", [doc_id.as_str()], |r| Ok((r.get::<_, Option<String>>(0)?, r.get::<_, Option<String>>(1)?, r.get::<_, Option<String>>(2)?))).unwrap()))
        .unwrap();
    assert!(manual.is_none());
    assert!(glossary.is_none());
    assert!(amount.is_none());
    assert_eq!(count(&store, "text_reviews"), 0);

    // 报告标记 unmatched_manual_layer，未应用的名录进 importMarkers。
    let report = read_json(&store.jobs_dir().join("imports").join(&migration.token).join("report.json"));
    let issues = report["items"][0]["issues"].as_array().unwrap();
    let unmatched_codes = issues
        .iter()
        .filter(|i| i["code"] == "unmatched_manual_layer")
        .count();
    assert!(unmatched_codes >= 3, "应报告 speakers/glossary/text-edits 未匹配");
    let markers = serde_json::from_str::<Value>(
        &store
            .read(|c| Ok(c.query_row("SELECT extra_json FROM meetings WHERE id=?1", [MID], |r| r.get::<_, String>(0)).unwrap()))
            .unwrap(),
    )
    .unwrap();
    let unmatched = markers["importMarkers"]["unmatchedManualLayer"]
        .as_array()
        .unwrap();
    let names: Vec<&str> = unmatched.iter().map(|v| v.as_str().unwrap()).collect();
    assert!(names.contains(&"speakers-senseVoice.json"));
    assert!(names.contains(&"glossary-senseVoice.json"));
    assert!(names.contains(&te1.as_str()));
    assert!(names.contains(&te2.as_str()));

    // 原件都进 raw 快照。
    let raw_dir = store
        .jobs_dir()
        .join("imports")
        .join(&migration.token)
        .join("raw")
        .join(MID);
    assert!(raw_dir.join("speakers-senseVoice.json").is_file());
    assert!(raw_dir.join("glossary-senseVoice.json").is_file());
    assert!(raw_dir.join(&te1).is_file());
    assert!(raw_dir.join(&te2).is_file());
    assert_eq!(source_before, tree(&source));
}

// ---------------------------------------------------------------------------
// T10 ISO 日期字段、imported 来源与 recording→interrupted 映射
// ---------------------------------------------------------------------------

#[test]
fn iso_dates_imported_source_and_recording_status_are_mapped() {
    let temp = TempDir::new().unwrap();
    let source = copy_fixture(&temp, false);
    let store = open_store(&temp);
    let meeting_dir = source.join(MID);
    let mut meeting = read_json(&meeting_dir.join("meeting.json"));
    // ISO 字段单独解析：不套 2001 纪元偏移。
    meeting["startedAt"] = serde_json::json!("2026-12-15T02:14:35.611347Z");
    meeting["imported"] = serde_json::json!(true);
    meeting["status"] = serde_json::json!("recording");
    write_json(&meeting_dir.join("meeting.json"), &meeting);
    let analysis_path = meeting_dir.join("analysis-senseVoice.json");
    let mut analysis = read_json(&analysis_path);
    analysis["createdAt"] = serde_json::json!("2026-12-15T03:53:45.733049Z");
    write_json(&analysis_path, &analysis);

    let migration = preview_and_import(&store, &source, false).unwrap();
    assert_eq!(migration.created, vec![MID.to_string()]);
    let (source_col, status, started_at, extra_json): (String, String, String, String) = store
        .read(|c| {
            Ok(c.query_row(
                "SELECT source,status,started_at,extra_json FROM meetings WHERE id=?1",
                [MID],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                    ))
                },
            )
            .unwrap())
        })
        .unwrap();
    assert_eq!(source_col, "imported");
    assert_eq!(status, "interrupted");
    assert_eq!(started_at, "2026-12-15T02:14:35.611347Z");
    let extra: Value = serde_json::from_str(&extra_json).unwrap();
    assert_eq!(extra["sourceMode"], "feishu");
    assert_eq!(extra["sourceStatus"], "recording");
    assert_eq!(extra["imported"], true);
    assert_eq!(extra["sourceTitle"], "导入录音");
    assert_eq!(extra["trackTitle"], "源录音");
    assert_eq!(extra["importMarkers"]["sourceStatus"], "recording");
    let generated_at: String = store
        .read(|c| Ok(c.query_row("SELECT generated_at FROM minutes WHERE meeting_id=?1", [MID], |r| r.get::<_, String>(0)).unwrap()))
        .unwrap();
    assert_eq!(generated_at, "2026-12-15T03:53:45.733049Z");
    let report = read_json(
        &store
            .jobs_dir()
            .join("imports")
            .join(&migration.token)
            .join("report.json"),
    );
    let issues = report["items"][0]["issues"].as_array().unwrap();
    assert!(issues.iter().any(|i| i["code"] == "recording_incomplete"));
    // recording 不自动续跑：任务仍为静态终态，live 队列为空。
    let (stage, live): (String, i64) = store
        .read(|c| {
            let stage: String = c
                .query_row("SELECT stage FROM jobs WHERE meeting_id=?1", [MID], |r| r.get(0))
                .unwrap();
            let live: i64 = c
                .query_row("SELECT count(*) FROM jobs WHERE stage NOT IN ('failed','cancelled','complete')", [], |r| r.get(0))
                .unwrap();
            Ok((stage, live))
        })
        .unwrap();
    assert_eq!(stage, "complete");
    assert_eq!(live, 0);
}

// ---------------------------------------------------------------------------
// T11 损坏的 Timeline 事件跳过、raw 保留、不拖垮整场
// ---------------------------------------------------------------------------

#[test]
fn damaged_timeline_entries_are_skipped_and_kept_in_raw() {
    let temp = TempDir::new().unwrap();
    let source = copy_fixture(&temp, false);
    let store = open_store(&temp);
    let meeting_dir = source.join(MID);
    // 破坏截图 PNG 字节；清空笔记文字。
    let png = meeting_dir.join("Timeline").join(SHOT_ID).join("screenshot.png");
    fs::write(&png, b"not a png").unwrap();
    let note_path = meeting_dir.join("Timeline").join(NOTE_ID).join("entry.json");
    let mut note = read_json(&note_path);
    note["text"] = serde_json::json!("   ");
    write_json(&note_path, &note);
    let source_before = tree(&source);

    let migration = preview_and_import(&store, &source, false).unwrap();
    assert_eq!(migration.created, vec![MID.to_string()]);
    // 只剩重点事件；编号 ord 从 0 开始。
    let entries: Vec<(String, String, i64, Option<String>)> = store
        .read(|c| {
            let mut stmt = c
                .prepare("SELECT id,kind,ord,body FROM entries WHERE meeting_id=?1 ORDER BY ord")
                .unwrap();
            let rows = stmt
                .query_map([MID], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, i64>(2)?,
                        r.get::<_, Option<String>>(3)?,
                    ))
                })
                .unwrap()
                .collect::<Result<Vec<_>, _>>()
                .unwrap();
            Ok(rows)
        })
        .unwrap();
    assert_eq!(
        entries,
        vec![(HL_ID.to_string(), "highlight".to_string(), 0, Some("重点标记".to_string()))]
    );
    assert_eq!(count(&store, "attachments"), 0);
    let extra: Value = serde_json::from_str(
        &store
            .read(|c| Ok(c.query_row("SELECT extra_json FROM meetings WHERE id=?1", [MID], |r| r.get::<_, String>(0)).unwrap()))
            .unwrap(),
    )
    .unwrap();
    let skipped: Vec<String> = extra["importMarkers"]["skippedEntries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_string())
        .collect();
    assert_eq!(skipped, vec![SHOT_ID.to_string(), NOTE_ID.to_string()]);
    // 事件损坏不拖垮纪要/任务/证据。
    assert_eq!(count(&store, "minutes"), 1);
    assert_eq!(count(&store, "results"), 1);
    assert_eq!(count(&store, "evidence"), 1);
    let report = read_json(
        &store
            .jobs_dir()
            .join("imports")
            .join(&migration.token)
            .join("report.json"),
    );
    let issues = report["items"][0]["issues"].as_array().unwrap();
    assert!(issues.iter().any(|i| i["code"] == "corrupt_image"));
    assert!(issues.iter().any(|i| i["code"] == "note_empty"));
    // 目标目录只有导入成功的重点事件；损坏事件原件留在 raw。
    let target_timeline = store.meeting_dir(MID).join("Timeline");
    assert!(!target_timeline.join(SHOT_ID).exists());
    assert!(!target_timeline.join(NOTE_ID).exists());
    assert!(target_timeline.join(HL_ID).join("entry.json").is_file());
    let raw_dir = store
        .jobs_dir()
        .join("imports")
        .join(&migration.token)
        .join("raw")
        .join(MID);
    assert_eq!(
        fs::read(raw_dir.join("Timeline").join(SHOT_ID).join("screenshot.png")).unwrap(),
        b"not a png"
    );
    assert!(raw_dir.join("Timeline").join(NOTE_ID).join("entry.json").is_file());
    assert_eq!(source_before, tree(&source));
}

// ---------------------------------------------------------------------------
// T12 incidents 映射；非法 incident 跳过并告警
// ---------------------------------------------------------------------------

#[test]
fn incidents_are_mapped_and_invalid_ones_are_skipped() {
    let temp = TempDir::new().unwrap();
    let source = copy_fixture(&temp, false);
    let store = open_store(&temp);
    let meeting_path = source.join(MID).join("meeting.json");
    let mut meeting = read_json(&meeting_path);
    meeting["incidents"] = serde_json::json!([
        {"id": "44444444-4444-4444-8444-444444444444", "track": "meeting", "start": 1.5, "end": 3.25, "detail": "远端开始共享"},
        {"id": "55555555-5555-4555-8555-555555555555", "track": "microphone", "start": 2.0, "detail": "未结束事件"},
        {"id": "66666666-6666-4666-8666-666666666666", "track": "bogus", "start": 1.0, "end": 2.0, "detail": "坏音轨"},
        {"id": "77777777-7777-4777-8777-777777777777", "track": "meeting", "start": 5.0, "end": 4.0, "detail": "end<start"}
    ]);
    write_json(&meeting_path, &meeting);
    let migration = preview_and_import(&store, &source, false).unwrap();
    assert_eq!(migration.created, vec![MID.to_string()]);
    let rows: Vec<(String, String, i64, Option<i64>, String)> = store
        .read(|c| {
            let mut stmt = c
                .prepare("SELECT id,track,start_ms,end_ms,reason FROM incidents WHERE meeting_id=?1 ORDER BY start_ms,id")
                .unwrap();
            let rows = stmt
                .query_map([MID], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, i64>(2)?,
                        r.get::<_, Option<i64>>(3)?,
                        r.get::<_, String>(4)?,
                    ))
                })
                .unwrap()
                .collect::<Result<Vec<_>, _>>()
                .unwrap();
            Ok(rows)
        })
        .unwrap();
    assert_eq!(
        rows,
        vec![
            (
                "44444444-4444-4444-8444-444444444444".to_string(),
                "meeting".to_string(),
                1500,
                Some(3250),
                "远端开始共享".to_string()
            ),
            (
                "55555555-5555-4555-8555-555555555555".to_string(),
                "microphone".to_string(),
                2000,
                None,
                "未结束事件".to_string()
            ),
        ]
    );
    let report = read_json(
        &store
            .jobs_dir()
            .join("imports")
            .join(&migration.token)
            .join("report.json"),
    );
    let issues = report["items"][0]["issues"].as_array().unwrap();
    assert!(issues.iter().any(|i| i["code"] == "unknown_version"));
    assert!(issues.iter().any(|i| i["code"] == "corrupt_json"));
}

// ---------------------------------------------------------------------------
// T13 缺音轨：不建 tracks 行、记 missingTracks，会议仍可导入
// ---------------------------------------------------------------------------

#[test]
fn missing_track_is_marked_and_meeting_still_imports() {
    let temp = TempDir::new().unwrap();
    let source = copy_fixture(&temp, false);
    let store = open_store(&temp);
    fs::remove_file(source.join(MID).join("meeting.pcm")).unwrap();
    let migration = preview_and_import(&store, &source, false).unwrap();
    assert_eq!(migration.created, vec![MID.to_string()]);
    let tracks: Vec<(String, i64, String)> = store
        .read(|c| {
            let mut stmt = c
                .prepare("SELECT track,frames,sha256 FROM tracks WHERE meeting_id=?1 ORDER BY track")
                .unwrap();
            let rows = stmt
                .query_map([MID], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, i64>(1)?,
                        r.get::<_, String>(2)?,
                    ))
                })
                .unwrap()
                .collect::<Result<Vec<_>, _>>()
                .unwrap();
            Ok(rows)
        })
        .unwrap();
    assert_eq!(
        tracks,
        vec![("microphone".to_string(), 1_344_000, MIC_SHA.to_string())]
    );
    let extra: Value = serde_json::from_str(
        &store
            .read(|c| Ok(c.query_row("SELECT extra_json FROM meetings WHERE id=?1", [MID], |r| r.get::<_, String>(0)).unwrap()))
            .unwrap(),
    )
    .unwrap();
    assert_eq!(
        extra["importMarkers"]["missingTracks"],
        serde_json::json!(["meeting"])
    );
    // 会议本身仍完整可读。
    assert_eq!(count(&store, "meetings"), 1);
    assert_eq!(count(&store, "docs"), 1);
    assert_eq!(count(&store, "minutes"), 1);
    let report = read_json(
        &store
            .jobs_dir()
            .join("imports")
            .join(&migration.token)
            .join("report.json"),
    );
    let issues = report["items"][0]["issues"].as_array().unwrap();
    assert!(issues.iter().any(|i| i["code"] == "missing_track"));
}

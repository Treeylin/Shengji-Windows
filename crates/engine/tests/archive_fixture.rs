//! Archive fixture tests: golden rendering, incremental updates, conflicts,
//! rename/migration, attachments, encoding/CRLF preservation and protocol
//! helpers. Data comes from `fixtures/Mac-Example` + `fixtures/archive`; the
//! fixture Markdown is only ever used as an output oracle, never as input for
//! rendering.

use chrono::{FixedOffset, Local, TimeZone, Utc};
use rusqlite::{params, OptionalExtension};
use shengji_domain::{codes, Fault, Model, Track};
use shengji_engine::archive::{
    self, archive_codes, archive_reasons, parse_note, render_plan, sync_meeting,
    sync_meeting_detailed, test_hooks, ArchiveInput, AttachmentView, EntryKind, EntryView,
    MeetingView, MinutesView, ReviewView, SegmentView, SpeakerView, SyncOutcome, TranscriptView,
    ANALYSIS_NOTE_OTHER_TRANSCRIPT, ANALYSIS_NOTE_STALE,
};
use shengji_store::Store;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tempfile::TempDir;

const MEETING: &str = "05F3AD37-55B5-483B-ABD9-233DEE026541";
const DOC_ID: &str = "11111111-1111-4111-8111-111111111111";
const SUMMARY_ID: &str = "22222222-2222-4222-8222-222222222222";
const SHOT_ENTRY: &str = "2FADA4FD-CBF8-439C-9303-C9EA856215A1";
const BODY_SHA: &str = "0c98d2aabebfa1015d452d64cd3491536636f9e30ca7ec566c3d66ed6acf1e40";
const FULL_SHA: &str = "5284e28b8d1500ad0f01233aa07a8e95fbd0a7d2192abfb3dee53a0b924a4ffb";
const PNG_SHA: &str = "35428b24ba3974ff82c6a1aef8dde4d7fe503b11e60fcd846771c78cee8eaccf";
const BODY_BYTES: usize = 2460;
const FULL_BYTES: usize = 2761;
const FIXTURE_NAME: &str = "新品设计评审.md";

// ---------------------------------------------------------------------------
// Fixture / DB helpers
// ---------------------------------------------------------------------------

fn fixtures_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("SHENGJI_FIXTURES") {
        return PathBuf::from(dir);
    }
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("fixtures")
}

fn fixture_meeting_dir() -> PathBuf {
    fixtures_dir().join("Mac-Example").join(MEETING)
}

fn fixture_archive_bytes() -> Vec<u8> {
    fs::read(fixtures_dir().join("archive").join(FIXTURE_NAME)).unwrap()
}

fn read_json(path: &Path) -> serde_json::Value {
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

fn local_started_at() -> String {
    // 2026-12-15 10:14 local time: the metadata line then reads 10:14 on any
    // machine timezone, matching the fixture's Asia/Shanghai rendering.
    Local
        .with_ymd_and_hms(2026, 12, 15, 10, 14, 35)
        .single()
        .expect("valid local time")
        .with_timezone(&Utc)
        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

fn test_fault(err: rusqlite::Error) -> Fault {
    Fault::new(codes::INTERNAL, format!("test db: {err}"))
}

fn exec(store: &Store, f: impl FnOnce(&rusqlite::Connection) -> rusqlite::Result<()>) {
    store
        .write(|conn| {
            f(conn).map_err(test_fault)?;
            Ok(())
        })
        .unwrap();
}

fn query<T>(store: &Store, f: impl FnOnce(&rusqlite::Connection) -> rusqlite::Result<T>) -> T {
    store.read(|conn| f(conn).map_err(test_fault)).unwrap()
}

fn open_store(root: &Path) -> Arc<Store> {
    Store::open(root, true).unwrap()
}

fn insert_fixture(store: &Store, started_at: &str) {
    let meeting = read_json(&fixture_meeting_dir().join("meeting.json"));
    let transcript = read_json(&fixture_meeting_dir().join("transcript-senseVoice.json"));
    let analysis = read_json(&fixture_meeting_dir().join("analysis-senseVoice.json"));
    let title = meeting["title"].as_str().unwrap();
    exec(store, |conn| {
        conn.execute(
            "INSERT INTO meetings(id,title,manual_title,source,started_at,duration_ms,status,revision)
             VALUES(?1,?2,1,'feishu',?3,28000,'complete',1)",
            params![MEETING, title, started_at],
        )?;
        for track in ["microphone", "meeting"] {
            conn.execute(
                "INSERT INTO tracks(meeting_id,track,path,sample_rate,channels,frames,sha256,origin_offset)
                 VALUES(?1,?2,?3,48000,1,1344000,NULL,0)",
                params![
                    MEETING,
                    track,
                    format!("Meetings/{MEETING}/{track}.pcm")
                ],
            )?;
        }
        conn.execute(
            "INSERT INTO docs(id,meeting_id,model,revision,created_at,parent_id,active,input_hash)
             VALUES(?1,?2,'senseVoice',1,'2026-12-15T02:20:00.000Z',NULL,1,'fixture')",
            params![DOC_ID, MEETING],
        )?;
        for speaker in transcript["speakers"].as_array().unwrap() {
            conn.execute(
                "INSERT INTO speakers(doc_id,id,name,confirmed,match_state,profile_id)
                 VALUES(?1,?2,?3,?4,NULL,NULL)",
                params![
                    DOC_ID,
                    speaker["id"].as_str().unwrap(),
                    speaker["name"].as_str().unwrap(),
                    if speaker["confirmedByUser"].as_bool().unwrap_or(false) {
                        1
                    } else {
                        0
                    }
                ],
            )?;
        }
        for (index, segment) in transcript["segments"]
            .as_array()
            .unwrap()
            .iter()
            .enumerate()
        {
            let number = index + 1;
            let start = (segment["start"].as_f64().unwrap() * 1000.0).round() as i64;
            let end = (segment["end"].as_f64().unwrap() * 1000.0).round() as i64;
            conn.execute(
                "INSERT INTO segments(doc_id,id,ordinal,track,start_ms,end_ms,raw,glossary_text,
                    amount_text,manual_text,speaker_id,speaker_override,needs_review,possible_echo,
                    duplicate,restored,details_json)
                 VALUES(?1,?2,?3,?4,?5,?6,?7,NULL,NULL,NULL,?8,0,0,0,0,0,'{}')",
                params![
                    DOC_ID,
                    format!("seg-{number}"),
                    number as i64,
                    segment["track"].as_str().unwrap(),
                    start,
                    end,
                    segment["text"].as_str().unwrap(),
                    segment["speakerID"].as_str()
                ],
            )?;
        }
        conn.execute(
            "INSERT INTO minutes(id,meeting_id,doc_id,revision,generated_at,provider,skill_snapshot,
                input_hash,body,manual_text,findings_json,active,summary_text,template_name)
             VALUES(?1,?2,?3,1,'2026-12-15T02:20:00.000Z','local','{}','fixture',?4,NULL,'[]',1,'fixture','通用')",
            params![SUMMARY_ID, MEETING, DOC_ID, analysis["markdown"].as_str().unwrap()],
        )?;
        conn.execute(
            "INSERT INTO results(summary_id,id,kind,body,owners_json,owner_state,due_text,due_date,checked,manual_json)
             VALUES(?1,'task-0','task','寄出','[\"许宁\"]','explicit','周五',NULL,0,'{}')",
            params![SUMMARY_ID],
        )?;
        conn.execute(
            "INSERT INTO evidence(summary_id,item_id,ref,meeting_id,doc_id,target_id,time_ms,track,quote,status,kind,ordinal)
             VALUES(?1,'task-0','T5',?2,?3,'seg-5',12000,'meeting','这批样机，许宁负责，周五寄出。','valid','T',5)",
            params![SUMMARY_ID, MEETING, DOC_ID],
        )?;
        Ok(())
    });

    let timeline_dir = fixture_meeting_dir().join("Timeline");
    let mut entries: Vec<(f64, String, serde_json::Value)> = Vec::new();
    for entry in fs::read_dir(&timeline_dir).unwrap() {
        let dir = entry.unwrap().path();
        let json = read_json(&dir.join("entry.json"));
        entries.push((
            json["seconds"].as_f64().unwrap(),
            json["id"].as_str().unwrap().to_string(),
            json,
        ));
    }
    entries.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap().then_with(|| a.1.cmp(&b.1)));
    for (ord, (seconds, id, json)) in entries.iter().enumerate() {
        let kind = json["kind"].as_str().unwrap();
        let text = json.get("text").and_then(|value| value.as_str());
        let time_ms = (*seconds * 1000.0).round() as i64;
        if kind == "screenshot" {
            let relative = format!("Meetings/{MEETING}/Timeline/{id}/screenshot.png");
            let source = timeline_dir.join(id).join("screenshot.png");
            let target = store.root().join(&relative);
            fs::create_dir_all(target.parent().unwrap()).unwrap();
            fs::copy(&source, &target).unwrap();
            let bytes = fs::read(&target).unwrap();
            exec(store, |conn| {
                conn.execute(
                    "INSERT INTO attachments(id,meeting_id,path,sha256,bytes,mime,ocr,description,engine)
                     VALUES(?1,?2,?3,?4,?5,'image/png',NULL,NULL,NULL)",
                    params![
                        id,
                        MEETING,
                        relative,
                        archive::sha256_hex(&bytes),
                        bytes.len() as i64
                    ],
                )?;
                Ok(())
            });
        }
        let attachment = if kind == "screenshot" {
            Some(id.as_str())
        } else {
            None
        };
        exec(store, |conn| {
            conn.execute(
                "INSERT INTO entries(id,meeting_id,time_ms,kind,body,attachment_id,revision,removed_at,ord)
                 VALUES(?1,?2,?3,?4,?5,?6,1,NULL,?7)",
                params![id, MEETING, time_ms, kind, text, attachment, ord as i64],
            )?;
            Ok(())
        });
    }
    let manifest = store
        .root()
        .join("Meetings")
        .join(MEETING)
        .join("meeting.json");
    fs::create_dir_all(manifest.parent().unwrap()).unwrap();
    fs::copy(fixture_meeting_dir().join("meeting.json"), &manifest).unwrap();
}

fn setup_fixture() -> (TempDir, Arc<Store>) {
    let tmp = tempfile::tempdir().unwrap();
    let store = open_store(&tmp.path().join("library"));
    insert_fixture(&store, &local_started_at());
    (tmp, store)
}

fn setup_simple_meeting(title: &str) -> (TempDir, Arc<Store>) {
    let tmp = tempfile::tempdir().unwrap();
    let store = open_store(&tmp.path().join("library"));
    exec(&store, |conn| {
        conn.execute(
            "INSERT INTO meetings(id,title,manual_title,source,started_at,duration_ms,status,revision)
             VALUES(?1,?2,1,'room',?3,1000,'complete',1)",
            params![MEETING, title, local_started_at()],
        )?;
        conn.execute(
            "INSERT INTO docs(id,meeting_id,model,revision,created_at,parent_id,active,input_hash)
             VALUES('aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa',?1,'senseVoice',1,
                    '2026-12-15T02:20:00.000Z',NULL,1,'simple')",
            params![MEETING],
        )?;
        conn.execute(
            "INSERT INTO segments(doc_id,id,ordinal,track,start_ms,end_ms,raw,glossary_text,
                amount_text,manual_text,speaker_id,speaker_override,needs_review,possible_echo,
                duplicate,restored,details_json)
             VALUES('aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa','seg-1',1,'microphone',0,1000,
                    '前一句',NULL,NULL,NULL,NULL,0,0,0,0,0,'{}')",
            [],
        )?;
        Ok(())
    });
    (tmp, store)
}

fn make_vault(tmp: &TempDir) -> PathBuf {
    let dir = tmp.path().join("vault");
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn note_path(vault: &Path, name: &str) -> PathBuf {
    vault.join(name)
}

fn next_ord(store: &Store) -> i64 {
    query(store, |conn| {
        conn.query_row(
            "SELECT coalesce(max(ord),-1)+1 FROM entries WHERE meeting_id=?1",
            params![MEETING],
            |row| row.get::<_, i64>(0),
        )
    })
}

fn add_note(store: &Store, id: &str, time_ms: i64, text: &str) {
    let ord = next_ord(store);
    exec(store, |conn| {
        conn.execute(
            "INSERT INTO entries(id,meeting_id,time_ms,kind,body,attachment_id,revision,removed_at,ord)
             VALUES(?1,?2,?3,'note',?4,NULL,1,NULL,?5)",
            params![id, MEETING, time_ms, text, ord],
        )?;
        Ok(())
    });
}

fn add_screenshot(store: &Store, id: &str, time_ms: i64, bytes: &[u8]) {
    let relative = format!("Meetings/{MEETING}/Timeline/{id}/screenshot.png");
    let target = store.root().join(&relative);
    fs::create_dir_all(target.parent().unwrap()).unwrap();
    fs::write(&target, bytes).unwrap();
    let ord = next_ord(store);
    exec(store, |conn| {
        conn.execute(
            "INSERT INTO attachments(id,meeting_id,path,sha256,bytes,mime,ocr,description,engine)
             VALUES(?1,?2,?3,?4,?5,'image/png',NULL,NULL,NULL)",
            params![
                id,
                MEETING,
                relative,
                archive::sha256_hex(bytes),
                bytes.len() as i64
            ],
        )?;
        conn.execute(
            "INSERT INTO entries(id,meeting_id,time_ms,kind,body,attachment_id,revision,removed_at,ord)
             VALUES(?1,?2,?3,'screenshot',NULL,?1,1,NULL,?4)",
            params![id, MEETING, time_ms, ord],
        )?;
        Ok(())
    });
}

fn attachment_target(vault: &Path, entry_id: &str) -> PathBuf {
    vault
        .join("声迹附件")
        .join(MEETING)
        .join(format!("{entry_id}.png"))
}

fn archive_row(store: &Store) -> (String, String, i64, String, Option<String>) {
    query(store, |conn| {
        conn.query_row(
            "SELECT path, block_hash, synced_rev, status, last_file_hash FROM archives WHERE meeting_id=?1",
            params![MEETING],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                ))
            },
        )
    })
}

fn outbox_archive_events(store: &Store) -> Vec<serde_json::Value> {
    query(store, |conn| {
        let mut stmt = conn
            .prepare("SELECT payload_json FROM outbox WHERE type='archive.changed' ORDER BY seq")?;
        let rows = stmt
            .query_map([], |row| row.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows
            .into_iter()
            .map(|payload| serde_json::from_str(&payload).unwrap())
            .collect())
    })
}

fn last_event(store: &Store) -> serde_json::Value {
    outbox_archive_events(store)
        .pop()
        .expect("archive.changed event")
}

fn set_old_mtime(path: &Path) {
    let file = fs::OpenOptions::new().write(true).open(path).unwrap();
    let old = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
    file.set_modified(old).unwrap();
}

fn mtime(path: &Path) -> std::time::SystemTime {
    fs::metadata(path).unwrap().modified().unwrap()
}

fn copy_dir_all(src: &Path, dst: &Path) {
    fs::create_dir_all(dst).unwrap();
    for entry in fs::read_dir(src).unwrap() {
        let entry = entry.unwrap();
        let to = dst.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_dir_all(&entry.path(), &to);
        } else {
            fs::copy(entry.path(), &to).unwrap();
        }
    }
}

fn sync_detail(store: &Store, vault: &Path, version: Option<&str>) -> SyncOutcome {
    sync_meeting_detailed(store, vault, MEETING, version)
        .expect("operational statuses are Ok(Archive), not Faults")
}

fn sync_ok(store: &Store, vault: &Path, version: Option<&str>) -> shengji_domain::Archive {
    let outcome = sync_detail(store, vault, version);
    assert!(
        outcome.is_synced(),
        "expected synced, got {:?}",
        outcome.archive
    );
    outcome.archive
}

fn assert_conflict(outcome: &SyncOutcome, reason: &str) {
    assert_eq!(
        outcome.archive.status, "conflict",
        "got {:?}",
        outcome.archive
    );
    assert_eq!(outcome.archive.reason.as_deref(), Some(reason));
    assert_eq!(outcome.fault_code(), Some(codes::ARCHIVE_CONFLICT));
}

fn assert_failed(outcome: &SyncOutcome, reason: &str) {
    assert_eq!(
        outcome.archive.status, "failed",
        "got {:?}",
        outcome.archive
    );
    assert_eq!(outcome.archive.reason.as_deref(), Some(reason));
}

fn read_note(path: &Path) -> String {
    String::from_utf8(fs::read(path).unwrap()).unwrap()
}

fn only_md_files(vault: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(vault)
        .unwrap()
        .filter_map(|entry| entry.ok())
        .filter(|entry| {
            entry
                .path()
                .extension()
                .map(|ext| ext.to_string_lossy().eq_ignore_ascii_case("md"))
                .unwrap_or(false)
        })
        .map(|entry| entry.file_name().to_string_lossy().to_string())
        .collect();
    names.sort();
    names
}

struct HookGuard;
impl Drop for HookGuard {
    fn drop(&mut self) {
        test_hooks::clear();
    }
}

// ---------------------------------------------------------------------------
// Golden fixture
// ---------------------------------------------------------------------------

fn fixture_input(store: &Store) -> ArchiveInput {
    archive::load_archive_input(store, MEETING, Some(DOC_ID)).expect("fixture input")
}

#[test]
fn golden_fixture_matches_rendered_block_byte_for_byte() {
    let (tmp, store) = setup_fixture();
    let fixture = fixture_archive_bytes();
    assert_eq!(fixture.len(), FULL_BYTES);
    assert_eq!(archive::sha256_hex(&fixture), FULL_SHA);
    let parsed = parse_note(&fixture, MEETING, false).expect("fixture parses");
    assert_eq!(parsed.body.len(), BODY_BYTES);
    assert_eq!(parsed.sha256, BODY_SHA);
    assert_eq!(parsed.body, archive::normalize_eol_lf(&parsed.body));
    assert_eq!(parsed.prefix, "");
    assert_eq!(
        parsed.suffix,
        "\n\n## 待办\n<!-- 声迹待办：以下由你维护，重复同步不会改动 -->\n\n- [ ] 寄出，负责人：许宁，截止：周五 [00:12 T5]\n",
        "the fixture already contains the user-maintained todo section"
    );
    assert_eq!(parsed.eol, archive::Eol::Lf);
    assert_eq!(parsed.encoding, archive::TextEncoding::Utf8);
    assert!(!parsed.bom);

    let mut input = fixture_input(&store);
    assert_eq!(input.meeting.tracks.len(), 2);
    assert_eq!(input.transcript.segments.len(), 8);
    let minutes = input.minutes.as_ref().expect("minutes loaded");
    assert!(minutes.current);
    assert_eq!(minutes.tasks.len(), 1, "results table read into snapshot");
    assert_eq!(minutes.tasks[0].body, "寄出");
    assert_eq!(
        minutes.evidence.len(),
        1,
        "evidence table read into snapshot"
    );
    assert_eq!(minutes.evidence[0].ref_, "T5");
    assert_eq!(minutes.evidence[0].item_id, "task-0");

    // Fixture timestamp 2026-12-15T02:14:35.611Z → Asia/Shanghai 10:14.
    assert_eq!(
        archive::format_started_at(
            "2026-12-15T02:14:35.611Z",
            FixedOffset::east_opt(8 * 3600).unwrap()
        )
        .unwrap(),
        "2026年12月15日 10:14"
    );
    assert_eq!(
        archive::format_started_at(
            "2026-12-15T02:14:35.611Z",
            FixedOffset::east_opt(0).unwrap()
        )
        .unwrap(),
        "2026年12月15日 02:14"
    );
    assert_eq!(
        archive::format_started_at(
            "2026-12-15T02:14:35.611Z",
            FixedOffset::east_opt(-5 * 3600).unwrap()
        )
        .unwrap(),
        "2026年12月14日 21:14"
    );

    input.meeting.started_at = "2026-12-15T02:14:35.611Z".to_string();
    let plan = render_plan(&input, FixedOffset::east_opt(8 * 3600).unwrap()).expect("render");
    assert_eq!(plan.body_lf, parsed.body);
    assert_eq!(plan.sha256, BODY_SHA);
    assert_eq!(plan.lines.len(), 65);
    assert_eq!(
        plan.todo_tasks,
        vec!["寄出，负责人：许宁，截止：周五 [00:12 T5]".to_string()]
    );
    assert_eq!(plan.attachments.len(), 1);
    assert_eq!(
        plan.attachments[0].relative_path,
        format!("声迹附件/{MEETING}/{SHOT_ENTRY}.png")
    );
    assert_eq!(
        plan.new_file_bytes(),
        fixture,
        "new file must equal fixture"
    );

    // End-to-end sync into a fresh folder. `started_at` was stored as the
    // local 10:14 instant, so metadata matches the fixture on any timezone.
    let vault = make_vault(&tmp);
    let archive = sync_ok(&store, &vault, Some(DOC_ID));
    let expected_note = std::path::absolute(&vault).unwrap().join(FIXTURE_NAME);
    assert_eq!(
        Path::new(&archive.directory),
        std::path::absolute(&vault).unwrap().as_path()
    );
    assert_eq!(
        archive.path.as_deref().map(Path::new),
        Some(expected_note.as_path())
    );
    assert_eq!(archive.status, "synced");
    assert_eq!(archive.reason, None);
    assert_eq!(fs::read(&expected_note).unwrap(), fixture);
    assert_eq!(
        archive::sha256_hex(&fs::read(&expected_note).unwrap()),
        FULL_SHA
    );

    let row = archive_row(&store);
    assert_eq!(row.0, expected_note.to_string_lossy());
    assert_eq!(row.1, BODY_SHA);
    assert_eq!(row.2, 1, "synced_rev = meeting revision");
    assert_eq!(row.3, "synced");
    assert_eq!(row.4.as_deref(), Some(FULL_SHA));

    let events = outbox_archive_events(&store);
    assert_eq!(events.len(), 1);
    assert_eq!(events[0]["meetingId"], MEETING);
    // Both shapes are present: flat Archive fields for the desktop handler and
    // `{meetingId, archive}` for the spec consumer.
    assert_eq!(events[0]["status"], "synced");
    assert_eq!(events[0]["directory"], archive.directory);
    assert_eq!(
        events[0]["path"].as_str(),
        Some(expected_note.to_string_lossy().as_ref())
    );
    assert_eq!(events[0]["archive"]["status"], "synced");
    assert_eq!(
        events[0]["archive"]["path"].as_str(),
        Some(expected_note.to_string_lossy().as_ref())
    );

    let target = attachment_target(&vault, SHOT_ENTRY);
    assert!(target.is_file());
    assert_eq!(
        fs::read(&target).unwrap(),
        fs::read(
            fixture_meeting_dir()
                .join("Timeline")
                .join(SHOT_ENTRY)
                .join("screenshot.png")
        )
        .unwrap()
    );
    assert_eq!(archive::sha256_hex(&fs::read(&target).unwrap()), PNG_SHA);
    let note = read_note(&expected_note);
    assert!(note.contains(&format!(
        "![截图 00:05](./声迹附件/{MEETING}/{SHOT_ENTRY}.png)"
    )));
    // Fixture bytes already contain the todo section and no duplicate marker.
    assert_eq!(note.matches("## 待办").count(), 1);
    assert_eq!(note.matches(archive::TODO_MARKER).count(), 1);
}

#[test]
fn synced_archive_is_idempotent_and_keeps_mtime() {
    let (tmp, store) = setup_fixture();
    let vault = make_vault(&tmp);
    sync_ok(&store, &vault, None);
    let path = note_path(&vault, FIXTURE_NAME);
    let attachment = attachment_target(&vault, SHOT_ENTRY);
    let bytes_before = fs::read(&path).unwrap();
    let attachment_before = fs::read(&attachment).unwrap();
    set_old_mtime(&path);
    set_old_mtime(&attachment);
    let note_mtime = mtime(&path);
    let attachment_mtime = mtime(&attachment);

    let outcome = sync_detail(&store, &vault, None);
    assert!(outcome.is_synced(), "got {:?}", outcome.archive);
    assert_eq!(outcome.code, None);
    assert_eq!(fs::read(&path).unwrap(), bytes_before);
    assert_eq!(
        mtime(&path),
        note_mtime,
        "identical content must not touch mtime"
    );
    assert_eq!(fs::read(&attachment).unwrap(), attachment_before);
    assert_eq!(
        mtime(&attachment),
        attachment_mtime,
        "identical attachments must not be rewritten"
    );
    assert_eq!(only_md_files(&vault), vec![FIXTURE_NAME.to_string()]);
    let row = archive_row(&store);
    assert_eq!(row.1, BODY_SHA);
    assert_eq!(row.4.as_deref(), Some(FULL_SHA));
    assert_eq!(outbox_archive_events(&store).len(), 2);
}

#[test]
fn copied_fixture_note_is_found_by_embedded_id_without_rewrite() {
    let (tmp, store) = setup_fixture();
    let vault = make_vault(&tmp);
    copy_dir_all(&fixtures_dir().join("archive"), &vault);
    let path = note_path(&vault, FIXTURE_NAME);
    let attachment = attachment_target(&vault, SHOT_ENTRY);
    let bytes = fs::read(&path).unwrap();
    fs::remove_file(&path).unwrap();
    fs::write(&path, &bytes).unwrap();
    set_old_mtime(&path);
    set_old_mtime(&attachment);
    let note_mtime = mtime(&path);
    let attachment_mtime = mtime(&attachment);

    // No DB mapping, no legacy name: discovery must use the embedded ID.
    let archive = sync_ok(&store, &vault, None);
    assert_eq!(Path::new(archive.path.as_deref().unwrap()), path.as_path());
    assert_eq!(fs::read(&path).unwrap(), bytes);
    assert_eq!(mtime(&path), note_mtime);
    assert_eq!(mtime(&attachment), attachment_mtime);
    let row = archive_row(&store);
    assert_eq!(row.0, path.to_string_lossy());
    assert_eq!(row.1, BODY_SHA);
    assert_eq!(row.3, "synced");
    assert_eq!(row.4.as_deref(), Some(FULL_SHA));
    assert_eq!(only_md_files(&vault), vec![FIXTURE_NAME.to_string()]);

    let outcome = sync_detail(&store, &vault, None);
    assert!(outcome.is_synced());
    assert_eq!(fs::read(&path).unwrap(), bytes);
    assert_eq!(mtime(&path), note_mtime);
}

// ---------------------------------------------------------------------------
// Incremental update: handwritten region, ticks, new note
// ---------------------------------------------------------------------------

#[test]
fn handwritten_suffix_ticks_and_new_note_survive_update() {
    let (tmp, store) = setup_fixture();
    let vault = make_vault(&tmp);
    sync_ok(&store, &vault, None);
    let path = note_path(&vault, FIXTURE_NAME);
    let original = read_note(&path);
    let ticked = original.replace(
        "- [ ] 寄出，负责人：许宁，截止：周五",
        "- [x] 寄出，负责人：许宁，截止：周五",
    );
    assert_ne!(ticked, original);
    let handwritten = "\n## 我的补充\n手写内容\n";
    let edited = format!("{ticked}{handwritten}");
    fs::write(&path, &edited).unwrap();
    add_note(
        &store,
        "33333333-3333-4333-8333-333333333333",
        10_000,
        "十秒的补充笔记",
    );

    let archive = sync_ok(&store, &vault, None);
    let updated = read_note(&path);
    assert!(
        updated.ends_with(handwritten),
        "user suffix must be byte-preserved"
    );
    assert!(updated.contains("- [x] 寄出，负责人：许宁，截止：周五 [00:12 T5]"));
    assert!(!updated.contains("- [ ] 寄出"));
    assert_eq!(updated.matches("## 待办").count(), 1);
    assert_eq!(updated.matches(archive::TODO_MARKER).count(), 1);
    assert_eq!(updated.matches("十秒的补充笔记").count(), 1);

    let speech8 = updated.find("夜间模式下，指示灯亮度降低一半。").unwrap();
    let note8 = updated.find("> `00:08` **笔记**").unwrap();
    let note10 = updated.find("> `00:10` **笔记**").unwrap();
    let speech12 = updated.find("这批样机，许宁负责，周五寄出。").unwrap();
    assert!(speech8 < note8 && note8 < note10 && note10 < speech12);
    assert!(updated.contains("> 夜间亮度降低 50%  \n"));
    assert!(updated.contains("> 十秒的补充笔记  \n"));

    let parsed = parse_note(&fs::read(&path).unwrap(), MEETING, false).unwrap();
    let row = archive_row(&store);
    assert_eq!(parsed.sha256, row.1);
    assert_eq!(archive.path.as_deref().map(Path::new), Some(path.as_path()));
    assert_eq!(row.3, "synced");

    set_old_mtime(&path);
    let stable_mtime = mtime(&path);
    let outcome = sync_detail(&store, &vault, None);
    assert!(outcome.is_synced());
    assert_eq!(read_note(&path), updated);
    assert_eq!(mtime(&path), stable_mtime);
    assert_eq!(only_md_files(&vault), vec![FIXTURE_NAME.to_string()]);
}

// ---------------------------------------------------------------------------
// Conflict handling
// ---------------------------------------------------------------------------

fn rewrite_note_id(text: &str, old_uuid: &str, new_uuid: &str) -> String {
    let updated = text.replace(
        &format!("<!-- 声迹会议 {old_uuid} -->"),
        &format!("<!-- 声迹会议 {new_uuid} -->"),
    );
    let begin_at = updated.find(archive::BEGIN_MARKER).unwrap() + archive::BEGIN_MARKER.len();
    let end_at = updated.find(archive::END_MARKER).unwrap();
    let inner = &updated[begin_at..end_at];
    let rest = inner
        .strip_prefix('\n')
        .unwrap()
        .strip_suffix('\n')
        .unwrap();
    let first_lf = rest.find('\n').unwrap();
    let body = &rest[first_lf + 1..];
    let sha = archive::managed_body_sha256(body);
    let new_inner = format!("\n<!-- sha256 {sha} -->\n{body}\n");
    format!(
        "{}{}{}",
        &updated[..begin_at],
        new_inner,
        &updated[end_at..]
    )
}

#[test]
fn manually_edited_block_and_duplicate_ids_conflict_without_overwrite() {
    let (tmp, store) = setup_fixture();
    let vault = make_vault(&tmp);
    let fixture = fixture_archive_bytes();
    sync_ok(&store, &vault, None);
    let path = note_path(&vault, FIXTURE_NAME);
    add_screenshot(
        &store,
        "44444444-4444-4444-8444-444444444444",
        9_000,
        b"new-screenshot-bytes",
    );
    let new_target = attachment_target(&vault, "44444444-4444-4444-8444-444444444444");
    assert!(!new_target.exists());

    // 1. Manual edit inside the managed block.
    let edited = fixture.iter().cloned().collect::<Vec<u8>>();
    let edited_text =
        String::from_utf8(edited)
            .unwrap()
            .replacen("夜间亮度降低 50%", "夜间亮度降低 60%", 1);
    let edited_bytes = edited_text.as_bytes().to_vec();
    fs::write(&path, &edited_bytes).unwrap();
    let outcome = sync_detail(&store, &vault, None);
    assert_conflict(&outcome, archive_reasons::MANUALLY_EDITED);
    assert_eq!(
        outcome.archive.path.as_deref().map(Path::new),
        Some(path.as_path())
    );
    assert_eq!(
        fs::read(&path).unwrap(),
        edited_bytes,
        "conflict must keep the edited file"
    );
    assert_eq!(archive_row(&store).3, "conflict");
    assert!(
        !new_target.exists(),
        "conflict must not publish new attachments"
    );
    assert_eq!(
        fs::read_dir(vault.join("声迹附件").join(MEETING))
            .unwrap()
            .count(),
        1
    );
    let event = last_event(&store);
    assert_eq!(event["status"], "conflict");
    assert_eq!(event["reason"], archive_reasons::MANUALLY_EDITED);
    assert_eq!(event["archive"]["status"], "conflict");
    assert_eq!(event["archive"]["reason"], archive_reasons::MANUALLY_EDITED);

    // Restore the managed block and retry: succeeds and publishes the staged shot.
    fs::write(&path, &fixture).unwrap();
    let archive = sync_ok(&store, &vault, None);
    assert_eq!(archive.status, "synced");
    assert!(new_target.is_file());
    let note = read_note(&path);
    assert!(note.contains(&format!(
        "![截图 00:09](./声迹附件/{MEETING}/44444444-4444-4444-8444-444444444444.png)"
    )));
    assert_eq!(archive_row(&store).3, "synced");

    // 2. Two files carrying the same meeting ID.
    let duplicate = vault.join(format!("会议 同ID备份 {MEETING}.md"));
    fs::copy(&path, &duplicate).unwrap();
    let before = fs::read(&path).unwrap();
    let outcome = sync_detail(&store, &vault, None);
    assert_conflict(&outcome, archive_reasons::DUPLICATE_NOTE);
    assert_eq!(fs::read(&path).unwrap(), before);
    assert_eq!(archive_row(&store).3, "conflict");
    fs::remove_file(&duplicate).unwrap();
    assert!(sync_detail(&store, &vault, None).is_synced());

    // 3. Missing end marker.
    let good = fs::read(&path).unwrap();
    let good_text = String::from_utf8(good.clone()).unwrap();
    fs::write(&path, good_text.replace(archive::END_MARKER, "")).unwrap();
    let outcome = sync_detail(&store, &vault, None);
    assert_conflict(&outcome, archive_reasons::MARKER_MISSING);
    assert_ne!(fs::read(&path).unwrap(), good);
    fs::write(&path, &good).unwrap();
    assert!(sync_detail(&store, &vault, None).is_synced());

    // 4. Checksum-valid block pointing at another meeting.
    let mismatched = rewrite_note_id(
        &String::from_utf8(good.clone()).unwrap(),
        MEETING,
        "99999999-9999-4999-8999-999999999999",
    );
    fs::write(&path, &mismatched).unwrap();
    let outcome = sync_detail(&store, &vault, None);
    assert_conflict(&outcome, archive_reasons::ID_MISMATCH);
    assert_eq!(fs::read(&path).unwrap(), mismatched.as_bytes());
    fs::write(&path, &good).unwrap();
    assert!(sync_detail(&store, &vault, None).is_synced());

    // 5. Unsupported encoding (invalid UTF-8, no BOM).
    let garbage = vec![0xC3, 0x28, 0x0A];
    fs::write(&path, &garbage).unwrap();
    let outcome = sync_detail(&store, &vault, None);
    assert_conflict(&outcome, archive_reasons::ENCODING);
    assert_eq!(fs::read(&path).unwrap(), garbage);
    fs::write(&path, &good).unwrap();
    assert!(sync_detail(&store, &vault, None).is_synced());

    // 6. Mapped note replaced by a non-regular file (directory with .md name).
    fs::remove_file(&path).unwrap();
    fs::create_dir(&path).unwrap();
    let outcome = sync_detail(&store, &vault, None);
    assert_conflict(&outcome, archive_reasons::TARGET_NOT_FILE);
    assert_eq!(
        outcome.archive.path, None,
        "a non-regular path is not reported as an archived note path"
    );
    assert!(
        path.is_dir(),
        "conflict must leave the non-regular path alone"
    );
    fs::remove_dir(&path).unwrap();
    fs::write(&path, &good).unwrap();
    assert!(sync_detail(&store, &vault, None).is_synced());

    // 7. Legacy-named entry that is not a regular file.
    let legacy_dir = vault.join(format!("会议 旧格式 {MEETING}.md"));
    fs::create_dir(&legacy_dir).unwrap();
    let outcome = sync_detail(&store, &vault, None);
    assert_conflict(&outcome, archive_reasons::OLD_NOTE_NOT_FILE);
    fs::remove_dir(&legacy_dir).unwrap();
    assert!(sync_detail(&store, &vault, None).is_synced());
}

// ---------------------------------------------------------------------------
// Rename / name collision / legacy migration
// ---------------------------------------------------------------------------

#[test]
fn rename_follows_title_and_finds_manually_renamed_note_by_id() {
    let (tmp, store) = setup_fixture();
    let vault = make_vault(&tmp);
    sync_ok(&store, &vault, None);
    let original_path = note_path(&vault, FIXTURE_NAME);
    let original = read_note(&original_path);
    let suffix = "\n## 我的补充\n手写内容\n";
    let ticked = original.replace("- [ ] 寄出", "- [x] 寄出");
    let with_user_area = format!("{ticked}{suffix}");
    fs::write(&original_path, &with_user_area).unwrap();
    let bytes_before_rename = fs::read(&original_path).unwrap();

    exec(&store, |conn| {
        conn.execute(
            "UPDATE meetings SET title=?1, manual_title=1, revision=revision+1 WHERE id=?2",
            params!["A/B:C*? 样机.", MEETING],
        )?;
        Ok(())
    });
    let expected_name = archive::note_file_name("A/B:C*? 样机.", 1);
    assert_eq!(expected_name, "A／B：C＊？ 样机.md");
    let archive = sync_ok(&store, &vault, None);
    let renamed = vault.join(&expected_name);
    assert_eq!(
        archive.path.as_deref().map(Path::new),
        Some(renamed.as_path())
    );
    assert!(
        !original_path.exists(),
        "old path must not remain after rename"
    );
    assert_eq!(only_md_files(&vault), vec![expected_name.clone()]);
    let renamed_text = read_note(&renamed);
    assert!(
        renamed_text.contains("# A/B:C\\*? 样机."),
        "H1 keeps the raw title (escaped)"
    );
    assert!(renamed_text.contains("- [x] 寄出"));
    assert!(renamed_text.ends_with(suffix), "suffix survives rename");
    assert_eq!(archive_row(&store).0, renamed.to_string_lossy());
    // Attachments are neither copied nor deleted by a rename.
    assert_eq!(
        fs::read_dir(vault.join("声迹附件").join(MEETING))
            .unwrap()
            .count(),
        1
    );
    assert_eq!(
        fs::read(attachment_target(&vault, SHOT_ENTRY)).unwrap(),
        fs::read(
            fixture_meeting_dir()
                .join("Timeline")
                .join(SHOT_ENTRY)
                .join("screenshot.png")
        )
        .unwrap()
    );
    // Recovery copy of the old bytes is retained.
    let backup_dir = store.root().join("Backups").join("archive").join(MEETING);
    let backups: Vec<Vec<u8>> = fs::read_dir(&backup_dir)
        .unwrap()
        .map(|entry| fs::read(entry.unwrap().path()).unwrap())
        .collect();
    assert!(backups.iter().any(|bytes| bytes == &bytes_before_rename));

    set_old_mtime(&renamed);
    let stable = mtime(&renamed);
    assert!(sync_detail(&store, &vault, None).is_synced());
    assert_eq!(read_note(&renamed), renamed_text);
    assert_eq!(mtime(&renamed), stable);

    // Reserved device name and trailing-dot titles use the `[Win]` sanitizer.
    for (title, expected) in [("CON", "_CON.md"), ("样机.", "样机.md")] {
        exec(&store, |conn| {
            conn.execute(
                "UPDATE meetings SET title=?1, manual_title=1, revision=revision+1 WHERE id=?2",
                params![title, MEETING],
            )?;
            Ok(())
        });
        let archive = sync_ok(&store, &vault, None);
        let expected_path = vault.join(expected);
        assert_eq!(
            archive.path.as_deref().map(Path::new),
            Some(expected_path.as_path()),
            "title {title}"
        );
        assert_eq!(only_md_files(&vault), vec![expected.to_string()]);
        assert!(
            read_note(&expected_path).contains(&format!("# {title}")),
            "H1 keeps the original title, not the sanitized filename"
        );
    }

    // Hand-renamed note with a user preface is found by embedded ID and moved
    // back to the meeting title; preface and suffix stay byte-for-byte.
    exec(&store, |conn| {
        conn.execute(
            "UPDATE meetings SET title='新品设计评审', manual_title=1, revision=revision+1 WHERE id=?1",
            params![MEETING],
        )?;
        Ok(())
    });
    let current_path = vault.join("样机.md");
    let current_text = read_note(&current_path);
    let preface = "用户前言\n";
    let manually_renamed = vault.join("手改名字.md");
    fs::write(&manually_renamed, format!("{preface}{current_text}")).unwrap();
    fs::remove_file(&current_path).unwrap();
    let archive = sync_ok(&store, &vault, None);
    let final_path = note_path(&vault, FIXTURE_NAME);
    assert_eq!(
        archive.path.as_deref().map(Path::new),
        Some(final_path.as_path())
    );
    assert!(!manually_renamed.exists());
    let final_text = read_note(&final_path);
    assert!(final_text.starts_with(preface));
    assert!(final_text.ends_with(suffix));
    assert!(final_text.contains("- [x] 寄出"));
    assert_eq!(only_md_files(&vault), vec![FIXTURE_NAME.to_string()]);
}

#[test]
fn same_name_user_file_is_never_overwritten_and_collision_uses_suffix() {
    let (tmp, store) = setup_fixture();
    let vault = make_vault(&tmp);
    let user_file = note_path(&vault, FIXTURE_NAME);
    fs::write(&user_file, "手写文件").unwrap();
    let archive = sync_ok(&store, &vault, None);
    let second = vault.join("新品设计评审（2）.md");
    assert_eq!(
        archive.path.as_deref().map(Path::new),
        Some(second.as_path())
    );
    assert_eq!(fs::read(&user_file).unwrap(), "手写文件".as_bytes());
    assert_eq!(fs::read(&second).unwrap(), fixture_archive_bytes());
    assert_eq!(
        only_md_files(&vault),
        vec![FIXTURE_NAME.to_string(), "新品设计评审（2）.md".to_string()]
    );
    let bytes = fs::read(&second).unwrap();
    assert!(sync_detail(&store, &vault, None).is_synced());
    assert_eq!(fs::read(&second).unwrap(), bytes);
    assert_eq!(fs::read(&user_file).unwrap(), "手写文件".as_bytes());
    assert_eq!(archive_row(&store).0, second.to_string_lossy());
}

#[test]
fn legacy_note_migrates_without_touching_the_same_named_user_file() {
    let (tmp, store) = setup_simple_meeting("同名文档");
    let vault = make_vault(&tmp);
    let user_file = vault.join("同名文档.md");
    fs::write(&user_file, "手写文件").unwrap();
    let legacy = vault.join(format!("会议 最初的名字 {MEETING}.md"));
    let old_sha = archive::managed_body_sha256("# 最初的名字");
    let legacy_text = format!(
        "{}\n<!-- sha256 {old_sha} -->\n# 最初的名字\n{}\n我的补充\n- [x] 已完成\n",
        archive::BEGIN_MARKER,
        archive::END_MARKER
    );
    fs::write(&legacy, &legacy_text).unwrap();

    let archive = sync_ok(&store, &vault, None);
    let target = vault.join("同名文档（2）.md");
    assert_eq!(
        archive.path.as_deref().map(Path::new),
        Some(target.as_path())
    );
    assert!(!legacy.exists());
    assert_eq!(fs::read(&user_file).unwrap(), "手写文件".as_bytes());
    let text = read_note(&target);
    assert!(text.contains(&format!("<!-- 声迹会议 {MEETING} -->")));
    assert!(text.contains("# 同名文档"));
    assert!(text.contains("## 原声逐字稿"));
    assert!(text.contains("- `00:00` **待确认** · 内置麦克风  前一句"));
    assert!(text.ends_with("\n我的补充\n- [x] 已完成\n"));
    assert!(
        !text.contains("## 待办"),
        "no minutes means no todo section"
    );
    assert!(parse_note(&fs::read(&target).unwrap(), MEETING, false).is_ok());
    assert_eq!(
        only_md_files(&vault),
        vec!["同名文档.md".to_string(), "同名文档（2）.md".to_string()]
    );
    let bytes = fs::read(&target).unwrap();
    assert!(sync_detail(&store, &vault, None).is_synced());
    assert_eq!(fs::read(&target).unwrap(), bytes);
    assert_eq!(fs::read(&user_file).unwrap(), "手写文件".as_bytes());
}

#[test]
fn mapped_legacy_note_without_id_marker_is_migrated_in_place() {
    let (tmp, store) = setup_simple_meeting("同名文档");
    let vault = make_vault(&tmp);
    let path = vault.join("同名文档.md");
    let old_sha = archive::managed_body_sha256("# 旧正文");
    let legacy_text = format!(
        "{}\n<!-- sha256 {old_sha} -->\n# 旧正文\n{}\n我的后记\n",
        archive::BEGIN_MARKER,
        archive::END_MARKER
    );
    fs::write(&path, &legacy_text).unwrap();
    exec(&store, |conn| {
        conn.execute(
            "INSERT INTO archives(meeting_id,path,block_hash,synced_rev,status,last_file_hash)
             VALUES(?1,?2,?3,0,'pending',NULL)",
            params![MEETING, path.to_string_lossy(), old_sha],
        )?;
        Ok(())
    });

    // Normal filename (not the `会议 <title> <UUID>.md` legacy shape): the DB
    // mapping claims the note, so a missing ID marker may be added in place.
    let archive = sync_ok(&store, &vault, None);
    assert_eq!(archive.path.as_deref().map(Path::new), Some(path.as_path()));
    let text = read_note(&path);
    assert!(text.contains(&format!("<!-- 声迹会议 {MEETING} -->")));
    assert!(text.contains("# 同名文档"));
    assert!(text.ends_with("\n我的后记\n"));
    assert!(!text.contains("# 旧正文"));
    assert_eq!(only_md_files(&vault), vec!["同名文档.md".to_string()]);
    let row = archive_row(&store);
    assert_eq!(row.3, "synced");
    assert_eq!(
        row.1,
        parse_note(&fs::read(&path).unwrap(), MEETING, false)
            .unwrap()
            .sha256
    );
    let bytes = fs::read(&path).unwrap();
    assert!(sync_detail(&store, &vault, None).is_synced());
    assert_eq!(fs::read(&path).unwrap(), bytes);
}

// ---------------------------------------------------------------------------
// CRLF / BOM / UTF-16 preservation
// ---------------------------------------------------------------------------

#[test]
fn crlf_bom_and_utf16_notes_are_preserved() {
    let (tmp, store) = setup_fixture();
    let vault = make_vault(&tmp);
    sync_ok(&store, &vault, None);
    let path = note_path(&vault, FIXTURE_NAME);
    add_note(
        &store,
        "55555555-5555-4555-8555-555555555555",
        10_000,
        "十秒的补充笔记",
    );

    // UTF-8 BOM + CRLF + user suffix. The fixture block itself carries an LF
    // checksum, which must still validate after CRLF normalization.
    let lf_fixture = String::from_utf8(fixture_archive_bytes()).unwrap();
    let crlf_text = lf_fixture.replace('\n', "\r\n");
    let mut crlf_bytes = vec![0xEF, 0xBB, 0xBF];
    crlf_bytes.extend_from_slice(crlf_text.as_bytes());
    crlf_bytes.extend_from_slice("\r\n手写区\r\n".as_bytes());
    fs::write(&path, &crlf_bytes).unwrap();
    assert!(sync_detail(&store, &vault, None).is_synced());

    let updated = fs::read(&path).unwrap();
    assert_eq!(&updated[..3], &[0xEF, 0xBB, 0xBF]);
    let parsed = parse_note(&updated, MEETING, false).expect("CRLF note parses");
    assert!(parsed.bom);
    assert_eq!(parsed.encoding, archive::TextEncoding::Utf8);
    assert_eq!(parsed.eol, archive::Eol::CrLf);
    assert_eq!(parsed.prefix, "");
    assert!(
        parsed.suffix.starts_with(
            "\r\n\r\n## 待办\r\n<!-- 声迹待办：以下由你维护，重复同步不会改动 -->\r\n"
        ),
        "todo area is preserved in CRLF form; suffix was {:?}",
        parsed.suffix
    );
    assert!(parsed.suffix.ends_with("\r\n手写区\r\n"));
    assert!(parsed.body.contains("\r\n"));
    assert!(
        !parsed.body.replace("\r\n", "").contains('\n'),
        "managed body must be pure CRLF"
    );
    assert!(parsed.body.contains("十秒的补充笔记"));
    assert_eq!(parsed.sha256, archive_row(&store).1);
    let text = String::from_utf8(updated.clone()).unwrap();
    let begin = text.find(archive::BEGIN_MARKER).unwrap() + archive::BEGIN_MARKER.len();
    assert!(text[begin..].starts_with("\r\n<!-- sha256 "));
    let end = text.find(archive::END_MARKER).unwrap();
    let block = &text[begin - archive::BEGIN_MARKER.len()..end + archive::END_MARKER.len()];
    assert!(!block.replace("\r\n", "").contains('\n'));
    assert!(block.ends_with("-->"));
    set_old_mtime(&path);
    let stable = mtime(&path);
    assert!(sync_detail(&store, &vault, None).is_synced());
    assert_eq!(fs::read(&path).unwrap(), updated);
    assert_eq!(mtime(&path), stable);

    // UTF-16LE with BOM + CRLF.
    let hand_crlf = format!("{}\r\n手写区\r\n", lf_fixture.replace('\n', "\r\n"));
    let mut utf16 = vec![0xFF, 0xFE];
    for unit in hand_crlf.encode_utf16() {
        utf16.extend_from_slice(&unit.to_le_bytes());
    }
    fs::write(&path, &utf16).unwrap();
    assert!(sync_detail(&store, &vault, None).is_synced());
    let utf16_updated = fs::read(&path).unwrap();
    assert_eq!(&utf16_updated[..2], &[0xFF, 0xFE]);
    let parsed16 = parse_note(&utf16_updated, MEETING, false).expect("UTF-16 note parses");
    assert!(parsed16.bom);
    assert_eq!(parsed16.encoding, archive::TextEncoding::Utf16Le);
    assert_eq!(parsed16.eol, archive::Eol::CrLf);
    assert!(parsed16.suffix.ends_with("\r\n手写区\r\n"));
    assert!(parsed16.suffix.contains("## 待办"));
    assert!(parsed16.body.contains("十秒的补充笔记"));
    assert_eq!(parsed16.sha256, archive_row(&store).1);
    let (decoded, encoding, bom) = archive::decode_note_text(&utf16_updated).unwrap();
    assert_eq!(encoding, archive::TextEncoding::Utf16Le);
    assert!(bom);
    assert!(decoded.contains("十秒的补充笔记"));
    assert!(decoded.ends_with("\r\n手写区\r\n"));
    set_old_mtime(&path);
    let stable16 = mtime(&path);
    assert!(sync_detail(&store, &vault, None).is_synced());
    assert_eq!(fs::read(&path).unwrap(), utf16_updated);
    assert_eq!(mtime(&path), stable16);
}

// ---------------------------------------------------------------------------
// Attachment failures and unsafe directories
// ---------------------------------------------------------------------------

#[test]
fn missing_attachment_conflicts_and_unsafe_directory_stop_writes() {
    let (tmp, store) = setup_fixture();
    let vault = make_vault(&tmp);
    sync_ok(&store, &vault, None);
    let path = note_path(&vault, FIXTURE_NAME);
    let fixture_bytes = fs::read(&path).unwrap();
    let source_png = store
        .root()
        .join("Meetings")
        .join(MEETING)
        .join("Timeline")
        .join(SHOT_ENTRY)
        .join("screenshot.png");
    let source_bytes = fs::read(&source_png).unwrap();

    // Missing source screenshot → failed, original note preserved.
    fs::remove_file(&source_png).unwrap();
    let outcome = sync_detail(&store, &vault, None);
    assert_failed(&outcome, archive_reasons::SCREENSHOT_MISSING);
    assert_eq!(fs::read(&path).unwrap(), fixture_bytes);
    assert_eq!(archive_row(&store).3, "failed");
    assert_eq!(last_event(&store)["archive"]["status"], "failed");
    fs::write(&source_png, &source_bytes).unwrap();

    // Different bytes already at the target → conflict, original image kept.
    let target = attachment_target(&vault, SHOT_ENTRY);
    fs::write(&target, b"different-image").unwrap();
    let outcome = sync_detail(&store, &vault, None);
    assert_conflict(&outcome, archive_reasons::ATTACHMENT_DIFFERENT);
    assert_eq!(fs::read(&path).unwrap(), fixture_bytes);
    assert_eq!(fs::read(&target).unwrap(), b"different-image");
    assert_eq!(archive_row(&store).3, "conflict");
    fs::write(&target, &source_bytes).unwrap();
    assert!(sync_detail(&store, &vault, None).is_synced());

    // `声迹附件` is a regular file → unsafe, nothing written.
    fs::remove_dir_all(vault.join("声迹附件")).unwrap();
    fs::write(vault.join("声迹附件"), b"not-a-directory").unwrap();
    let outcome = sync_detail(&store, &vault, None);
    assert_conflict(&outcome, archive_reasons::ATTACHMENT_UNSAFE);
    assert_eq!(fs::read(&path).unwrap(), fixture_bytes);
    fs::remove_file(vault.join("声迹附件")).unwrap();
    assert!(sync_detail(&store, &vault, None).is_synced());
    assert_eq!(fs::read(&target).unwrap(), source_bytes);

    // Attachment target is a directory → "already a non-regular file".
    fs::remove_file(&target).unwrap();
    fs::create_dir(&target).unwrap();
    let outcome = sync_detail(&store, &vault, None);
    assert_conflict(&outcome, archive_reasons::TARGET_NOT_FILE);
    assert_eq!(fs::read(&path).unwrap(), fixture_bytes);
    fs::remove_dir(&target).unwrap();
    assert!(sync_detail(&store, &vault, None).is_synced());
    assert_eq!(fs::read(&target).unwrap(), source_bytes);
}

// ---------------------------------------------------------------------------
// Concurrency hooks and lock serialization
// ---------------------------------------------------------------------------

#[test]
fn concurrent_external_edit_conflicts_and_leaves_no_new_attachment() {
    let (tmp, store) = setup_fixture();
    let vault = make_vault(&tmp);
    sync_ok(&store, &vault, None);
    let path = note_path(&vault, FIXTURE_NAME);
    let before = fs::read(&path).unwrap();
    add_screenshot(
        &store,
        "66666666-6666-4666-8666-666666666666",
        9_000,
        b"concurrent-shot",
    );
    let new_target = attachment_target(&vault, "66666666-6666-4666-8666-666666666666");

    let hook_path = path.clone();
    test_hooks::set(Some(Box::new(move |stage| {
        if stage == "before_resnapshot" {
            let mut text = fs::read_to_string(&hook_path).unwrap();
            text.push_str("\n外部并发修改\n");
            fs::write(&hook_path, text).unwrap();
        }
    })));
    let guard = HookGuard;
    let outcome = sync_detail(&store, &vault, None);
    drop(guard);
    assert_conflict(&outcome, archive_reasons::CONCURRENT_EDIT);
    let external = format!(
        "{}\n外部并发修改\n",
        String::from_utf8(before.clone()).unwrap()
    );
    assert_eq!(fs::read(&path).unwrap(), external.as_bytes());
    assert!(
        !new_target.exists(),
        "concurrent conflict must not publish new attachments"
    );
    assert_eq!(archive_row(&store).3, "conflict");
    let leftovers: Vec<String> = fs::read_dir(&vault)
        .unwrap()
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.file_name().to_string_lossy().to_string())
        .filter(|name| name.starts_with(".shengji-archive-"))
        .collect();
    assert!(
        leftovers.is_empty(),
        "staged temp files must be cleaned: {leftovers:?}"
    );

    // Restore the previous bytes and retry: succeeds and publishes the shot.
    fs::write(&path, &before).unwrap();
    assert!(sync_detail(&store, &vault, None).is_synced());
    assert!(new_target.is_file());
    assert_eq!(fs::read(&new_target).unwrap(), b"concurrent-shot");
    assert!(read_note(&path).contains("66666666-6666-4666-8666-666666666666"));
}

#[test]
fn edit_during_rename_rolls_back_and_keeps_external_bytes() {
    let (tmp, store) = setup_fixture();
    let vault = make_vault(&tmp);
    sync_ok(&store, &vault, None);
    let old_path = note_path(&vault, FIXTURE_NAME);
    let old_bytes = fs::read(&old_path).unwrap();
    let new_title = "改名后的会议";
    let new_path = vault.join(format!("{new_title}.md"));
    exec(&store, |conn| {
        conn.execute(
            "UPDATE meetings SET title=?1, manual_title=1, revision=revision+1 WHERE id=?2",
            params![new_title, MEETING],
        )?;
        Ok(())
    });
    add_note(
        &store,
        "77777777-7777-4777-8777-777777777777",
        10_000,
        "改名时的补充",
    );

    let hook_path = new_path.clone();
    test_hooks::set(Some(Box::new(move |stage| {
        if stage == "after_rename" {
            let mut text = fs::read_to_string(&hook_path).unwrap();
            text.push_str("\n改名时外部修改\n");
            fs::write(&hook_path, text).unwrap();
        }
    })));
    let guard = HookGuard;
    let outcome = sync_detail(&store, &vault, None);
    drop(guard);
    assert_conflict(&outcome, archive_reasons::RENAME_CONCURRENT_EDIT);
    assert!(!new_path.exists(), "rename must be rolled back");
    let external = format!(
        "{}\n改名时外部修改\n",
        String::from_utf8(old_bytes).unwrap()
    );
    assert_eq!(fs::read(&old_path).unwrap(), external.as_bytes());
    assert_eq!(archive_row(&store).3, "conflict");
    assert_eq!(archive_row(&store).0, old_path.to_string_lossy());
    assert_eq!(only_md_files(&vault), vec![FIXTURE_NAME.to_string()]);

    // Retry with the same title: renames, updates the block and keeps the
    // external suffix.
    let archive = sync_ok(&store, &vault, None);
    assert_eq!(
        archive.path.as_deref().map(Path::new),
        Some(new_path.as_path())
    );
    assert!(!old_path.exists());
    let final_text = read_note(&new_path);
    assert!(final_text.ends_with("\n改名时外部修改\n"));
    assert!(final_text.contains("改名时的补充"));
    assert_eq!(only_md_files(&vault), vec![format!("{new_title}.md")]);
    assert_eq!(
        fs::read_dir(vault.join("声迹附件").join(MEETING))
            .unwrap()
            .count(),
        1
    );
}

#[test]
fn two_threads_syncing_the_same_meeting_serialize() {
    let (tmp, store) = setup_fixture();
    let vault = make_vault(&tmp);
    let store_a = store.clone();
    let store_b = store.clone();
    let vault_a = vault.clone();
    let vault_b = vault.clone();
    let (a, b) = std::thread::scope(|scope| {
        let ha = scope.spawn(move || sync_meeting(&store_a, &vault_a, MEETING, None));
        let hb = scope.spawn(move || sync_meeting(&store_b, &vault_b, MEETING, None));
        (ha.join().unwrap(), hb.join().unwrap())
    });
    assert_eq!(a.unwrap().status, "synced");
    assert_eq!(b.unwrap().status, "synced");
    assert_eq!(
        fs::read(note_path(&vault, FIXTURE_NAME)).unwrap(),
        fixture_archive_bytes()
    );
    assert_eq!(only_md_files(&vault), vec![FIXTURE_NAME.to_string()]);
    assert_eq!(
        fs::read_dir(vault.join("声迹附件").join(MEETING))
            .unwrap()
            .count(),
        1
    );
    let row = archive_row(&store);
    assert_eq!(row.1, BODY_SHA);
    assert_eq!(row.3, "synced");
    assert_eq!(outbox_archive_events(&store).len(), 2);
}

// ---------------------------------------------------------------------------
// Pure protocol helpers
// ---------------------------------------------------------------------------

#[test]
fn escaping_timestamps_demotion_and_todo_parsing_match_the_spec() {
    assert_eq!(
        archive::markdown_escape("a\\b`c*d_e{f}[g]<h>i!j|k#l"),
        "a\\\\b\\`c\\*d\\_e\\{f\\}\\[g\\]\\<h\\>i\\!j\\|k\\#l"
    );
    assert_eq!(
        archive::markdown_escape("a\nb\r\nc\rd\u{000B}e\u{000C}f\u{0085}g\u{2028}h\u{2029}i"),
        "a b c d e f g h i"
    );
    assert_eq!(
        archive::markdown_escape("emoji 😀 e\u{0301} -+().:~"),
        "emoji 😀 e\u{0301} -+().:~"
    );
    assert_eq!(archive::markdown_escape("# 标题"), "\\# 标题");

    assert_eq!(archive::timestamp(0.5), "00:00");
    assert_eq!(archive::timestamp(262.0), "04:22");
    assert_eq!(archive::timestamp(3700.0), "01:01:40");
    assert_eq!(archive::timestamp(3599.999), "59:59");
    assert_eq!(archive::timestamp(3600.0), "01:00:00");
    assert_eq!(archive::timestamp(-5.0), "00:00");
    assert_eq!(archive::timestamp(f64::NAN), "00:00");
    assert_eq!(archive::timestamp_ms(3599999), "59:59");
    assert_eq!(archive::timestamp_ms(3600000), "01:00:00");
    assert_eq!(archive::timestamp_ms(28_000), "00:28");

    let md = "**会议时间**　2026年12月15日 10:14 · 00:28\n\n## 会议目标\n- 无\n\n## 时间轴资料\n- [00:05 I1] 截图\n- [00:08 N2] 文字笔记\n\n## 手记补充\n- 夜间亮度降低 50%   [00:08 N2]\n\n### 子标题  \n内容  \n留白  \n";
    assert_eq!(
        archive::demote_minutes(md),
        vec![
            "**会议时间**　2026年12月15日 10:14 · 00:28",
            "",
            "### 会议目标",
            "- 无",
            "",
            "### 手记补充",
            "- 夜间亮度降低 50% [00:08 N2]",
            "",
            "#### 子标题",
            "内容",
            "留白"
        ]
    );
    assert_eq!(
        archive::demote_minutes("  # 不是标题  \n正文"),
        vec!["  # 不是标题", "正文"]
    );
    assert_eq!(
        archive::demote_minutes("## 时间轴资料\n- 索引\n"),
        Vec::<String>::new()
    );

    let todos = "## 我的待办\n- 跳过1\n## 行动项\n- 寄出，负责人：许宁，截止：周五 [00:12 T5]\n* 准备材料\n- [ ] 已完成\n- 无\n- 负责人：林晨\n- 截止：周三\n1. 有序项\n## 其他\n- 不属于\n## 待办\n- 负责人：许宁\n- 截止：明天\n";
    assert_eq!(
        archive::parse_todos(Some(todos)),
        vec![
            "寄出，负责人：许宁，截止：周五 [00:12 T5]",
            "准备材料",
            // The source parser keeps `result.last` across headings, so the
            // later owner/deadline fragments merge with the previous task.
            "负责人：林晨，截止：周三，负责人：许宁，截止：明天"
        ]
    );
    assert!(archive::parse_todos(None).is_empty());
    assert!(archive::parse_todos(Some("## 行动项\n- 无\n- [ ] 已完成\n")).is_empty());
    assert_eq!(
        archive::todo_section(&["任务".to_string()], "\n"),
        "## 待办\n<!-- 声迹待办：以下由你维护，重复同步不会改动 -->\n\n- [ ] 任务\n"
    );
    assert_eq!(
        archive::todo_section(&["任务".to_string()], "\r\n"),
        "## 待办\r\n<!-- 声迹待办：以下由你维护，重复同步不会改动 -->\r\n\r\n- [ ] 任务\r\n"
    );
}

#[test]
fn file_name_sanitizer_follows_source_rules_and_win_supplements() {
    assert_eq!(
        archive::note_file_name("新品设计评审", 1),
        "新品设计评审.md"
    );
    assert_eq!(
        archive::note_file_name("新品设计评审", 2),
        "新品设计评审（2）.md"
    );
    assert_eq!(archive::note_file_name("A/B:C*?", 1), "A／B：C＊？.md");
    assert_eq!(archive::note_file_name("样机.", 1), "样机.md");
    assert_eq!(archive::note_file_name("CON", 1), "_CON.md");
    assert_eq!(archive::note_file_name("com1", 1), "_com1.md");
    assert_eq!(archive::note_file_name("CON.tar", 1), "_CON.tar.md");
    assert_eq!(archive::note_file_name("CONIN$", 1), "_CONIN$.md");
    assert_eq!(archive::note_file_name("COM¹", 1), "_COM¹.md");
    assert_eq!(archive::note_file_name("", 1), "会议.md");
    assert_eq!(archive::note_file_name("   ", 1), "会议.md");
    assert_eq!(archive::note_file_name("...", 1), "．.md");
    assert_eq!(archive::note_file_name("  .hidden", 1), "．hidden.md");
    assert_eq!(archive::note_file_name("a\tb", 1), "a b.md");
    assert_eq!(archive::note_file_name("标题. . .", 1), "标题.md");
    assert_eq!(
        archive::note_file_name(" 新品设计评审 ", 1),
        "新品设计评审.md"
    );
    let long = "字".repeat(300);
    let one = archive::note_file_name(&long, 1);
    assert_eq!(one.len(), 255);
    assert!(one.ends_with(".md"));
    let two = archive::note_file_name(&long, 2);
    assert_eq!(two.len(), 253);
    assert!(two.ends_with("（2）.md"));
    assert_eq!(
        archive::note_file_name("a/b\\c:d*e?f\"g<h>i|j#k^l[m]n", 1),
        "a／b＼c：d＊e？f＂g＜h＞i｜j＃k＾l［m］n.md"
    );
}

fn review(original: &str, candidates: &[&str]) -> ReviewView {
    ReviewView {
        original: original.to_string(),
        candidates: candidates.iter().map(|value| value.to_string()).collect(),
    }
}

fn text_segment() -> SegmentView {
    SegmentView {
        id: "seg".into(),
        ordinal: 1,
        track: Track::Meeting,
        start_ms: 0,
        end_ms: 1000,
        raw: "旧稿".into(),
        glossary_text: None,
        amount_text: None,
        manual_text: None,
        speaker_id: None,
        hidden: false,
        possible_echo: false,
        restored: false,
        prior_edits_need_review: false,
        term_reviews: Vec::new(),
        amount_reviews: Vec::new(),
    }
}

#[test]
fn text_for_output_appends_review_suffixes_in_order() {
    let mut segment = text_segment();
    segment.raw = "夜间亮度降低百分之五十".into();
    segment.glossary_text = Some("夜间亮度降低 50%".into());
    segment.term_reviews = vec![review("百分之五十", &["50%"])];
    assert_eq!(
        archive::segment_text_for_output(&segment),
        "夜间亮度降低 50% 【术语待确认：百分之五十】"
    );

    segment.manual_text = Some("夜间亮度降低 50%".into());
    segment.amount_reviews = vec![review("50%", &[])];
    assert_eq!(
        archive::segment_text_for_output(&segment),
        "夜间亮度降低 50% 【金额待确认：50%】",
        "term review no longer matches manual text; amount review does"
    );

    segment.manual_text = None;
    segment.prior_edits_need_review = true;
    segment.term_reviews = vec![review("三", &["三个"])];
    segment.amount_reviews = vec![review("50%", &[])];
    assert_eq!(
        archive::segment_text_for_output(&segment),
        "夜间亮度降低 50% 【术语待确认：三】 【金额待确认：50%】 【旧稿人工修改待核对】"
    );

    let mut manual = text_segment();
    manual.manual_text = Some("三个".into());
    manual.term_reviews = vec![review("三", &["三个"])];
    manual.prior_edits_need_review = true;
    assert_eq!(
        archive::segment_text_for_output(&manual),
        "三个",
        "confirmed candidate removes the term review and manual text suppresses the old-edit marker"
    );

    let mut amount_only = text_segment();
    amount_only.raw = "预算三千元".into();
    amount_only.amount_text = Some("预算3000元".into());
    amount_only.amount_reviews = vec![review("三千元", &[])];
    assert_eq!(
        archive::segment_text_for_output(&amount_only),
        "预算3000元 【金额待确认：三千元】"
    );
}

// ---------------------------------------------------------------------------
// Event interleaving, multi-attachment and visibility
// ---------------------------------------------------------------------------

fn base_input(title: &str, duration_ms: i64) -> ArchiveInput {
    ArchiveInput {
        meeting: MeetingView {
            id: "11111111-1111-4111-8111-111111111111".into(),
            title: title.into(),
            source: "room".into(),
            started_at: "2026-12-15T02:14:35.611Z".into(),
            duration_ms,
            tracks: vec![Track::Microphone, Track::Meeting],
        },
        transcript: TranscriptView {
            doc_id: "doc".into(),
            model: Model::SenseVoice,
            revision: 1,
            speakers: vec![SpeakerView {
                id: "s1".into(),
                name: "甲".into(),
            }],
            segments: Vec::new(),
        },
        minutes: None,
        entries: Vec::new(),
    }
}

fn view_segment(ordinal: i64, start_ms: i64, text: &str) -> SegmentView {
    SegmentView {
        id: format!("seg-{ordinal}"),
        ordinal,
        track: Track::Microphone,
        start_ms,
        end_ms: start_ms + 500,
        raw: text.into(),
        glossary_text: None,
        amount_text: None,
        manual_text: None,
        speaker_id: Some("s1".into()),
        hidden: false,
        possible_echo: false,
        restored: false,
        prior_edits_need_review: false,
        term_reviews: Vec::new(),
        amount_reviews: Vec::new(),
    }
}

fn note_view(id: &str, time_ms: i64, ord: i64, text: &str) -> EntryView {
    EntryView {
        id: id.into(),
        time_ms,
        ord,
        kind: EntryKind::Note,
        text: Some(text.into()),
        attachments: Vec::new(),
    }
}

#[test]
fn events_interleave_by_strictly_earlier_time_and_survive_after_the_last_sentence() {
    let mut input = base_input("交错", 13_000);
    input.transcript.segments = vec![
        view_segment(1, 5_000, "A"),
        view_segment(2, 5_000, "B"),
        view_segment(3, 12_000, "C"),
    ];
    input.entries = vec![
        note_view("e-13", 13_000, 6, "E13.000"),
        note_view("e-05", 5_000, 2, "E5.000"),
        note_view("e-0005", 500, 0, "E0.5"),
        note_view("e-4999", 4_999, 1, "E4.999"),
        note_view("e-5001", 5_001, 3, "E5.001"),
        note_view("e-11999", 11_999, 4, "E11.999"),
        note_view("e-12000", 12_000, 5, "E12.000"),
    ];
    let plan = render_plan(&input, FixedOffset::east_opt(8 * 3600).unwrap()).unwrap();
    let body = &plan.body_lf;
    let pos = |needle: &str| {
        body.find(needle)
            .unwrap_or_else(|| panic!("missing {needle:?} in:\n{body}"))
    };
    let speech_a = "- `00:05` **甲** · 内置麦克风  A";
    let speech_b = "- `00:05` **甲** · 内置麦克风  B";
    let speech_c = "- `00:12` **甲** · 内置麦克风  C";
    assert!(pos("> E0.5  ") < pos("> E4.999  "));
    assert!(pos("> E4.999  ") < pos(speech_a));
    assert!(pos(speech_a) < pos(speech_b));
    assert!(pos(speech_b) < pos("> E5.000  "));
    assert!(pos("> E5.000  ") < pos("> E5.001  "));
    assert!(pos("> E5.001  ") < pos("> E11.999  "));
    assert!(pos("> E11.999  ") < pos(speech_c));
    assert!(pos(speech_c) < pos("> E12.000  "));
    assert!(pos("> E12.000  ") < pos("> E13.000  "));
    assert!(
        body.ends_with('\n'),
        "trailing event leaves one blank line in the body"
    );
    assert_eq!(plan.lines.last().map(String::as_str), Some(""));
    assert_eq!(
        plan.lines
            .iter()
            .rev()
            .find(|line| !line.is_empty())
            .map(String::as_str),
        Some("> E13.000  ")
    );
    assert_eq!(plan.todo_tasks, Vec::<String>::new());

    // Same timestamp: first by `ord`, then by uppercase id.
    let mut ties = base_input("同刻", 7_000);
    ties.transcript.segments = vec![view_segment(1, 5_000, "发言")];
    ties.entries = vec![
        note_view("BBBBBBBB-BBBB-4BBB-8BBB-BBBBBBBBBBBB", 6_000, 5, "ORD5-B"),
        note_view("ZZZZZZZZ-ZZZZ-4ZZZ-8ZZZ-ZZZZZZZZZZZZ", 6_000, 1, "ORD1-Z"),
        note_view("aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa", 6_000, 1, "ORD1-A"),
    ];
    let plan = render_plan(&ties, FixedOffset::east_opt(8 * 3600).unwrap()).unwrap();
    let body = &plan.body_lf;
    let p_ord1_a = body.find("> ORD1-A  ").unwrap();
    let p_ord1_z = body.find("> ORD1-Z  ").unwrap();
    let p_ord5_b = body.find("> ORD5-B  ").unwrap();
    assert!(p_ord1_a < p_ord1_z && p_ord1_z < p_ord5_b);
}

#[test]
fn multi_attachment_note_paragraphs_and_visibility_rules() {
    let mut input = base_input("附件", 6_000);
    input.transcript.segments = vec![view_segment(1, 5_000, "发言")];
    let entry_id = "AAAAAAAA-AAAA-4AAA-8AAA-AAAAAAAAAAAA";
    input.entries = vec![EntryView {
        id: entry_id.to_string(),
        time_ms: 5_000,
        ord: 0,
        kind: EntryKind::Screenshot,
        text: None,
        attachments: vec![
            AttachmentView {
                attachment_id: "a1".into(),
                source_path: PathBuf::from("first.png"),
            },
            AttachmentView {
                attachment_id: "a2".into(),
                source_path: PathBuf::from("second.png"),
            },
        ],
    }];
    let plan = render_plan(&input, FixedOffset::east_opt(8 * 3600).unwrap()).unwrap();
    let body = &plan.body_lf;
    let expected_block = format!(
        "> `00:05` **截图**\n>\n> ![截图 00:05](./声迹附件/11111111-1111-4111-8111-111111111111/{entry_id}.png)\n>\n> ![截图 00:05](./声迹附件/11111111-1111-4111-8111-111111111111/{entry_id}-2.png)\n"
    );
    assert!(body.contains(&expected_block), "body was:\n{body}");
    assert_eq!(body.matches("**截图**").count(), 1);
    assert_eq!(plan.attachments.len(), 2);
    assert_eq!(
        plan.attachments[0].relative_path,
        format!("声迹附件/11111111-1111-4111-8111-111111111111/{entry_id}.png")
    );
    assert_eq!(
        plan.attachments[1].relative_path,
        format!("声迹附件/11111111-1111-4111-8111-111111111111/{entry_id}-2.png")
    );
    assert_eq!(plan.attachments[0].source_path, PathBuf::from("first.png"));
    assert_eq!(plan.attachments[1].source_path, PathBuf::from("second.png"));

    // Note paragraphs keep empty segments, end with two spaces, and CRLF is one separator.
    let mut notes = base_input("笔记", 6_000);
    notes.transcript.segments = vec![view_segment(1, 5_000, "发言")];
    notes.entries = vec![note_view("n-0", 0, 0, "第一行\r\n第二行\n\n尾行  ")];
    let plan = render_plan(&notes, FixedOffset::east_opt(8 * 3600).unwrap()).unwrap();
    let lines = &plan.lines;
    let start = lines
        .iter()
        .position(|line| line == "> `00:00` **笔记**")
        .unwrap();
    assert_eq!(lines[start + 1], ">");
    assert_eq!(lines[start + 2], "> 第一行  ");
    assert_eq!(lines[start + 3], "> 第二行  ");
    assert_eq!(lines[start + 4], ">   ");
    assert_eq!(lines[start + 5], "> 尾行    ");

    // Hidden echoes are skipped, possibleEcho is not hidden, and only visible
    // glossary/amount corrections switch the heading. Events on a hidden
    // timestamp still land before the next visible sentence.
    let mut visible = base_input("可见性", 6_000);
    let mut hidden = view_segment(1, 0, "隐藏回声");
    hidden.hidden = true;
    hidden.possible_echo = true;
    let mut shown = view_segment(2, 5_000, "可见文本");
    shown.possible_echo = true;
    shown.glossary_text = Some("校对文本".into());
    visible.transcript.segments = vec![hidden, shown];
    visible.entries = vec![note_view("n-hidden-time", 3_000, 0, "隐藏时间点事件")];
    let plan = render_plan(&visible, FixedOffset::east_opt(8 * 3600).unwrap()).unwrap();
    let body = &plan.body_lf;
    assert!(body.contains("## 校对后逐字稿"));
    assert!(!body.contains("隐藏回声"));
    assert!(body.contains("校对文本"));
    assert!(body.contains("**甲**"));
    let event_at = body.find("> 隐藏时间点事件  ").unwrap();
    let speech_at = body.find("- `00:05` **甲**").unwrap();
    assert!(
        event_at < speech_at,
        "event 3s must precede the 5s sentence"
    );

    let mut manual_only = base_input("手动稿", 6_000);
    let mut manual = view_segment(1, 5_000, "原始文本");
    manual.manual_text = Some("人工文本".into());
    manual.possible_echo = true;
    manual_only.transcript.segments = vec![manual];
    let plan = render_plan(&manual_only, FixedOffset::east_opt(8 * 3600).unwrap()).unwrap();
    assert!(plan.body_lf.contains("## 原声逐字稿"));
    assert!(plan.body_lf.contains("人工文本"));
    assert!(!plan.body_lf.contains("原始文本"));
}

// ---------------------------------------------------------------------------
// Minutes: notes, manualText, visibility of fallbacks
// ---------------------------------------------------------------------------

fn minutes_view(effective: &str, note: Option<&str>) -> MinutesView {
    MinutesView {
        id: "minutes".into(),
        doc_id: "doc".into(),
        revision: 1,
        current: note.is_none(),
        effective_markdown: effective.into(),
        analysis_note: note.map(|value| value.to_string()),
        tasks: Vec::new(),
        evidence: Vec::new(),
    }
}

#[test]
fn minutes_notes_manual_text_and_empty_sections_render_per_spec() {
    let mut input = base_input("纪要", 5_000);
    input.transcript.segments = vec![view_segment(1, 0, "发言")];
    input.minutes = Some(minutes_view(
        "## 行动项\n- 任务A\n## 其他\n- 不采集\n",
        Some(ANALYSIS_NOTE_STALE),
    ));
    let plan = render_plan(&input, FixedOffset::east_opt(8 * 3600).unwrap()).unwrap();
    let body = &plan.body_lf;
    assert!(body.contains(
        "## 会议纪要\n\n> 逐字稿、时间轴或纪要设置已更新，以下为上次生成的纪要。\n\n### 行动项\n- 任务A\n### 其他\n- 不采集\n\n## 原声逐字稿"
    ));
    assert_eq!(plan.todo_tasks, vec!["任务A".to_string()]);
    let new_file = String::from_utf8(plan.new_file_bytes()).unwrap();
    assert!(new_file
        .ends_with("## 待办\n<!-- 声迹待办：以下由你维护，重复同步不会改动 -->\n\n- [ ] 任务A\n"));

    input.minutes = Some(minutes_view(
        "## 待办\n- 备用任务\n",
        Some(ANALYSIS_NOTE_OTHER_TRANSCRIPT),
    ));
    let plan = render_plan(&input, FixedOffset::east_opt(8 * 3600).unwrap()).unwrap();
    assert!(plan.body_lf.contains(
        "## 会议纪要\n\n> 以下为此前使用另一份逐字稿生成的纪要。\n\n### 待办\n- 备用任务\n"
    ));
    assert_eq!(plan.todo_tasks, vec!["备用任务".to_string()]);

    // Whitespace-only effective minutes omit the whole section and the note.
    input.minutes = Some(minutes_view("   \n", Some(ANALYSIS_NOTE_STALE)));
    let plan = render_plan(&input, FixedOffset::east_opt(8 * 3600).unwrap()).unwrap();
    assert!(!plan.body_lf.contains("## 会议纪要"));
    assert!(!plan.body_lf.contains(ANALYSIS_NOTE_STALE));
    assert!(plan.todo_tasks.is_empty());
    assert!(!String::from_utf8(plan.new_file_bytes())
        .unwrap()
        .contains("## 待办"));
}

#[test]
fn loader_uses_manual_minutes_and_stale_or_backup_notes() {
    let (tmp, store) = setup_fixture();
    let vault = make_vault(&tmp);
    sync_ok(&store, &vault, None);
    let path = note_path(&vault, FIXTURE_NAME);

    // manualText wins over the generated body for the current minutes.
    exec(&store, |conn| {
        conn.execute(
            "UPDATE minutes SET manual_text='## 行动项\n- 手改任务\n' WHERE id=?1",
            params![SUMMARY_ID],
        )?;
        Ok(())
    });
    let input = archive::load_archive_input(&store, MEETING, Some(DOC_ID)).unwrap();
    let minutes = input.minutes.as_ref().unwrap();
    assert!(minutes.current);
    assert_eq!(minutes.analysis_note, None);
    assert_eq!(minutes.effective_markdown, "## 行动项\n- 手改任务\n");
    let archive = sync_ok(&store, &vault, Some(DOC_ID));
    let note = read_note(&path);
    assert!(note.contains("### 行动项\n- 手改任务\n"));
    assert_eq!(archive.status, "synced");
    // Existing todo marker is untouched even though parsed tasks changed.
    assert!(note.contains("- [ ] 寄出，负责人：许宁，截止：周五 [00:12 T5]"));
    assert!(!note.contains("- [ ] 手改任务"));

    // Selected transcript's minutes exists but is not current → stale note.
    exec(&store, |conn| {
        conn.execute(
            "UPDATE minutes SET active=0, manual_text=NULL WHERE id=?1",
            params![SUMMARY_ID],
        )?;
        Ok(())
    });
    let input = archive::load_archive_input(&store, MEETING, Some(DOC_ID)).unwrap();
    let minutes = input.minutes.as_ref().unwrap();
    assert!(!minutes.current);
    assert_eq!(minutes.analysis_note.as_deref(), Some(ANALYSIS_NOTE_STALE));
    assert!(minutes.effective_markdown.contains("## 行动项"));

    // No minutes for the selected transcript; another transcript has an active one.
    exec(&store, |conn| {
        conn.execute(
            "INSERT INTO docs(id,meeting_id,model,revision,created_at,parent_id,active,input_hash)
             VALUES('ffffffff-ffff-4fff-8fff-ffffffffffff',?1,'fireRed',1,
                    '2026-12-15T02:30:00.000Z',NULL,1,'other')",
            params![MEETING],
        )?;
        conn.execute("DELETE FROM minutes WHERE id=?1", params![SUMMARY_ID])?;
        conn.execute(
            "INSERT INTO minutes(id,meeting_id,doc_id,revision,generated_at,provider,skill_snapshot,
                input_hash,body,manual_text,findings_json,active,summary_text,template_name)
             VALUES('33333333-3333-4333-8333-333333333333',?1,'ffffffff-ffff-4fff-8fff-ffffffffffff',
                    2,'2026-12-15T02:31:00.000Z','local','{}','other','## 行动项\n- 备用任务\n',
                    NULL,'[]',1,'backup','通用')",
            params![MEETING],
        )?;
        Ok(())
    });
    let input = archive::load_archive_input(&store, MEETING, Some(DOC_ID)).unwrap();
    let minutes = input.minutes.as_ref().unwrap();
    assert!(!minutes.current);
    assert_eq!(
        minutes.analysis_note.as_deref(),
        Some(ANALYSIS_NOTE_OTHER_TRANSCRIPT)
    );
    assert!(minutes.effective_markdown.contains("备用任务"));
    let archive = sync_ok(&store, &vault, Some(DOC_ID));
    let note = read_note(&path);
    assert!(note.contains("> 以下为此前使用另一份逐字稿生成的纪要。"));
    assert!(note.contains("### 行动项\n- 备用任务\n"));
    assert_eq!(archive.status, "synced");
}

// ---------------------------------------------------------------------------
// Protocol errors, no-transcript failures and active-doc selection
// ---------------------------------------------------------------------------

fn insert_other_meeting(store: &Store, meeting_id: &str, doc_id: &str, title: &str) {
    exec(store, |conn| {
        conn.execute(
            "INSERT INTO meetings(id,title,manual_title,source,started_at,duration_ms,status,revision)
             VALUES(?1,?2,1,'room',?3,1000,'complete',1)",
            params![meeting_id, title, local_started_at()],
        )?;
        conn.execute(
            "INSERT INTO docs(id,meeting_id,model,revision,created_at,parent_id,active,input_hash)
             VALUES(?1,?2,'senseVoice',1,'2026-12-15T02:20:00.000Z',NULL,1,'other')",
            params![doc_id, meeting_id],
        )?;
        conn.execute(
            "INSERT INTO segments(doc_id,id,ordinal,track,start_ms,end_ms,raw,glossary_text,
                amount_text,manual_text,speaker_id,speaker_override,needs_review,possible_echo,
                duplicate,restored,details_json)
             VALUES(?1,'s1',1,'microphone',0,1000,'另一场',NULL,NULL,NULL,NULL,0,0,0,0,0,'{}')",
            params![doc_id],
        )?;
        Ok(())
    });
}

#[test]
fn protocol_errors_and_no_transcript_are_reported_correctly() {
    let (tmp, store) = setup_fixture();
    let vault = tmp.path().join("vault");
    let _ = &vault;

    // Malformed ids and unknown meetings/versions are protocol Faults.
    let err = sync_meeting(&store, &vault, "not-a-uuid", None).unwrap_err();
    assert_eq!(err.code, codes::INVALID_REQUEST);
    let err =
        sync_meeting(&store, &vault, "00000000-0000-4000-8000-000000000000", None).unwrap_err();
    assert_eq!(err.code, codes::NOT_FOUND);
    let err = sync_meeting(&store, &vault, MEETING, Some("nope")).unwrap_err();
    assert_eq!(err.code, codes::INVALID_REQUEST);
    let err = sync_meeting(
        &store,
        &vault,
        MEETING,
        Some("99999999-9999-4999-8999-999999999999"),
    )
    .unwrap_err();
    assert_eq!(err.code, codes::NOT_FOUND);

    insert_other_meeting(
        &store,
        "88888888-8888-4888-8888-888888888888",
        "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb",
        "另一场会议",
    );
    let err = sync_meeting(
        &store,
        &vault,
        MEETING,
        Some("bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb"),
    )
    .unwrap_err();
    assert_eq!(err.code, codes::NOT_FOUND, "version of another meeting");

    // Explicit version whose raw segments are empty → failed (no fallback).
    exec(&store, |conn| {
        conn.execute(
            "INSERT INTO docs(id,meeting_id,model,revision,created_at,parent_id,active,input_hash)
             VALUES('cccccccc-cccc-4ccc-8ccc-cccccccccccc',?1,'fireRed',1,
                    '2026-12-15T02:20:00.000Z',NULL,1,'empty')",
            params![MEETING],
        )?;
        Ok(())
    });
    let outcome = sync_detail(&store, &vault, Some("cccccccc-cccc-4ccc-8ccc-cccccccccccc"));
    assert_failed(&outcome, archive_reasons::NO_TRANSCRIPT);
    assert_eq!(outcome.code, Some(archive_codes::NO_TRANSCRIPT));
    assert_eq!(outcome.fault_code(), Some(archive_codes::NO_TRANSCRIPT));
    assert!(outcome.to_fault().is_some());
    assert!(
        !vault.exists(),
        "failed sync must not create the archive folder"
    );

    // Meeting with no transcript at all (active doc selection finds nothing).
    let empty_meeting = "77777777-7777-4777-8777-777777777777";
    exec(&store, |conn| {
        conn.execute(
            "INSERT INTO meetings(id,title,manual_title,source,started_at,duration_ms,status,revision)
             VALUES(?1,'无稿会议',1,'room',?2,1000,'complete',1)",
            params![empty_meeting, local_started_at()],
        )?;
        Ok(())
    });
    let outcome = sync_meeting_detailed(&store, &vault, empty_meeting, None).unwrap();
    assert_failed(&outcome, archive_reasons::NO_TRANSCRIPT);
    assert_eq!(last_event(&store)["meetingId"], empty_meeting);
    assert_eq!(last_event(&store)["archive"]["status"], "failed");
    let archived: Option<i64> = query(&store, |conn| {
        conn.query_row(
            "SELECT 1 FROM archives WHERE meeting_id=?1",
            params![empty_meeting],
            |row| row.get(0),
        )
        .optional()
    });
    assert!(
        archived.is_none(),
        "no transcript must not create a mapping"
    );
    assert!(!vault.exists(), "no transcript must not create the folder");

    // Recording and trashed meetings.
    exec(&store, |conn| {
        conn.execute(
            "UPDATE meetings SET status='active' WHERE id=?1",
            params![MEETING],
        )?;
        Ok(())
    });
    let outcome = sync_detail(&store, &vault, Some(DOC_ID));
    assert_failed(&outcome, archive_reasons::NO_TRANSCRIPT);
    exec(&store, |conn| {
        conn.execute(
            "UPDATE meetings SET status='trashed' WHERE id=?1",
            params![MEETING],
        )?;
        Ok(())
    });
    let err = sync_meeting(&store, &vault, MEETING, Some(DOC_ID)).unwrap_err();
    assert_eq!(err.code, codes::NOT_FOUND);
    exec(&store, |conn| {
        conn.execute(
            "UPDATE meetings SET status='complete' WHERE id=?1",
            params![MEETING],
        )?;
        Ok(())
    });

    // Archive folder problems are failed statuses, not Faults.
    let outcome = sync_detail(&store, &vault, Some(DOC_ID));
    assert_failed(&outcome, archive_reasons::FOLDER_UNAVAILABLE);
    assert_eq!(outcome.code, Some(archive_codes::ACCESS));
    assert!(!vault.exists(), "missing folder must not be created");
    let file_folder = tmp.path().join("not-a-folder");
    fs::write(&file_folder, b"file").unwrap();
    let outcome = sync_detail(&store, &file_folder, Some(DOC_ID));
    assert_failed(&outcome, archive_reasons::FOLDER_UNAVAILABLE);
    let outcome = sync_meeting_detailed(&store, Path::new(""), MEETING, Some(DOC_ID)).unwrap();
    assert_failed(&outcome, archive_reasons::NO_FOLDER);
    assert_eq!(outcome.code, Some(archive_codes::NO_FOLDER));
}

#[test]
fn active_doc_uses_preference_then_source_order_and_backup_minutes() {
    let (tmp, store) = setup_fixture();
    let vault = make_vault(&tmp);

    // Default preference is senseVoice (seeded) → fixture transcript.
    let input = archive::load_archive_input(&store, MEETING, None).unwrap();
    assert_eq!(input.transcript.doc_id, DOC_ID);
    assert_eq!(input.transcript.segments.len(), 8);

    // Second active transcript for another model; no minutes of its own.
    exec(&store, |conn| {
        conn.execute(
            "INSERT INTO docs(id,meeting_id,model,revision,created_at,parent_id,active,input_hash)
             VALUES('eeeeeeee-eeee-4eee-8eee-eeeeeeeeeeee',?1,'fireRed',1,
                    '2026-12-15T02:30:00.000Z',NULL,1,'fire')",
            params![MEETING],
        )?;
        conn.execute(
            "INSERT INTO segments(doc_id,id,ordinal,track,start_ms,end_ms,raw,glossary_text,
                amount_text,manual_text,speaker_id,speaker_override,needs_review,possible_echo,
                duplicate,restored,details_json)
             VALUES('eeeeeeee-eeee-4eee-8eee-eeeeeeeeeeee','fire-1',1,'meeting',0,1000,'火红稿',
                    NULL,NULL,NULL,NULL,0,0,0,0,0,'{}')",
            [],
        )?;
        Ok(())
    });
    let raw: String = query(&store, |conn| {
        conn.query_row(
            "SELECT value_json FROM settings WHERE key='preferences'",
            [],
            |row| row.get(0),
        )
    });
    let mut preferences: serde_json::Value = serde_json::from_str(&raw).unwrap();
    preferences["model"] = serde_json::json!("fireRed");
    exec(&store, |conn| {
        conn.execute(
            "UPDATE settings SET value_json=?1 WHERE key='preferences'",
            params![preferences.to_string()],
        )?;
        Ok(())
    });

    let archive = sync_ok(&store, &vault, None);
    let note = read_note(Path::new(archive.path.as_deref().unwrap()));
    assert!(note.contains("## 原声逐字稿"));
    assert!(note.contains("FireRedASR2 · 普通话"));
    assert!(note.contains("火红稿"));
    assert!(note.contains("**待确认**"));
    assert!(
        note.contains("> 以下为此前使用另一份逐字稿生成的纪要。"),
        "minutes from the other transcript use the backup note"
    );
    assert!(
        note.contains("## 待办"),
        "todos still parse from the backup minutes"
    );
    assert!(!note.contains("先看一下音箱的三款配色。"));

    // Explicit version_id overrides the preference.
    let archive = sync_ok(&store, &vault, Some(DOC_ID));
    let note = read_note(Path::new(archive.path.as_deref().unwrap()));
    assert!(note.contains("SenseVoice · 离线多语种"));
    assert!(note.contains("先看一下音箱的三款配色。"));
    assert!(!note.contains("FireRedASR2 · 普通话"));
    assert!(!note.contains("> 以下为此前使用另一份逐字稿生成的纪要。"));
}

#[test]
fn missing_todo_marker_is_appended_once_and_never_rebuilt() {
    let (tmp, store) = setup_fixture();
    let vault = make_vault(&tmp);
    sync_ok(&store, &vault, None);
    let path = note_path(&vault, FIXTURE_NAME);
    let fixture_text = String::from_utf8(fixture_archive_bytes()).unwrap();
    let block_only = &fixture_text[..fixture_text.find("\n\n## 待办").unwrap()];
    let with_suffix = format!("{block_only}\n用户后记\n");
    fs::write(&path, &with_suffix).unwrap();

    assert!(sync_detail(&store, &vault, None).is_synced());
    let text = read_note(&path);
    assert_eq!(text.matches("## 待办").count(), 1);
    assert_eq!(text.matches(archive::TODO_MARKER).count(), 1);
    assert!(
        text.contains("\n用户后记\n\n## 待办\n<!-- 声迹待办：以下由你维护，重复同步不会改动 -->\n\n- [ ] 寄出，负责人：许宁，截止：周五 [00:12 T5]\n"),
        "todo area is appended after the user suffix with one blank line"
    );
    assert!(text.ends_with("- [ ] 寄出，负责人：许宁，截止：周五 [00:12 T5]\n"));
    let bytes = fs::read(&path).unwrap();
    set_old_mtime(&path);
    let stable = mtime(&path);
    assert!(sync_detail(&store, &vault, None).is_synced());
    assert_eq!(fs::read(&path).unwrap(), bytes);
    assert_eq!(mtime(&path), stable);
    assert_eq!(text.matches("- [ ] 寄出").count(), 1);
}

#[test]
fn lock_files_live_in_app_data_and_stale_locks_are_reclaimed() {
    let (tmp, store) = setup_fixture();
    let vault = make_vault(&tmp);
    let lock_dir = store.root().join("Temp").join("archive-locks");
    fs::create_dir_all(&lock_dir).unwrap();
    let folder_actual = fs::canonicalize(&vault).unwrap();
    let meeting_key = format!("meeting:{MEETING}");
    let folder_key = format!("folder:{}", folder_actual.to_string_lossy().to_lowercase());
    let meeting_lock = lock_dir.join(format!(
        "{}.lock",
        archive::sha256_hex(meeting_key.as_bytes())
    ));
    let folder_lock = lock_dir.join(format!(
        "{}.lock",
        archive::sha256_hex(folder_key.as_bytes())
    ));
    fs::write(&meeting_lock, b"stale").unwrap();
    fs::write(&folder_lock, b"stale").unwrap();
    let old = std::time::SystemTime::now() - std::time::Duration::from_secs(600);
    for path in [&meeting_lock, &folder_lock] {
        let file = fs::OpenOptions::new().write(true).open(path).unwrap();
        file.set_modified(old).unwrap();
    }
    // Lock files live under the library Temp directory, not in the vault.
    let archive = sync_ok(&store, &vault, None);
    assert_eq!(archive.status, "synced");
    assert!(
        !meeting_lock.exists(),
        "stale meeting lock must be reclaimed"
    );
    assert!(!folder_lock.exists(), "stale folder lock must be reclaimed");
    assert_eq!(
        fs::read_dir(&lock_dir).unwrap().count(),
        0,
        "no lock files remain after a successful sync"
    );
    assert!(fs::read_dir(&vault)
        .unwrap()
        .filter_map(|entry| entry.ok())
        .all(|entry| !entry.file_name().to_string_lossy().ends_with(".lock")));
}

#[cfg(windows)]
#[test]
fn read_only_target_fails_without_overwriting() {
    let (tmp, store) = setup_fixture();
    let vault = make_vault(&tmp);
    sync_ok(&store, &vault, None);
    let path = note_path(&vault, FIXTURE_NAME);
    let before = fs::read(&path).unwrap();
    add_note(
        &store,
        "88888888-8888-4888-8888-888888888888",
        10_000,
        "只读失败测试",
    );
    let mut permissions = fs::metadata(&path).unwrap().permissions();
    permissions.set_readonly(true);
    fs::set_permissions(&path, permissions).unwrap();
    let outcome = sync_detail(&store, &vault, None);
    assert_failed(&outcome, archive_reasons::WRITE_FAILED);
    assert_eq!(fs::read(&path).unwrap(), before);
    assert_eq!(archive_row(&store).3, "failed");
    let mut permissions = fs::metadata(&path).unwrap().permissions();
    permissions.set_readonly(false);
    fs::set_permissions(&path, permissions).unwrap();
    assert!(sync_detail(&store, &vault, None).is_synced());
    assert!(read_note(&path).contains("只读失败测试"));
}

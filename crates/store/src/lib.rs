use parking_lot::Mutex;
use rusqlite::{params, Connection};
use shengji_domain as domain;
use shengji_domain::types::EventEnvelope;
use shengji_domain::{codes, Fault, Id};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

const INITIAL_SQL: &str = include_str!("../migrations/001-initial.sql");
const WINDOWS_SQL: &str = include_str!("../migrations/002-windows.sql");
const MINUTES_SQL: &str = include_str!("../migrations/003-minutes-and-assets.sql");
const PRIORITY_SQL: &str = include_str!("../migrations/004-job-priority.sql");
const DEDUPE_SQL: &str = include_str!("../migrations/005-job-dedupe-yield.sql");
const SNAPSHOT_SQL: &str = include_str!("../migrations/006-minutes-snapshot.sql");
const CHECKPOINT_SQL: &str = include_str!("../migrations/007-job-checkpoints.sql");
const ECHO_EXCERPT_SQL: &str = include_str!("../migrations/008-echo-excerpt.sql");
const TERM_CHOICES_SQL: &str = include_str!("../migrations/009-term-choices.sql");
const SUPPORTED_VERSION: i64 = 9;

pub struct Store {
    root: PathBuf,
    db_path: PathBuf,
    write: Mutex<Connection>,
    qa: bool,
    imports: AtomicUsize,
}

pub fn fs_fault(message: impl Into<String>) -> Fault {
    Fault::new(codes::INTERNAL, message)
}

fn db_fault(err: rusqlite::Error) -> Fault {
    Fault::new(codes::INTERNAL, format!("本地数据库错误：{err}"))
}

impl Store {
    pub fn open(root: &Path, qa: bool) -> Result<Arc<Self>, Fault> {
        let root = root.to_path_buf();
        for dir in [
            root.clone(),
            root.join("Database"),
            root.join("Meetings"),
            root.join("Models"),
            root.join("Jobs"),
            root.join("Backups"),
            root.join("Logs"),
            root.join("Temp"),
        ] {
            std::fs::create_dir_all(&dir)
                .map_err(|e| fs_fault(format!("无法创建数据目录 {}：{e}", dir.display())))?;
        }
        let db_path = root.join("Database").join("shengji.db");
        let mut conn = Connection::open(&db_path).map_err(db_fault)?;
        conn.busy_timeout(std::time::Duration::from_secs(10))
            .map_err(db_fault)?;
        conn.pragma_update(None, "journal_mode", "WAL")
            .map_err(db_fault)?;
        conn.pragma_update(None, "synchronous", "FULL")
            .map_err(db_fault)?;
        conn.pragma_update(None, "foreign_keys", "ON")
            .map_err(db_fault)?;
        // Mac 74 upgrade safety: before changing an older schema, take a
        // consistent full-database snapshot in Backups. Rollback is manual:
        // close the app, replace Database/shengji.db with this snapshot (and
        // remove -wal/-shm), then reopen with the older build.
        let pre_version: i64 = conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .map_err(db_fault)?;
        if pre_version > 0 && pre_version < SUPPORTED_VERSION {
            let backup = root.join("Backups").join(format!(
                "pre-migrate-v{}-{}.sqlite",
                pre_version,
                domain::unix_ms()
            ));
            conn.execute(
                "VACUUM INTO ?1",
                params![backup.to_string_lossy().to_string()],
            )
            .map_err(|e| {
                fs_fault(format!(
                    "升级前备份失败（未改动资料库）：{}：{e}",
                    backup.display()
                ))
            })?;
        }
        migrate(&mut conn)?;
        let store = Arc::new(Self {
            root,
            db_path,
            write: Mutex::new(conn),
            qa,
            imports: AtomicUsize::new(0),
        });
        store.ensure_library_manifest()?;
        store.ensure_seeds()?;
        Ok(store)
    }

    pub fn root(&self) -> &Path {
        &self.root
    }
    pub fn db_path(&self) -> &Path {
        &self.db_path
    }
    pub fn is_qa(&self) -> bool {
        self.qa
    }

    /// Marks a library/audio import as in progress. While any guard is held
    /// the job scheduler must not dequeue new heavy work (recording priority).
    /// Counted so nested import helpers and multiple callers compose safely.
    pub fn import_guard(&self) -> ImportGuard<'_> {
        self.imports.fetch_add(1, Ordering::SeqCst);
        ImportGuard(self)
    }

    pub fn is_importing(&self) -> bool {
        self.imports.load(Ordering::SeqCst) > 0
    }

    pub fn read<T>(
        &self,
        f: impl FnOnce(&Connection) -> Result<T, Fault>,
    ) -> Result<T, Fault> {
        let conn = Connection::open(&self.db_path).map_err(db_fault)?;
        conn.busy_timeout(std::time::Duration::from_secs(10))
            .map_err(db_fault)?;
        conn.pragma_update(None, "foreign_keys", "ON")
            .map_err(db_fault)?;
        f(&conn)
    }

    pub fn write<T>(
        &self,
        f: impl FnOnce(&mut Connection) -> Result<T, Fault>,
    ) -> Result<T, Fault> {
        let mut guard = self.write.lock();
        f(&mut guard)
    }

    /// Runs `f` inside a single IMMEDIATE transaction.
    pub fn tx<T>(&self, f: impl FnOnce(&rusqlite::Transaction) -> Result<T, Fault>) -> Result<T, Fault> {
        let mut guard = self.write.lock();
        let tx = guard
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(db_fault)?;
        let result = f(&tx)?;
        tx.commit().map_err(db_fault)?;
        Ok(result)
    }

    fn ensure_library_manifest(&self) -> Result<(), Fault> {
        let path = self.root.join("library.json");
        if !path.exists() {
            let value = serde_json::json!({
                "id": uuid::Uuid::new_v4().to_string(),
                "createdAt": domain::now_iso(),
                "schema": SUPPORTED_VERSION,
                "platform": "windows"
            });
            std::fs::write(&path, serde_json::to_vec_pretty(&value).unwrap())
                .map_err(|e| fs_fault(format!("无法写入库清单：{e}")))?;
        }
        Ok(())
    }

    fn ensure_seeds(&self) -> Result<(), Fault> {
        let guard = self.write.lock();
        let now = domain::now_iso();
        for name in ["人名", "行业专业术语", "常见语"] {
            guard
                .execute(
                    "INSERT OR IGNORE INTO categories(id,name,builtin) VALUES(?1,?2,1)",
                    params![format!("builtin-{name}"), name],
                )
                .map_err(db_fault)?;
        }
        for (id, name, body, active) in domain::builtin_skills() {
            guard
                .execute(
                    "INSERT OR IGNORE INTO skills(id,name,body,revision,active,origin) VALUES(?1,?2,?3,1,?4,'builtin')",
                    params![id, name, body, active as i64],
                )
                .map_err(db_fault)?;
        }
        let prefs = guard
            .query_row(
                "SELECT value_json FROM settings WHERE key='preferences'",
                [],
                |row| row.get::<_, String>(0),
            )
            .ok();
        if prefs.is_none() {
            let summary = serde_json::json!({
                "preset": "local", "baseUrl": "https://api.deepseek.com",
                "model": "deepseek-flash", "sendsImages": false
            });
            let mut hotkeys = serde_json::Map::new();
            for action in [
                domain::types::HotAction::Record,
                domain::types::HotAction::Capture,
                domain::types::HotAction::Note,
                domain::types::HotAction::Mark,
            ] {
                hotkeys.insert(
                    action.as_str().to_string(),
                    serde_json::Value::String(action.default_combo().to_string()),
                );
            }
            let value = serde_json::json!({
                "mode": "transcript",
                "model": "senseVoice",
                "summary": summary,
                "hotkeys": hotkeys,
                "activeSkillId": "00000000-0000-0000-0000-000000000003",
                "archiveDir": null
            });
            guard
                .execute(
                    "INSERT INTO settings(key,value_json,revision) VALUES('preferences',?1,1)",
                    params![value.to_string()],
                )
                .map_err(db_fault)?;
        }
        let guide: Option<String> = guard
            .query_row("SELECT value_json FROM settings WHERE key='guide'", [], |r| r.get(0))
            .ok();
        if guide.is_none() {
            guard
                .execute(
                    "INSERT INTO settings(key,value_json,revision) VALUES('guide','false',1)",
                    [],
                )
                .map_err(db_fault)?;
        }
        for (id, preset) in [("summary", "local"), ("transcription", "qwen")] {
            guard
                .execute(
                    "INSERT OR IGNORE INTO providers(id,preset,base_url,model,secret_ref,send_image,revision) VALUES(?1,?2,'','',NULL,0,1)",
                    params![id, preset],
                )
                .map_err(db_fault)?;
        }
        guard
            .execute(
                "INSERT OR IGNORE INTO assets(id,version,state,path,manifest_hash,installed_at) VALUES('senseVoice','bundled','installed',NULL,NULL,?1)",
                params![now],
            )
            .map_err(db_fault)?;
        Ok(())
    }

    pub fn emit(
        &self,
        type_: &str,
        meeting_id: Option<&str>,
        job_id: Option<&str>,
        attempt: Option<u32>,
        revision: Option<u64>,
        payload: serde_json::Value,
    ) -> Result<i64, Fault> {
        let guard = self.write.lock();
        emit_conn(
            &guard,
            type_,
            meeting_id,
            job_id,
            attempt,
            revision,
            &payload,
        )
    }
}

pub fn emit_tx(
    tx: &rusqlite::Transaction,
    type_: &str,
    meeting_id: Option<&str>,
    job_id: Option<&str>,
    attempt: Option<u32>,
    revision: Option<u64>,
    payload: serde_json::Value,
) -> Result<i64, Fault> {
    emit_conn(
        tx,
        type_,
        meeting_id,
        job_id,
        attempt,
        revision,
        &payload,
    )
}

fn emit_conn(
    conn: &Connection,
    type_: &str,
    meeting_id: Option<&str>,
    job_id: Option<&str>,
    attempt: Option<u32>,
    revision: Option<u64>,
    payload: &serde_json::Value,
) -> Result<i64, Fault> {
    conn.execute(
        "INSERT INTO outbox(type,entity_id,revision,payload_json,created_at,meeting_id,job_id,attempt) VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",
        params![
            type_,
            meeting_id,
            revision.map(|r| r as i64),
            payload.to_string(),
            domain::now_iso(),
            meeting_id,
            job_id,
            attempt.map(|a| a as i64)
        ],
    )
    .map_err(db_fault)?;
    Ok(conn.last_insert_rowid())
}

pub fn last_seq(conn: &Connection) -> i64 {
    conn.query_row("SELECT coalesce(max(seq),0) FROM outbox", [], |r| r.get(0))
        .unwrap_or(0)
}

pub fn read_outbox_after(
    conn: &Connection,
    after: i64,
    limit: usize,
) -> Result<Vec<EventEnvelope<serde_json::Value>>, Fault> {
    let mut stmt = conn
        .prepare("SELECT seq,type,created_at,meeting_id,job_id,attempt,revision,payload_json FROM outbox WHERE seq>?1 ORDER BY seq LIMIT ?2")
        .map_err(db_fault)?;
    let rows = stmt
        .query_map(params![after, limit as i64], |row| {
            let payload: String = row.get(7)?;
            Ok(EventEnvelope {
                seq: row.get(0)?,
                r#type: row.get(1)?,
                at: row.get(2)?,
                meeting_id: row.get(3)?,
                job_id: row.get(4)?,
                attempt: row.get::<_, Option<i64>>(5)?.map(|v| v as u32),
                revision: row.get::<_, Option<i64>>(6)?.map(|v| v as u64),
                payload: serde_json::from_str(&payload).unwrap_or(serde_json::Value::Null),
            })
        })
        .map_err(db_fault)?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row.map_err(db_fault)?);
    }
    Ok(out)
}

fn migrate(conn: &mut Connection) -> Result<(), Fault> {
    let version: i64 = conn
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .map_err(db_fault)?;
    if version > SUPPORTED_VERSION {
        return Err(Fault::new(
            codes::UNSUPPORTED,
            "这个资料库由更新版本的声迹创建，当前版本只能只读查看，请升级声迹。",
        ));
    }
    if version == 0 {
        conn.execute_batch(INITIAL_SQL).map_err(db_fault)?;
    }
    let version: i64 = conn
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .map_err(db_fault)?;
    if version == 1 {
        let tx = conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(db_fault)?;
        tx.execute_batch(WINDOWS_SQL).map_err(db_fault)?;
        tx.execute(
            "INSERT OR REPLACE INTO migrations(version,applied_at) VALUES(2,datetime('now'))",
            [],
        )
        .map_err(db_fault)?;
        tx.commit().map_err(db_fault)?;
    }
    let version: i64 = conn
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .map_err(db_fault)?;
    if version == 2 {
        let tx = conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(db_fault)?;
        tx.execute_batch(MINUTES_SQL).map_err(db_fault)?;
        tx.execute(
            "INSERT OR REPLACE INTO migrations(version,applied_at) VALUES(3,datetime('now'))",
            [],
        )
        .map_err(db_fault)?;
        tx.commit().map_err(db_fault)?;
    }
    let version: i64 = conn
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .map_err(db_fault)?;
    if version == 3 {
        let tx = conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(db_fault)?;
        tx.execute_batch(PRIORITY_SQL).map_err(db_fault)?;
        tx.execute(
            "INSERT OR REPLACE INTO migrations(version,applied_at) VALUES(4,datetime('now'))",
            [],
        )
        .map_err(db_fault)?;
        tx.commit().map_err(db_fault)?;
    }
    let version: i64 = conn
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .map_err(db_fault)?;
    if version == 4 {
        let tx = conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(db_fault)?;
        tx.execute_batch(DEDUPE_SQL).map_err(db_fault)?;
        tx.execute(
            "INSERT OR REPLACE INTO migrations(version,applied_at) VALUES(5,datetime('now'))",
            [],
        )
        .map_err(db_fault)?;
        tx.commit().map_err(db_fault)?;
    }
    let version: i64 = conn
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .map_err(db_fault)?;
    if version == 5 {
        let tx = conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(db_fault)?;
        tx.execute_batch(SNAPSHOT_SQL).map_err(db_fault)?;
        tx.execute(
            "INSERT OR REPLACE INTO migrations(version,applied_at) VALUES(6,datetime('now'))",
            [],
        )
        .map_err(db_fault)?;
        tx.commit().map_err(db_fault)?;
    }
    let version: i64 = conn
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .map_err(db_fault)?;
    if version == 6 {
        let tx = conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(db_fault)?;
        tx.execute_batch(CHECKPOINT_SQL).map_err(db_fault)?;
        tx.execute(
            "INSERT OR REPLACE INTO migrations(version,applied_at) VALUES(7,datetime('now'))",
            [],
        )
        .map_err(db_fault)?;
        tx.commit().map_err(db_fault)?;
    }
    let version: i64 = conn
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .map_err(db_fault)?;
    if version == 7 {
        let tx = conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(db_fault)?;
        tx.execute_batch(ECHO_EXCERPT_SQL).map_err(db_fault)?;
        tx.execute(
            "INSERT OR REPLACE INTO migrations(version,applied_at) VALUES(8,datetime('now'))",
            [],
        )
        .map_err(db_fault)?;
        tx.commit().map_err(db_fault)?;
    }
    let version: i64 = conn
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .map_err(db_fault)?;
    if version == 8 {
        let tx = conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(db_fault)?;
        tx.execute_batch(TERM_CHOICES_SQL).map_err(db_fault)?;
        tx.execute(
            "INSERT OR REPLACE INTO migrations(version,applied_at) VALUES(9,datetime('now'))",
            [],
        )
        .map_err(db_fault)?;
        tx.commit().map_err(db_fault)?;
    }
    let version: i64 = conn
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .map_err(db_fault)?;
    if version != SUPPORTED_VERSION {
        return Err(db_fault(rusqlite::Error::InvalidQuery));
    }
    conn.execute_batch("PRAGMA foreign_keys=ON;").map_err(db_fault)?;
    Ok(())
}

/// RAII marker for an in-progress import; see [`Store::import_guard`].
pub struct ImportGuard<'a>(&'a Store);

impl Drop for ImportGuard<'_> {
    fn drop(&mut self) {
        self.0.imports.fetch_sub(1, Ordering::SeqCst);
    }
}

impl Store {
    pub fn meeting_dir(&self, id: &str) -> PathBuf {
        self.root.join("Meetings").join(id)
    }
    pub fn pcm_path(&self, meeting_id: &str, track: domain::Track) -> PathBuf {
        self.meeting_dir(meeting_id)
            .join(format!("{}.pcm", track.as_str()))
    }
    pub fn meeting_json_path(&self, meeting_id: &str) -> PathBuf {
        self.meeting_dir(meeting_id).join("meeting.json")
    }
    pub fn entry_dir(&self, meeting_id: &str, entry_id: &str) -> PathBuf {
        self.meeting_dir(meeting_id).join("Timeline").join(entry_id)
    }
    pub fn entry_png_path(&self, meeting_id: &str, entry_id: &str) -> PathBuf {
        self.entry_dir(meeting_id, entry_id).join("screenshot.png")
    }
    pub fn entry_entry_json_path(&self, meeting_id: &str, entry_id: &str) -> PathBuf {
        self.entry_dir(meeting_id, entry_id).join("entry.json")
    }
    pub fn model_dir(&self) -> PathBuf {
        self.root.join("Models")
    }
    pub fn jobs_dir(&self) -> PathBuf {
        self.root.join("Jobs")
    }
    pub fn temp_dir(&self) -> PathBuf {
        self.root.join("Temp")
    }
    pub fn logs_dir(&self) -> PathBuf {
        self.root.join("Logs")
    }
    pub fn backups_dir(&self) -> PathBuf {
        self.root.join("Backups")
    }
    pub fn exports_dir(&self) -> PathBuf {
        self.root.join("Exports")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opens_and_seeds_new_library() {
        let dir = tempdir();
        let store = Store::open(&dir, true).unwrap();
        let count: i64 = store
            .read(|c| {
                c.query_row("SELECT count(*) FROM skills", [], |r| r.get(0))
                    .map_err(db_fault)
            })
            .unwrap();
        assert_eq!(count, 3);
        let cats: i64 = store
            .read(|c| {
                c.query_row("SELECT count(*) FROM categories WHERE builtin=1", [], |r| r.get(0))
                    .map_err(db_fault)
            })
            .unwrap();
        assert_eq!(cats, 3);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn user_version_is_supported() {
        let dir = tempdir();
        let store = Store::open(&dir, true).unwrap();
        let v: i64 = store
            .read(|c| c.query_row("PRAGMA user_version", [], |r| r.get(0)).map_err(db_fault))
            .unwrap();
        assert_eq!(v, 9);
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn tempdir() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("shengji-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }
}

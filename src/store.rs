//! SQLite: user groups, work schedules, the audit log, settings and the connection. The table of
//! the groups is the one of the earlier C# service, so its groups can be copied in.

use std::path::Path;
use std::sync::Mutex;

use base64::Engine;
use chrono::Utc;
use rusqlite::{params, Connection, OptionalExtension};
use serde::de::DeserializeOwned;
use serde::Serialize;
use uuid::Uuid;

use crate::models::*;
use crate::win;

pub struct Store {
    /// The data folder: where the database lies.
    folder: std::path::PathBuf,
    db: Mutex<Connection>,
    /// A second connection to the same file that cannot write, behind a lock of its own: the long
    /// readings (the activity, `describe`, the measuring of `trim_audit`) go through it, so that no
    /// write and no short reading waits for them. The file is in WAL mode: it sees what is committed.
    long: Mutex<Connection>,
    /// How many entries the activity has: counted once when the file is opened, then kept with every
    /// entry written and every trimming (the numbers of the entries may have gaps, so they do not say it).
    audit_rows: std::sync::atomic::AtomicU64,
    /// Held by `editing`.
    edit: Mutex<()>,
    /// Counts the writes of user groups and work schedules, for the pages that show them.
    changes: std::sync::atomic::AtomicU64,
    /// That the stored service account cannot be read was said: it is asked for again and again.
    unreadable_said: std::sync::atomic::AtomicBool,
    /// What `has_connection` found, beside the stored row it found it for: the same row is not unsealed again.
    has_connection: Mutex<Option<(String, bool)>>,
}

/// A task of Milestone whose record is still to be cleaned up.
pub struct OpenTask {
    pub id: String,
    /// "Adding the hardware".
    pub what: String,
    pub since: chrono::DateTime<Utc>,
    /// The address of the management server that has the record.
    pub server: String,
    pub user: String,
    pub about: String,
    /// For a task that moves or encrypts a storage: which, and what it must be like afterwards (`storagetasks::Subject` as JSON).
    pub subject: String,
    /// Whether Activity already has how it ended.
    pub told: bool,
}

const B64: base64::engine::GeneralPurpose = base64::engine::general_purpose::STANDARD;

/// Stands before a password sealed for the account the service runs as. One without it was
/// sealed by an earlier version for the whole computer, and is sealed anew when it is read.
pub(crate) const FOR_ACCOUNT: &str = "u1:";

/// `plain` sealed by Windows for the account the service runs as, as base64: every secret that is stored. A secret
/// that is found by its mark has `FOR_ACCOUNT` before it (5.15). None when Windows could not.
pub(crate) fn seal(plain: &str) -> Option<String> {
    win::protect(plain.as_bytes()).map(|bytes| B64.encode(bytes))
}

/// What `seal` sealed (without the mark); none when this account cannot read it, or nothing is in it.
pub(crate) fn unseal(sealed: &str) -> Option<String> {
    B64.decode(sealed).ok().and_then(|bytes| win::unprotect(&bytes)).and_then(|plain| String::from_utf8(plain).ok()).filter(|s| !s.is_empty())
}

/// What a write of a tile server or an assistant does with its key.
pub enum KeyChange {
    Keep,
    Set(String),
    Clear,
}

/// A new key as it is kept: sealed by Windows for the account the service runs as.
fn sealed_key(key: &KeyChange) -> Result<Option<String>, String> {
    let KeyChange::Set(plain) = key else { return Ok(None) };
    Ok(Some(format!("{FOR_ACCOUNT}{}", seal(plain).ok_or("Windows could not encrypt the key for the account the service runs as")?)))
}

/// What an entry of the activity is read from, in this order.
const AUDIT_COLUMNS: &str = "id, time, action, detail, success, user, rid, via";

fn audit_entry(r: &rusqlite::Row) -> rusqlite::Result<AuditEntry> {
    Ok(AuditEntry { id: r.get(0)?, time: r.get(1)?, action: r.get(2)?, detail: r.get(3)?, success: r.get::<_, i32>(4)? == 1, user: r.get(5)?, rid: r.get(6)?, via: r.get(7)? })
}

/// The condition for a search in the activity, with its parameters: every word in the entry.
fn audit_filter(search: &str) -> (String, Vec<String>) {
    let words: Vec<String> = search.split_whitespace().map(|w| format!("%{}%", w.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_"))).collect();
    let filter = if words.is_empty() { String::new() } else { format!("WHERE {}", words.iter().enumerate().map(|(i, _)| format!("(action || ' ' || detail || ' ' || user || ' ' || rid) LIKE ?{} ESCAPE '\\'", i + 1)).collect::<Vec<_>>().join(" AND ")) };
    (filter, words)
}

/// A write the database did not take: an ERROR line, and a sentence for whoever asked for it.
pub(crate) fn wrote(what: &str, result: rusqlite::Result<usize>) -> Result<(), String> {
    result.map(|_| ()).map_err(|e| {
        crate::error!("the database did not take a write {} {}", crate::log::kv("what", what), crate::log::kv("said", &e.to_string()));
        format!("The database of the service did not take {what}: {e}")
    })
}

impl Store {
    pub fn open(path: &Path) -> Result<Store, String> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("Cannot create {}: {e}", dir.display()))?;
        }
        let db = Connection::open(path).map_err(|e| format!("Cannot open {}: {e}", path.display()))?;
        // `views` held the own views of an earlier version: no longer read or written, and left as it is.
        db.execute_batch(
            "PRAGMA journal_mode=WAL;
             CREATE TABLE IF NOT EXISTS groups(id TEXT PRIMARY KEY, json TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS audit(id INTEGER PRIMARY KEY AUTOINCREMENT, time TEXT NOT NULL, action TEXT NOT NULL, detail TEXT NOT NULL, success INTEGER NOT NULL, user TEXT NOT NULL DEFAULT '');
             CREATE TABLE IF NOT EXISTS settings(key TEXT PRIMARY KEY, value TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS work_schedules(id TEXT PRIMARY KEY, json TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS views(id TEXT PRIMARY KEY, json TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS open_tasks(id TEXT PRIMARY KEY, what TEXT NOT NULL, time TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS walls(id TEXT PRIMARY KEY, json TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS points(id TEXT PRIMARY KEY, json TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS connectors(id TEXT PRIMARY KEY, json TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS xrules(id TEXT PRIMARY KEY, json TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS xrule_log(id INTEGER PRIMARY KEY AUTOINCREMENT, time INTEGER NOT NULL, rule TEXT NOT NULL, name TEXT NOT NULL, test INTEGER NOT NULL, outcome TEXT NOT NULL, detail TEXT NOT NULL);
             CREATE INDEX IF NOT EXISTS xrule_log_rule ON xrule_log(rule, id);
             CREATE TABLE IF NOT EXISTS dashboards(id TEXT PRIMARY KEY, json TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS alarm_views(id TEXT PRIMARY KEY, json TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS overlays(id TEXT PRIMARY KEY, json TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS maps(id TEXT PRIMARY KEY, json TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS tile_servers(id TEXT PRIMARY KEY, json TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS assistants(id TEXT PRIMARY KEY, json TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS map_pictures(id TEXT PRIMARY KEY, mime TEXT NOT NULL, data BLOB NOT NULL);
             CREATE TABLE IF NOT EXISTS sounds(id TEXT PRIMARY KEY, name TEXT NOT NULL, modified TEXT NOT NULL, pcm BLOB NOT NULL);",
        )
        .map_err(|e| format!("Cannot set up the database: {e}"))?;
        db.execute_batch(crate::forums::TABLES_SQL).map_err(|e| format!("Cannot set up the database: {e}"))?;
        // What later versions added to a table that is there already.
        for (table, column, kind) in [("open_tasks", "server", "TEXT NOT NULL DEFAULT ''"), ("open_tasks", "user", "TEXT NOT NULL DEFAULT ''"), ("open_tasks", "about", "TEXT NOT NULL DEFAULT ''"), ("open_tasks", "told", "INTEGER NOT NULL DEFAULT 0"), ("open_tasks", "subject", "TEXT NOT NULL DEFAULT ''"), ("audit", "rid", "TEXT NOT NULL DEFAULT ''"), ("audit", "via", "TEXT NOT NULL DEFAULT ''")] {
            let there: bool = db.query_row(&format!("SELECT count(*) FROM pragma_table_info('{table}') WHERE name = ?1"), params![column], |r| r.get::<_, i64>(0)).map(|n| n > 0).unwrap_or(false);
            if !there {
                db.execute(&format!("ALTER TABLE {table} ADD COLUMN {column} {kind}"), []).map_err(|e| format!("Cannot set up the database: {e}"))?;
            }
        }
        // The Local entry of the tile servers is always there.
        let local = crate::models::TileServer { id: crate::models::LOCAL_TILES, name: "Local".into(), local: true, ..Default::default() };
        let json = serde_json::to_string(&local).map_err(|e| format!("Cannot set up the database: {e}"))?;
        db.execute("INSERT OR IGNORE INTO tile_servers(id, json) VALUES(?1, ?2)", params![local.id.to_string(), json]).map_err(|e| format!("Cannot set up the database: {e}"))?;
        let long = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX).map_err(|e| format!("Cannot open {}: {e}", path.display()))?;
        let audit_rows = db.query_row("SELECT count(*) FROM audit", [], |r| r.get::<_, i64>(0)).map_or(0, |n| n.max(0) as u64);
        Ok(Store { folder: path.parent().map(Path::to_path_buf).unwrap_or_default(), db: Mutex::new(db), long: Mutex::new(long), audit_rows: audit_rows.into(), edit: Mutex::new(()), changes: Default::default(), has_connection: Default::default(), unreadable_said: std::sync::atomic::AtomicBool::new(false) })
    }

    pub fn folder(&self) -> &Path {
        &self.folder
    }

    pub(crate) fn db(&self) -> std::sync::MutexGuard<'_, Connection> {
        self.db.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The connection of the long readings. It takes time: called from `spawn_blocking`, never in a request's own thread.
    pub(crate) fn long(&self) -> std::sync::MutexGuard<'_, Connection> {
        self.long.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// A database that broke, for the tests of who reads it.
    #[cfg(test)]
    pub(crate) fn run_sql(&self, sql: &str) {
        self.db().execute_batch(sql).unwrap();
    }

    /// One consistent copy of the whole database into the new file `to`, for a backup. Takes time: through the
    /// connection of the long readings, so that no write waits for it.
    pub fn vacuum_into(&self, to: &Path) -> Result<(), String> {
        self.long().execute("VACUUM INTO ?1", params![to.to_string_lossy()]).map(|_| ()).map_err(|e| format!("The database of the service could not be copied: {e}"))
    }

    /// How many rows a table has; `table` is one of our own names.
    pub fn rows(&self, table: &'static str) -> u64 {
        self.long().query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get::<_, i64>(0)).map_or(0, |n| n.max(0) as u64)
    }

    /// Held from the reading of something of our own to the write of what was made of it: requests
    /// run on several threads, and a write in between would be lost. Nothing is awaited while it is
    /// held (the compiler refuses that in a route).
    pub fn editing(&self) -> std::sync::MutexGuard<'_, ()> {
        self.edit.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn count(&self, table: &str) {
        if matches!(table, "groups" | "work_schedules") {
            self.changes.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
    }

    /// For a write outside those two tables that other pages show as well (a dismissed warning).
    pub fn changed(&self) {
        self.changes.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }

    /// Goes up with every write of a user group or a work schedule.
    pub fn changes(&self) -> u64 {
        self.changes.load(std::sync::atomic::Ordering::Relaxed)
    }

    pub(crate) fn read<T: DeserializeOwned>(&self, table: &str) -> Vec<T> {
        let db = self.db();
        let Ok(mut q) = db.prepare(&format!("SELECT json FROM {table}")) else { return vec![] };
        let rows = q.query_map([], |r| r.get::<_, String>(0)).map(|rows| rows.flatten().collect::<Vec<_>>()).unwrap_or_default();
        // A row that cannot be read is left out, not a reason to lose the others.
        rows.iter().filter_map(|json| serde_json::from_str(json).map_err(|e| crate::log::trouble("store", &format!("row of {table}"), &format!("a row of the table {table} cannot be read and is left out {}", crate::log::kv("said", &e.to_string())))).ok()).collect()
    }

    /// The same for who must know that the table could not be read (the worker, which would take
    /// "no rows" for "nobody is on a work schedule"): any failure of the reading is an error.
    fn try_read<T: DeserializeOwned>(&self, table: &str, what: &str) -> Result<Vec<T>, String> {
        let rows = {
            let db = self.db();
            let read = db.prepare(&format!("SELECT json FROM {table}")).and_then(|mut q| q.query_map([], |r| r.get::<_, String>(0)).and_then(|rows| rows.collect::<rusqlite::Result<Vec<String>>>()));
            read.map_err(|e| format!("The database of the service did not give {what}: {e}"))?
        };
        Ok(rows.iter().filter_map(|json| serde_json::from_str(json).ok()).collect())
    }

    pub(crate) fn upsert<T: Serialize>(&self, table: &str, what: &str, id: Uuid, value: &T) -> Result<(), String> {
        let json = serde_json::to_string(value).map_err(|e| format!("The service could not write down {what}: {e}"))?;
        let done = self.db().execute(&format!("INSERT INTO {table}(id, json) VALUES(?1, ?2) ON CONFLICT(id) DO UPDATE SET json = excluded.json"), params![id.to_string(), json]);
        self.count(table);
        wrote(what, done)
    }

    fn delete(&self, table: &str, what: &str, id: Uuid) -> Result<(), String> {
        // Ids written by the C# service may differ in case.
        let done = self.db().execute(&format!("DELETE FROM {table} WHERE lower(id) = ?1"), params![id.to_string()]);
        self.count(table);
        wrote(what, done)
    }

    // ---------- groups

    pub fn groups(&self) -> Vec<UserGroup> {
        let mut all: Vec<UserGroup> = self.read("groups");
        all.sort_by_key(|g| g.name.to_lowercase());
        all
    }
    pub fn try_groups(&self) -> Result<Vec<UserGroup>, String> {
        self.try_read("groups", "the user groups")
    }
    pub fn group(&self, id: Uuid) -> Option<UserGroup> {
        self.groups().into_iter().find(|g| g.id == id)
    }
    pub fn save_group(&self, g: &mut UserGroup) {
        let _ = self.try_save_group(g);
    }
    pub fn try_save_group(&self, g: &mut UserGroup) -> Result<(), String> {
        g.modified = Utc::now();
        self.upsert("groups", "the user group", g.id, g)
    }
    #[cfg(test)]
    pub fn delete_group(&self, id: Uuid) {
        let _ = self.try_delete_group(id);
    }
    pub fn try_delete_group(&self, id: Uuid) -> Result<(), String> {
        self.delete("groups", "the removal of the user group", id)
    }

    // ---------- left over from earlier versions

    /// Earlier versions put users into roles for a time and took them out again. That is gone, so
    /// members they had added and not yet removed now stay in their roles. Said once, in the
    /// activity, with the roles and users concerned, so someone can look at them in Milestone.
    pub fn note_left_role_members(&self) {
        if self.setting("leftRoleMembersNoted").is_some() {
            return;
        }
        let rows: Vec<(String, String)> = {
            let db = self.db();
            // The table only exists in a database an earlier version made.
            let Ok(mut q) = db.prepare("SELECT role_id, sid FROM managed_members ORDER BY role_id, sid") else { return };
            q.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).map(|rows| rows.flatten().collect()).unwrap_or_default()
        };
        if !rows.is_empty() {
            let list: Vec<String> = rows.iter().map(|(role, sid)| format!("role {role}: {sid}")).collect();
            let text = format!("{} that a schedule of an earlier version added are no longer removed by this service. They stay in their roles until someone takes them out: {}", crate::models::counted(rows.len(), "role member"), list.join("; "));
            crate::warn!("{text}");
            self.audit("", "Schedules removed", &text, true);
        }
        self.set_setting("leftRoleMembersNoted", "1");
    }

    // ---------- audit

    /// `user` is who did it; empty for what the service did by itself. Every entry is a line in
    /// the log too, and both carry the id of the request that caused it.
    pub fn audit(&self, user: &str, action: &str, detail: &str, success: bool) {
        let rid = crate::log::rid();
        let via = if crate::log::through_assistant() { "assistant" } else { "" };
        // An entry the database does not take is an ERROR line, and the line of the entry follows as ever.
        // The page shows the entry: without the numbers of the operating system, which the log line below keeps.
        // Counted under the lock of the write, as the trimming counts under it.
        let _ = wrote("an entry of the activity", { let db = self.db(); db.execute("INSERT INTO audit(time, action, detail, success, user, rid, via) VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7)", params![Utc::now().to_rfc3339(), action, crate::log::without_os_error(detail).as_ref(), success as i32, user, rid, via]).inspect(|_| { self.audit_rows.fetch_add(1, std::sync::atomic::Ordering::Relaxed); }) });
        crate::log::emit(if success { crate::log::Level::Info } else { crate::log::Level::Warn }, "audit", &format!("{} {} ok={success} {}", crate::log::kv("action", action), crate::log::kv("user", if user.is_empty() { "service" } else { user }), crate::log::kv("detail", detail)));
    }

    /// The activity since `since` (RFC 3339), oldest first, for the server report.
    pub fn audit_since(&self, since: &str) -> Vec<AuditEntry> {
        let db = self.long();
        let Ok(mut q) = db.prepare(&format!("SELECT {AUDIT_COLUMNS} FROM audit WHERE time >= ?1 ORDER BY id")) else { return vec![] };
        q.query_map(params![since], audit_entry).map(|rows| rows.flatten().collect()).unwrap_or_default()
    }

    /// The database as it is, for the server report: its tables with their columns and how many
    /// rows each has, the size of its pages, and what SQLite says about its integrity.
    pub fn describe(&self) -> String {
        let db = self.long();
        let one = |sql: &str| db.query_row(sql, [], |r| r.get::<_, rusqlite::types::Value>(0)).map(|v| match v { rusqlite::types::Value::Integer(n) => n.to_string(), rusqlite::types::Value::Text(t) => t, other => format!("{other:?}") }).unwrap_or_else(|e| format!("({e})"));
        let mut out = format!("SQLite {}\npage_count {}  page_size {}  freelist_count {}  journal_mode {}\nintegrity_check: {}\n\n", rusqlite::version(), one("PRAGMA page_count"), one("PRAGMA page_size"), one("PRAGMA freelist_count"), one("PRAGMA journal_mode"), one("PRAGMA integrity_check"));
        let tables: Vec<(String, String)> = db.prepare("SELECT name, coalesce(sql, '') FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' ORDER BY name").and_then(|mut q| q.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).map(|rows| rows.flatten().collect())).unwrap_or_default();
        for (name, sql) in tables {
            // The names come from the database itself and are those this service made.
            let rows = if name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_') { one(&format!("SELECT count(*) FROM {name}")) } else { "?".to_string() };
            out.push_str(&format!("{name}: {rows} row(s)\n  {}\n", sql.replace('\n', " ")));
        }
        out
    }

    /// One page of the activity, newest first, and how many entries match in all. Every word of
    /// `search` must be in the action, the detail or the user. Without a search the number is the one
    /// that is kept; with one the table is looked through.
    pub fn audit_page(&self, search: &str, offset: u32, take: u32) -> (Vec<AuditEntry>, u64) {
        let (filter, words) = audit_filter(search);
        let db = self.long();
        let total: u64 = if filter.is_empty() { self.audit_rows.load(std::sync::atomic::Ordering::Relaxed) } else { db.query_row(&format!("SELECT count(*) FROM audit {filter}"), rusqlite::params_from_iter(words.iter()), |r| r.get::<_, i64>(0)).map_or(0, |n| n.max(0) as u64) };
        let Ok(mut q) = db.prepare(&format!("SELECT {AUDIT_COLUMNS} FROM audit {filter} ORDER BY id DESC LIMIT {take} OFFSET {offset}")) else { return (vec![], total) };
        let rows = q
            .query_map(rusqlite::params_from_iter(words.iter()), audit_entry)
            .map(|rows| rows.flatten().collect())
            .unwrap_or_default();
        (rows, total)
    }

    /// The next `take` entries of the same search before the entry `below`, newest first: for a
    /// file written piece by piece, which new entries must not shift.
    pub fn audit_below(&self, search: &str, below: i64, take: u32) -> rusqlite::Result<Vec<AuditEntry>> {
        let (filter, words) = audit_filter(search);
        let db = self.long();
        let mut q = db.prepare(&format!("SELECT {AUDIT_COLUMNS} FROM audit {filter} {} id < {below} ORDER BY id DESC LIMIT {take}", if filter.is_empty() { "WHERE" } else { "AND" }))?;
        let rows = q.query_map(rusqlite::params_from_iter(words.iter()), audit_entry)?.collect();
        rows
    }

    /// Keeps the activity under 100 MB: when it has grown past that, the oldest tenth goes.
    pub fn trim_audit(&self) {
        const MAX_BYTES: i64 = 100 * 1024 * 1024;
        // Measuring reads the whole table: once an hour is enough.
        static LAST: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);
        let now = Utc::now().timestamp();
        if now - LAST.load(std::sync::atomic::Ordering::Relaxed) < 3600 {
            return;
        }
        LAST.store(now, std::sync::atomic::Ordering::Relaxed);
        let bytes: i64 = self.long().query_row("SELECT coalesce(sum(length(time) + length(action) + length(detail) + length(user) + 16), 0) FROM audit", [], |r| r.get(0)).unwrap_or(0);
        if bytes > MAX_BYTES {
            self.trim_audit_now();
        }
    }

    /// The oldest tenth of the activity goes, and what is left is counted anew.
    fn trim_audit_now(&self) {
        let db = self.db();
        let _ = wrote("the trimming of the activity", db.execute("DELETE FROM audit WHERE id IN (SELECT id FROM audit ORDER BY id LIMIT (SELECT count(*) / 10 FROM audit))", []));
        if let Ok(rows) = db.query_row("SELECT count(*) FROM audit", [], |r| r.get::<_, i64>(0)) {
            self.audit_rows.store(rows.max(0) as u64, std::sync::atomic::Ordering::Relaxed);
        }
    }

    // ---------- tasks of Milestone whose record still has to be cleaned up

    /// Remembers a task before it is followed: its record at Milestone may hold the password of a
    /// device, and whatever happens to the service meanwhile, it is cleaned up later. `server` is
    /// the management server that has the record; `user` and `about` are who asked for it and
    /// what it is about, for Activity should it end when nobody follows it any more.
    pub fn task_opened(&self, id: &str, what: &str, server: &str, user: &str, about: &str) {
        let _ = wrote("a task to clean up", self.db().execute("INSERT OR IGNORE INTO open_tasks(id, what, time, server, user, about) VALUES(?1, ?2, ?3, ?4, ?5, ?6)", params![id, what, Utc::now().to_rfc3339(), server, user, about]));
    }

    pub fn task_subject(&self, id: &str, subject: &str) {
        let _ = wrote("what a task is about", self.db().execute("UPDATE open_tasks SET subject = ?2 WHERE id = ?1", params![id, subject]));
    }

    pub fn task_closed(&self, id: &str) {
        let _ = wrote("a cleaned-up task", self.db().execute("DELETE FROM open_tasks WHERE id = ?1", params![id]));
    }

    /// Activity has how the task ended: not said again while its record waits to be cleaned up.
    pub fn task_told(&self, id: &str) {
        let _ = wrote("the end of a task", self.db().execute("UPDATE open_tasks SET told = 1 WHERE id = ?1", params![id]));
    }

    /// A task an earlier version wrote down without its server belongs to the server of that time.
    pub fn task_server(&self, id: &str, server: &str) {
        let _ = wrote("the server of a task", self.db().execute("UPDATE open_tasks SET server = ?2 WHERE id = ?1 AND server = ''", params![id, server]));
    }

    /// The tasks still to clean up, oldest first.
    pub fn open_tasks(&self) -> Vec<OpenTask> {
        let db = self.db();
        let Ok(mut q) = db.prepare("SELECT id, what, time, server, user, about, told, subject FROM open_tasks ORDER BY time") else { return vec![] };
        let since = |time: String| chrono::DateTime::parse_from_rfc3339(&time).map(|t| t.with_timezone(&Utc)).unwrap_or_else(|_| Utc::now());
        q.query_map([], |r| Ok(OpenTask { id: r.get(0)?, what: r.get(1)?, since: since(r.get(2)?), server: r.get(3)?, user: r.get(4)?, about: r.get(5)?, told: r.get::<_, i64>(6)? != 0, subject: r.get(7)? })).map(|rows| rows.flatten().collect()).unwrap_or_default()
    }

    // ---------- work schedules

    pub fn work_schedules(&self) -> Vec<crate::shifts::WorkSchedule> {
        let mut all: Vec<crate::shifts::WorkSchedule> = self.read("work_schedules");
        all.sort_by_key(|w| w.name.to_lowercase());
        all
    }

    pub fn try_work_schedules(&self) -> Result<Vec<crate::shifts::WorkSchedule>, String> {
        self.try_read("work_schedules", "the work schedules")
    }

    #[cfg(test)]
    pub fn save_work_schedule(&self, w: &mut crate::shifts::WorkSchedule) {
        let _ = self.try_save_work_schedule(w);
    }
    pub fn try_save_work_schedule(&self, w: &mut crate::shifts::WorkSchedule) -> Result<(), String> {
        w.modified = Utc::now();
        self.upsert("work_schedules", "the work schedule", w.id, w)
    }

    pub fn try_delete_work_schedule(&self, id: Uuid) -> Result<(), String> {
        self.delete("work_schedules", "the removal of the work schedule", id)
    }

    // ---------- what earlier versions kept of XVideo-Wall, to become rules of XRules

    /// What earlier versions kept, until the start has made rules of it (`xengine.rs`).
    pub fn walls(&self) -> Vec<crate::xengine::WallEntry> {
        let mut all: Vec<crate::xengine::WallEntry> = self.read("walls");
        all.sort_by_key(|w| w.name.to_lowercase());
        all
    }

    /// Only tests write entries of earlier versions.
    #[cfg(test)]
    pub fn try_save_wall(&self, w: &mut crate::xengine::WallEntry) -> Result<(), String> {
        w.modified = Utc::now();
        self.upsert("walls", "the XVideo-Wall entry", w.id, w)
    }

    pub fn try_delete_wall(&self, id: Uuid) -> Result<(), String> {
        self.delete("walls", "the removal of the XVideo-Wall entry", id)
    }

    // ---------- data points (points.rs, which alone writes them: it sets their times)

    pub fn points(&self) -> Vec<crate::points::Point> {
        self.read("points")
    }

    pub fn try_save_point(&self, p: &crate::points::Point) -> Result<(), String> {
        self.upsert("points", "the data point", p.id, p)
    }

    /// Many data points in one transaction: hundreds may change every few seconds, and each write of its own waits for the disk.
    pub fn try_save_points(&self, points: &[crate::points::Point]) -> Result<(), String> {
        let db = self.db();
        let done = (|| -> rusqlite::Result<usize> {
            let tx = db.unchecked_transaction()?;
            for p in points {
                let json = serde_json::to_string(p).map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))?;
                tx.execute("INSERT INTO points(id, json) VALUES(?1, ?2) ON CONFLICT(id) DO UPDATE SET json = excluded.json", params![p.id.to_string(), json])?;
            }
            tx.commit()?;
            Ok(points.len())
        })();
        drop(db);
        self.count("points");
        wrote("the values of the data points", done)
    }

    pub fn try_delete_point(&self, id: Uuid) -> Result<(), String> {
        self.delete("points", "the removal of the data point", id)
    }

    /// All of them or none.
    pub fn try_delete_points(&self, ids: &[Uuid]) -> Result<(), String> {
        let db = self.db();
        let done = (|| -> rusqlite::Result<usize> {
            let tx = db.unchecked_transaction()?;
            for id in ids {
                tx.execute("DELETE FROM points WHERE lower(id) = ?1", params![id.to_string()])?;
            }
            tx.commit()?;
            Ok(ids.len())
        })();
        drop(db);
        self.count("points");
        wrote("the removal of the data points", done)
    }

    // ---------- connectors (connectors.rs, which alone writes them: it sets their times)

    pub fn connectors(&self) -> Vec<crate::connectors::Connector> {
        self.read("connectors")
    }

    pub fn try_save_connector(&self, c: &crate::connectors::Connector) -> Result<(), String> {
        self.upsert("connectors", "the connector", c.id, c)
    }

    /// The connector and its data points, all or none.
    pub fn try_delete_connector(&self, id: Uuid, points: &[Uuid]) -> Result<(), String> {
        let db = self.db();
        let done = (|| -> rusqlite::Result<usize> {
            let tx = db.unchecked_transaction()?;
            for point in points {
                tx.execute("DELETE FROM points WHERE lower(id) = ?1", params![point.to_string()])?;
            }
            let gone = tx.execute("DELETE FROM connectors WHERE lower(id) = ?1", params![id.to_string()])?;
            tx.commit()?;
            Ok(gone)
        })();
        drop(db);
        self.count("points");
        self.count("connectors");
        wrote("the removal of the connector", done)
    }

    // ---------- rules of XRules and their run log (xengine.rs, which alone writes them)

    pub fn xrules(&self) -> Vec<crate::xrules::Rule> {
        self.read("xrules")
    }

    pub fn try_save_xrule(&self, r: &crate::xrules::Rule) -> Result<(), String> {
        self.upsert("xrules", "the rule", r.id, r)
    }

    pub fn try_delete_xrule(&self, id: Uuid) -> Result<(), String> {
        self.delete("xrules", "the removal of the rule", id)
    }

    /// Writes a row of the run log, which gets its id, and takes away the oldest of its rule beyond
    /// `LOG_KEPT_OF_A_RULE`, and of all beyond `LOG_KEPT` (the rows of deleted rules).
    pub fn add_rule_log(&self, row: &mut crate::xengine::LogRow) -> Result<(), String> {
        let db = self.db();
        let done = (|| -> rusqlite::Result<usize> {
            let tx = db.unchecked_transaction()?;
            tx.execute("INSERT INTO xrule_log(time, rule, name, test, outcome, detail) VALUES(?1, ?2, ?3, ?4, ?5, ?6)", params![row.time, row.rule.to_string(), row.name, row.test, row.outcome, row.detail.to_string()])?;
            let id = tx.last_insert_rowid();
            tx.execute("DELETE FROM xrule_log WHERE rule = ?1 AND id <= (SELECT id FROM xrule_log WHERE rule = ?1 ORDER BY id DESC LIMIT 1 OFFSET ?2)", params![row.rule.to_string(), crate::xengine::LOG_KEPT_OF_A_RULE])?;
            // Counted first, over the index: walking to an offset would read the whole log at every row.
            let rows: i64 = tx.query_row("SELECT count(*) FROM xrule_log", [], |r| r.get(0))?;
            if rows > crate::xengine::LOG_KEPT {
                tx.execute("DELETE FROM xrule_log WHERE id IN (SELECT id FROM xrule_log ORDER BY id LIMIT ?1)", params![rows - crate::xengine::LOG_KEPT])?;
            }
            tx.commit()?;
            row.id = id;
            Ok(1)
        })();
        drop(db);
        wrote("a row of the run log", done)
    }

    /// Takes away every row of the run log and says how many there were.
    pub fn clear_rule_log(&self) -> Result<usize, String> {
        let done = self.db().execute("DELETE FROM xrule_log", []);
        let rows = done.as_ref().ok().copied().unwrap_or(0);
        wrote("the emptying of the run log", done).map(|()| rows)
    }

    /// At most 200 rows of the run log, newest first: those before the row `before`, of one rule
    /// when one is named.
    pub fn rule_log(&self, rule: Option<Uuid>, before: Option<i64>, take: u32) -> Vec<crate::xengine::LogRow> {
        let db = self.db();
        let Ok(mut q) = db.prepare("SELECT id, time, rule, name, test, outcome, detail FROM xrule_log WHERE id < ?1 AND (?2 = '' OR rule = ?2) ORDER BY id DESC LIMIT ?3") else { return vec![] };
        let of = rule.map(|r| r.to_string()).unwrap_or_default();
        let rows = q.query_map(params![before.unwrap_or(i64::MAX), of, take.min(200)], |r| {
            Ok(crate::xengine::LogRow { id: r.get(0)?, time: r.get(1)?, rule: Uuid::parse_str(&r.get::<_, String>(2)?).unwrap_or_default(), name: r.get(3)?, test: r.get(4)?, outcome: r.get(5)?, detail: serde_json::from_str(&r.get::<_, String>(6)?).unwrap_or_default() })
        })
        .map(|rows| rows.flatten().collect())
        .unwrap_or_default();
        rows
    }

    // ---------- sounds of XRules (api/xsounds.rs, which alone writes them)

    /// Every sound without its samples: SQLite gives their length and leaves the blobs where they are.
    pub fn sounds(&self) -> Vec<crate::xsounds::Sound> {
        let db = self.db();
        let Ok(mut q) = db.prepare("SELECT id, name, length(pcm), modified FROM sounds") else { return vec![] };
        let rows = q.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?, r.get::<_, String>(3)?))).map(|rows| rows.flatten().collect::<Vec<_>>()).unwrap_or_default();
        rows.into_iter().filter_map(|(id, name, bytes, modified)| Some(crate::xsounds::Sound { id: Uuid::parse_str(&id).ok()?, name, bytes: u64::try_from(bytes).ok()?, modified: modified.parse().ok()? })).collect()
    }

    /// The name and the samples of one sound. A row out of a backup file that is no sound is none.
    pub fn sound_audio(&self, id: Uuid) -> Option<(String, Vec<u8>)> {
        let most = i64::try_from(crate::xsounds::BYTES_AT_MOST).unwrap_or(i64::MAX);
        self.db().query_row("SELECT name, pcm FROM sounds WHERE lower(id) = ?1 AND length(pcm) BETWEEN 2 AND ?2 AND length(pcm) % 2 = 0", params![id.to_string(), most], |r| Ok((r.get(0)?, r.get(1)?))).optional().ok().flatten()
    }

    pub fn try_add_sound(&self, s: &crate::xsounds::Sound, pcm: &[u8]) -> Result<(), String> {
        let done = self.db().execute("INSERT INTO sounds(id, name, modified, pcm) VALUES(?1, ?2, ?3, ?4)", params![s.id.to_string(), s.name, s.modified.to_rfc3339(), pcm]);
        wrote("the sound", done)
    }

    pub fn try_rename_sound(&self, s: &crate::xsounds::Sound) -> Result<(), String> {
        let done = self.db().execute("UPDATE sounds SET name = ?2, modified = ?3 WHERE lower(id) = ?1", params![s.id.to_string(), s.name, s.modified.to_rfc3339()]);
        wrote("the sound", done)
    }

    pub fn try_delete_sound(&self, id: Uuid) -> Result<(), String> {
        self.delete("sounds", "the removal of the sound", id)
    }

    // ---------- dashboards

    pub fn dashboards(&self) -> Vec<crate::models::Dashboard> {
        let mut all: Vec<crate::models::Dashboard> = self.read::<crate::models::Dashboard>("dashboards").into_iter().map(crate::models::Dashboard::on_today_grid).collect();
        all.sort_by_key(|d| d.name.to_lowercase());
        all
    }

    /// One dashboard, read by its id alone: the others, with their pictures, are not parsed for it.
    pub fn dashboard(&self, id: Uuid) -> Option<crate::models::Dashboard> {
        // Ids written by the C# service may differ in case.
        let json: String = self.db().query_row("SELECT json FROM dashboards WHERE lower(id) = ?1", params![id.to_string()], |r| r.get(0)).optional().ok().flatten()?;
        serde_json::from_str::<crate::models::Dashboard>(&json).ok().map(crate::models::Dashboard::on_today_grid)
    }

    /// Of every dashboard only its id, name and roles (what a list of them shows and who sees each),
    /// taken out by SQLite: the widgets with their pictures never reach the service.
    pub fn dashboard_heads(&self) -> Vec<(Uuid, String, Vec<String>)> {
        let db = self.db();
        let Ok(mut q) = db.prepare("SELECT json_extract(json, '$.id'), json_extract(json, '$.name'), json_extract(json, '$.roles') FROM dashboards") else { return vec![] };
        let rows = q.query_map([], |r| Ok((r.get::<_, Option<String>>(0)?, r.get::<_, Option<String>>(1)?, r.get::<_, Option<String>>(2)?))).map(|rows| rows.flatten().collect::<Vec<_>>()).unwrap_or_default();
        let mut all: Vec<(Uuid, String, Vec<String>)> = rows.into_iter().filter_map(|(id, name, roles)| Some((Uuid::parse_str(&id?).ok()?, name.unwrap_or_default(), serde_json::from_str(&roles.unwrap_or_default()).unwrap_or_default()))).collect();
        all.sort_by_key(|d| d.1.to_lowercase());
        all
    }

    pub fn try_save_dashboard(&self, d: &mut crate::models::Dashboard) -> Result<(), String> {
        d.modified = Utc::now();
        self.upsert("dashboards", "the dashboard", d.id, d)
    }

    pub fn try_delete_dashboard(&self, id: Uuid) -> Result<(), String> {
        self.delete("dashboards", "the removal of the dashboard", id)
    }

    // ---------- alarm views

    pub fn alarm_views(&self) -> Vec<crate::models::AlarmView> {
        let mut all: Vec<crate::models::AlarmView> = self.read("alarm_views");
        all.sort_by_key(|v| v.name.to_lowercase());
        all
    }

    pub fn alarm_view(&self, id: Uuid) -> Option<crate::models::AlarmView> {
        self.alarm_views().into_iter().find(|v| v.id == id)
    }

    pub fn try_save_alarm_view(&self, v: &mut crate::models::AlarmView) -> Result<(), String> {
        v.modified = Utc::now();
        self.upsert("alarm_views", "the alarm view", v.id, v)
    }

    pub fn try_delete_alarm_view(&self, id: Uuid) -> Result<(), String> {
        self.delete("alarm_views", "the removal of the alarm view", id)
    }

    // ---------- data point overlays

    pub fn overlays(&self) -> Vec<crate::models::Overlay> {
        let mut all: Vec<crate::models::Overlay> = self.read("overlays");
        all.sort_by_key(|v| v.name.to_lowercase());
        all
    }

    pub fn overlay(&self, id: Uuid) -> Option<crate::models::Overlay> {
        self.overlays().into_iter().find(|v| v.id == id)
    }

    pub fn try_save_overlay(&self, v: &mut crate::models::Overlay) -> Result<(), String> {
        v.modified = Utc::now();
        self.upsert("overlays", "the overlay", v.id, v)
    }

    pub fn try_delete_overlay(&self, id: Uuid) -> Result<(), String> {
        self.delete("overlays", "the removal of the overlay", id)
    }

    // ---------- maps

    pub fn map(&self, id: Uuid) -> Option<crate::models::Map> {
        // Ids written by the C# service may differ in case.
        let json: String = self.db().query_row("SELECT json FROM maps WHERE lower(id) = ?1", params![id.to_string()], |r| r.get(0)).optional().ok().flatten()?;
        serde_json::from_str(&json).ok()
    }

    /// Of every map only its id, name, kind and roles, taken out by SQLite: the items never reach the service.
    pub fn map_heads(&self) -> Vec<(Uuid, String, String, Vec<String>)> {
        let db = self.db();
        let Ok(mut q) = db.prepare("SELECT json_extract(json, '$.id'), json_extract(json, '$.name'), json_extract(json, '$.kind'), json_extract(json, '$.roles') FROM maps") else { return vec![] };
        let rows = q.query_map([], |r| Ok((r.get::<_, Option<String>>(0)?, r.get::<_, Option<String>>(1)?, r.get::<_, Option<String>>(2)?, r.get::<_, Option<String>>(3)?))).map(|rows| rows.flatten().collect::<Vec<_>>()).unwrap_or_default();
        let mut all: Vec<(Uuid, String, String, Vec<String>)> = rows.into_iter().filter_map(|(id, name, kind, roles)| Some((Uuid::parse_str(&id?).ok()?, name.unwrap_or_default(), kind.unwrap_or_default(), serde_json::from_str(&roles.unwrap_or_default()).unwrap_or_default()))).collect();
        all.sort_by_key(|m| m.1.to_lowercase());
        all
    }

    pub fn try_save_map(&self, m: &mut crate::models::Map) -> Result<(), String> {
        m.modified = Utc::now();
        self.upsert("maps", "the map", m.id, m)
    }

    /// The map and its picture, in one transaction (a picture is never left without its map, and never made again between).
    pub fn try_delete_map(&self, id: Uuid) -> Result<(), String> {
        let db = self.db();
        let done = (|| -> rusqlite::Result<usize> {
            let tx = db.unchecked_transaction()?;
            tx.execute("DELETE FROM map_pictures WHERE lower(id) = ?1", params![id.to_string()])?;
            tx.execute("DELETE FROM maps WHERE lower(id) = ?1", params![id.to_string()])?;
            tx.commit()?;
            Ok(1)
        })();
        drop(db);
        wrote("the removal of the map", done)
    }

    /// The map and, with it, its picture (type and bytes; none takes away the one there is), in one transaction: both are
    /// written or neither.
    pub fn try_save_map_with_picture(&self, m: &mut crate::models::Map, picture: Option<(&str, &[u8])>) -> Result<(), String> {
        m.modified = Utc::now();
        let json = serde_json::to_string(&*m).map_err(|e| format!("The service could not write down the map: {e}"))?;
        let db = self.db();
        let done = (|| -> rusqlite::Result<usize> {
            let tx = db.unchecked_transaction()?;
            tx.execute("INSERT INTO maps(id, json) VALUES(?1, ?2) ON CONFLICT(id) DO UPDATE SET json = excluded.json", params![m.id.to_string(), json])?;
            match picture {
                Some((mime, data)) => tx.execute("INSERT INTO map_pictures(id, mime, data) VALUES(?1, ?2, ?3) ON CONFLICT(id) DO UPDATE SET mime = excluded.mime, data = excluded.data", params![m.id.to_string(), mime, data])?,
                None => tx.execute("DELETE FROM map_pictures WHERE lower(id) = ?1", params![m.id.to_string()])?,
            };
            tx.commit()?;
            Ok(1)
        })();
        drop(db);
        wrote("the map and its picture", done)
    }

    /// The picture of a floor plan: its type (from the content, checked when it was written) and its bytes.
    pub fn map_picture(&self, id: Uuid) -> Option<(String, Vec<u8>)> {
        self.db().query_row("SELECT mime, data FROM map_pictures WHERE lower(id) = ?1", params![id.to_string()], |r| Ok((r.get(0)?, r.get(1)?))).optional().ok().flatten()
    }

    /// The size of one picture in bytes (0 when there is none), without reading it.
    pub fn map_picture_len(&self, id: Uuid) -> i64 {
        self.db().query_row("SELECT length(data) FROM map_pictures WHERE lower(id) = ?1", params![id.to_string()], |r| r.get(0)).optional().ok().flatten().unwrap_or(0)
    }

    /// How many pictures there are and what they take of the database, without reading them.
    pub fn map_pictures_size(&self) -> (usize, i64) {
        self.db().query_row("SELECT count(*), coalesce(sum(length(data)), 0) FROM map_pictures", [], |r| Ok((usize::try_from(r.get::<_, i64>(0)?).unwrap_or(0), r.get::<_, i64>(1)?))).unwrap_or((0, 0))
    }

    // ---------- tile servers. The key of an entry is sealed like the password of the connection and lives apart from it.

    pub fn tile_servers(&self) -> Vec<crate::models::TileServer> {
        let mut all: Vec<crate::models::TileServer> = self.read("tile_servers");
        all.sort_by_key(|t| (!t.local, t.name.to_lowercase()));
        all
    }

    pub fn tile_server(&self, id: Uuid) -> Option<crate::models::TileServer> {
        let json: String = self.db().query_row("SELECT json FROM tile_servers WHERE lower(id) = ?1", params![id.to_string()], |r| r.get(0)).optional().ok().flatten()?;
        serde_json::from_str(&json).ok()
    }

    /// Writes the entry and, in the same transaction, what happens to its key (the routes use `try_change_tile_servers`).
    #[cfg(test)]
    pub fn try_save_tile_server(&self, t: &mut crate::models::TileServer, key: KeyChange) -> Result<(), String> {
        self.try_change_tile_servers(None, &mut [(t, key)])
    }

    /// Removes the entry `delete` (and its key) and writes the entries of `save` with what happens to each key, all in
    /// one transaction: all of it happens or none, so that never two entries are the active one.
    pub fn try_change_tile_servers(&self, delete: Option<Uuid>, save: &mut [(&mut crate::models::TileServer, KeyChange)]) -> Result<(), String> {
        let mut rows = Vec::with_capacity(save.len());
        for (t, key) in save.iter_mut() {
            t.modified = Utc::now();
            let sealed = sealed_key(key)?;
            if matches!(key, KeyChange::Set(_)) {
                t.key_set = true;
            } else if matches!(key, KeyChange::Clear) {
                t.key_set = false;
            }
            let json = serde_json::to_string(&**t).map_err(|e| format!("The service could not write down the tile server: {e}"))?;
            rows.push((t.id, format!("tilekey:{}", t.id), json, sealed, matches!(key, KeyChange::Clear)));
        }
        let db = self.db();
        let done = (|| -> rusqlite::Result<usize> {
            let tx = db.unchecked_transaction()?;
            if let Some(id) = delete {
                tx.execute("DELETE FROM tile_servers WHERE lower(id) = ?1", params![id.to_string()])?;
                tx.execute("DELETE FROM settings WHERE key = ?1", params![format!("tilekey:{id}")])?;
            }
            for (id, name, json, sealed, clear) in &rows {
                tx.execute("INSERT INTO tile_servers(id, json) VALUES(?1, ?2) ON CONFLICT(id) DO UPDATE SET json = excluded.json", params![id.to_string(), json])?;
                if let Some(sealed) = sealed {
                    tx.execute("INSERT INTO settings(key, value) VALUES(?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value", params![name, sealed])?;
                } else if *clear {
                    tx.execute("DELETE FROM settings WHERE key = ?1", params![name])?;
                }
            }
            tx.commit()?;
            Ok(1)
        })();
        drop(db);
        wrote("the tile server", done)
    }

    /// The key of an entry in plain text, for the one call that sends it to the provider. None when there is none
    /// or the account the service runs as cannot read it.
    pub fn tile_key(&self, id: Uuid) -> Option<String> {
        self.unsealed_key(&format!("tilekey:{id}"))
    }

    /// A key sealed by `sealed_key` and kept in the settings under `name`, in plain text.
    fn unsealed_key(&self, name: &str) -> Option<String> {
        let stored = self.setting(name)?;
        unseal(stored.strip_prefix(FOR_ACCOUNT)?)
    }

    // ---------- AI assistants (`api\assistants.rs`): entries and keys as those of the tile servers, and one row of the settings for what the assistant may do.

    pub fn assistants(&self) -> Vec<crate::models::Assistant> {
        let mut all: Vec<crate::models::Assistant> = self.read("assistants");
        all.sort_by_key(|a| a.name.to_lowercase());
        all
    }

    pub fn assistant(&self, id: Uuid) -> Option<crate::models::Assistant> {
        let json: String = self.db().query_row("SELECT json FROM assistants WHERE lower(id) = ?1", params![id.to_string()], |r| r.get(0)).optional().ok().flatten()?;
        serde_json::from_str(&json).ok()
    }

    /// Writes the entry and what happens to its key, both or neither.
    pub fn try_save_assistant(&self, a: &mut crate::models::Assistant, key: KeyChange) -> Result<(), String> {
        a.modified = Utc::now();
        let sealed = sealed_key(&key)?;
        match key {
            KeyChange::Set(_) => a.key_set = true,
            KeyChange::Clear => a.key_set = false,
            KeyChange::Keep => {}
        }
        let json = serde_json::to_string(&*a).map_err(|e| format!("The service could not write down the assistant: {e}"))?;
        let name = format!("assistantkey:{}", a.id);
        let db = self.db();
        let done = (|| -> rusqlite::Result<usize> {
            let tx = db.unchecked_transaction()?;
            tx.execute("INSERT INTO assistants(id, json) VALUES(?1, ?2) ON CONFLICT(id) DO UPDATE SET json = excluded.json", params![a.id.to_string(), json])?;
            if let Some(sealed) = &sealed {
                tx.execute("INSERT INTO settings(key, value) VALUES(?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value", params![name, sealed])?;
            } else if matches!(key, KeyChange::Clear) {
                tx.execute("DELETE FROM settings WHERE key = ?1", params![name])?;
            }
            tx.commit()?;
            Ok(1)
        })();
        drop(db);
        wrote("the assistant", done)
    }

    /// Removes the entry and its key.
    pub fn try_delete_assistant(&self, id: Uuid) -> Result<(), String> {
        let db = self.db();
        let done = (|| -> rusqlite::Result<usize> {
            let tx = db.unchecked_transaction()?;
            tx.execute("DELETE FROM assistants WHERE lower(id) = ?1", params![id.to_string()])?;
            tx.execute("DELETE FROM settings WHERE key = ?1", params![format!("assistantkey:{id}")])?;
            tx.commit()?;
            Ok(1)
        })();
        drop(db);
        wrote("the removal of the assistant", done)
    }

    /// The key of an entry in plain text, for the one call that sends it to its server.
    pub fn assistant_key(&self, id: Uuid) -> Option<String> {
        self.unsealed_key(&format!("assistantkey:{id}"))
    }

    pub fn assistant_use(&self) -> crate::models::AssistantUse {
        self.setting("assistant").and_then(|json| serde_json::from_str(&json).ok()).unwrap_or_default()
    }

    pub fn try_set_assistant_use(&self, value: &crate::models::AssistantUse) -> Result<(), String> {
        let json = serde_json::to_string(value).map_err(|e| format!("The service could not write down the assistant settings: {e}"))?;
        self.try_set_setting("assistant", &json)
    }

    /// Every write of a setting fails from now on.
    #[cfg(test)]
    pub(crate) fn refuse_settings(&self) {
        self.db().execute_batch("CREATE TRIGGER refuse_settings BEFORE INSERT ON settings BEGIN SELECT RAISE(ABORT, 'refused'); END;").unwrap();
    }

    /// Every write of a tile server fails from now on.
    #[cfg(test)]
    pub(crate) fn refuse_tile_servers(&self) {
        self.db().execute_batch("CREATE TRIGGER refuse_tile_servers BEFORE INSERT ON tile_servers BEGIN SELECT RAISE(ABORT, 'refused'); END;").unwrap();
    }

    // ---------- plain settings

    pub fn setting(&self, key: &str) -> Option<String> {
        self.db().query_row("SELECT value FROM settings WHERE key = ?1", params![key], |r| r.get(0)).optional().ok().flatten()
    }

    /// `setting` for who must tell "not set" from "could not be read".
    pub fn try_setting(&self, key: &str) -> Result<Option<String>, String> {
        self.db().query_row("SELECT value FROM settings WHERE key = ?1", params![key], |r| r.get(0)).optional().map_err(|e| format!("The database of the service did not give the setting {key}: {e}"))
    }

    pub fn set_setting(&self, key: &str, value: &str) {
        let _ = self.try_set_setting(key, value);
    }
    pub fn try_set_setting(&self, key: &str, value: &str) -> Result<(), String> {
        wrote(&format!("the setting {key}"), self.db().execute("INSERT INTO settings(key, value) VALUES(?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value", params![key, value]))
    }

    pub fn try_forget_setting(&self, key: &str) -> Result<(), String> {
        wrote(&format!("the removal of the setting {key}"), self.db().execute("DELETE FROM settings WHERE key = ?1", params![key]))
    }

    /// Writes a setting only when it is not there yet, in one statement: true for the one caller
    /// that wrote it, false for every later one (the first-start tour, shown once per installation).
    pub fn try_claim_setting(&self, key: &str, value: &str) -> Result<bool, String> {
        let result = self.db().execute("INSERT OR IGNORE INTO settings(key, value) VALUES(?1, ?2)", params![key, value]);
        let first = matches!(result, Ok(1));
        wrote(&format!("the setting {key}"), result)?;
        Ok(first)
    }

    // ---------- connection. The password is kept encrypted for the account the service runs as (DPAPI).

    /// Whether `connection` would give one, for whoever asks that with every look of a page (`/api/status`):
    /// the password is unsealed once for the row as it is stored, and again only when the row is another one.
    /// So whoever changes it is seen at once, whoever that is: a save, a removal, another program
    /// (`--reset-connection` by hand), and nobody has to say that it changed.
    pub fn has_connection(&self) -> bool {
        let Some(row) = self.setting("connection") else { return false };
        if let Some((_, known)) = self.has_connection.lock().unwrap_or_else(|e| e.into_inner()).as_ref().filter(|(of, _)| *of == row) {
            return *known;
        }
        let known = self.connection().is_some();
        *self.has_connection.lock().unwrap_or_else(|e| e.into_inner()) = Some((row, known));
        known
    }

    /// None also when the stored password cannot be read: the data folder was used under another
    /// account, and the service account has to be given again (first setup).
    pub fn connection(&self) -> Option<ConnectionSettings> {
        use std::sync::atomic::Ordering;
        let json: String = self.db().query_row("SELECT value FROM settings WHERE key = 'connection'", [], |r| r.get(0)).optional().ok().flatten()?;
        let mut cs: ConnectionSettings = serde_json::from_str(&json).ok()?;
        let Some(stored) = cs.password.take().filter(|p| !p.is_empty()) else { return Some(cs) };
        #[cfg(test)]
        tests::UNSEALED.with(|times| times.set(times.get() + 1));
        let (ours, sealed) = stored.strip_prefix(FOR_ACCOUNT).map_or((false, stored.as_str()), |rest| (true, rest));
        let Some(plain) = unseal(sealed) else {
            if !self.unreadable_said.swap(true, Ordering::Relaxed) {
                crate::error!("The stored service account cannot be read by the account this service runs as now {}: the data folder was used under another account. Set the connection up again on the computer of the service.", crate::log::kv("account", &win::process_account()));
            }
            return None;
        };
        self.unreadable_said.store(false, Ordering::Relaxed);
        cs.password = Some(plain);
        if !ours {
            // Sealed for the whole computer by an earlier version: any account here could read it.
            match self.save_connection(&cs) {
                Ok(()) => crate::info!("the stored service account is now sealed for the account the service runs as {}", crate::log::kv("account", &win::process_account())),
                Err(e) => crate::log::trouble("store", "reseal", &format!("the stored service account could not be sealed anew for the account the service runs as {}", crate::log::kv("said", &e))),
            }
        }
        Some(cs)
    }

    /// Without a password in `cs`, the one that is kept stays.
    pub fn save_connection(&self, cs: &ConnectionSettings) -> Result<(), String> {
        let mut copy = cs.clone();
        if copy.password.as_deref().unwrap_or("").is_empty() {
            copy.password = self.connection().and_then(|c| c.password);
        }
        copy.password = match copy.password.filter(|p| !p.is_empty()) {
            Some(plain) => Some(format!("{FOR_ACCOUNT}{}", seal(&plain).ok_or("Windows could not encrypt the password for the account the service runs as")?)),
            None => None,
        };
        let json = serde_json::to_string(&copy).map_err(|e| e.to_string())?;
        self.db().execute("INSERT INTO settings(key, value) VALUES('connection', ?1) ON CONFLICT(key) DO UPDATE SET value = excluded.value", params![json]).map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn forget_connection(&self) {
        let _ = wrote("the removal of the connection", self.db().execute("DELETE FROM settings WHERE key = 'connection'", []));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tasks_of_an_earlier_version_get_their_new_columns_and_are_kept() {
        let path = std::env::temp_dir().join(format!("oxc-store-tasks-{}.db", Uuid::new_v4().simple()));
        {
            let old = Connection::open(&path).unwrap();
            old.execute_batch("CREATE TABLE open_tasks(id TEXT PRIMARY KEY, what TEXT NOT NULL, time TEXT NOT NULL); INSERT INTO open_tasks VALUES('t-1', 'Adding the hardware', '2026-12-01T10:00:00+00:00');").unwrap();
        }
        for _ in 0..2 {
            // Opened twice: the columns are added once.
            let store = Store::open(&path).unwrap();
            let all = store.open_tasks();
            assert_eq!(all.iter().map(|t| (t.id.as_str(), t.what.as_str(), t.server.as_str(), t.user.as_str(), t.told)).collect::<Vec<_>>(), [("t-1", "Adding the hardware", "", "", false)]);
            assert_eq!(all[0].since.to_rfc3339(), "2026-12-01T10:00:00+00:00");
        }
        let store = Store::open(&path).unwrap();
        store.task_server("t-1", "https://vms");
        store.task_server("t-1", "https://other"); // only where none is written
        store.task_told("t-1");
        store.task_opened("t-2", "The scan", "https://vms", "admin", "http://192.0.2.5");
        let all = store.open_tasks();
        assert_eq!((all[0].server.as_str(), all[0].told, all[1].user.as_str(), all[1].about.as_str(), all[1].told), ("https://vms", true, "admin", "http://192.0.2.5", false));
        store.task_closed("t-1");
        assert_eq!(store.open_tasks().len(), 1);
    }

    fn temp(name: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!("oxc-store-{name}-{}.db", Uuid::new_v4().simple()))
    }

    #[test]
    fn the_long_readings_have_a_connection_of_their_own_that_cannot_write_and_sees_what_was_written() {
        let path = temp("long");
        let store = Store::open(&path).unwrap();
        // The file is in WAL mode, which is what lets a second connection read beside the writer.
        assert_eq!(store.db().query_row("PRAGMA journal_mode", [], |r| r.get::<_, String>(0)).unwrap(), "wal");
        for n in 0..30 {
            store.audit("anna", if n % 3 == 0 { "Camera changed" } else { "Role updated" }, &format!("entry {n}"), true);
        }
        // An entry that was not taken leaves a gap in the numbers; the oldest tenth goes; the numbers alone would say 29.
        store.db().execute_batch("INSERT INTO audit(time, action, detail, success, user, rid) VALUES('t', 'a', 'd', 1, 'u', '-'); DELETE FROM audit WHERE id = (SELECT max(id) FROM audit)").unwrap();
        store.audit("anna", "Role updated", "after the gap", true);
        store.trim_audit_now();
        let count = |filter: &str| store.db().query_row(&format!("SELECT count(*) FROM audit {filter}"), [], |r| r.get::<_, i64>(0)).unwrap() as u64;
        // The totals are those a count gives, with a search and without, and a fresh entry is there at once.
        assert_eq!((store.audit_page("", 0, 5).1, count("")), (28, 28));
        assert_eq!((store.audit_page("camera", 0, 5).1, store.audit_page("camera", 0, 50).0.len() as u64), (count("WHERE action = 'Camera changed'"), count("WHERE action = 'Camera changed'")));
        store.audit("anna", "Role updated", "fresh", true);
        let (page, total) = store.audit_page("", 0, 1);
        assert_eq!((page[0].detail.as_str(), total, store.audit_since("2000").len(), store.audit_below("", page[0].id, 100).unwrap().len()), ("fresh", 29, 29, 28));
        assert!(store.describe().contains("audit: 29 row(s)") && store.describe().contains("integrity_check: ok"));
        // A long reading holds the lock of its own connection, not the one a write needs: a write goes through meanwhile.
        {
            let _reading = store.long();
            assert!(store.db.try_lock().is_ok(), "the connection of the writes is free");
            store.audit("anna", "Role updated", "while a long reading runs", true);
            assert_eq!(store.setting("none"), None);
        }
        assert_eq!(store.audit_page("", 0, 1).0[0].detail, "while a long reading runs");
        // It never writes.
        let refused = store.long().execute("INSERT INTO settings(key, value) VALUES('k', 'v')", []).unwrap_err();
        assert!(refused.to_string().contains("readonly"), "{refused}");
        // Opened again, the entries are counted anew.
        drop(store);
        assert_eq!(Store::open(&path).unwrap().audit_page("", 0, 1).1, 30);
    }

    #[test]
    fn a_write_the_database_does_not_take_is_said_and_logged_and_never_a_panic() {
        let store = Store::open(&temp("writes")).unwrap();
        let mut group = UserGroup { name: "Night".into(), ..Default::default() };
        store.try_save_group(&mut group).unwrap();
        store.try_set_setting("some", "value").unwrap();
        assert_eq!((store.groups().len(), store.setting("some").as_deref()), (1, Some("value")));
        // The tables are gone, as with a database that broke: every writer says so or goes on.
        store.db().execute_batch("DROP TABLE groups; DROP TABLE settings; DROP TABLE work_schedules; DROP TABLE views; DROP TABLE audit;").unwrap();
        let said = store.try_save_group(&mut group).unwrap_err();
        assert!(said.starts_with("The database of the service did not take the user group: "), "{said}");
        assert!(store.try_delete_group(group.id).is_err() && store.try_set_setting("some", "other").is_err());
        assert!(store.try_save_work_schedule(&mut crate::shifts::WorkSchedule::default()).is_err() && store.try_delete_work_schedule(Uuid::new_v4()).is_err());
        store.save_group(&mut group);
        store.set_setting("some", "other");
        store.audit("anna", "Unique write test 7f3a", "x", true);
        let log = crate::log::seen();
        assert!(log.iter().any(|l| l.contains("ERROR") && l.contains("the database did not take a write") && l.contains("an entry of the activity")), "the failed entry is an ERROR line");
        assert!(log.iter().any(|l| l.contains("Unique write test 7f3a") && l.contains(" audit ")), "the line of the entry is written all the same");
    }

    #[test]
    fn tile_servers_are_changed_all_or_none_so_that_never_two_are_active() {
        let store = Store::open(&temp("tiles")).unwrap();
        let mut old = crate::models::TileServer { name: "Old".into(), active: true, ..Default::default() };
        let mut dark = crate::models::TileServer { name: "Dark".into(), ..Default::default() };
        store.try_save_tile_server(&mut old, KeyChange::Keep).unwrap();
        store.try_save_tile_server(&mut dark, KeyChange::Keep).unwrap();
        // The database refuses the second write of a change, as a full disk or a lock could.
        store.db().execute_batch("CREATE TRIGGER refuse BEFORE UPDATE ON tile_servers WHEN json_extract(NEW.json, '$.name') = 'Old' BEGIN SELECT RAISE(ABORT, 'refused'); END;").unwrap();
        let mut new = crate::models::TileServer { name: "New".into(), active: true, ..Default::default() };
        let mut off = old.clone();
        off.active = false;
        assert!(store.try_change_tile_servers(None, &mut [(&mut new, KeyChange::Keep), (&mut off, KeyChange::Keep)]).is_err());
        let all = store.tile_servers();
        assert_eq!(all.iter().filter(|t| t.active).map(|t| t.name.as_str()).collect::<Vec<_>>(), ["Old"], "nothing of the failed change was kept");
        assert!(all.iter().all(|t| t.name != "New"));
        store.db().execute_batch("DROP TRIGGER refuse;").unwrap();
        store.try_change_tile_servers(Some(dark.id), &mut []).unwrap();
        assert!(store.tile_server(dark.id).is_none());
    }

    #[test]
    fn a_map_and_its_picture_are_written_and_deleted_together() {
        let store = Store::open(&temp("mappic")).unwrap();
        let mut m = crate::models::Map { name: "Plan".into(), ..Default::default() };
        store.try_save_map_with_picture(&mut m, Some(("image/png", b"png"))).unwrap();
        assert!(store.map(m.id).is_some() && store.map_picture(m.id).is_some());
        // The database refuses the removal of the map: the picture is still there, not left without its map.
        store.db().execute_batch("CREATE TRIGGER keep BEFORE DELETE ON maps BEGIN SELECT RAISE(ABORT, 'refused'); END;").unwrap();
        assert!(store.try_delete_map(m.id).is_err());
        assert!(store.map(m.id).is_some() && store.map_picture(m.id).is_some(), "the picture went without the map");
        store.db().execute_batch("DROP TRIGGER keep;").unwrap();
        // The database refuses the picture: the map is not written either.
        store.db().execute_batch("CREATE TRIGGER nopic BEFORE INSERT ON map_pictures BEGIN SELECT RAISE(ABORT, 'refused'); END;").unwrap();
        let mut other = crate::models::Map { name: "Other".into(), ..Default::default() };
        assert!(store.try_save_map_with_picture(&mut other, Some(("image/png", b"x"))).is_err());
        assert!(store.map(other.id).is_none(), "a map without the picture it names");
        store.db().execute_batch("DROP TRIGGER nopic;").unwrap();
        // The database refuses the removal of the picture: the map still names it.
        m.picture = "token".into();
        store.try_save_map(&mut m).unwrap();
        store.db().execute_batch("CREATE TRIGGER stay BEFORE DELETE ON map_pictures BEGIN SELECT RAISE(ABORT, 'refused'); END;").unwrap();
        let mut bare = crate::models::Map { picture: String::new(), ..m.clone() };
        assert!(store.try_save_map_with_picture(&mut bare, None).is_err());
        assert_eq!((store.map(m.id).unwrap().picture.as_str(), store.map_picture(m.id).is_some()), ("token", true));
        store.db().execute_batch("DROP TRIGGER stay;").unwrap();
        store.try_save_map_with_picture(&mut bare, None).unwrap();
        assert!(store.map(m.id).unwrap().picture.is_empty() && store.map_picture(m.id).is_none());
        store.try_delete_map(m.id).unwrap();
        assert!(store.map(m.id).is_none() && store.map_picture(m.id).is_none());
    }

    fn stored_password(store: &Store) -> String {
        serde_json::from_str::<serde_json::Value>(&store.setting("connection").unwrap()).unwrap()["password"].as_str().unwrap_or("").to_string()
    }

    #[test]
    fn a_password_sealed_for_the_computer_is_read_and_sealed_anew_for_the_account() {
        let store = Store::open(&temp("reseal")).unwrap();
        let old = B64.encode(win::protect_for_machine(b"pw-of-an-earlier-version").unwrap());
        store.set_setting("connection", &serde_json::json!({ "serverUrl": "https://vms.example", "username": "svc", "password": old }).to_string());
        let read = store.connection().unwrap();
        assert_eq!((read.username.as_str(), read.password.as_deref()), ("svc", Some("pw-of-an-earlier-version")));
        // Written back once, with the mark of the new sealing, and read again as it is.
        let now = stored_password(&store);
        assert!(now.starts_with(FOR_ACCOUNT) && now != old);
        assert_eq!(store.connection().unwrap().password.as_deref(), Some("pw-of-an-earlier-version"));
        assert_eq!(stored_password(&store), now);
        // Saved without a password, the kept one stays.
        store.save_connection(&ConnectionSettings { username: "other".into(), password: None, ..read.clone() }).unwrap();
        let read = store.connection().unwrap();
        assert_eq!((read.username.as_str(), read.password.as_deref()), ("other", Some("pw-of-an-earlier-version")));
    }

    thread_local! {
        /// How often this thread has unsealed a stored password.
        pub(super) static UNSEALED: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    }

    #[test]
    fn whether_there_is_a_connection_is_unsealed_once_and_a_change_is_seen_at_once() {
        let path = temp("has-connection");
        let store = Store::open(&path).unwrap();
        let unsealed = || UNSEALED.with(|times| times.get());
        assert!(!store.has_connection());
        store.save_connection(&ConnectionSettings { server_url: "https://vms.example".into(), username: "svc".into(), password: Some("first".into()), ..Default::default() }).unwrap();
        let before = unsealed();
        assert!(store.has_connection() && store.has_connection() && store.has_connection());
        assert_eq!(unsealed() - before, 1, "asked three times, unsealed once");
        // Saved anew: seen at once, and unsealed once more.
        store.save_connection(&ConnectionSettings { server_url: "https://vms.example".into(), username: "svc".into(), password: Some("second".into()), ..Default::default() }).unwrap();
        let before = unsealed();
        assert!(store.has_connection() && store.has_connection());
        assert_eq!(unsealed() - before, 1);
        // One that cannot be unsealed, written by whoever (the earlier data folder): no, tried once.
        store.set_setting("connection", &serde_json::json!({ "serverUrl": "https://vms.example", "username": "svc-has-7d2a", "password": format!("{FOR_ACCOUNT}{}", B64.encode(b"sealed under another account 7d2a")) }).to_string());
        let before = unsealed();
        assert!(!store.has_connection() && !store.has_connection());
        assert_eq!(unsealed() - before, 1);
        assert!(store.unreadable_said.load(std::sync::atomic::Ordering::Relaxed), "and said, as by every reading of it");
        // Forgotten, also by another program that has the file open (`--reset-connection` by hand): seen at once.
        store.save_connection(&ConnectionSettings { server_url: "https://vms.example".into(), username: "svc".into(), password: Some("third".into()), ..Default::default() }).unwrap();
        assert!(store.has_connection());
        Store::open(&path).unwrap().forget_connection();
        assert!(!store.has_connection());
    }

    #[test]
    fn a_password_that_cannot_be_unsealed_leaves_no_connection_and_one_error_line() {
        let store = Store::open(&temp("unreadable")).unwrap();
        for password in [format!("{FOR_ACCOUNT}{}", B64.encode(b"sealed under another account 5c1e")), B64.encode(b"neither"), "not even base64".to_string()] {
            store.set_setting("connection", &serde_json::json!({ "serverUrl": "https://vms.example", "username": "svc-unreadable-5c1e", "password": password }).to_string());
            assert!(store.connection().is_none() && store.connection().is_none());
        }
        // Without a password stored there is a connection, as before.
        store.set_setting("connection", &serde_json::json!({ "serverUrl": "https://vms.example", "username": "svc" }).to_string());
        assert_eq!(store.connection().map(|c| c.password), Some(None));
        assert!(crate::log::seen().iter().any(|l| l.contains("ERROR") && l.contains("The stored service account cannot be read")));
        assert!(store.unreadable_said.load(std::sync::atomic::Ordering::Relaxed), "said once for this store, not with every look");
    }
}

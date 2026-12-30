//! Backup and restore of what only OpenXClient has (AGENTS.md 5.15): what goes
//! into a backup, how it is made, checked and staged, how the next start puts it in place, and the daily one.
//!
//! The database that comes out of a file is outside data: it is opened with SQLite's defences and only known rows are
//! copied into a database the service makes itself. Secrets are found in the data rather than listed, so that a new
//! one cannot be forgotten, and travel unsealed inside the encrypted file only.

pub(crate) mod file;

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime};

use axum::http::Method;
use base64::Engine;
use chrono::{DateTime, Local, Utc};
use rusqlite::config::DbConfig;
use rusqlite::limits::Limit;
use rusqlite::types::Value as Sql;
use rusqlite::{params, params_from_iter, Connection, OpenFlags, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::Notify;
use uuid::Uuid;
use zeroize::{Zeroize, Zeroizing};

use self::file::{Reader, Writer};
use crate::api::AppState;
use crate::export::{free_space, size_text};
use crate::store::{Store, FOR_ACCOUNT};

// ---------- what goes where

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Policy {
    /// Comes back from the backup.
    Back,
    /// From the backup on a new installation only; else the current rows stay.
    New,
    /// Not in a backup.
    Stays,
}

/// Every table of the database. A test fails for one that is not listed.
pub const TABLES: &[(&str, Policy)] = &[
    ("groups", Policy::Back),
    ("work_schedules", Policy::Back),
    ("points", Policy::Back),
    ("connectors", Policy::Back),
    ("xrules", Policy::Back),
    ("walls", Policy::Back),
    ("dashboards", Policy::Back),
    ("alarm_views", Policy::Back),
    ("overlays", Policy::Back),
    ("maps", Policy::Back),
    ("map_pictures", Policy::Back),
    ("tile_servers", Policy::Back),
    ("assistants", Policy::Back),
    ("forums", Policy::Back),
    ("forum_threads", Policy::Back),
    ("forum_posts", Policy::Back),
    ("forum_pictures", Policy::Back),
    ("forum_links", Policy::Back),
    ("forum_seen", Policy::Back),
    ("forum_notes", Policy::Back),
    ("open_tasks", Policy::New),
    ("audit", Policy::Stays),
    ("xrule_log", Policy::Stays),
    ("views", Policy::Stays),
    ("managed_members", Policy::Stays),
];

/// The settings that are not in a backup: what belongs to this computer, or is about the day.
const STAYS_KEYS: &[&str] = &["connection", "port", "vmsInstanceId", "takenOver", "xrulesStruck", "tourShown", "terms", "report.lastDaily", "report.folderSaid", "smartClientFolder", "backup", "backup.last", "restoredFrom", MERGED];
/// Those that come from the backup on a new installation only: an old list of locked users would unlock somebody
/// an administrator has locked since.
const NEW_KEYS: &[&str] = &["shiftLocked", "shiftMissed", "xrulesRecordings", "rules.unreadable", "leftRoleMembersNoted"];
/// In the staged database once the rows that stay are in it, so that a start that was cut off takes them once.
const MERGED: &str = "restoreMerged";

pub fn key_policy(key: &str) -> Policy {
    if STAYS_KEYS.contains(&key) || key.starts_with("updates.") {
        Policy::Stays
    } else if NEW_KEYS.contains(&key) {
        Policy::New
    } else {
        Policy::Back
    }
}

const EXTENSION: &str = ".oxcbackup";
const WORK: &str = "backup-work";
const RESTORE: &str = "restore";
const UPLOAD: &str = "upload.oxcbackup";
const READY: &str = "ready.json";
const DB: &str = "openxclient.db";
const BEFORE: &str = "openxclient.db.before-restore";
const KEPT_OF_OUR_OWN: usize = 7;
const LISTED_AT_MOST: usize = 500;
const MADE_FOR: Duration = Duration::from_secs(600);
const STAGE_FOR: Duration = Duration::from_secs(3600);
const OLD_DATABASE_FOR: Duration = Duration::from_secs(30 * 86_400);
const RETRY_AFTER_S: i64 = 3600;
/// The largest value of the database out of a file: above what a map picture or a dashboard takes.
const VALUE_AT_MOST: i32 = 128 * 1024 * 1024;
/// The longest JSON of a row and the longest setting out of a file: read into memory it takes many times that.
const JSON_AT_MOST: usize = 32 * 1024 * 1024;
/// How long reading the database out of a file may take: a view in it could run for ever. The secrets have as long.
const READ_WITHIN: Duration = Duration::from_secs(600);
const B64: base64::engine::GeneralPurpose = base64::engine::general_purpose::STANDARD;

fn sql(e: rusqlite::Error) -> String {
    format!("A database could not be worked on: {e}")
}

fn disk(e: std::io::Error) -> String {
    format!("A file could not be worked on: {e}")
}

fn reserve() -> u64 {
    crate::export::Limits::default().free_bytes
}

/// Refuses when the disk of `folder` has not room for `bytes` and what stays free.
fn room(folder: &Path, bytes: u64) -> Result<(), String> {
    match free_space(folder) {
        Some(free) if free < bytes.saturating_add(reserve()) => Err(format!("The disk has not enough room: {} are needed, and {} stay free.", size_text(bytes), size_text(reserve()))),
        _ => Ok(()),
    }
}

fn beside(path: &Path, end: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(end);
    PathBuf::from(name)
}

/// Removes a file that may not be there.
fn drop_file(path: &Path) {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => crate::warn!("a file of the backup could not be removed {} {}", crate::log::kv("file", &path.to_string_lossy()), crate::log::kv("said", &e.to_string())),
        _ => {}
    }
}

/// Renames, and tries again for a while: a virus scanner may have a file open that was just written or closed.
fn moved(from: &Path, to: &Path) -> std::io::Result<()> {
    let (tries, wait) = if cfg!(test) { (3, 20) } else { (12, 500) };
    for _ in 1..tries {
        match std::fs::rename(from, to) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => std::thread::sleep(Duration::from_millis(wait)),
            done => return done,
        }
    }
    std::fs::rename(from, to)
}

/// Removes a database and what SQLite keeps beside it.
fn drop_database(path: &Path) {
    drop_file(path);
    drop_side_files(path);
}

fn drop_side_files(path: &Path) {
    for end in ["-wal", "-shm", "-journal"] {
        drop_file(&beside(path, end));
    }
}

fn drop_folder(path: &Path) {
    match std::fs::remove_dir_all(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => crate::warn!("a folder of the backup could not be removed {} {}", crate::log::kv("folder", &path.to_string_lossy()), crate::log::kv("said", &e.to_string())),
        _ => {}
    }
}

fn is_table(db: &Connection, table: &str) -> rusqlite::Result<bool> {
    db.query_row("SELECT count(*) FROM sqlite_schema WHERE type = 'table' AND name = ?1", params![table], |r| r.get::<_, i64>(0)).map(|n| n > 0)
}

fn columns(db: &Connection, schema: &str, table: &str) -> rusqlite::Result<Vec<String>> {
    let mut q = db.prepare("SELECT name FROM pragma_table_info(?1, ?2)")?;
    let names = q.query_map(params![table, schema], |r| r.get(0))?.collect();
    names
}

fn count(db: &Connection, table: &str) -> rusqlite::Result<u64> {
    db.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get::<_, i64>(0)).map(|n| u64::try_from(n).unwrap_or(0))
}

fn setting(db: &Connection, key: &str) -> rusqlite::Result<Option<String>> {
    db.query_row("SELECT value FROM settings WHERE key = ?1", params![key], |r| r.get(0)).optional()
}

fn set(db: &Connection, key: &str, value: &str) -> rusqlite::Result<()> {
    db.execute("INSERT OR REPLACE INTO settings(key, value) VALUES(?1, ?2)", params![key, value]).map(|_| ())
}

// ---------- secrets

/// A secret of the backup: where it stands, and what it is.
#[derive(Serialize, Deserialize)]
pub struct SecretAt {
    /// `settings`, or a table with a `json` column.
    table: String,
    /// The key of the setting, or the id of the row.
    id: String,
    /// JSON pointer to the object that holds it; empty for a setting that is sealed whole.
    pointer: String,
    plain: String,
}

impl Drop for SecretAt {
    fn drop(&mut self) {
        self.plain.zeroize();
    }
}

fn unseal(sealed: &str) -> Option<String> {
    B64.decode(sealed).ok().and_then(|bytes| crate::win::unprotect(&bytes)).and_then(|plain| String::from_utf8(plain).ok()).filter(|s| !s.is_empty())
}

fn seal(plain: &str) -> Result<String, String> {
    crate::win::protect(plain.as_bytes()).map(|bytes| B64.encode(bytes)).ok_or_else(|| "Windows could not encrypt a secret for the account the service runs as.".into())
}

/// Every object with a non-empty `sealed`, at any depth: its pointer and what it holds (none when this account cannot
/// read it). The sealed text is taken out on the way, so that a backup holds none of this computer's.
fn take_sealed(value: &mut Value, pointer: &str, found: &mut Vec<(String, Option<String>)>) {
    match value {
        Value::Object(map) => {
            if let Some(sealed) = map.get("sealed").and_then(Value::as_str).filter(|s| !s.is_empty()).map(String::from) {
                map.insert("sealed".into(), "".into());
                map.insert("set".into(), false.into());
                found.push((pointer.to_string(), unseal(&sealed)));
            }
            for (name, inner) in map.iter_mut() {
                take_sealed(inner, &format!("{pointer}/{}", name.replace('~', "~0").replace('/', "~1")), found);
            }
        }
        Value::Array(list) => {
            for (at, inner) in list.iter_mut().enumerate() {
                take_sealed(inner, &format!("{pointer}/{at}"), found);
            }
        }
        _ => {}
    }
}

// ---------- the snapshot

pub struct Snapshot {
    pub secrets: Vec<SecretAt>,
    /// Secrets this account cannot unseal: they are left out.
    pub missing: u32,
    /// Rows of each table that comes back.
    pub counts: BTreeMap<String, u64>,
}

/// The database as a backup holds it, written to `to`: without what stays, and without a sealed secret.
pub fn snapshot(store: &Store, to: &Path) -> Result<Snapshot, String> {
    drop_database(to); // VACUUM INTO refuses a file that is there
    store.vacuum_into(to)?;
    let db = Connection::open(to).map_err(sql)?;
    strip(&db).map_err(sql)
}

fn strip(db: &Connection) -> rusqlite::Result<Snapshot> {
    db.query_row("PRAGMA journal_mode=DELETE", [], |_| Ok(()))?;
    db.pragma_update(None, "secure_delete", true)?;
    let mut found = Snapshot { secrets: vec![], missing: 0, counts: BTreeMap::new() };
    let tx = db.unchecked_transaction()?;
    for (table, policy) in TABLES {
        if *policy == Policy::Stays && is_table(&tx, table)? {
            tx.execute(&format!("DELETE FROM {table}"), [])?;
        }
    }
    let settings: Vec<(String, String)> = {
        let mut q = tx.prepare("SELECT key, value FROM settings")?;
        let rows = q.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?;
        rows
    };
    for (key, value) in settings {
        if key_policy(&key) == Policy::Stays {
            tx.execute("DELETE FROM settings WHERE key = ?1", params![key])?;
            continue;
        }
        if let Some(sealed) = value.strip_prefix(FOR_ACCOUNT) {
            match unseal(sealed) {
                Some(plain) => found.secrets.push(SecretAt { table: "settings".into(), id: key.clone(), pointer: String::new(), plain }),
                None => found.missing += 1,
            }
            tx.execute("DELETE FROM settings WHERE key = ?1", params![key])?;
            continue;
        }
        if let Some(value) = emptied(&value, "settings", &key, &mut found) {
            set(&tx, &key, &value)?;
        }
    }
    for (table, policy) in TABLES {
        if *policy == Policy::Stays || !is_table(&tx, table)? || !columns(&tx, "main", table)?.iter().any(|c| c == "json") {
            continue;
        }
        let rows: Vec<(String, String)> = {
            let mut q = tx.prepare(&format!("SELECT id, json FROM {table}"))?;
            let rows = q.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?;
            rows
        };
        for (id, json) in rows {
            if let Some(json) = emptied(&json, table, &id, &mut found) {
                tx.execute(&format!("UPDATE {table} SET json = ?2 WHERE id = ?1"), params![id, json])?;
            }
        }
    }
    for (table, policy) in TABLES {
        if *policy != Policy::Stays && is_table(&tx, table)? {
            found.counts.insert(table.to_string(), count(&tx, table)?);
        }
    }
    tx.commit()?;
    db.execute_batch("VACUUM")?;
    Ok(found)
}

/// The JSON without its sealed texts, when it had one.
fn emptied(json: &str, table: &str, id: &str, found: &mut Snapshot) -> Option<String> {
    let mut value: Value = serde_json::from_str(json).ok().filter(|v: &Value| v.is_object() || v.is_array())?;
    let mut at = vec![];
    take_sealed(&mut value, "", &mut at);
    if at.is_empty() {
        return None;
    }
    for (pointer, plain) in at {
        match plain {
            Some(plain) => found.secrets.push(SecretAt { table: table.into(), id: id.into(), pointer, plain }),
            None => found.missing += 1,
        }
    }
    Some(value.to_string())
}

// ---------- making a backup

#[derive(Clone, Default, Serialize, Deserialize, PartialEq, Debug)]
pub struct Site {
    pub id: String,
    pub name: String,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Manifest {
    pub version: String,
    pub created: String,
    pub installation: String,
    pub server: String,
    pub site: Option<Site>,
    pub by: String,
    pub parts: Vec<String>,
    pub counts: BTreeMap<String, u64>,
    pub secrets_missing: u32,
}

/// How far a job is, in bytes.
#[derive(Default)]
pub struct Progress {
    pub done: AtomicU64,
    pub total: AtomicU64,
}

pub struct Wanted {
    pub password: Zeroizing<String>,
    pub tiles: bool,
    pub by: String,
    pub site: Option<Site>,
}

pub struct Made {
    pub size: u64,
    pub missing: u32,
}

/// The address of the management server, read without unsealing anything.
fn server(store: &Store) -> String {
    store.setting("connection").and_then(|json| serde_json::from_str::<Value>(&json).ok()).and_then(|v| v["serverUrl"].as_str().map(String::from)).unwrap_or_default()
}

/// The id and name of the site, when Milestone says them soon.
pub async fn site(app: &AppState) -> Option<Site> {
    let client = app.conn.client()?;
    let sites = tokio::time::timeout(Duration::from_secs(10), client.call(Method::GET, "sites", None)).await.ok()?.ok()?;
    let first = sites["array"].get(0)?;
    Some(Site { id: first["id"].as_str().unwrap_or_default().into(), name: first["name"].as_str().unwrap_or_default().into() })
}

/// Removes the snapshot from the work folder when a backup is done, however it ends.
struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        drop_database(&self.0);
    }
}

/// Makes a backup at `to`, written beside it first and then renamed. Blocking; the data points were saved before.
pub fn make(store: &Store, data: &Path, wanted: &Wanted, iterations: u32, to: &Path, progress: &Progress) -> Result<Made, String> {
    let work = data.join(WORK);
    std::fs::create_dir_all(&work).map_err(disk)?;
    // The copy, and once more what it takes to make it smaller.
    let size = |path: &Path| std::fs::metadata(path).map_or(0, |m| m.len());
    let database = data.join(DB);
    room(data, (size(&database) + size(&beside(&database, "-wal"))).saturating_mul(2))?;
    let database = work.join(file::DATABASE);
    let _scratch = Scratch(database.clone());
    let snapshot = snapshot(store, &database)?;
    let mut sources = vec![(file::DATABASE, database)];
    let model = data.join("objecttools").join(file::MODEL);
    if model.is_file() {
        sources.push((file::MODEL, model));
    }
    let map = data.join("tiles").join(file::MAP);
    if wanted.tiles && map.is_file() {
        sources.push((file::MAP, map));
    }
    // Opened now: what is replaced while the backup is written stays the file that was opened.
    let mut parts = vec![];
    for (name, path) in sources {
        let from = File::open(path).map_err(|e| format!("{name} could not be read: {e}"))?;
        let size = from.metadata().map_err(disk)?.len();
        parts.push((name, size, from));
    }
    let total = parts.iter().map(|p| p.1).sum::<u64>();
    let created = Utc::now().to_rfc3339();
    let manifest = Manifest {
        version: env!("CARGO_PKG_VERSION").into(),
        created: created.clone(),
        installation: crate::recorders::instance_id(store),
        server: server(store),
        site: wanted.site.clone(),
        by: wanted.by.clone(),
        parts: parts.iter().map(|p| p.0.to_string()).collect(),
        counts: snapshot.counts.clone(),
        secrets_missing: snapshot.missing,
    };
    let manifest = serde_json::to_vec(&manifest).map_err(|e| e.to_string())?;
    let secrets = Zeroizing::new(serde_json::to_vec(&snapshot.secrets).map_err(|e| e.to_string())?);
    if secrets.len() as u64 > file::SMALL_AT_MOST {
        return Err("There are too many secrets for a backup.".into());
    }
    let total = total + manifest.len() as u64 + secrets.len() as u64;
    progress.total.store(total, Ordering::Relaxed);
    if let Some(folder) = to.parent() {
        room(folder, total)?;
    }
    let part = beside(to, ".part");
    let written = (|| -> Result<(), String> {
        let out = BufWriter::new(File::create(&part).map_err(disk)?);
        let mut writer = Writer::new(out, &wanted.password, env!("CARGO_PKG_VERSION"), &created, iterations)?;
        writer.entry(file::MANIFEST, manifest.len() as u64, &mut manifest.as_slice(), &progress.done)?;
        writer.entry(file::SECRETS, secrets.len() as u64, &mut secrets.as_slice(), &progress.done)?;
        for (name, size, from) in &mut parts {
            writer.entry(name, *size, from, &progress.done)?;
        }
        let out = writer.finish()?.into_inner().map_err(|e| disk(e.into_error()))?;
        out.sync_all().map_err(disk)?;
        drop(out);
        std::fs::rename(&part, to).map_err(disk)
    })();
    if written.is_err() {
        drop_file(&part);
    }
    written?;
    Ok(Made { size: std::fs::metadata(to).map_err(disk)?.len(), missing: snapshot.missing })
}

// ---------- checking and staging

/// What a checked backup holds, as the page is told.
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Staged {
    /// Tells what one administrator looked at from what another checked meanwhile.
    pub id: String,
    pub name: String,
    pub created: String,
    pub version: String,
    pub same: bool,
    pub server: String,
    pub same_server: bool,
    pub site: Option<Site>,
    pub counts: BTreeMap<String, u64>,
    pub now: BTreeMap<String, u64>,
    pub parts: Vec<String>,
    pub secrets_missing: u32,
    /// How many users are locked by work schedules after the restore, as far as the backup says it.
    pub locked: u64,
    #[serde(skip)]
    pub installation: String,
}

fn newer(version: &str) -> Result<(), String> {
    use crate::api::updates::version_of;
    if version_of(version) > version_of(env!("CARGO_PKG_VERSION")) {
        return Err(format!("This backup was made by a newer version of OpenXClient ({version}). Update first."));
    }
    Ok(())
}

/// Whether the backup is of the Milestone system this service is connected to. The id of the site decides: the same
/// system has another address when it is reached from another computer. The addresses only where an id is not known.
fn same_system(manifest: &Manifest, here: Option<&Site>, address: &str) -> bool {
    match (manifest.site.as_ref().filter(|s| !s.id.is_empty()), here.filter(|s| !s.id.is_empty())) {
        (Some(there), Some(here)) => there.id.eq_ignore_ascii_case(&here.id),
        _ => manifest.server.trim_end_matches('/').eq_ignore_ascii_case(address.trim_end_matches('/')),
    }
}

fn remove_stage(data: &Path) {
    let restore = data.join(RESTORE);
    drop_folder(&restore.join("staged"));
    drop_database(&restore.join("from.db"));
}

/// Reads the whole of `source` and, when it is in order, leaves a database of our own with its content ready in
/// `restore\staged`. Blocking.
pub fn check(store: &Store, data: &Path, source: &Path, name: &str, password: &str, here: Option<&Site>, progress: &Progress) -> Result<Staged, String> {
    remove_stage(data);
    let staged = read_and_stage(store, data, source, name, password, here, progress);
    drop_database(&data.join(RESTORE).join("from.db"));
    if staged.is_err() {
        remove_stage(data);
    }
    staged
}

fn read_and_stage(store: &Store, data: &Path, source: &Path, name: &str, password: &str, here: Option<&Site>, progress: &Progress) -> Result<Staged, String> {
    let restore = data.join(RESTORE);
    let folder = restore.join("staged");
    std::fs::create_dir_all(&folder).map_err(disk)?;
    let from = restore.join("from.db");
    let source = File::open(source).map_err(|e| format!("The backup could not be read: {e}"))?;
    let length = source.metadata().map_err(disk)?.len();
    progress.total.store(length, Ordering::Relaxed);
    // What is taken out, and the database made of it.
    room(data, length.saturating_mul(2))?;
    let mut reader = Reader::open(BufReader::new(source), password)?;
    newer(&reader.head.version)?;
    let (mut manifest, mut secrets, mut parts) = (None::<Manifest>, None::<Vec<SecretAt>>, vec![]);
    while let Some((entry, size)) = reader.entry()? {
        if entry == file::MANIFEST || entry == file::SECRETS {
            let mut bytes = Zeroizing::new(Vec::new());
            reader.body(size, &mut *bytes, &progress.done)?;
            if entry == file::MANIFEST {
                manifest = Some(serde_json::from_slice(&bytes).map_err(|_| file::DAMAGED)?);
            } else {
                secrets = Some(serde_json::from_slice(&bytes).map_err(|_| file::DAMAGED)?);
            }
        } else {
            let to = if entry == file::DATABASE { from.clone() } else { folder.join(entry) };
            let mut to = BufWriter::new(File::create(to).map_err(disk)?);
            reader.body(size, &mut to, &progress.done)?;
            to.into_inner().map_err(|e| disk(e.into_error()))?.sync_all().map_err(disk)?;
            parts.push(entry.to_string());
        }
    }
    let manifest = manifest.ok_or(file::DAMAGED)?;
    if !from.is_file() {
        return Err(file::DAMAGED.into());
    }
    newer(&manifest.version)?;
    let staged = folder.join(DB);
    build(&staged, &from, &secrets.unwrap_or_default())?;

    let own = crate::recorders::instance_id(store);
    let same = manifest.installation == own || store.setting("restoredFrom").is_some_and(|from| from == manifest.installation);
    let locked = if same {
        0
    } else {
        let db = Connection::open(&staged).map_err(sql)?;
        setting(&db, "shiftLocked").map_err(sql)?.and_then(|json| serde_json::from_str::<Vec<Value>>(&json).ok()).map_or(0, |list| list.len() as u64)
    };
    let comes_back = |table: &str| TABLES.iter().any(|(name, policy)| *name == table && *policy != Policy::Stays);
    let mut now = BTreeMap::new();
    for (table, policy) in TABLES {
        if *policy != Policy::Stays {
            now.insert(table.to_string(), store.rows(table));
        }
    }
    let same_server = same_system(&manifest, here, &server(store));
    Ok(Staged {
        id: Uuid::new_v4().to_string(),
        name: name.into(),
        created: manifest.created,
        version: manifest.version,
        same,
        same_server,
        server: manifest.server,
        site: manifest.site,
        counts: manifest.counts.into_iter().filter(|(table, _)| comes_back(table)).collect(),
        now,
        parts,
        secrets_missing: manifest.secrets_missing,
        locked,
        installation: manifest.installation,
    })
}

/// SQLite's defences for a database out of a file.
fn defend(db: &mut Connection) -> rusqlite::Result<()> {
    db.set_db_config(DbConfig::SQLITE_DBCONFIG_DEFENSIVE, true)?;
    db.set_db_config(DbConfig::SQLITE_DBCONFIG_TRUSTED_SCHEMA, false)?;
    db.set_limit(Limit::SQLITE_LIMIT_LENGTH, VALUE_AT_MOST)?;
    db.set_limit(Limit::SQLITE_LIMIT_SQL_LENGTH, 100_000)?;
    db.set_limit(Limit::SQLITE_LIMIT_COLUMN, 100)?;
    db.set_limit(Limit::SQLITE_LIMIT_ATTACHED, 0)?;
    db.pragma_update(None, "query_only", true)?;
    let until = Instant::now() + READ_WITHIN;
    db.progress_handler(1000, Some(move || Instant::now() > until))
}

fn open_defended(path: &Path) -> Result<Connection, String> {
    let mut db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX).map_err(|_| file::DAMAGED)?;
    defend(&mut db).map_err(|_| file::DAMAGED)?;
    let said: String = db.query_row("PRAGMA quick_check", [], |r| r.get(0)).map_err(|_| file::DAMAGED)?;
    if said != "ok" {
        return Err(file::DAMAGED.into());
    }
    Ok(db)
}

/// A database of the service's own at `staged`, with the known rows of `from` and the secrets sealed anew.
fn build(staged: &Path, from: &Path, secrets: &[SecretAt]) -> Result<(), String> {
    drop(Store::open(staged)?);
    let to = Connection::open(staged).map_err(sql)?;
    // One file, without a write-ahead log beside it: it is renamed into place.
    let mode: String = to.query_row("PRAGMA journal_mode=DELETE", [], |r| r.get(0)).map_err(sql)?;
    if mode != "delete" {
        return Err("The database of the restore could not be made.".into());
    }
    let from = open_defended(from)?;
    let tx = to.unchecked_transaction().map_err(sql)?;
    for (table, policy) in TABLES {
        if *policy != Policy::Stays {
            copy_table(&from, &tx, table)?;
        }
    }
    raise_counters(&from, &tx)?;
    copy_settings(&from, &tx)?;
    let until = Instant::now() + READ_WITHIN;
    for secret in secrets {
        if Instant::now() > until {
            return Err("The backup takes too long to read.".into());
        }
        put_back(&tx, secret)?;
    }
    tx.commit().map_err(sql)
}

/// The rows of a table, by the columns both have.
fn copy_table(from: &Connection, to: &Connection, table: &str) -> Result<(), String> {
    let damaged = |_: rusqlite::Error| file::DAMAGED.to_string();
    if !is_table(from, table).map_err(damaged)? || !is_table(to, table).map_err(sql)? {
        return Ok(()); // an older backup does not have it
    }
    let theirs = columns(from, "main", table).map_err(damaged)?;
    let shared: Vec<String> = columns(to, "main", table).map_err(sql)?.into_iter().filter(|c| theirs.contains(c)).collect();
    if shared.is_empty() {
        return Err(file::DAMAGED.into());
    }
    // The names are those of our own database.
    let list = shared.join(", ");
    let places = (1..=shared.len()).map(|n| format!("?{n}")).collect::<Vec<_>>().join(", ");
    let insert = format!("INSERT OR REPLACE INTO {table}({list}) VALUES({places})");
    let mut query = from.prepare(&format!("SELECT {list} FROM {table}")).map_err(damaged)?;
    let mut rows = query.query([]).map_err(damaged)?;
    while let Some(row) = rows.next().map_err(damaged)? {
        let values = (0..shared.len()).map(|i| row.get::<_, Sql>(i)).collect::<rusqlite::Result<Vec<_>>>().map_err(damaged)?;
        let json = shared.iter().zip(&values).find(|(name, _)| *name == "json").map(|(_, value)| value);
        if json.is_some_and(|v| matches!(v, Sql::Text(text) if text.len() > JSON_AT_MOST)) {
            return Err(file::DAMAGED.into());
        }
        // The service that made the backup could not read this row either and went on without it (store.rs).
        if json.is_some_and(|v| !matches!(v, Sql::Text(text) if serde_json::from_str::<Value>(text).is_ok())) {
            crate::warn!("a row of the backup cannot be read and is left out table={table}");
            continue;
        }
        to.execute(&insert, params_from_iter(values)).map_err(damaged)?;
    }
    Ok(())
}

/// An id a table counts (AUTOINCREMENT) is never used again, also that of a row deleted before the backup was made.
fn raise_counters(from: &Connection, to: &Connection) -> Result<(), String> {
    let damaged = |_: rusqlite::Error| file::DAMAGED.to_string();
    if !is_table(from, "sqlite_sequence").map_err(damaged)? {
        return Ok(());
    }
    for (table, policy) in TABLES {
        if *policy == Policy::Stays {
            continue;
        }
        let theirs: Option<i64> = from.query_row("SELECT max(seq) FROM sqlite_sequence WHERE name = ?1", params![table], |r| r.get(0)).map_err(damaged)?;
        let Some(theirs) = theirs else { continue };
        raise_counter(to, table, theirs).map_err(sql)?;
    }
    Ok(())
}

fn raise_counter(db: &Connection, table: &str, seq: i64) -> rusqlite::Result<()> {
    if db.execute("UPDATE main.sqlite_sequence SET seq = max(seq, ?2) WHERE name = ?1", params![table, seq])? == 0 {
        db.execute("INSERT INTO main.sqlite_sequence(name, seq) VALUES(?1, ?2)", params![table, seq])?;
    }
    Ok(())
}

fn copy_settings(from: &Connection, to: &Connection) -> Result<(), String> {
    let damaged = |_: rusqlite::Error| file::DAMAGED.to_string();
    if !is_table(from, "settings").map_err(damaged)? {
        return Err(file::DAMAGED.into());
    }
    let mut query = from.prepare("SELECT key, value FROM settings").map_err(damaged)?;
    let mut rows = query.query([]).map_err(damaged)?;
    while let Some(row) = rows.next().map_err(damaged)? {
        let (key, value): (String, String) = (row.get(0).map_err(damaged)?, row.get(1).map_err(damaged)?);
        if value.len() > JSON_AT_MOST {
            return Err(file::DAMAGED.into());
        }
        if key_policy(&key) != Policy::Stays {
            set(to, &key, &value).map_err(sql)?;
        }
    }
    Ok(())
}

/// Seals a secret for this computer at its place.
fn put_back(db: &Connection, secret: &SecretAt) -> Result<(), String> {
    let sealed = seal(&secret.plain)?;
    if secret.table == "settings" {
        if key_policy(&secret.id) == Policy::Stays {
            return Ok(());
        }
        if secret.pointer.is_empty() {
            return set(db, &secret.id, &format!("{FOR_ACCOUNT}{sealed}")).map_err(sql);
        }
        let json = setting(db, &secret.id).map_err(sql)?.ok_or(file::DAMAGED)?;
        return set(db, &secret.id, &placed(&json, &secret.pointer, sealed)?).map_err(sql);
    }
    // Only a name of our own list goes into a statement.
    let (table, _) = TABLES.iter().find(|(name, policy)| *name == secret.table && *policy != Policy::Stays).ok_or(file::DAMAGED)?;
    let json: String = db.query_row(&format!("SELECT json FROM {table} WHERE id = ?1"), params![secret.id], |r| r.get(0)).map_err(|_| file::DAMAGED)?;
    db.execute(&format!("UPDATE {table} SET json = ?2 WHERE id = ?1"), params![secret.id, placed(&json, &secret.pointer, sealed)?]).map_err(sql)?;
    Ok(())
}

fn placed(json: &str, pointer: &str, sealed: String) -> Result<String, String> {
    let mut value: Value = serde_json::from_str(json).map_err(|_| file::DAMAGED)?;
    let object = value.pointer_mut(pointer).and_then(Value::as_object_mut).ok_or(file::DAMAGED)?;
    object.insert("sealed".into(), sealed.into());
    object.insert("set".into(), true.into());
    Ok(value.to_string())
}

// ---------- confirming

/// `restore\ready.json`, the mark that the next start has something to do.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Ready {
    id: String,
    created: String,
    version: String,
    by: String,
    same: bool,
    installation: String,
}

/// Whether a restore waits for the next start.
pub fn waiting(data: &Path) -> bool {
    data.join(RESTORE).join(READY).is_file()
}

/// Takes the staged database into the next start. On another installation rules and connectors come switched off
/// unless `switch_on`: the old computer may still run them.
pub fn confirm(data: &Path, staged: &Staged, switch_on: bool, who: &str) -> Result<(), String> {
    let restore = data.join(RESTORE);
    let database = restore.join("staged").join(DB);
    if !database.is_file() {
        return Err("The backup is no longer there. Choose it again.".into());
    }
    if !staged.same && !switch_on {
        let db = Connection::open(&database).map_err(sql)?;
        for table in ["xrules", "connectors"] {
            db.execute(&format!("UPDATE {table} SET json = json_set(json, '$.enabled', json('false'))"), []).map_err(sql)?;
        }
    }
    let ready = Ready { id: Uuid::new_v4().to_string(), created: staged.created.clone(), version: staged.version.clone(), by: who.into(), same: staged.same, installation: staged.installation.clone() };
    let part = restore.join("ready.json.part");
    let mut file = File::create(&part).map_err(disk)?;
    file.write_all(&serde_json::to_vec(&ready).map_err(|e| e.to_string())?).map_err(disk)?;
    file.sync_all().map_err(disk)?;
    drop(file);
    std::fs::rename(&part, restore.join(READY)).map_err(disk)
}

// ---------- the start

/// How a restore ended, for Activity.
pub struct Finished {
    pub ok: bool,
    pub who: String,
    pub said: String,
}

/// Puts a confirmed restore in place, before anything reads the database. Each point where this can be cut off is
/// taken up by the next start: the database is the old one or the new one, never none. An error means that this start
/// must not go on, since the service would begin with an empty database, or restore weeks later; the next one tries again.
pub fn finish_restore(data: &Path) -> Result<Option<Finished>, String> {
    let restore = data.join(RESTORE);
    let text = match std::fs::read(restore.join(READY)) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        read => read.map_err(|e| format!("A restore waits and its note cannot be read: {e}"))?,
    };
    let ready: Option<Ready> = serde_json::from_slice(&text).ok();
    let done = match &ready {
        Some(ready) => swap(data, ready),
        None => Err("The note of the restore cannot be read.".into()),
    };
    if done.is_err() {
        // Without a database of its own the service would start empty.
        let (current, before) = (data.join(DB), data.join(BEFORE));
        if !current.is_file() && before.is_file() {
            drop_side_files(&current);
            moved(&before, &current).map_err(|e| format!("The database from before the restore could not be put back, it is {BEFORE}: {e}"))?;
        }
    }
    // The mark first: a start that is cut off while the folder goes has nothing left to do.
    drop_file(&restore.join(READY));
    drop_folder(&restore);
    let who = ready.as_ref().map(|r| r.by.clone()).unwrap_or_default();
    Ok(Some(match (done, ready) {
        (Ok(()), Some(ready)) => Finished { ok: true, who, said: format!("backup of {} (version {}), {}", ready.created, ready.version, if ready.same { "of this installation" } else { "of another installation" }) },
        (Err(said), _) => Finished { ok: false, who, said },
        (Ok(()), None) => Finished { ok: false, who, said: "The note of the restore cannot be read.".into() },
    }))
}

fn swap(data: &Path, ready: &Ready) -> Result<(), String> {
    let restore = data.join(RESTORE);
    let staged = restore.join("staged").join(DB);
    let (current, before) = (data.join(DB), data.join(BEFORE));
    if staged.is_file() {
        merge(&staged, current.is_file().then_some(current.as_path()), ready)?;
        if current.is_file() {
            fold(&current)?;
            drop_database(&before);
            moved(&current, &before).map_err(disk)?;
            // Its age is counted from now: the time of its last write may be long ago.
            if let Err(e) = File::options().write(true).open(&before).and_then(|f| f.set_modified(SystemTime::now())) {
                crate::warn!("the database from before the restore keeps its time {}", crate::log::kv("said", &e.to_string()));
            }
        }
        drop_side_files(&current);
        moved(&staged, &current).map_err(disk)?;
    } else {
        // Already in place when the start was cut off after the change, else there is nothing to restore.
        let done = current.is_file() && Connection::open(&current).and_then(|db| setting(&db, MERGED)).map_err(sql)?.is_some_and(|id| id == ready.id);
        if !done {
            return Err("The restored database is no longer there.".into());
        }
    }
    let others = [(file::MODEL, data.join("objecttools").join(file::MODEL)), (file::MAP, data.join("tiles").join(file::MAP))];
    // The earlier file is kept beside the new one until all are in place: a model goes with its database.
    let aside = |to: &Path| beside(to, ".before-restore");
    let mut placed: Vec<&PathBuf> = vec![];
    for (name, to) in &others {
        let from = restore.join("staged").join(name);
        if !from.is_file() {
            continue;
        }
        let done = to.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| {
            if to.is_file() {
                drop_side_files(to);
                moved(to, &aside(to))?;
            }
            moved(&from, to)
        });
        let Err(e) = done else {
            placed.push(to);
            continue;
        };
        for (_, to) in &others {
            if aside(to).is_file() {
                if let Err(e) = moved(&aside(to), to) {
                    crate::error!("a file from before the restore could not be put back {} {}", crate::log::kv("file", &aside(to).to_string_lossy()), crate::log::kv("said", &e.to_string()));
                }
            } else if placed.contains(&to) {
                drop_file(to);
            }
        }
        // The earlier database goes on.
        if before.is_file() {
            drop_database(&current);
            moved(&before, &current).map_err(disk)?;
        }
        return Err(format!("{name} could not be put in place: {e}"));
    }
    others.iter().for_each(|(_, to)| drop_file(&aside(to)));
    Ok(())
}

/// The write-ahead log of the current database into its file, so that the file alone is moved.
fn fold(current: &Path) -> Result<(), String> {
    let db = Connection::open(current).map_err(sql)?;
    let busy: i64 = db.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| r.get(0)).map_err(sql)?;
    if busy != 0 {
        return Err("The current database is in use by another program.".into());
    }
    Ok(())
}

/// Takes into the staged database what stays of the current one, in one transaction.
fn merge(staged: &Path, current: Option<&Path>, ready: &Ready) -> Result<(), String> {
    let db = Connection::open(staged).map_err(sql)?;
    let said: String = db.query_row("PRAGMA quick_check", [], |r| r.get(0)).map_err(sql)?;
    if said != "ok" {
        return Err("The restored database is damaged.".into());
    }
    if setting(&db, MERGED).map_err(sql)?.is_some_and(|id| id == ready.id) {
        return Ok(());
    }
    if let Some(current) = current {
        db.execute("ATTACH DATABASE ?1 AS cur", params![current.to_string_lossy()]).map_err(sql)?;
    }
    let tx = db.unchecked_transaction().map_err(sql)?;
    if current.is_some() {
        take_current(&tx, ready.same).map_err(sql)?;
    }
    if !ready.same {
        set(&tx, "restoredFrom", &ready.installation).map_err(sql)?;
    }
    set(&tx, MERGED, &ready.id).map_err(sql)?;
    tx.commit().map_err(sql)
}

fn take_current(db: &Connection, same: bool) -> rusqlite::Result<()> {
    let has = |table: &str| db.query_row("SELECT count(*) FROM cur.sqlite_schema WHERE type = 'table' AND name = ?1", params![table], |r| r.get::<_, i64>(0)).map(|n| n > 0);
    for (table, policy) in TABLES {
        if !(*policy == Policy::Stays || (*policy == Policy::New && same)) || !has(table)? {
            continue;
        }
        if !is_table(db, table)? {
            db.execute(&format!("CREATE TABLE main.{table} AS SELECT * FROM cur.{table}"), [])?;
            continue;
        }
        let theirs = columns(db, "cur", table)?;
        let list = columns(db, "main", table)?.into_iter().filter(|c| theirs.contains(c)).collect::<Vec<_>>().join(", ");
        db.execute(&format!("DELETE FROM main.{table}"), [])?;
        db.execute(&format!("INSERT INTO main.{table}({list}) SELECT {list} FROM cur.{table}"), [])?;
    }
    // Nor is an id that was given here since the backup was made.
    if same && has("sqlite_sequence")? && is_table(db, "sqlite_sequence")? {
        for (table, _) in TABLES {
            let here: Option<i64> = db.query_row("SELECT max(seq) FROM cur.sqlite_sequence WHERE name = ?1", params![table], |r| r.get(0))?;
            if let Some(here) = here {
                raise_counter(db, table, here)?;
            }
        }
    }
    let keys = |schema: &str| -> rusqlite::Result<Vec<String>> {
        let mut q = db.prepare(&format!("SELECT key FROM {schema}.settings"))?;
        let keys = q.query_map([], |r| r.get(0))?.collect();
        keys
    };
    let stays = |key: &str| key_policy(key) == Policy::Stays || (same && key_policy(key) == Policy::New);
    let report = |schema: &str| db.query_row(&format!("SELECT value FROM {schema}.settings WHERE key = 'report'"), [], |r| r.get::<_, String>(0)).optional();
    let folder = report("cur")?.and_then(|json| serde_json::from_str::<Value>(&json).ok()).and_then(|v| v["folder"].as_str().map(String::from)).unwrap_or_default();
    for key in keys("main")?.iter().filter(|k| stays(k)) {
        db.execute("DELETE FROM main.settings WHERE key = ?1", params![key])?;
    }
    for key in keys("cur")?.iter().filter(|k| stays(k)) {
        db.execute("INSERT OR REPLACE INTO main.settings(key, value) SELECT key, value FROM cur.settings WHERE key = ?1", params![key])?;
    }
    // The folder of the reports is one of this computer.
    let restored = report("main")?;
    if restored.is_some() || !folder.is_empty() {
        let mut settings = restored.and_then(|json| serde_json::from_str::<Value>(&json).ok()).filter(Value::is_object).unwrap_or_else(|| serde_json::json!({}));
        settings["folder"] = folder.into();
        db.execute("INSERT OR REPLACE INTO main.settings(key, value) VALUES('report', ?1)", params![settings.to_string()])?;
    }
    Ok(())
}

// ---------- automatic backups

/// The setting `backup`.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Auto {
    pub on: bool,
    /// "HH:MM".
    pub time: String,
    /// Empty: `backups` in the data folder.
    pub folder: String,
    /// Sealed, with the mark of `store.rs`.
    pub password: String,
}

/// The setting `backup.last`.
#[derive(Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Last {
    pub at: String,
    pub ok: bool,
    pub said: String,
    /// The day of the last backup that was made.
    pub day: String,
    /// The day whose failure Activity has.
    pub failed_day: String,
}

impl Auto {
    pub fn read(store: &Store) -> Auto {
        store.setting("backup").and_then(|json| serde_json::from_str(&json).ok()).unwrap_or_default()
    }

    /// The password in plain text, when one is stored and this account can read it.
    pub fn plain_password(&self) -> Option<Zeroizing<String>> {
        unseal(self.password.strip_prefix(FOR_ACCOUNT)?).map(Zeroizing::new)
    }

    pub fn set_password(&mut self, plain: &str) -> Result<(), String> {
        self.password = format!("{FOR_ACCOUNT}{}", seal(plain)?);
        Ok(())
    }
}

impl Last {
    pub fn read(store: &Store) -> Option<Last> {
        store.setting("backup.last").and_then(|json| serde_json::from_str(&json).ok())
    }
}

pub fn default_folder(data: &Path) -> PathBuf {
    data.join("backups")
}

/// The folder of the automatic backups: on a drive of this computer, like that of the reports.
pub fn folder_of(data: &Path, folder: &str) -> Result<PathBuf, String> {
    if folder.trim().is_empty() {
        return Ok(default_folder(data));
    }
    crate::report::local_folder(folder).map_err(|_| r"Backups are written to a folder on a drive of this computer, like D:\Backups. A network share is not used.".into())
}

/// The day a backup made now is of: today once the time has come, until then yesterday.
fn due_day(now: DateTime<Local>, time: &str) -> String {
    let come = chrono::NaiveTime::parse_from_str(time, "%H:%M").is_ok_and(|time| now.time() >= time);
    (now.date_naive() - chrono::Duration::days(i64::from(!come))).to_string()
}

/// Once a day after its time, or as soon as the service runs again; after a failure again an hour later, also past
/// midnight. The first of all waits for its time.
pub fn auto_due(now: DateTime<Local>, auto: &Auto, last: Option<&Last>) -> bool {
    let today = now.date_naive().to_string();
    let due = due_day(now, &auto.time);
    // A day still to come is of a clock that was put back.
    let open = last.map_or(due == today, |l| l.day < due || l.day > today);
    if !auto.on || chrono::NaiveTime::parse_from_str(&auto.time, "%H:%M").is_err() || !open {
        return false;
    }
    let lately = last.filter(|l| !l.ok).and_then(|l| DateTime::parse_from_rfc3339(&l.at).ok()).is_some_and(|at| (0..RETRY_AFTER_S).contains(&(now.timestamp() - at.timestamp())));
    !lately
}

/// Whether `name` is one of the automatic backups of `prefix`.
fn ours(name: &str, prefix: &str) -> bool {
    let Some(stamp) = name.strip_prefix(prefix).and_then(|rest| rest.strip_suffix(EXTENSION)) else { return false };
    stamp.len() == 15 && stamp.bytes().enumerate().all(|(i, c)| if i == 8 { c == b'-' } else { c.is_ascii_digit() })
}

pub fn own_prefix(installation: &str) -> String {
    format!("OpenXClient-{}-", installation.chars().take(8).collect::<String>())
}

/// Removes what is beyond the newest of our own, and what a backup that was cut off left. Nothing else is touched.
pub fn keep_newest(folder: &Path, prefix: &str) {
    let Ok(entries) = std::fs::read_dir(folder) else { return };
    let mut made = vec![];
    for entry in entries.flatten() {
        let Ok(name) = entry.file_name().into_string() else { continue };
        if ours(&name, prefix) {
            made.push(name);
        } else if name.strip_suffix(".part").is_some_and(|whole| ours(whole, prefix)) {
            drop_file(&entry.path());
        }
    }
    made.sort_unstable_by(|a, b| b.cmp(a));
    for name in made.iter().skip(KEPT_OF_OUR_OWN) {
        drop_file(&folder.join(name));
    }
}

#[derive(Serialize)]
pub struct Listed {
    pub name: String,
    pub size: u64,
    pub at: String,
}

/// The backups in a folder, the newest first. Only a name out of this list is opened or deleted.
pub fn list(folder: &Path) -> Vec<Listed> {
    let Ok(entries) = std::fs::read_dir(folder) else { return vec![] };
    let mut all: Vec<(SystemTime, Listed)> = entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok().filter(|n| n.starts_with("OpenXClient-") && n.ends_with(EXTENSION))?;
            let of = entry.metadata().ok().filter(|m| m.is_file())?;
            let at = of.modified().ok()?;
            Some((at, Listed { name, size: of.len(), at: DateTime::<Utc>::from(at).to_rfc3339() }))
        })
        .collect();
    all.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.name.cmp(&a.1.name)));
    all.into_iter().take(LISTED_AT_MOST).map(|(_, file)| file).collect()
}

/// One automatic backup, with what is kept of how it went. Blocking.
pub fn run_auto(store: &Store, data: &Path, iterations: u32, progress: &Progress, now: DateTime<Local>, site: Option<Site>) {
    let auto = Auto::read(store);
    let mut last = Last::read(store).unwrap_or_default();
    let done = (|| -> Result<Made, String> {
        let password = auto.plain_password().ok_or("The password of the automatic backup cannot be read by the account the service runs as. Set it again.")?;
        let folder = folder_of(data, &auto.folder)?;
        crate::report::writable(&folder)?;
        let prefix = own_prefix(&crate::recorders::instance_id(store));
        keep_newest(&folder, &prefix); // what a cut off backup left takes room
        let to = folder.join(format!("{prefix}{}{EXTENSION}", now.format("%Y%m%d-%H%M%S")));
        let wanted = Wanted { password, tiles: false, by: String::new(), site };
        let made = make(store, data, &wanted, iterations, &to, progress)?;
        keep_newest(&folder, &prefix);
        Ok(made)
    })();
    last.at = now.to_rfc3339();
    let today = now.date_naive().to_string();
    match done {
        Ok(made) => {
            (last.ok, last.day) = (true, due_day(now, &auto.time));
            last.said = if made.missing == 0 { String::new() } else { missing_said(made.missing) };
            if made.missing > 0 {
                store.audit("", "Automatic backup", &last.said, false);
            }
            crate::info!("automatic backup made size={}", made.size);
        }
        Err(said) => {
            crate::warn!("the automatic backup failed {}", crate::log::kv("said", &said));
            if last.failed_day != today {
                store.audit("", "Automatic backup failed", &said, false);
                last.failed_day = today;
            }
            (last.ok, last.said) = (false, said);
        }
    }
    match serde_json::to_string(&last) {
        Ok(json) => store.set_setting("backup.last", &json),
        Err(e) => crate::warn!("how the automatic backup went could not be written down {}", crate::log::kv("said", &e.to_string())),
    }
}

pub fn missing_said(missing: u32) -> String {
    format!("{} could not be read and {} not in the backup", crate::models::counted(missing as usize, "secret"), if missing == 1 { "is" } else { "are" })
}

// ---------- what the running service holds

/// That the service is to end so that Windows starts it again.
#[derive(Default)]
pub struct Restart {
    pub asked: AtomicBool,
    pub now: Notify,
}

/// A backup made by hand that waits for its download.
pub struct Waiting {
    pub id: String,
    pub name: String,
    pub path: PathBuf,
    pub size: u64,
    /// Secrets that are not in it.
    pub missing: u32,
    pub at: Instant,
}

#[derive(Default)]
pub struct State {
    pub job: Option<(&'static str, Arc<Progress>)>,
    pub uploading: bool,
    /// The last job by hand that failed, and why.
    pub failed: Option<(&'static str, String)>,
    /// How the restore of this start ended.
    pub restored: Option<(bool, String)>,
    pub made: Option<Waiting>,
    /// The name of the uploaded file, and when it came.
    pub upload: Option<(String, Instant)>,
    pub staged: Option<(Staged, Instant)>,
}

pub struct Backups {
    pub data: PathBuf,
    pub iterations: u32,
    state: Mutex<State>,
}

/// The one job, or the one upload: dropped, however it ends, the next may begin.
pub struct Busy {
    of: Arc<Backups>,
    pub progress: Arc<Progress>,
}

impl Drop for Busy {
    fn drop(&mut self) {
        let mut state = self.of.state();
        state.job = None;
        state.uploading = false;
    }
}

impl Backups {
    /// Of the data folder `data`. What an earlier run left is removed, a confirmed restore aside.
    pub fn new(data: &Path) -> Backups {
        drop_folder(&data.join(WORK));
        if !waiting(data) {
            drop_folder(&data.join(RESTORE));
        }
        Backups { data: data.to_path_buf(), iterations: file::ITERATIONS, state: Mutex::new(State::default()) }
    }

    pub fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Takes the place of the one job (`what`), or of the upload (none). Refused while another has it.
    pub fn begin(self: &Arc<Self>, what: Option<&'static str>) -> Option<Busy> {
        let mut state = self.state();
        if state.job.is_some() || state.uploading {
            return None;
        }
        let progress = Arc::new(Progress::default());
        match what {
            Some(what) => state.job = Some((what, progress.clone())),
            None => state.uploading = true,
        }
        drop(state);
        Some(Busy { of: self.clone(), progress })
    }

    pub fn upload_path(&self) -> PathBuf {
        self.data.join(RESTORE).join(UPLOAD)
    }

    pub fn work_folder(&self) -> PathBuf {
        self.data.join(WORK)
    }

    /// Forgets the upload and the stage, and the files of both.
    pub fn forget(&self) {
        let mut state = self.state();
        (state.upload, state.staged) = (None, None);
        remove_stage(&self.data);
        drop_file(&self.upload_path());
        drop_file(&beside(&self.upload_path(), ".part"));
    }

    /// What has waited long enough goes: the made file, the upload with its stage, the database from before a restore.
    pub fn tidy(&self, now: Instant, clock: SystemTime) {
        let expired = {
            let mut state = self.state();
            if state.made.as_ref().is_some_and(|m| now.saturating_duration_since(m.at) >= MADE_FOR) {
                if let Some(made) = state.made.take() {
                    drop_file(&made.path);
                }
            }
            let newest = state.staged.as_ref().map(|s| s.1).into_iter().chain(state.upload.as_ref().map(|u| u.1)).max();
            state.job.is_none() && !state.uploading && newest.is_some_and(|at| now.saturating_duration_since(at) >= STAGE_FOR)
        };
        if expired && !waiting(&self.data) {
            self.forget();
        }
        let before = self.data.join(BEFORE);
        let old = std::fs::metadata(&before).and_then(|m| m.modified()).ok().and_then(|at| clock.duration_since(at).ok()).is_some_and(|age| age >= OLD_DATABASE_FOR);
        if old {
            drop_database(&before);
            crate::info!("the database from before a restore was removed after 30 days");
        }
    }
}

/// Once a minute: tidies, and makes the automatic backup when it is due.
pub async fn run(app: Arc<AppState>) {
    loop {
        tokio::time::sleep(Duration::from_secs(60)).await;
        let backups = app.backups.clone();
        let store = app.store.clone();
        let due = tokio::task::spawn_blocking(move || {
            backups.tidy(Instant::now(), SystemTime::now());
            auto_due(Local::now(), &Auto::read(&store), Last::read(&store).as_ref())
        })
        .await;
        match due {
            Ok(true) => {}
            Ok(false) => continue,
            Err(e) => {
                crate::error!("the backup could not be looked after {}", crate::log::kv("said", &e.to_string()));
                continue;
            }
        }
        // While somebody makes or checks one by hand, the daily one waits.
        let Some(busy) = app.backups.begin(Some("backup")) else { continue };
        let site = site(&app).await;
        let job = app.clone();
        let made = tokio::task::spawn_blocking(move || {
            job.points.persist();
            run_auto(&job.store, &job.backups.data, job.backups.iterations, &busy.progress, Local::now(), site);
        })
        .await;
        if let Err(e) = made {
            crate::error!("the automatic backup stopped unexpectedly {}", crate::log::kv("said", &e.to_string()));
        }
    }
}

#[cfg(test)]
mod tests;

//! Statistics over time: what the service learns anyway (Milestone's answers, the recording servers and their
//! cameras, its own work) written down every 30 s into a database of its own, `statistics.db` beside
//! `openxclient.db`, so that an administrator can look back at it on the page Statistics.
//!
//! Every figure is a series under a key ("ms.answer", "rs:<id>.in", "cam:<id>.fps"). A series is written at three
//! finenesses at once: every 30 s (kept 7 days; not for the series of single cameras, which would be the bulk), as
//! 5-minute and as hourly aggregates (average with lowest and highest, or a histogram of answer times). States
//! (a recording server connected, on failover or not connected; a camera online or offline) are written when they
//! change. The points of 30 s are written with each sample; the 5-minute and hourly point that runs is kept in
//! memory and written when its five minutes are over, so a hard end of the service loses at most those. The file has an upper end (`maxMb` of the setting `statistics`, 1 GB by default): the oldest go first.
//! While statistics are kept the system status is read all the time, not only while somebody looks at it, and every
//! enabled camera is asked once an hour how far back its recordings reach (`Spans`).
//! The store of series (`Statistics`) also keeps the history of data points, as an instance of its own with its
//! own file and `Keeping` (`datastore.rs`).

use std::collections::hash_map::Entry;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicI64, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};

use crate::api::AppState;
use crate::sysstatus::CamState;

/// Seconds between two samples.
pub const EVERY: i64 = 30;
/// The 30-s points are kept this long, the 5-minute ones this long; hourly ones until the file is full.
pub const FINE_FOR: i64 = 7 * 86400;
pub const MIDDLE_FOR: i64 = 30 * 86400;
pub const DEFAULT_MB: u64 = 1024;
pub const MB_LEAST: u64 = 100;
pub const MB_MOST: u64 = 100 * 1024;
/// Rows of points one step of `forget` deletes at most.
const FORGET_ROWS: i64 = 50_000;
/// Free pages one step of `forget` gives back at most.
const FORGET_PAGES: u32 = 2000;
/// Kinds of Milestone requests kept apart in one window; more are not counted by kind.
const RECORDERS_AT_MOST: usize = 500;
/// The failover servers are read this often, to know which recording server one stands in for.
const FAILOVER_EVERY: Duration = Duration::from_secs(300);
const PRUNE_EVERY: Duration = Duration::from_secs(600);
/// A reading answers at most about this many points per line.
const POINTS: i64 = 720;
/// A range of the page is at most this long.
pub const RANGE_MOST: i64 = 366 * 86400;
/// A reading of many cameras takes at most this many ids.
pub const IDS_MOST: usize = 300;
/// Points of all cameras of such a reading together: 300 cameras have 300 each, up to 125 have all of `POINTS`.
const EACH_VALUES: i64 = 90_000;
/// Outages of all cameras of such a reading together: of 300 cameras the newest 100 each.
const EACH_OUTAGES: usize = 30_000;
/// What a reading of many cameras can be of.
const EACH: [&str; 5] = ["outages", "bps", "fps", "used", "span"];
/// Cameras of such a reading that are a row of their own at most: the page shows 24 rows.
const ONE_MOST: usize = 24;

// ---------- answer times as a histogram

/// Upper ends of the buckets of an answer time in ms; the last bucket is everything above.
const BOUNDS: [u32; 23] = [1, 2, 3, 5, 7, 10, 15, 20, 30, 50, 70, 100, 150, 200, 300, 500, 700, 1000, 1500, 2000, 3000, 5000, 10000];
const BUCKETS: usize = BOUNDS.len() + 1;

/// Answer times as counts per bucket, with the failures and the slowest: two of them add up exactly, so a range of
/// any length has its median and 95th percentile without keeping every request.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Hist {
    counts: [u32; BUCKETS],
    failed: u32,
    max: u32,
}

impl Hist {
    pub fn add(&mut self, ms: u64, ok: bool) {
        let ms = u32::try_from(ms).unwrap_or(u32::MAX);
        let at = BOUNDS.iter().position(|b| ms <= *b).unwrap_or(BOUNDS.len());
        self.counts[at] = self.counts[at].saturating_add(1);
        if !ok {
            self.failed = self.failed.saturating_add(1);
        }
        self.max = self.max.max(ms);
    }

    pub fn merge(&mut self, other: &Hist) {
        self.counts.iter_mut().zip(other.counts).for_each(|(a, b)| *a = a.saturating_add(b));
        self.failed = self.failed.saturating_add(other.failed);
        self.max = self.max.max(other.max);
    }

    pub fn total(&self) -> u64 {
        self.counts.iter().map(|c| u64::from(*c)).sum()
    }

    /// The time within which `q` of the answers came, read off the buckets (straight within one).
    pub fn quantile(&self, q: f64) -> Option<f64> {
        let total = self.total();
        if total == 0 {
            return None;
        }
        let want = q.clamp(0.0, 1.0) * total as f64;
        let mut seen = 0.0;
        for (at, count) in self.counts.iter().enumerate() {
            let count = f64::from(*count);
            if count > 0.0 && seen + count >= want {
                let low = if at == 0 { 0.0 } else { f64::from(BOUNDS[at - 1]) };
                let high = BOUNDS.get(at).map_or(f64::from(self.max), |b| f64::from(*b)).min(f64::from(self.max)).max(low);
                return Some(low + (high - low) * ((want - seen) / count).clamp(0.0, 1.0));
            }
            seen += count;
        }
        Some(f64::from(self.max))
    }

    fn bytes(&self) -> Vec<u8> {
        self.counts.iter().chain([&self.failed, &self.max]).flat_map(|n| n.to_le_bytes()).collect()
    }

    fn from_bytes(b: &[u8]) -> Option<Hist> {
        if b.len() != (BUCKETS + 2) * 4 {
            return None;
        }
        let n: Vec<u32> = b.as_chunks::<4>().0.iter().map(|c| u32::from_le_bytes(*c)).collect();
        let mut counts = [0u32; BUCKETS];
        counts.copy_from_slice(&n[..BUCKETS]);
        Some(Hist { counts, failed: n[BUCKETS], max: n[BUCKETS + 1] })
    }
}

// ---------- what the rest of the service tells, between two samples

#[derive(Default)]
struct Window {
    milestone: Hist,
    wait_most: u64,
    recorders: HashMap<String, Hist>,
    routes: Hist,
}

static WINDOW: LazyLock<Mutex<Window>> = LazyLock::new(Mutex::default);
static WARNINGS: AtomicU64 = AtomicU64::new(0);
static ERRORS: AtomicU64 = AtomicU64::new(0);
static SENT: AtomicU64 = AtomicU64::new(0);

fn window() -> std::sync::MutexGuard<'static, Window> {
    WINDOW.lock().unwrap_or_else(|e| e.into_inner())
}

/// One request to Milestone: how long it took and waited for a slot. Not by kind of request (owner's decision,
/// 2026-12-18: nobody needs that depth).
pub fn milestone_call(ms: u64, waited: u64, ok: bool) {
    let mut w = window();
    w.milestone.add(ms, ok);
    w.wait_most = w.wait_most.max(waited);
}

/// One call of the status service of a recording server.
pub fn recorder_call(id: &str, ms: u64, ok: bool) {
    let mut w = window();
    let id = id.to_lowercase();
    if w.recorders.len() < RECORDERS_AT_MOST || w.recorders.contains_key(&id) {
        w.recorders.entry(id).or_default().add(ms, ok);
    }
}

/// One request of a page to this service (sockets are not counted: they last as long as they are open).
pub fn route(ms: u64, ok: bool) {
    window().routes.add(ms, ok);
}

/// A line of the log of this level. Atomic, not under a lock: whatever holds a lock may write a line.
pub fn logged(level: crate::log::Level) {
    match level {
        crate::log::Level::Warn => WARNINGS.fetch_add(1, Relaxed),
        crate::log::Level::Error => ERRORS.fetch_add(1, Relaxed),
        _ => 0,
    };
}

/// Bytes handed to a browser over a socket (live, recordings, PTZ, XVideo-Wall).
pub fn sent(bytes: u64) {
    SENT.fetch_add(bytes, Relaxed);
}

fn take() -> Window {
    std::mem::take(&mut *window())
}

// ---------- one sample

#[derive(Clone, Debug, PartialEq)]
pub enum Val {
    Gauge(f64),
    Hist(Hist),
}

/// One value of a series. `fine`: written as a point of the finest fineness.
#[derive(Debug, Clone)]
pub struct Point {
    pub key: String,
    pub label: String,
    pub fine: bool,
    /// Added to the 5-minute and hourly point of its series.
    pub sums: bool,
    pub val: Val,
}

#[derive(Debug, Default)]
pub struct Sample {
    pub points: Vec<Point>,
    /// Key, label and state of every recording server and camera there is: what is missing then is gone.
    pub states: Option<Vec<(String, String, String)>>,
}

impl Sample {
    fn gauge(&mut self, key: impl Into<String>, label: impl Into<String>, fine: bool, v: f64) {
        if v.is_finite() {
            self.points.push(Point { key: key.into(), label: label.into(), fine, sums: true, val: Val::Gauge(v) });
        }
    }

    fn hist(&mut self, key: impl Into<String>, label: impl Into<String>, fine: bool, h: Hist) {
        self.points.push(Point { key: key.into(), label: label.into(), fine, sums: true, val: Val::Hist(h) });
    }
}

// ---------- the settings

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    pub keep: bool,
    pub max_mb: u64,
}

impl Settings {
    pub fn read(store: &crate::store::Store) -> Settings {
        let v: Value = store.setting("statistics").and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null);
        Settings { keep: v["keep"].as_bool().unwrap_or(true), max_mb: v["maxMb"].as_u64().unwrap_or(DEFAULT_MB).clamp(MB_LEAST, MB_MOST) }
    }

    pub fn json(&self) -> Value {
        json!({ "keep": self.keep, "maxMb": self.max_mb })
    }
}

// ---------- the store

/// What an instance of the store keeps, and how it is named in the log.
#[derive(Clone, Copy, Debug)]
pub struct Keeping {
    /// As the log lines name it: "statistics", "data storage".
    pub name: &'static str,
    /// Seconds of the finest points: what `Point::fine` is written at. Less than 300.
    pub fine: i64,
    /// The finest points are kept this long, the 5-minute ones this long, in seconds.
    pub fine_for: i64,
    pub middle_for: i64,
    /// Everything older than this goes, in seconds; none: only the size ends it.
    pub all_for: Option<i64>,
}

/// Running aggregate of a 5-minute or hourly point: kept here while its five minutes run and written when they
/// are over (`settle`), so what a hard end of the service loses is at most those five minutes. It holds the
/// whole point, also what the file had of it (`stored`), so writing it replaces the row.
#[derive(Clone, Debug)]
struct Acc {
    t: i64,
    n: u32,
    sum: f64,
    lo: f64,
    hi: f64,
    /// The value written last.
    last: f64,
    hist: Hist,
    /// Answer times (`hist`), not a value.
    timed: bool,
    /// Holds a sample the file does not.
    unwritten: bool,
}

impl Acc {
    fn put(&self, c: &Connection, id: i64, res: i64) -> rusqlite::Result<()> {
        let mut q = c.prepare_cached(PUT)?;
        if self.timed {
            q.execute(params![id, res, self.t, self.hist.total() as f64, Option::<f64>::None, f64::from(self.hist.max), self.hist.bytes(), self.n, Option::<f64>::None])
        } else {
            q.execute(params![id, res, self.t, self.sum / f64::from(self.n.max(1)), self.lo, self.hi, Option::<Vec<u8>>::None, self.n, self.last])
        }
        .map(|_| ())
    }

    /// The point as `read_rows` reads it once it is written.
    fn row(&self) -> Row {
        let n = f64::from(self.n.max(1));
        if self.timed {
            let v = self.hist.total() as f64;
            Row { t: self.t, v, lo: v, hi: f64::from(self.hist.max), last: v, hist: Some(self.hist.clone()), n }
        } else {
            Row { t: self.t, v: self.sum / n, lo: self.lo, hi: self.hi, last: self.last, hist: None, n }
        }
    }
}

/// The id of a series is forgotten when no sample named it for this long, in seconds (cameras and streams that
/// come and go would add to the map for the whole run): the map holds what the samples of an hour held.
const SERIES_FOR: i64 = 3600;

/// The open file and what is not written of it yet.
struct Open {
    conn: Connection,
    /// The running 5-minute and hourly point of every series, by series id and fineness: at most two for each
    /// series a sample of this hour named. Forgotten when its point is over (the first sample of the next five
    /// minutes), when statistics are no longer kept or the service ends (`write_running`), and with the file.
    acc: HashMap<(i64, i64), Acc>,
}

impl std::ops::Deref for Open {
    type Target = Connection;
    fn deref(&self) -> &Connection {
        &self.conn
    }
}

#[derive(Default)]
struct Db {
    conn: Option<Open>,
    /// Series by key: id, label and the time of the last sample that named it.
    ids: HashMap<String, (i64, String, i64)>,
    /// The five minutes of the last sample: when they change, the running points are written.
    five: Option<i64>,
    /// The last state written of every recording server and camera (read from the file at the first sample).
    states: HashMap<String, String>,
    states_read: bool,
    failed_said: bool,
}

pub struct Statistics {
    path: PathBuf,
    db: Mutex<Db>,
    keeping: Keeping,
    /// `Keeping::all_for` as it is now (`keep_for`); negative: only the size ends it.
    all_for: AtomicI64,
}

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS meta(key TEXT PRIMARY KEY, value TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS series(id INTEGER PRIMARY KEY, key TEXT NOT NULL UNIQUE, label TEXT NOT NULL DEFAULT '');
CREATE TABLE IF NOT EXISTS points(series INTEGER NOT NULL, res INTEGER NOT NULL, t INTEGER NOT NULL, v REAL, lo REAL, hi REAL, hist BLOB, n INTEGER, last REAL, PRIMARY KEY(series, res, t)) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS states(series INTEGER NOT NULL, t INTEGER NOT NULL, v TEXT NOT NULL, PRIMARY KEY(series, t)) WITHOUT ROWID;
";

/// One point of a series as it is kept.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Kept {
    /// Where the point begins, seconds since 1970.
    pub t: i64,
    /// The average of the values in it, the lowest, the highest and the one written last; of a point of the finest fineness all four are its value.
    pub avg: f64,
    pub lo: f64,
    pub hi: f64,
    pub last: f64,
    /// Values behind the point.
    pub n: f64,
}

/// Points one reading of `kept` answers at most: an upper end for the memory it takes, whatever the caller asks.
const KEPT_MOST: usize = 500_000;
/// Changes one reading of `changes` answers at most: each carries a text, so far fewer than points.
const CHANGES_MOST: usize = 50_000;

impl From<Row> for Kept {
    fn from(r: Row) -> Kept {
        Kept { t: r.t, avg: r.v, lo: r.lo, hi: r.hi, last: r.last, n: r.n }
    }
}

/// One point as read back.
#[derive(Clone, Debug)]
struct Row {
    t: i64,
    /// The average of the samples behind the point (or, of an answer time, how many requests).
    v: f64,
    lo: f64,
    hi: f64,
    /// The value written last into the point; `v` where the file has none.
    pub last: f64,
    hist: Option<Hist>,
    /// Samples behind the point: 1 for a point of 30 s.
    n: f64,
}

impl Row {
    /// What the samples behind the point add up to: a count per 30 s, over the whole point.
    fn total(&self) -> f64 {
        self.v * self.n
    }
}

impl Statistics {
    /// The statistics of the page Statistics.
    pub fn new(path: PathBuf) -> Statistics {
        Statistics::with(path, Keeping { name: "statistics", fine: EVERY, fine_for: FINE_FOR, middle_for: MIDDLE_FOR, all_for: None })
    }

    /// An instance with a file of its own.
    pub fn with(path: PathBuf, keeping: Keeping) -> Statistics {
        let all_for = AtomicI64::new(keeping.all_for.map_or(-1, |s| s.max(0)));
        Statistics { path, db: Mutex::new(Db::default()), keeping, all_for }
    }

    /// Changes how long everything is kept; the next `prune` goes by it.
    pub fn keep_for(&self, all_for: Option<i64>) {
        self.all_for.store(all_for.map_or(-1, |s| s.max(0)), Relaxed);
    }

    /// The part of `log::trouble` for this instance: one word, as a line of the log has it.
    fn log_part(&self) -> String {
        self.keeping.name.replace(' ', "")
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Db> {
        self.db.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The open database, opened (and made) at its first use. A failure is said once until it works again.
    fn open<'a>(&self, db: &'a mut Db) -> Option<&'a Open> {
        if db.conn.is_none() {
            let made = || -> rusqlite::Result<Connection> {
                let c = Connection::open(&self.path)?;
                // Before the first table: a file that gives back what was deleted.
                c.execute_batch("PRAGMA auto_vacuum=INCREMENTAL;")?;
                c.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL;")?;
                c.execute_batch(SCHEMA)?;
                // A file of a build before `n` (samples behind a point) or `last` (the value written last) was there.
                for (column, kind) in [("n", "INTEGER"), ("last", "REAL")] {
                    let has: bool = c.query_row("SELECT COUNT(*) FROM pragma_table_info('points') WHERE name = ?1", params![column], |r| r.get::<_, i64>(0))? > 0;
                    if !has {
                        c.execute_batch(&format!("ALTER TABLE points ADD COLUMN {column} {kind};"))?;
                    }
                }
                Ok(c)
            };
            match made() {
                Ok(c) => {
                    db.conn = Some(Open { conn: c, acc: HashMap::new() });
                    db.failed_said = false;
                }
                Err(e) if !db.failed_said => {
                    db.failed_said = true;
                    crate::error!("the {} cannot be kept {} {}", self.keeping.name, crate::log::kv("file", &self.path.display().to_string()), crate::log::kv("said", &e.to_string()));
                }
                Err(_) => {}
            }
        }
        db.conn.as_ref()
    }

    fn series_id(db: &mut Db, key: &str, label: &str, at: i64) -> rusqlite::Result<i64> {
        if let Some((id, known, seen)) = db.ids.get_mut(key) {
            if known == label {
                *seen = at;
                return Ok(*id);
            }
        }
        let Some(c) = db.conn.as_ref() else { return Err(rusqlite::Error::InvalidQuery) };
        c.execute("INSERT INTO series(key, label) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET label = excluded.label", params![key, label])?;
        let id: i64 = c.query_row("SELECT id FROM series WHERE key = ?1", params![key], |r| r.get(0))?;
        // The map only spares the file a question: a key forgotten (`SERIES_FOR`) is asked anew.
        db.ids.insert(key.to_string(), (id, label.to_string(), at));
        Ok(id)
    }

    /// Writes the running points that hold a sample the file does not, as one transaction.
    fn settle(o: &mut Open) -> rusqlite::Result<()> {
        if !o.acc.values().any(|a| a.unwritten) {
            return Ok(());
        }
        o.conn.execute_batch("BEGIN")?;
        let written = o.acc.iter().filter(|(_, a)| a.unwritten).try_for_each(|((id, res), a)| a.put(&o.conn, *id, *res));
        match written.and_then(|()| o.conn.execute_batch("COMMIT")) {
            Ok(()) => {
                o.acc.values_mut().for_each(|a| a.unwritten = false);
                Ok(())
            }
            Err(e) => {
                let _ = o.conn.execute_batch("ROLLBACK");
                Err(e)
            }
        }
    }

    /// Writes the running points and forgets them: when statistics are no longer kept and when the service ends.
    /// A point that goes on afterwards is read from the file again (`stored`).
    pub fn write_running(&self) {
        let mut db = self.lock();
        let Some(o) = db.conn.as_mut() else { return };
        match Self::settle(o) {
            Ok(()) => o.acc.clear(),
            Err(e) => crate::error!("the running {} were not written {}", self.keeping.name, crate::log::kv("said", &e.to_string())),
        }
    }

    /// Writes one sample taken at `at` (seconds since 1970, a multiple of the instance's fine seconds).
    pub fn write(&self, at: i64, sample: Sample) {
        let mut db = self.lock();
        if self.open(&mut db).is_none() {
            return;
        }
        let (name, part) = (self.keeping.name, self.log_part());
        if let Err(e) = Self::write_in(&mut db, self.keeping.fine, at, sample) {
            crate::log::trouble(&part, "write", &format!("{name} not written {}", crate::log::kv("said", &e.to_string())));
        } else {
            crate::log::recovered(&part, "write", &format!("{name} written"));
        }
    }

    fn write_in(db: &mut Db, fine: i64, at: i64, sample: Sample) -> rusqlite::Result<()> {
        let five = at - at.rem_euclid(300);
        if db.five != Some(five) {
            // Other five minutes than the last sample's (later, or earlier when the clock was set back): the
            // points that ran are written, each once, before anything of this sample; if that fails they stay
            // as they are and are tried with the next sample. Those of an hour that goes on stay in memory.
            if let Some(o) = db.conn.as_mut() {
                Self::settle(o)?;
                o.acc.retain(|(_, res), a| a.t == at - at.rem_euclid(*res));
            }
            db.ids.retain(|_, (_, _, seen)| (at - *seen).abs() < SERIES_FOR);
            db.five = Some(five);
        }
        db.conn.as_ref().map(|c| c.execute_batch("BEGIN")).transpose()?;
        let done = (|| -> rusqlite::Result<()> {
            if let Some(c) = db.conn.as_ref() {
                c.execute("INSERT OR IGNORE INTO meta(key, value) VALUES ('since', ?1)", params![at.to_string()])?;
            }
            for p in &sample.points {
                let id = Self::series_id(db, &p.key, &p.label, at)?;
                let Some(Open { conn: c, acc }) = db.conn.as_mut() else { break };
                if p.fine {
                    put(c, id, fine, at, &p.val)?;
                }
                if !p.sums {
                    continue;
                }
                for res in [300, 3600] {
                    let t = at - at.rem_euclid(res);
                    let a = match acc.entry((id, res)) {
                        Entry::Occupied(e) => e.into_mut(),
                        // A new point, or the first after a start: what is stored of it already counts too (its
                        // samples are added to these, its lowest and highest stay, answer times add up).
                        Entry::Vacant(e) => e.insert(stored(c, id, res, t)?),
                    };
                    a.n += 1;
                    match &p.val {
                        Val::Gauge(v) => {
                            a.sum += v;
                            a.lo = a.lo.min(*v);
                            a.hi = a.hi.max(*v);
                            a.last = *v;
                        }
                        Val::Hist(h) => {
                            a.hist.merge(h);
                            a.timed = true;
                        }
                    }
                    a.unwritten = true;
                }
            }
            if let Some(states) = &sample.states {
                if !db.states_read {
                    // What was there when the service stopped: a thing deleted meanwhile is gone from now on.
                    if let Some(c) = db.conn.as_ref() {
                        let mut q = c.prepare("SELECT s.key, s.id, s.label, st.v FROM states st JOIN series s ON s.id = st.series WHERE st.t = (SELECT MAX(t) FROM states WHERE series = st.series)")?;
                        let last: Vec<(String, i64, String, String)> = q.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?.collect::<rusqlite::Result<_>>()?;
                        for (key, id, label, v) in last {
                            if v != "gone" {
                                db.ids.insert(key.clone(), (id, label, at));
                                db.states.insert(key, v);
                            }
                        }
                    }
                    db.states_read = true;
                }
                let mut seen = HashSet::new();
                for (key, label, state) in states {
                    seen.insert(key.clone());
                    if db.states.get(key) != Some(state) {
                        let id = Self::series_id(db, key, label, at)?;
                        if let Some(c) = db.conn.as_ref() {
                            c.execute("INSERT OR REPLACE INTO states(series, t, v) VALUES (?1, ?2, ?3)", params![id, at, state])?;
                        }
                        db.states.insert(key.clone(), state.clone());
                    }
                }
                let gone: Vec<String> = db.states.keys().filter(|k| !seen.contains(*k)).cloned().collect();
                for key in gone {
                    db.states.remove(&key);
                    let Some(c) = db.conn.as_ref() else { break };
                    // Its id may be forgotten: a state that does not change names its series in no sample.
                    let id = match db.ids.get(&key) {
                        Some((id, _, _)) => Some(*id),
                        None => c.query_row("SELECT id FROM series WHERE key = ?1", params![key], |r| r.get::<_, i64>(0)).optional()?,
                    };
                    if let Some(id) = id {
                        c.execute("INSERT OR REPLACE INTO states(series, t, v) VALUES (?1, ?2, 'gone')", params![id, at])?;
                    }
                }
            }
            Ok(())
        })();
        let c = db.conn.as_ref();
        match done {
            Ok(()) => c.map(|c| c.execute_batch("COMMIT")).transpose().map(|_| ()),
            Err(e) => {
                let _ = c.map(|c| c.execute_batch("ROLLBACK"));
                // What is kept in memory may not be in the file now: the next sample writes every state anew.
                db.states.clear();
                db.states_read = false;
                db.ids.clear();
                Err(e)
            }
        }
    }

    /// Bytes the database holds (without the pages it has free), since when it holds them.
    pub fn usage(&self) -> (u64, Option<i64>) {
        let mut db = self.lock();
        if !self.path.exists() {
            return (0, None);
        }
        let Some(c) = self.open(&mut db) else { return (0, None) };
        (used(c), c.query_row("SELECT value FROM meta WHERE key = 'since'", [], |r| r.get::<_, String>(0)).optional().ok().flatten().and_then(|t| t.parse().ok()))
    }

    /// Makes the file larger by about `bytes`, for a test of what a size below it does.
    #[cfg(test)]
    pub(crate) fn pad(&self, bytes: usize) {
        let mut db = self.lock();
        let c = self.open(&mut db).unwrap();
        c.execute_batch("CREATE TABLE pad (b BLOB)").unwrap();
        c.execute("INSERT INTO pad VALUES (zeroblob(?1))", params![bytes as i64]).unwrap();
    }

    /// What is too old for its fineness goes, then the oldest of all while it is older than `all_for` or the file
    /// is over `max_bytes`.
    /// Each step is one transaction and lets the lock go after it, so that a sample or a reading waits for one
    /// step only, never for the whole work.
    pub fn prune(&self, now: i64, max_bytes: u64) {
        let Keeping { name, fine, fine_for, middle_for, .. } = self.keeping;
        // What is older than this goes whatever the size.
        let all_for = self.all_for.load(Relaxed);
        let old = (all_for >= 0).then(|| now.saturating_sub(all_for));
        // One step under the lock, in a transaction: `Ok(false)` when there is nothing more to do.
        let step = |work: &dyn Fn(&Connection) -> rusqlite::Result<bool>| -> rusqlite::Result<bool> {
            let mut db = self.lock();
            let Some(c) = self.open(&mut db) else { return Ok(false) };
            c.execute_batch("BEGIN")?;
            match work(c) {
                Ok(more) => c.execute_batch("COMMIT").map(|_| more),
                Err(e) => {
                    let _ = c.execute_batch("ROLLBACK");
                    Err(e)
                }
            }
        };
        let pruned = (|| -> rusqlite::Result<u32> {
            let ids: Vec<i64> = {
                let mut db = self.lock();
                let Some(c) = self.open(&mut db) else { return Ok(0) };
                let mut q = c.prepare("SELECT id FROM series")?;
                let ids = q.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
                ids
            };
            for part in ids.chunks(200) {
                step(&|c| {
                    for id in part {
                        c.execute("DELETE FROM points WHERE series = ?1 AND res = ?2 AND t < ?3", params![id, fine, now - fine_for])?;
                        c.execute("DELETE FROM points WHERE series = ?1 AND res = 300 AND t < ?2", params![id, now - middle_for])?;
                    }
                    Ok(true)
                })?;
            }
            // `smaller`: the days the size took, which the log names; what only its age took is as it should be.
            let (mut days, mut smaller) = (0, 0);
            while days < 400 {
                let by_age = std::cell::Cell::new(false);
                let cut_at = std::cell::Cell::new(0);
                let more = step(&|c| {
                    let since: i64 = c.query_row("SELECT value FROM meta WHERE key = 'since'", [], |r| r.get::<_, String>(0)).optional()?.and_then(|t| t.parse().ok()).unwrap_or(now);
                    let full = used(c) > max_bytes;
                    let aged = old.filter(|old| since < *old);
                    if (!full && aged.is_none()) || since >= now - fine {
                        return Ok(false);
                    }
                    by_age.set(!full);
                    // A file that is full before it holds four days loses a quarter of what it holds, not all of it.
                    let most = if full { ((now - since) / 4).clamp(3600, 86400) } else { 86400 };
                    // For its age alone nothing newer than that goes.
                    cut_at.set((since + most).min(aged.filter(|_| !full).unwrap_or(now)));
                    Ok(true)
                })?;
                if more {
                    let cut = cut_at.get();
                    // By series, as the key of `points` begins with it (a delete by time alone reads the whole table); the ids are
                    // read here, so that a series made since the loop began is pruned too. Some series at a time: the writer
                    // and the readings get their turn in between. What stops half way is done again the next time.
                    let ids: Vec<i64> = {
                        let mut db = self.lock();
                        let Some(c) = self.open(&mut db) else { return Ok(smaller) };
                        let mut q = c.prepare("SELECT id FROM series")?;
                        let ids = q.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
                        ids
                    };
                    for part in ids.chunks(5) {
                        step(&|c| {
                            for id in part {
                                for res in [fine, 300, 3600] {
                                    c.execute("DELETE FROM points WHERE series = ?1 AND res = ?2 AND t < ?3", params![id, res, cut])?;
                                }
                            }
                            Ok(true)
                        })?;
                    }
                    step(&|c| {
                        // The state at the cut stays, so that what follows it still has a beginning.
                        c.execute("DELETE FROM states WHERE t < (SELECT COALESCE(MAX(s.t), 0) FROM states s WHERE s.series = states.series AND s.t <= ?1)", params![cut])?;
                        c.execute("UPDATE meta SET value = ?1 WHERE key = 'since'", params![cut.to_string()])?;
                        Ok(true)
                    })?;
                }
                if !more {
                    break;
                }
                // Out of the transaction: the pages freed are given back, so that the file gets smaller.
                self.give_back()?;
                days += 1;
                if !by_age.get() {
                    smaller += 1;
                }
            }
            self.give_back()?;
            let mut db = self.lock();
            if let Some(c) = self.open(&mut db) {
                c.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")?;
            }
            Ok(smaller)
        })();
        match pruned {
            Ok(days) if days > 0 => crate::info!("{name} made smaller days={days} {}", crate::log::kv("bytes", &self.usage().0.to_string())),
            Ok(_) => {}
            Err(e) => crate::log::trouble(&self.log_part(), "prune", &format!("{name} not made smaller {}", crate::log::kv("said", &e.to_string()))),
        }
    }

    /// Deletes every statistic: the file goes, and the next sample begins a new one.
    pub fn delete_all(&self) -> Result<(), String> {
        let mut db = self.lock();
        *db = Db::default();
        for end in ["", "-wal", "-shm"] {
            let file = PathBuf::from(format!("{}{end}", self.path.display()));
            if file.exists() {
                std::fs::remove_file(&file).map_err(|e| format!("The {} could not be deleted: {e}", self.keeping.name))?;
            }
        }
        Ok(())
    }

    // ---------- the series of an instance

    /// Runs `work` on the file under the lock. While there is no file, none is made and the answer is empty.
    fn with_file<T: Default>(&self, work: impl FnOnce(&Open) -> rusqlite::Result<T>) -> Result<T, String> {
        let mut db = self.lock();
        if !self.path.exists() {
            return Ok(T::default());
        }
        let Some(c) = self.open(&mut db) else { return Err(format!("the {} cannot be opened", self.keeping.name)) };
        work(c).map_err(|e| self.failed(e))
    }

    fn failed(&self, e: rusqlite::Error) -> String {
        format!("the {} did not answer: {e}", self.keeping.name)
    }

    /// The keys of every series in the file.
    pub fn keys(&self) -> Result<Vec<String>, String> {
        self.with_file(|c| {
            let mut q = c.prepare("SELECT key FROM series ORDER BY key")?;
            let rows = q.query_map([], |r| r.get(0))?;
            rows.collect()
        })
    }

    /// How many points and states the series whose key begins with `prefix` hold together, and the time of the oldest
    /// value among them: as the file has them, without the running points that are not written yet. A 5-minute or
    /// hourly point begins before the values in it: it names an older time only when it ended before the oldest
    /// that is known otherwise (its finer points are gone).
    pub fn size_of(&self, prefix: &str) -> Result<(u64, Option<i64>), String> {
        let (mut rows, mut oldest) = (0u64, None::<i64>);
        // The lock is taken for one series at a time.
        for (id, _, _) in self.with_file(|c| Self::series(c, prefix))? {
            // Of the states, then of the points of each fineness, the finest first: how many and the first time.
            let found: Vec<(i64, i64, Option<i64>)> = self.with_file(|c| {
                let mut found = vec![c.query_row("SELECT 0, COUNT(*), MIN(t) FROM states WHERE series = ?1", params![id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?];
                let mut q = c.prepare_cached("SELECT res, COUNT(*), MIN(t) FROM points WHERE series = ?1 GROUP BY res ORDER BY res")?;
                found.extend(q.query_map(params![id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<rusqlite::Result<Vec<_>>>()?);
                Ok(found)
            })?;
            for (res, n, first) in found {
                rows = rows.saturating_add(u64::try_from(n).unwrap_or(0));
                let Some(first) = first else { continue };
                let long = if res > self.keeping.fine { res } else { 0 };
                if oldest.is_none_or(|known| first.saturating_add(long) <= known) {
                    oldest = Some(first);
                }
            }
        }
        Ok((rows, oldest))
    }

    /// What memory holds of the series under `prefix` is dropped, their running points unwritten.
    fn let_go(db: &mut Db, prefix: &str, series: &[(i64, String, String)]) {
        if let Some(o) = db.conn.as_mut() {
            let ids: HashSet<i64> = series.iter().map(|(id, _, _)| *id).collect();
            o.acc.retain(|(id, _), _| !ids.contains(id));
        }
        db.ids.retain(|key, _| !key.starts_with(prefix));
        db.states.retain(|key, _| !key.starts_with(prefix));
    }

    /// Deletes the series whose key begins with `prefix` with everything they hold, a piece at a time with the lock
    /// let go between. The caller stops writing them first: a sample between two pieces names a series again.
    pub fn forget(&self, prefix: &str) -> Result<(), String> {
        let series = self.with_file(|c| Self::series(c, prefix))?;
        Self::let_go(&mut self.lock(), prefix, &series);
        for (id, _, _) in &series {
            for res in [self.keeping.fine, 300, 3600] {
                // Whole pieces only: the rest goes with the series.
                loop {
                    let more = self.with_file(|c| {
                        let end: Option<i64> = c.query_row("SELECT t FROM points WHERE series = ?1 AND res = ?2 ORDER BY t LIMIT 1 OFFSET ?3", params![id, res, FORGET_ROWS - 1], |r| r.get(0)).optional()?;
                        if let Some(end) = end {
                            c.execute("DELETE FROM points WHERE series = ?1 AND res = ?2 AND t <= ?3", params![id, res, end])?;
                        }
                        Ok(end.is_some())
                    })?;
                    if !more {
                        break;
                    }
                }
            }
        }
        for one in &series {
            let id = one.0;
            let mut db = self.lock();
            let Some(c) = self.open(&mut db) else { return Err(format!("the {} cannot be opened", self.keeping.name)) };
            (|| -> rusqlite::Result<()> {
                let t = c.unchecked_transaction()?;
                t.execute("DELETE FROM points WHERE series = ?1", params![id])?;
                t.execute("DELETE FROM states WHERE series = ?1", params![id])?;
                t.execute("DELETE FROM series WHERE id = ?1", params![id])?;
                t.commit()
            })()
            .map_err(|e| self.failed(e))?;
            // Under the same lock: the id of a deleted series may be given to the next new one.
            Self::let_go(&mut db, prefix, std::slice::from_ref(one));
        }
        self.give_back().map_err(|e| self.failed(e))
    }

    /// Gives the pages nothing uses back to the disk, some at a time with the lock let go between. The pragma
    /// gives back one page at each step, so it is stepped to its end.
    fn give_back(&self) -> rusqlite::Result<()> {
        loop {
            let mut db = self.lock();
            let Some(c) = self.open(&mut db) else { return Ok(()) };
            let mut q = c.prepare(&format!("PRAGMA incremental_vacuum({FORGET_PAGES})"))?;
            let mut rows = q.query([])?;
            let mut freed = 0;
            while rows.next()?.is_some() {
                freed += 1;
            }
            if freed < FORGET_PAGES {
                return Ok(());
            }
        }
    }

    // ---------- the points and changes of one series

    fn id_of(c: &Connection, key: &str) -> rusqlite::Result<Option<i64>> {
        c.query_row("SELECT id FROM series WHERE key = ?1", params![key], |r| r.get(0)).optional()
    }

    /// The points of the series `key` at the fineness `res` (the instance's finest seconds, 300 or 3600) with `from <= t < to`,
    /// oldest first, with the running point that is not written yet; at most `most` of them, the newest ones. No such series: none.
    pub fn kept(&self, key: &str, res: i64, from: i64, to: i64, most: usize) -> Result<Vec<Kept>, String> {
        if res <= 0 {
            return Ok(vec![]);
        }
        self.with_file(|c| {
            let Some(id) = Self::id_of(c, key)? else { return Ok(vec![]) };
            Ok(Self::newest_rows(c, id, res, from, to, most.min(KEPT_MOST))?.into_iter().map(Kept::from).collect())
        })
    }

    /// The newest point of the series `key` at the fineness `res` with `t < before` and `t >= before - within`; the running point counts.
    pub fn kept_before(&self, key: &str, res: i64, before: i64, within: i64) -> Result<Option<Kept>, String> {
        if res <= 0 {
            return Ok(None);
        }
        self.with_file(|c| {
            let Some(id) = Self::id_of(c, key)? else { return Ok(None) };
            Ok(Self::newest_rows(c, id, res, before.saturating_sub(within), before, 1)?.pop().map(Kept::from))
        })
    }

    /// The changes of the state series `key` with `from <= t < to`, oldest first, and before them the last change
    /// with `t < from` if there is one (so that the range has a beginning); at most `most` changes, the newest ones
    /// (then the first of them is not the one before `from`: the second value says so).
    pub fn changes(&self, key: &str, from: i64, to: i64, most: usize) -> Result<(Vec<(i64, String)>, bool), String> {
        let most = most.min(CHANGES_MOST);
        self.with_file(|c| {
            let Some(id) = Self::id_of(c, key)? else { return Ok((vec![], false)) };
            let mut q = c.prepare_cached("SELECT t, v FROM states WHERE series = ?1 AND t >= (SELECT COALESCE(MAX(t), ?2) FROM states WHERE series = ?1 AND t < ?2) AND t < ?3 ORDER BY t DESC LIMIT ?4")?;
            // One more than asked tells whether some were left out.
            let mut found: Vec<(i64, String)> = q.query_map(params![id, from, to, most as i64 + 1], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?;
            let cut = found.len() > most;
            found.truncate(most);
            found.reverse();
            Ok((found, cut))
        })
    }

    // ---------- reading

    /// The points of a series as they are in the file, and its running point as it is in memory: whoever reads
    /// reads here, so nobody sees whether the last five minutes are written yet.
    fn read_rows(c: &Open, id: i64, res: i64, from: i64, to: i64) -> rusqlite::Result<Vec<Row>> {
        Self::newest_rows(c, id, res, from, to, usize::MAX)
    }

    /// `read_rows`, the newest `most` of them only; the file is not read further than that.
    fn newest_rows(c: &Open, id: i64, res: i64, from: i64, to: i64, most: usize) -> rusqlite::Result<Vec<Row>> {
        // A negative limit is none.
        let limit = i64::try_from(most).unwrap_or(-1);
        let mut q = c.prepare_cached("SELECT t, v, lo, hi, hist, n, last FROM points WHERE series = ?1 AND res = ?2 AND t >= ?3 AND t < ?4 ORDER BY t DESC LIMIT ?5")?;
        let rows = q.query_map(params![id, res, from, to, limit], |r| {
            let v: Option<f64> = r.get(1)?;
            let lo: Option<f64> = r.get(2)?;
            let hi: Option<f64> = r.get(3)?;
            let hist: Option<Vec<u8>> = r.get(4)?;
            let n: Option<i64> = r.get(5)?;
            let last: Option<f64> = r.get(6)?;
            Ok(Row { t: r.get(0)?, v: v.unwrap_or(0.0), lo: lo.or(v).unwrap_or(0.0), hi: hi.or(v).unwrap_or(0.0), last: last.or(v).unwrap_or(0.0), hist: hist.as_deref().and_then(Hist::from_bytes), n: n.unwrap_or(1).max(1) as f64 })
        })?;
        let mut rows: Vec<Row> = rows.collect::<rusqlite::Result<_>>()?;
        rows.reverse();
        if let Some(a) = c.acc.get(&(id, res)).filter(|a| a.t >= from && a.t < to) {
            match rows.binary_search_by_key(&a.t, |r| r.t) {
                Ok(i) => rows[i] = a.row(),
                Err(i) => rows.insert(i, a.row()),
            }
        }
        // The running point may be one more than asked.
        let over = rows.len().saturating_sub(most);
        rows.drain(..over);
        Ok(rows)
    }

    fn series(c: &Connection, prefix: &str) -> rusqlite::Result<Vec<(i64, String, String)>> {
        let mut q = c.prepare_cached("SELECT id, key, label FROM series WHERE key >= ?1 AND key < ?2 ORDER BY key")?;
        let end = format!("{prefix}\u{10ffff}");
        let rows = q.query_map(params![prefix, end], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        rows.collect()
    }

    /// The series under `prefix` that have a state at all: a camera has one of them beside a dozen of figures, and only
    /// these are asked for their changes.
    fn with_states(c: &Connection, prefix: &str) -> rusqlite::Result<Vec<(i64, String, String)>> {
        let mut q = c.prepare_cached("SELECT id, key, label FROM series WHERE key >= ?1 AND key < ?2 AND EXISTS (SELECT 1 FROM states WHERE states.series = series.id) ORDER BY key")?;
        let end = format!("{prefix}\u{10ffff}");
        let rows = q.query_map(params![prefix, end], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        rows.collect()
    }

    /// The changes of every state series under `prefix` within the range, each with the last one before it.
    fn states_of(c: &Connection, prefix: &str, from: i64, to: i64) -> rusqlite::Result<Vec<Entity>> {
        let mut out = vec![];
        for (id, key, label) in Self::with_states(c, prefix)? {
            let mut q = c.prepare_cached("SELECT t, v FROM states WHERE series = ?1 AND t >= (SELECT COALESCE(MAX(t), 0) FROM states WHERE series = ?1 AND t <= ?2) AND t < ?3 ORDER BY t")?;
            let changes: Vec<(i64, String)> = q.query_map(params![id, from, to], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?;
            if !changes.is_empty() {
                out.push((key, label, changes));
            }
        }
        Ok(out)
    }

    /// Answers a reading of one part for the page.
    pub fn answer(&self, ask: &Ask, now: i64) -> Result<Value, String> {
        let mut db = self.lock();
        if !self.path.exists() {
            return Ok(json!({ "empty": true }));
        }
        let Some(c) = self.open(&mut db) else { return Err("The statistics cannot be read: the log of the service says why.".into()) };
        // Many cameras in one reading have fewer points each, so that the answer stays of one size.
        // A row of one camera has more lines: its streams (four at most) or the frame rate asked for.
        let points = ask.each.as_ref().map_or(POINTS, |e| {
            let more = match e.what {
                "bps" => 4 * e.one.len(),
                "fps" => e.one.len(),
                _ => 0,
            };
            (EACH_VALUES / (e.ids.len() + more).max(1) as i64).min(POINTS)
        });
        let frame = Frame::within(ask.from, ask.to, now, points);
        let read = match ask.part {
            Part::Milestone => milestone(c, &frame, now),
            Part::Recorders => recorders(c, &frame, now),
            Part::Cameras => match &ask.each {
                Some(each) => cameras_each(c, &frame, each, now),
                None => cameras(c, &frame, ask.camera.as_deref(), now),
            },
            Part::Service => service(c, &frame),
        };
        let mut out = read.map_err(|e| format!("The statistics could not be read: {e}"))?;
        out["t"] = json!(frame.times());
        out["step"] = json!(frame.step);
        Ok(out)
    }

    /// The rows of a tab as CSV: time, series, then the value or the answer times.
    /// At most `most` rows, and how many there were in all (the rest is counted, not built).
    pub fn csv_rows(&self, ask: &Ask, now: i64, most: usize) -> Result<(Vec<Vec<String>>, usize), String> {
        let mut db = self.lock();
        if !self.path.exists() {
            return Ok((vec![], 0));
        }
        let Some(c) = self.open(&mut db) else { return Err("The statistics cannot be read: the log of the service says why.".into()) };
        let frame = Frame::of(ask.from, ask.to, now);
        let prefixes: &[&str] = match ask.part {
            Part::Milestone => &["ms."],
            Part::Recorders => &["rs:", "st:"],
            Part::Cameras => &["cam:", "sys."],
            Part::Service => &["svc."],
        };
        let rows = (|| -> rusqlite::Result<(Vec<Vec<String>>, usize)> {
            let (mut out, mut all) = (vec![], 0);
            for prefix in prefixes {
                for (id, key, label) in Self::series(c, prefix)? {
                    let res = frame.res_for(&key);
                    for p in frame.merge(Self::read_rows(c, id, res, frame.from, frame.to)?) {
                        all += 1;
                        if out.len() >= most {
                            continue;
                        }
                        let at = chrono::DateTime::from_timestamp(p.t, 0).map(|t| t.with_timezone(&chrono::Local).format("%Y-%m-%dT%H:%M:%S%:z").to_string()).unwrap_or_default();
                        let name = named(&key, &label);
                        let row = match &p.hist {
                            Some(h) => vec![at, name, h.total().to_string(), String::new(), String::new(), fmt(h.quantile(0.5)), fmt(h.quantile(0.95)), h.max.to_string(), h.failed.to_string()],
                            None => vec![at, name, if COUNTED.contains(&key.as_str()) { fmt(Some(p.total())) } else { String::new() }, fmt(Some(p.v)), fmt(Some(p.lo)), String::new(), String::new(), fmt(Some(p.hi)), String::new()],
                        };
                        out.push(row);
                    }
                }
            }
            Ok((out, all))
        })();
        rows.map_err(|e| format!("The statistics could not be read: {e}"))
    }
}

/// Series that count something within each sample: their Count in a CSV file is the total of the point.
const COUNTED: &[&str] = &["svc.warnings", "svc.errors", "ms.held"];

fn fmt(v: Option<f64>) -> String {
    v.map(|v| if v.fract() == 0.0 { format!("{v:.0}") } else { format!("{v:.2}") }).unwrap_or_default()
}

/// The name of a series in a CSV file.
fn named(key: &str, label: &str) -> String {
    let plain = match key {
        "ms.answer" => "Answer time of Milestone, ms",
        "ms.wait" => "Longest wait for a slot, ms",
        "ms.held" => "Held back while Milestone did not answer",
        "svc.route" => "Answer time of this service, ms",
        "svc.people" => "People signed in",
        "svc.live" => "Live streams",
        "svc.archive" => "Archive sessions",
        "svc.exports" => "Exports writing",
        "svc.sent" => "Sent to browsers, bytes a second",
        "svc.memory" => "Memory, MB",
        "svc.cpu" => "Processor, percent",
        "svc.warnings" => "Warnings in the log",
        "svc.errors" => "Errors in the log",
        "sys.online" => "Cameras online",
        "sys.offline" => "Cameras offline",
        "sys.unlicensed" => "Cameras not licensed",
        _ => "",
    };
    if !plain.is_empty() {
        return plain.into();
    }
    // Written by builds before 2026-12-18, kept until pruned.
    if let Some(kind) = key.strip_prefix("ms.kind:") {
        return format!("{kind} (answer time, ms)");
    }
    let what = what_of(key);
    match (label.is_empty(), what.is_empty()) {
        (true, _) => key.into(),
        (false, true) => label.into(),
        (false, false) => format!("{label} ({what})"),
    }
}

fn what_of(key: &str) -> &'static str {
    let end = key.rsplit('.').next().unwrap_or("");
    match end {
        "answer" => "answer time, ms",
        "in" => "incoming, bytes a second",
        "rec" => "recorded, bytes a second",
        "bps" => "bytes a second",
        "fps" => "frames a second",
        "asked" => "frames a second asked for",
        "pct" => "percent full",
        "online" => "cameras online",
        "offline" => "cameras offline",
        "used" => "used in the recording storage, bytes",
        "span" => "recordings reach back, seconds",
        _ => "",
    }
}

fn used(c: &Connection) -> u64 {
    let n = |pragma: &str| c.query_row(pragma, [], |r| r.get::<_, i64>(0)).unwrap_or(0).max(0) as u64;
    n("PRAGMA page_count").saturating_sub(n("PRAGMA freelist_count")).saturating_mul(n("PRAGMA page_size"))
}

/// The running sums of a point as stored, or empty.
fn stored(c: &Connection, id: i64, res: i64, t: i64) -> rusqlite::Result<Acc> {
    let mut q = c.prepare_cached("SELECT v, lo, hi, hist, n, last FROM points WHERE series = ?1 AND res = ?2 AND t = ?3")?;
    let found = q.query_row(params![id, res, t], |r| {
        let (v, lo, hi): (Option<f64>, Option<f64>, Option<f64>) = (r.get(0)?, r.get(1)?, r.get(2)?);
        let hist: Option<Vec<u8>> = r.get(3)?;
        let n: Option<i64> = r.get(4)?;
        let n = u32::try_from(n.unwrap_or(1).max(1)).unwrap_or(1);
        let last: Option<f64> = r.get(5)?;
        Ok(match hist.as_deref().and_then(Hist::from_bytes) {
            Some(hist) => Acc { t, n, sum: 0.0, lo: f64::MAX, hi: f64::MIN, last: 0.0, hist, timed: true, unwritten: false },
            None => Acc { t, n, sum: v.unwrap_or(0.0) * f64::from(n), lo: lo.or(v).unwrap_or(f64::MAX), hi: hi.or(v).unwrap_or(f64::MIN), last: last.or(v).unwrap_or(0.0), hist: Hist::default(), timed: false, unwritten: false },
        })
    }).optional()?;
    Ok(found.unwrap_or(Acc { t, n: 0, sum: 0.0, lo: f64::MAX, hi: f64::MIN, last: 0.0, hist: Hist::default(), timed: false, unwritten: false }))
}

const PUT: &str = "INSERT OR REPLACE INTO points(series, res, t, v, lo, hi, hist, n, last) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)";

/// One value as its point of the finest fineness (a running point: `Acc::put`). Its last value is its `v`.
fn put(c: &Connection, id: i64, res: i64, t: i64, val: &Val) -> rusqlite::Result<()> {
    let mut q = c.prepare_cached(PUT)?;
    let none = Option::<f64>::None;
    match val {
        Val::Gauge(v) => q.execute(params![id, res, t, v, none, none, Option::<Vec<u8>>::None, 1, none]),
        Val::Hist(h) => q.execute(params![id, res, t, h.total() as f64, none, f64::from(h.max), h.bytes(), 1, none]),
    }
    .map(|_| ())
}

// ---------- what a reading asks

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Part {
    Milestone,
    Recorders,
    Cameras,
    Service,
}

#[derive(Clone, Debug)]
pub struct Ask {
    pub part: Part,
    pub from: i64,
    pub to: i64,
    pub camera: Option<String>,
    pub each: Option<Each>,
}

/// One measure of many cameras, each with its own line.
#[derive(Clone, Debug)]
pub struct Each {
    /// One of `EACH`.
    pub what: &'static str,
    /// Each once, at most `IDS_MOST`.
    pub ids: Vec<String>,
    /// Those of `ids` that are a row of their own: they get what is drawn of one camera too (at most `ONE_MOST`).
    pub one: Vec<String>,
    /// How many more were asked.
    pub left_out: usize,
}

/// An id of a camera as an address gives it.
fn one_id(v: &str) -> Option<String> {
    let v = v.trim().to_lowercase();
    (!v.is_empty() && v.len() <= 64 && v.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-')).then_some(v)
}

impl Ask {
    /// `part` of the address; `from` and `to` in ms since 1970; `camera`, or `each` with `ids` and `one`, as it applies.
    pub fn parse(part: &str, q: &HashMap<String, String>, now: i64) -> Result<Ask, String> {
        let part = match part {
            "milestone" => Part::Milestone,
            "recorders" => Part::Recorders,
            "cameras" => Part::Cameras,
            "service" => Part::Service,
            _ => return Err("There are no such statistics.".into()),
        };
        // Left out is now and a day before; given but no number is a range nobody can show.
        let moment = |key: &str| q.get(key).map(|v| v.parse::<i64>().map(|ms| ms.div_euclid(1000)).map_err(|_| "The range is not one the statistics can show: its moments are no numbers.".to_string())).transpose();
        let to = moment("to")?.unwrap_or(now).min(now + 60);
        let from = moment("from")?.unwrap_or(to - 86400);
        if from >= to || to - from > RANGE_MOST || from < 946_684_800 {
            return Err("The range is not one the statistics can show: at most a year, its end after its beginning.".into());
        }
        let each = match q.get("each").filter(|_| part == Part::Cameras) {
            None => None,
            Some(asked) => {
                let what = EACH.into_iter().find(|w| w == asked).ok_or("There are no such statistics.")?;
                let mut seen = HashSet::new();
                let mut ids: Vec<String> = q.get("ids").map_or("", String::as_str).split(',').filter_map(one_id).filter(|id| seen.insert(id.clone())).collect();
                let left_out = ids.len().saturating_sub(IDS_MOST);
                ids.truncate(IDS_MOST);
                let mut seen = HashSet::new();
                let one = q.get("one").map_or("", String::as_str).split(',').filter_map(one_id).filter(|id| ids.contains(id) && seen.insert(id.clone())).take(ONE_MOST).collect();
                Some(Each { what, ids, one, left_out })
            }
        };
        Ok(Ask { part, from, to, camera: q.get("camera").and_then(|v| one_id(v)), each })
    }
}

/// A recording server or camera of a reading: key, name and its states as (time, state), oldest first.
type Entity = (String, String, Vec<(i64, String)>);

/// The points of a reading: their base fineness and the step they are merged to.
struct Frame {
    from: i64,
    to: i64,
    res: i64,
    step: i64,
}

impl Frame {
    fn of(from: i64, to: i64, now: i64) -> Frame {
        Frame::within(from, to, now, POINTS)
    }

    /// The frame of a range with about `points` points at most.
    fn within(from: i64, to: i64, now: i64, points: i64) -> Frame {
        let span = to - from;
        let res = if span <= 6 * 3600 && from >= now - FINE_FOR {
            EVERY
        } else if span <= 8 * 86400 && from >= now - MIDDLE_FOR {
            300
        } else {
            3600
        };
        let step = ((span + points - 1) / points).max(res);
        let step = (step + res - 1) / res * res;
        let from = from - from.rem_euclid(step);
        Frame { from, to, res, step }
    }

    /// The fineness for a key: single cameras have no 30-s points.
    fn res_for(&self, key: &str) -> i64 {
        if key.starts_with("cam:") { self.res.max(300) } else { self.res }
    }

    fn count(&self) -> usize {
        usize::try_from((self.to - self.from + self.step - 1) / self.step).unwrap_or(0).min(POINTS as usize * 2)
    }

    fn times(&self) -> Vec<i64> {
        (0..self.count()).map(|i| (self.from + i as i64 * self.step) * 1000).collect()
    }

    fn at(&self, t: i64) -> Option<usize> {
        let i = usize::try_from((t - self.from).div_euclid(self.step)).ok()?;
        (i < self.count()).then_some(i)
    }

    /// Rows merged into the points of the step: averages weighted by their samples, lowest of the lowest,
    /// highest of the highest; answer times added up.
    fn merge(&self, rows: Vec<Row>) -> Vec<Row> {
        let mut out: BTreeMap<usize, Row> = BTreeMap::new();
        for r in rows {
            let Some(i) = self.at(r.t) else { continue };
            match out.get_mut(&i) {
                None => {
                    let t = self.from + i as i64 * self.step;
                    let v = if r.hist.is_none() { r.total() } else { r.v };
                    out.insert(i, Row { t, v, ..r });
                }
                Some(m) => {
                    m.v += if r.hist.is_none() { r.total() } else { r.v };
                    m.lo = m.lo.min(r.lo);
                    m.hi = m.hi.max(r.hi);
                    // Rows come oldest first.
                    m.last = r.last;
                    if let (Some(a), Some(b)) = (m.hist.as_mut(), r.hist.as_ref()) {
                        a.merge(b);
                    }
                    m.n += r.n;
                }
            }
        }
        out.into_values().map(|mut r| {
            if r.hist.is_none() {
                r.v /= r.n.max(1.0);
            }
            r
        }).collect()
    }

    /// One line: a value per point, null where nothing was written.
    fn line(&self, rows: &[Row], f: impl Fn(&Row) -> Option<f64>) -> Vec<Option<f64>> {
        let mut out = vec![None; self.count()];
        for r in rows {
            if let Some(i) = self.at(r.t) {
                out[i] = f(r).map(|v| (v * 100.0).round() / 100.0);
            }
        }
        out
    }
}

fn rows_of(c: &Open, frame: &Frame, key: &str) -> rusqlite::Result<Vec<Row>> {
    let id: Option<i64> = c.query_row("SELECT id FROM series WHERE key = ?1", params![key], |r| r.get(0)).optional()?;
    match id {
        Some(id) => Ok(frame.merge(Statistics::read_rows(c, id, frame.res_for(key), frame.from, frame.to)?)),
        None => Ok(vec![]),
    }
}

fn label_of(c: &Connection, key: &str) -> rusqlite::Result<String> {
    Ok(c.query_row("SELECT label FROM series WHERE key = ?1", params![key], |r| r.get::<_, String>(0)).optional()?.unwrap_or_default())
}

/// Requests a minute. The step that is not over at `now` is left out: divided by the whole step it would read low.
fn per_minute(frame: &Frame, rows: &[Row], now: i64, f: impl Fn(&Hist) -> u64) -> Vec<Option<f64>> {
    frame.line(rows, |r| r.hist.as_ref().filter(|_| r.t + frame.step <= now).map(|h| f(h) as f64 * 60.0 / frame.step as f64))
}

/// A series that counts within each sample, as a number a minute.
fn counted_per_minute(frame: &Frame, rows: &[Row]) -> Vec<Option<f64>> {
    frame.line(rows, |r| Some(r.v * 60.0 / EVERY as f64))
}

// ---------- the four parts

fn milestone(c: &Open, frame: &Frame, now: i64) -> rusqlite::Result<Value> {
    let answer = rows_of(c, frame, "ms.answer")?;
    Ok(json!({
        "answer": { "median": frame.line(&answer, |r| r.hist.as_ref()?.quantile(0.5)) },
        "requests": { "total": per_minute(frame, &answer, now, Hist::total), "failed": per_minute(frame, &answer, now, |h| u64::from(h.failed)) },
        "wait": frame.line(&rows_of(c, frame, "ms.wait")?, |r| Some(r.hi)),
        "held": counted_per_minute(frame, &rows_of(c, frame, "ms.held")?),
    }))
}

/// How bad a state is, for "the worst within a point". Gone and unknown count as nothing.
fn rank(state: &str) -> Option<u8> {
    match state.split(':').next().unwrap_or("") {
        "ok" | "on" => Some(0),
        "fo" | "unl" => Some(1),
        "down" | "off" => Some(2),
        _ => None,
    }
}

/// For every point the worst state of each entity within it: counts per state and the names of the bad ones, and how
/// many were only unknown. Points without a sample of the status (the service was stopped, kept no statistics or
/// had no status), and points where no state is known, are null.
fn sweep(frame: &Frame, alive: &[Row], entities: &[Entity], names_of: impl Fn(&str, &str) -> String) -> Value {
    let n = frame.count();
    let mut counts = [vec![0u32; n], vec![0u32; n], vec![0u32; n]];
    let mut names: [Vec<Vec<String>>; 3] = [vec![vec![]; n], vec![vec![]; n], vec![vec![]; n]];
    let mut unknown = vec![0u32; n];
    for (_, label, changes) in entities {
        // The changes are oldest first: one walk through them for all points.
        let mut at = 0;
        for i in 0..n {
            let (start, end) = (frame.from + i as i64 * frame.step, frame.from + (i as i64 + 1) * frame.step);
            while at < changes.len() && changes[at].0 <= start {
                at += 1;
            }
            // The state at the start of the point, then every change within it.
            let before = at.checked_sub(1).map(|b| changes[b].1.as_str());
            let mut upto = at;
            while upto < changes.len() && changes[upto].0 < end {
                upto += 1;
            }
            let held = || before.into_iter().chain(changes[at..upto].iter().map(|(_, v)| v.as_str()));
            let worst = held().filter_map(|v| rank(v).map(|r| (r, v))).max_by_key(|(r, _)| *r);
            if let Some((r, v)) = worst {
                counts[r as usize][i] += 1;
                if r > 0 && names[r as usize][i].len() < 12 {
                    names[r as usize][i].push(names_of(label, v));
                }
            } else if held().any(|v| v == "unk") {
                unknown[i] += 1;
            }
        }
    }
    let live: HashSet<usize> = alive.iter().filter_map(|r| frame.at(r.t)).collect();
    let known = |i: usize| live.contains(&i) && counts.iter().any(|line| line[i] > 0);
    let shown = |line: &Vec<u32>| (0..n).map(|i| known(i).then_some(line[i])).collect::<Vec<_>>();
    // The names of a point as a list, 12 at most: the count says how many more there are.
    json!({ "good": shown(&counts[0]), "middle": shown(&counts[1]), "bad": shown(&counts[2]), "unknown": shown(&unknown), "middleNames": names[1], "badNames": names[2] })
}

/// The last state written of every series under `prefix`, whatever the range: what is switched off or gone now.
fn last_states(c: &Connection, prefix: &str) -> rusqlite::Result<HashMap<String, String>> {
    let mut out = HashMap::new();
    for (id, key, _) in Statistics::with_states(c, prefix)? {
        let mut q = c.prepare_cached("SELECT v FROM states WHERE series = ?1 ORDER BY t DESC LIMIT 1")?;
        out.insert(key, q.query_row(params![id], |r| r.get::<_, String>(0))?);
    }
    Ok(out)
}

/// Neither switched off nor gone: what the page offers to choose.
fn offered(state: Option<&String>) -> bool {
    state.is_some_and(|s| s != "dis" && s != "gone")
}

/// Adds a line onto a total, point by point; a point is null while no line has a value there.
fn add_onto(total: &mut [Option<f64>], line: &[Option<f64>]) {
    for (sum, v) in total.iter_mut().zip(line) {
        if let Some(v) = v {
            *sum = Some(sum.unwrap_or(0.0) + v);
        }
    }
}

/// The start of the newest hourly point of a series: of the file, or the one that runs.
fn last_hour(c: &Open, id: i64) -> rusqlite::Result<Option<i64>> {
    let mut q = c.prepare_cached("SELECT MAX(t) FROM points WHERE series = ?1 AND res = 3600")?;
    let in_file: Option<i64> = q.query_row(params![id], |r| r.get(0))?;
    Ok(in_file.max(c.acc.get(&(id, 3600)).map(|a| a.t)))
}

/// Every recording server that is not switched off: how many of them were connected, what each received and
/// recorded and when it was not connected, the sums of all, and how full their storages were.
fn recorders(c: &Open, frame: &Frame, now: i64) -> rusqlite::Result<Value> {
    let alive = rows_of(c, frame, "sys.online")?;
    let without = unsampled(frame, &alive, now);
    let last = last_states(c, "rs:")?;
    let off = |key: &str| last.get(key).is_some_and(|v| v == "dis");
    let mut states = Statistics::states_of(c, "rs:", frame.from, frame.to)?;
    states.retain(|(key, _, _)| !off(key));
    let state = sweep(frame, &alive, &states, |name, v| match v.split_once(':') {
        Some(("fo", by)) if !by.is_empty() => format!("{name}: {by} stands in"),
        _ => name.to_string(),
    });
    let line = |key: String| -> rusqlite::Result<Vec<Option<f64>>> { Ok(frame.line(&rows_of(c, frame, &key)?, |r| Some(r.v))) };
    let end = frame.to.min(now);
    let (mut recorded, mut received) = (vec![None; frame.count()], vec![None; frame.count()]);
    let (mut online, mut offline) = (vec![None; frame.count()], vec![None; frame.count()]);
    let (mut list, mut storages) = (vec![], vec![]);
    // Switched off or gone, recording servers and storages: what the page takes off its rows.
    let mut taken = switched_off(last.iter());
    let ids_of = |prefix: String| -> rusqlite::Result<Vec<String>> { Ok(Statistics::series(c, &prefix)?.into_iter().map(|(_, key, _)| key.trim_start_matches("st:").trim_end_matches(".pct").to_string()).collect()) };
    for (_, key, name) in Statistics::with_states(c, "rs:")? {
        let id = key.trim_start_matches("rs:");
        if off(&key) {
            taken.extend(ids_of(format!("st:{id}:"))?);
            continue;
        }
        let (rec, inc) = (line(format!("{key}.rec"))?, line(format!("{key}.in"))?);
        add_onto(&mut recorded, &rec);
        add_onto(&mut received, &inc);
        let (on, out) = (line(format!("{key}.online"))?, line(format!("{key}.offline"))?);
        add_onto(&mut online, &on);
        add_onto(&mut offline, &out);
        // One that is gone counted while it was there, and is not offered.
        if !offered(last.get(&key)) {
            taken.extend(ids_of(format!("st:{id}:"))?);
            continue;
        }
        let changes = states.iter().find(|(k, _, _)| *k == key).map_or(&[][..], |e| &e.2);
        let found_out = outages(changes, "down", frame.from, end, &without, OUTAGES_AT_MOST);
        let (spans, gaps) = found_out.json();
        let answer = frame.line(&rows_of(c, frame, &format!("{key}.answer"))?, |r| r.hist.as_ref()?.quantile(0.5));
        list.push(json!({ "id": id, "name": name, "recorded": rec, "received": inc, "online": on, "offline": out, "answer": answer, "outages": spans, "gaps": gaps, "cut": found_out.cut }));
        // A storage that was removed is no longer written while its siblings are.
        let mut found = vec![];
        for (sid, skey, label) in Statistics::series(c, &format!("st:{id}:"))? {
            if let Some(t) = last_hour(c, sid)? {
                found.push((t, sid, skey, label));
            }
        }
        let newest = found.iter().map(|f| f.0).max().unwrap_or(0);
        let (found, removed): (Vec<_>, Vec<_>) = found.into_iter().partition(|f| f.0 >= newest - 3600);
        taken.extend(removed.iter().map(|f| f.2.trim_start_matches("st:").trim_end_matches(".pct").to_string()));
        for (_, sid, skey, label) in found {
            let rows = frame.merge(Statistics::read_rows(c, sid, frame.res, frame.from, frame.to)?);
            let of = skey.trim_start_matches("st:").trim_end_matches(".pct");
            storages.push(json!({ "id": of, "name": label, "recorder": name, "pct": frame.line(&rows, |r| Some(r.v)) }));
        }
    }
    Ok(json!({ "state": state, "off": taken, "recorders": list, "total": { "recorded": recorded, "received": received, "online": online, "offline": offline }, "storages": storages }))
}

/// The outages of a camera's dialog at most; the newest are kept.
const OUTAGES_AT_MOST: usize = 2000;

/// Stretches in order of their beginning, those that touch or overlap made one.
fn joined(mut list: Vec<(i64, i64)>) -> Vec<(i64, i64)> {
    list.sort_unstable();
    let mut out: Vec<(i64, i64)> = vec![];
    for (a, b) in list {
        match out.last_mut() {
            Some(last) if last.1 >= a => last.1 = last.1.max(b),
            _ => out.push((a, b)),
        }
    }
    out
}

/// The stretches of the frame in which no sample of the status was written (`alive`: the points that have one). The
/// newest minute does not count (its sample may not be written yet), nor a stretch shorter than two samples (one that
/// came late).
fn unsampled(frame: &Frame, alive: &[Row], now: i64) -> Vec<(i64, i64)> {
    let live: HashSet<usize> = alive.iter().filter_map(|r| frame.at(r.t)).collect();
    let without = (0..frame.count()).filter(|i| !live.contains(i)).map(|i| {
        let a = frame.from + i as i64 * frame.step;
        (a, a + frame.step)
    });
    let mut out = joined(without.filter(|(_, b)| *b <= now - 2 * EVERY).collect());
    out.retain(|(a, b)| b - a >= 2 * EVERY);
    out
}

/// When within a range an entity was in one state, and when nothing is known of it.
#[derive(Debug, Default, PartialEq)]
struct Outages {
    /// [start, end) of each time, in order; none of them within a gap.
    spans: Vec<(i64, i64)>,
    gaps: Vec<(i64, i64)>,
    /// Older ones were left out: the time before the oldest kept is a gap.
    cut: bool,
}

impl Outages {
    fn json(&self) -> (Vec<[i64; 2]>, Vec<[i64; 2]>) {
        let ms = |list: &[(i64, i64)]| list.iter().map(|(a, b)| [a * 1000, b * 1000]).collect();
        (ms(&self.spans), ms(&self.gaps))
    }
}

/// When within [from, to) an entity was in the state `what` ("off" a camera, "down" a recording server), and when
/// nothing is known of it: before its first state, while its state was unknown or it was gone, and while no sample was
/// taken (`unsampled`). At most `most` of each, the newest.
fn outages(changes: &[(i64, String)], what: &str, from: i64, to: i64, unsampled: &[(i64, i64)], most: usize) -> Outages {
    let mut gaps = unsampled.to_vec();
    gaps.push((from, changes.first().map_or(to, |c| c.0)));
    let stretch = |at: usize| (changes[at].0.max(from), changes.get(at + 1).map_or(to, |(n, _)| *n).min(to));
    gaps.extend((0..changes.len()).filter(|at| matches!(changes[*at].1.as_str(), "unk" | "gone")).map(stretch));
    let mut gaps = joined(gaps.into_iter().map(|(a, b)| (a.max(from), b.min(to))).filter(|(a, b)| b > a).collect());
    let mut spans: Vec<(i64, i64)> = vec![];
    let mut add = |a: i64, b: i64| {
        if b > a {
            match spans.last_mut() {
                Some(last) if last.1 == a => last.1 = b,
                _ => spans.push((a, b)),
            }
        }
    };
    for at in (0..changes.len()).filter(|at| changes[*at].1 == what) {
        let (mut a, b) = stretch(at);
        // Without the time nothing is known of it.
        let first = gaps.partition_point(|g| g.1 <= a);
        for &(x, y) in gaps[first..].iter().take_while(|g| g.0 < b) {
            add(a, x);
            a = y;
        }
        add(a, b);
    }
    let horizon = [&spans, &gaps].iter().filter(|list| list.len() > most).map(|list| list[list.len() - most].0).max();
    if let Some(horizon) = horizon {
        spans.retain(|(_, b)| *b > horizon);
        spans.iter_mut().for_each(|s| s.0 = s.0.max(horizon));
        gaps.retain(|(_, b)| *b > horizon);
        gaps.push((from, horizon));
        gaps = joined(gaps);
    }
    Outages { spans, gaps, cut: horizon.is_some() }
}

/// The bit rate of each stream of a camera that has something in this time, four at most (the colours of the page).
fn streams_of(c: &Open, frame: &Frame, key: &str) -> rusqlite::Result<Vec<Value>> {
    let mut streams = vec![];
    for (sid, skey, label) in Statistics::series(c, &format!("{key}.s:"))? {
        let bps = frame.line(&frame.merge(Statistics::read_rows(c, sid, frame.res_for(&skey), frame.from, frame.to)?), |r| Some(r.v));
        if streams.len() < 4 && bps.iter().any(Option::is_some) {
            streams.push(json!({ "name": label, "bps": bps }));
        }
    }
    Ok(streams)
}

/// The ids among `states` that are switched off or gone: what the page takes off its rows.
fn switched_off<'a>(states: impl Iterator<Item = (&'a String, &'a String)>) -> Vec<String> {
    states.filter(|(_, state)| !offered(Some(*state))).filter_map(|(key, _)| key.split_once(':')).map(|(_, id)| id.to_string()).collect()
}

fn cameras(c: &Open, frame: &Frame, chosen: Option<&str>, now: i64) -> rusqlite::Result<Value> {
    let line = |rows: &[Row]| frame.line(rows, |r| Some(r.v));
    // One camera: its curves alone. One that is switched off or gone is none.
    if let Some(id) = chosen {
        let key = format!("cam:{id}");
        let state = last_states(c, &key)?.remove(&key);
        if !offered(state.as_ref()) {
            // Unknown is not the same as switched off or gone: only those are named.
            return Ok(json!({ "chosen": null, "off": if state.is_some() { vec![id] } else { vec![] } }));
        }
        let changes = Statistics::states_of(c, &key, frame.from, frame.to)?.into_iter().find(|(k, _, _)| *k == key).map(|e| e.2).unwrap_or_default();
        let end = frame.to.min(now);
        let without = unsampled(frame, &rows_of(c, frame, "sys.online")?, now);
        let found = outages(&changes, "off", frame.from, end, &without, OUTAGES_AT_MOST);
        let (spans, gaps) = found.json();
        let streams = streams_of(c, frame, &key)?;
        return Ok(json!({ "chosen": {
            "id": id, "name": label_of(c, &key)?,
            "bps": line(&rows_of(c, frame, &format!("{key}.bps"))?),
            "fps": line(&rows_of(c, frame, &format!("{key}.fps"))?),
            "asked": line(&rows_of(c, frame, &format!("{key}.asked"))?),
            "used": line(&rows_of(c, frame, &format!("{key}.used"))?),
            "span": line(&rows_of(c, frame, &format!("{key}.span"))?),
            "streams": streams,
            "outages": spans,
            "gaps": gaps,
            "outagesCut": found.cut,
        } }));
    }
    // Written with every sample that has the status of the system: whether states could be written.
    let alive = rows_of(c, frame, "sys.online")?;
    let last = last_states(c, "cam:")?;
    let off = |key: &str| last.get(key).is_some_and(|v| v == "dis");
    let mut states = Statistics::states_of(c, "cam:", frame.from, frame.to)?;
    states.retain(|(key, _, _)| !off(key));
    let offline = sweep(frame, &alive, &states, |name, _| name.to_string());
    // Every series of the cameras by key, read once: then each curve is one reading.
    let ids: HashMap<String, i64> = Statistics::series(c, "cam:")?.into_iter().map(|(id, key, _)| (key, id)).collect();
    let curve = |key: String| -> rusqlite::Result<Vec<Row>> {
        match ids.get(&key) {
            Some(&id) => Ok(frame.merge(Statistics::read_rows(c, id, frame.res_for(&key), frame.from, frame.to)?)),
            None => Ok(vec![]),
        }
    };
    // All together: the bit rates added up, the frames a second on average.
    let (mut bps, mut fps) = (vec![None; frame.count()], vec![None; frame.count()]);
    let mut with_fps = vec![0u32; frame.count()];
    // The used space added up; of the recording spans the shortest, with the camera that has it.
    let mut used = vec![None; frame.count()];
    let mut span: Vec<Option<f64>> = vec![None; frame.count()];
    let mut span_of = vec![String::new(); frame.count()];
    for (key, name, _) in states.iter().take(5000) {
        add_onto(&mut bps, &line(&curve(format!("{key}.bps"))?));
        let one = line(&curve(format!("{key}.fps"))?);
        add_onto(&mut fps, &one);
        with_fps.iter_mut().zip(&one).for_each(|(n, v)| *n += u32::from(v.is_some()));
        add_onto(&mut used, &line(&curve(format!("{key}.used"))?));
        for (i, v) in line(&curve(format!("{key}.span"))?).into_iter().enumerate() {
            if v.is_some_and(|v| span[i].is_none_or(|least| v < least)) {
                span[i] = v;
                span_of[i].clone_from(name);
            }
        }
    }
    let fps: Vec<Option<f64>> = fps.iter().zip(with_fps).map(|(sum, n)| sum.map(|s| (s / f64::from(n.max(1)) * 100.0).round() / 100.0)).collect();
    let list: Vec<Value> = Statistics::with_states(c, "cam:")?.into_iter().filter(|(_, key, _)| offered(last.get(key))).map(|(_, key, name)| json!({ "id": key.trim_start_matches("cam:"), "name": name })).collect();
    let online = line(&rows_of(c, frame, "sys.online")?);
    let unlicensed = line(&rows_of(c, frame, "sys.unlicensed")?);
    Ok(json!({ "offline": offline, "cameras": list, "off": switched_off(last.iter()), "total": { "bps": bps, "fps": fps, "used": used, "span": span, "spanOf": span_of, "online": online, "unlicensed": unlicensed } }))
}

/// One measure of each of the cameras asked, by name and id: a line, or for outages when it was offline. One
/// that is switched off, gone or not known is left out.
fn cameras_each(c: &Open, frame: &Frame, each: &Each, now: i64) -> rusqlite::Result<Value> {
    let last = last_states(c, "cam:")?;
    let series: HashMap<String, (i64, String)> = Statistics::series(c, "cam:")?.into_iter().map(|(id, key, label)| (key, (id, label))).collect();
    let asked: Vec<(&String, String)> = each.ids.iter().map(|id| (id, format!("cam:{id}"))).filter(|(_, key)| offered(last.get(key))).collect();
    let outage_lines = each.what == "outages";
    let states: HashMap<String, Vec<(i64, String)>> = if outage_lines { Statistics::states_of(c, "cam:", frame.from, frame.to)?.into_iter().map(|(key, _, changes)| (key, changes)).collect() } else { HashMap::new() };
    let most = EACH_OUTAGES / asked.len().max(1);
    let without = if outage_lines { unsampled(frame, &rows_of(c, frame, "sys.online")?, now) } else { vec![] };
    let off = switched_off(each.ids.iter().filter_map(|id| last.get_key_value(&format!("cam:{id}"))));
    let mut list = vec![];
    for (id, key) in asked {
        let name = series.get(&key).map_or("", |(_, label)| label.as_str());
        if outage_lines {
            let found = outages(states.get(&key).map_or(&[][..], Vec::as_slice), "off", frame.from, frame.to.min(now), &without, most);
            let (spans, gaps) = found.json();
            list.push(json!({ "id": id, "name": name, "outages": spans, "gaps": gaps, "cut": found.cut }));
        } else {
            let curve = |end: &str| -> rusqlite::Result<Vec<Option<f64>>> {
                let curve = format!("{key}.{end}");
                let rows = match series.get(&curve) {
                    Some((sid, _)) => frame.merge(Statistics::read_rows(c, *sid, frame.res_for(&curve), frame.from, frame.to)?),
                    None => vec![],
                };
                Ok(frame.line(&rows, |r| Some(r.v)))
            };
            let mut one = json!({ "id": id, "name": name, "values": curve(each.what)? });
            if each.one.contains(id) {
                match each.what {
                    "bps" => one["streams"] = json!(streams_of(c, frame, &key)?),
                    "fps" => one["asked"] = json!(curve("asked")?),
                    _ => {}
                }
            }
            list.push(one);
        }
    }
    Ok(json!({ "each": list, "off": off, "leftOut": each.left_out }))
}

fn service(c: &Open, frame: &Frame) -> rusqlite::Result<Value> {
    // Levels show the highest within a point, what flows the average, counts a number a minute.
    let most = |key: &str| -> rusqlite::Result<Vec<Option<f64>>> { Ok(frame.line(&rows_of(c, frame, key)?, |x| Some(x.hi))) };
    let average = |key: &str| -> rusqlite::Result<Vec<Option<f64>>> { Ok(frame.line(&rows_of(c, frame, key)?, |x| Some(x.v))) };
    Ok(json!({
        "viewing": { "live": most("svc.live")?, "archive": most("svc.archive")?, "exports": most("svc.exports")? },
        "people": most("svc.people")?,
        "sent": average("svc.sent")?,
        "memory": average("svc.memory")?,
        "cpu": average("svc.cpu")?,
        "pages": frame.line(&rows_of(c, frame, "svc.route")?, |x| x.hist.as_ref()?.quantile(0.5)),
        "warnings": counted_per_minute(frame, &rows_of(c, frame, "svc.warnings")?),
        "errors": counted_per_minute(frame, &rows_of(c, frame, "svc.errors")?),
    }))
}

// ---------- taking a sample

/// What a sample needs that is not counted between samples: kept by the loop of `run`.
struct Taking {
    failover: Vec<(String, String)>,
    failover_read: Option<Instant>,
    cpu: Option<(Instant, f64)>,
    sent: u64,
    warnings: u64,
    errors: u64,
    held: Option<u64>,
}

/// The state written of a camera. One of a recording server that is switched off counts as switched off: the status
/// only says unknown of it, and it would be offered and counted.
fn camera_state(state: CamState, recorder_off: bool) -> &'static str {
    match state {
        CamState::Unknown if recorder_off => "dis",
        CamState::Online => "on",
        CamState::Offline => "off",
        CamState::Unlicensed => "unl",
        CamState::Disabled => "dis",
        CamState::Unknown => "unk",
    }
}

/// Whether a camera is asked how far back it records: it and its recording server (`on`, ids in small letters) are on.
fn asked_for_span(state: CamState, id: &str, recorder: &str, on: &HashSet<String>) -> bool {
    state != CamState::Disabled && on.contains(&recorder.to_lowercase()) && uuid::Uuid::parse_str(id).is_ok()
}

/// The used space and the recording span of one camera: what is not known writes nothing.
fn camera_storage(s: &mut Sample, key: &str, name: &str, used: Option<u64>, span: Option<f64>) {
    if let Some(bytes) = used {
        s.gauge(format!("{key}.used"), name, false, bytes as f64);
    }
    if let Some(seconds) = span {
        s.gauge(format!("{key}.span"), name, false, seconds);
    }
}

fn gather(app: &AppState, w: Window, k: &mut Taking, spans: &Spans) -> Sample {
    let mut s = Sample::default();
    s.hist("ms.answer", "Milestone", true, w.milestone);
    s.gauge("ms.wait", "Longest wait for a slot", true, w.wait_most as f64);
    // Counted by the client since the start of the service: written as the number within the sample.
    let held = crate::milestone::stats()["requests"]["heldBack"].as_u64().unwrap_or(0);
    s.gauge("ms.held", "Requests held back", true, held.saturating_sub(k.held.unwrap_or(held)) as f64);
    k.held = Some(held);
    s.hist("svc.route", "Pages", true, w.routes);
    s.gauge("svc.people", "People signed in", true, app.people() as f64);
    s.gauge("svc.live", "Live streams", true, app.live.figures()["streams"].as_f64().unwrap_or(0.0));
    s.gauge("svc.archive", "Archive sessions", true, app.archive.open() as f64);
    s.gauge("svc.exports", "Exports writing", true, app.exports.figures()["writing"].as_f64().unwrap_or(0.0));
    let sent = SENT.load(Relaxed);
    s.gauge("svc.sent", "Sent to browsers", true, sent.saturating_sub(k.sent) as f64 / EVERY as f64);
    k.sent = sent;
    let (warnings, errors) = (WARNINGS.load(Relaxed), ERRORS.load(Relaxed));
    s.gauge("svc.warnings", "Warnings", true, warnings.saturating_sub(k.warnings) as f64);
    s.gauge("svc.errors", "Errors", true, errors.saturating_sub(k.errors) as f64);
    (k.warnings, k.errors) = (warnings, errors);
    if let Some((now, _, _)) = crate::win::process_memory() {
        s.gauge("svc.memory", "Memory", true, now as f64 / 1048576.0);
    }
    if let Some(busy) = crate::win::process_cpu_seconds() {
        let at = Instant::now();
        if let Some((then, before)) = k.cpu {
            let cpus = std::thread::available_parallelism().map_or(1, |n| n.get()) as f64;
            let wall = at.duration_since(then).as_secs_f64();
            if wall > 0.0 {
                s.gauge("svc.cpu", "Processor", true, ((busy - before) / wall / cpus * 100.0).clamp(0.0, 100.0));
            }
        }
        k.cpu = Some((at, busy));
    }
    if let Some(status) = app.sysstatus.sampled() {
        let mut states = vec![];
        let (mut online, mut offline, mut unlicensed) = (0, 0, 0);
        for r in &status.recorders {
            let key = format!("rs:{}", r.id.to_lowercase());
            let failover = k.failover.iter().find(|(host, _)| !host.is_empty() && host.eq_ignore_ascii_case(&r.host)).map(|(_, name)| name.clone());
            let state = match (r.enabled, failover, r.ok, r.unreachable || r.attach.is_some()) {
                (false, _, _, _) => "dis".to_string(),
                (true, Some(by), _, _) => format!("fo:{by}"),
                (true, None, true, _) => "ok".to_string(),
                (true, None, false, true) => "down".to_string(),
                _ => "unk".to_string(),
            };
            states.push((key.clone(), r.name.clone(), state));
            if let Some(h) = w.recorders.get(&r.id.to_lowercase()) {
                s.hist(format!("{key}.answer"), r.name.clone(), true, h.clone());
            }
            if let Some(b) = r.bytes_per_second {
                s.gauge(format!("{key}.in"), r.name.clone(), true, b as f64);
            }
            if let Some(b) = r.recorded_bytes_per_second {
                s.gauge(format!("{key}.rec"), r.name.clone(), true, b as f64);
            }
            if r.enabled {
                s.gauge(format!("{key}.online"), r.name.clone(), true, r.cameras_online as f64);
                s.gauge(format!("{key}.offline"), r.name.clone(), true, r.cameras_offline as f64);
            }
            for st in &r.storages {
                if let Some(p) = st.percent {
                    s.gauge(format!("st:{}:{}.pct", r.id.to_lowercase(), st.id.to_lowercase()), st.name.clone(), true, p);
                }
            }
        }
        let ids = |enabled: bool| status.recorders.iter().filter(|r| r.enabled == enabled).map(|r| r.id.to_lowercase()).collect::<HashSet<String>>();
        let (on, off) = (ids(true), ids(false));
        for (row, streams) in &status.cameras {
            let key = format!("cam:{}", row.id.to_lowercase());
            let state = camera_state(row.state, off.contains(&row.recorder_id.to_lowercase()));
            match row.state {
                CamState::Online => online += 1,
                CamState::Offline => offline += 1,
                CamState::Unlicensed => unlicensed += 1,
                _ => {}
            }
            states.push((key.clone(), row.name.clone(), state.to_string()));
            if !streams.is_empty() {
                s.gauge(format!("{key}.bps"), row.name.clone(), false, streams.iter().map(|x| x.bps).sum::<u64>() as f64);
                for x in streams {
                    let what = match (x.recording, x.live) {
                        (true, true) => "recorded and live",
                        (true, false) => "recorded",
                        (false, true) => "live",
                        _ => "not used",
                    };
                    s.gauge(format!("{key}.s:{}", x.id.to_lowercase()), format!("{} ({what})", x.name), false, x.bps as f64);
                }
            }
            if let Some(f) = row.fps {
                s.gauge(format!("{key}.fps"), row.name.clone(), false, f);
            }
            if let Some(f) = row.fps_requested {
                s.gauge(format!("{key}.asked"), row.name.clone(), false, f);
            }
            // A span read a while ago counts only while the recording server says how the camera is.
            let span = (!matches!(row.state, CamState::Unknown | CamState::Disabled)).then(|| spans.held(&row.id.to_lowercase(), Instant::now())).flatten();
            camera_storage(&mut s, &key, &row.name, row.used_bytes, span);
        }
        spans.set_cameras(status.cameras.iter().filter(|(row, _)| asked_for_span(row.state, &row.id, &row.recorder_id, &on)).map(|(row, _)| (row.id.to_lowercase(), row.recorder_id.to_lowercase())).collect());
        s.gauge("sys.online", "Cameras online", true, f64::from(online));
        s.gauge("sys.offline", "Cameras offline", true, f64::from(offline));
        s.gauge("sys.unlicensed", "Cameras not licensed", true, f64::from(unlicensed));
        s.states = Some(states);
    }
    s
}

/// Seconds until the next multiple of `EVERY` on the clock.
fn until_next() -> Duration {
    let ms = chrono::Utc::now().timestamp_millis();
    let every = EVERY * 1000;
    Duration::from_millis(u64::try_from(every - ms.rem_euclid(every)).unwrap_or(1000).max(200))
}

/// Writes the running points when it is dropped.
struct AtTheEnd(Arc<Statistics>);

impl Drop for AtTheEnd {
    fn drop(&mut self) {
        self.0.write_running();
    }
}

// ---------- how far back the recordings of each camera reach

/// Each enabled camera is asked once in this time at most, the calls spread evenly over it.
const SPAN_EVERY: Duration = Duration::from_secs(3600);
/// Never more often than this, however many cameras there are.
const SPAN_GAP: Duration = Duration::from_millis(500);
pub(crate) const SPAN_WITHIN: Duration = Duration::from_secs(10);
/// A span that was read is written with every sample until it is this old.
const SPAN_HELD: Duration = Duration::from_secs(2 * 3600);
const SPAN_CAMERAS_AT_MOST: usize = 5000;
/// A recording server that failed so many cameras in a row is not asked for the rest of the round.
const SPAN_FAILURES: u32 = 3;
/// The longest the asking sleeps: cameras may have come meanwhile.
const SPAN_IDLE: Duration = Duration::from_secs(5);

/// Whose turn it is and what was read. One call at a time for the whole service, so never two to a recording server.
/// The health of XRules (`xengine\health.rs`) paces its own reading of the recordings with one of these.
#[derive(Default)]
pub(crate) struct Spans(Mutex<SpanState>, Option<&'static str>);

#[derive(Default)]
struct SpanState {
    /// Camera and its recording server, of the cameras that are on, as the last sample saw them.
    cameras: Vec<(String, String)>,
    tried: HashMap<String, Instant>,
    /// Seconds the recordings of a camera reached back, and when that was read.
    held: HashMap<String, (f64, Instant)>,
    last: Option<Instant>,
    /// Of the round: cameras that had their turn, those read, those that failed, what one of them said, and the
    /// failures in a row of each recording server.
    had: usize,
    read: usize,
    failed: usize,
    said: String,
    failures: HashMap<String, u32>,
}

impl Spans {
    /// One whose lines in the log are of `part`, not of the statistics.
    pub(crate) fn for_part(part: &'static str) -> Spans {
        Spans(Mutex::default(), Some(part))
    }

    /// Whether the turn just answered was the last of its round.
    pub(crate) fn round_over(&self) -> bool {
        self.lock().had == 0
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, SpanState> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(crate) fn set_cameras(&self, mut cameras: Vec<(String, String)>) {
        cameras.truncate(SPAN_CAMERAS_AT_MOST);
        let mut s = self.lock();
        let ids: HashSet<&str> = cameras.iter().map(|(c, _)| c.as_str()).collect();
        s.held.retain(|id, _| ids.contains(id.as_str()));
        // Statistics switched off and on again ask nothing sooner than the hour allows.
        if !cameras.is_empty() {
            s.tried.retain(|id, _| ids.contains(id.as_str()));
        }
        drop(ids);
        s.cameras = cameras;
    }

    fn gap(cameras: usize) -> Option<Duration> {
        Some((SPAN_EVERY / u32::try_from(cameras).ok().filter(|n| *n > 0)?).max(SPAN_GAP))
    }

    /// How long to sleep before the next look: what is left of the gap since the last turn, so that the turns come at
    /// that pace and not at a tick of their own.
    pub(crate) fn wait(&self, now: Instant) -> Duration {
        let s = self.lock();
        let Some(gap) = Self::gap(s.cameras.len()) else { return SPAN_IDLE };
        let left = s.last.map_or(Duration::ZERO, |at| (at + gap).saturating_duration_since(now));
        if !left.is_zero() {
            return left.min(SPAN_IDLE);
        }
        let due = s.cameras.iter().any(|(c, _)| s.tried.get(c).is_none_or(|at| now.saturating_duration_since(*at) >= SPAN_EVERY));
        if due { Duration::ZERO } else { SPAN_GAP }
    }

    /// Whether a recording server gets no call now: it is left alone (`reach`), or it failed too often this round.
    pub(crate) fn skips(&self, recorder: &str, reach: Option<Duration>) -> bool {
        reach.is_some() || self.lock().failures.get(recorder).is_some_and(|n| *n >= SPAN_FAILURES)
    }

    /// The camera and recording server whose turn it is now: one never asked first, then the one asked longest ago.
    pub(crate) fn next(&self, now: Instant) -> Option<(String, String)> {
        let mut s = self.lock();
        let gap = Self::gap(s.cameras.len())?;
        if s.last.is_some_and(|at| now.saturating_duration_since(at) < gap) {
            return None;
        }
        let due = s.cameras.iter().filter(|(c, _)| s.tried.get(c).is_none_or(|at| now.saturating_duration_since(*at) >= SPAN_EVERY)).min_by_key(|(c, _)| s.tried.get(c).copied()).cloned()?;
        s.tried.insert(due.0.clone(), now);
        s.last = Some(now);
        Some(due)
    }

    /// What the turn of a camera brought: None when it was not asked (its recording server is skipped). At the end of
    /// a round: one WARN line when something failed, "read again" only when a camera was read. Answers which of the two
    /// was said.
    pub(crate) fn answered(&self, camera: &str, recorder: &str, got: Option<Result<Option<i64>, String>>, now_ms: i64, now: Instant) -> Option<bool> {
        let mut s = self.lock();
        s.had += 1;
        if let Some(got) = &got {
            if got.is_ok() {
                s.read += 1;
                s.failures.remove(recorder);
            } else {
                *s.failures.entry(recorder.to_string()).or_default() += 1;
            }
        }
        match got {
            Some(Ok(Some(begin))) => {
                s.held.insert(camera.to_string(), (now_ms.saturating_sub(begin).max(0) as f64 / 1000.0, now));
            }
            Some(Ok(None)) => {
                s.held.remove(camera);
            }
            Some(Err(said)) => {
                s.held.remove(camera);
                s.failed += 1;
                s.said = said;
            }
            None => {}
        }
        if s.had < s.cameras.len() {
            return None;
        }
        let said = if s.failed > 0 {
            crate::log::trouble(self.1.unwrap_or("statistics"), "span", &format!("recording span not read cameras={} of={} {}", s.failed, s.had, crate::log::kv("said", &s.said)));
            Some(false)
        } else if s.read > 0 {
            crate::log::recovered(self.1.unwrap_or("statistics"), "span", "recording span read");
            Some(true)
        } else {
            None
        };
        (s.had, s.read, s.failed) = (0, 0, 0);
        s.failures.clear();
        said
    }

    fn held(&self, camera: &str, now: Instant) -> Option<f64> {
        self.lock().held.get(camera).filter(|(_, at)| now.saturating_duration_since(*at) < SPAN_HELD).map(|(seconds, _)| *seconds)
    }
}

/// Asks one camera after the other for its oldest recording, with the token of the service.
async fn read_spans(app: &AppState, spans: &Spans) {
    loop {
        tokio::time::sleep(spans.wait(Instant::now())).await;
        let Some((camera, recorder)) = spans.next(Instant::now()) else { continue };
        let found = app.conn.recorders().await.ok().and_then(|all| all.iter().find(|r| r.enabled && !r.uri.is_empty() && r.id.eq_ignore_ascii_case(&recorder)).cloned());
        let got = match found.filter(|r| !spans.skips(&recorder, app.recorders.reach(&r.id).wait())) {
            Some(r) => Some(app.recorders.oldest_recording(&r, &camera, chrono::Utc::now().timestamp_millis(), SPAN_WITHIN).await),
            None => None,
        };
        spans.answered(&camera, &recorder, got, chrono::Utc::now().timestamp_millis(), Instant::now());
    }
}

/// Takes a sample every 30 s while statistics are kept, and asks for the recording spans beside it, for as long as
/// the service runs.
pub async fn run(app: Arc<AppState>) {
    let spans = Spans::default();
    // Both in this one task: the stop of the service ends both.
    tokio::join!(samples(&app, &spans), read_spans(&app, &spans));
}

async fn samples(app: &Arc<AppState>, spans: &Spans) {
    let mut k = Taking { failover: vec![], failover_read: None, cpu: None, sent: SENT.load(Relaxed), warnings: WARNINGS.load(Relaxed), errors: ERRORS.load(Relaxed), held: None };
    let mut pruned: Option<Instant> = None;
    // Dropped with this task when the service stops (the runtime ends): a stop loses nothing.
    let _at_the_end = AtTheEnd(app.statistics.clone());
    let mut kept = false;
    loop {
        tokio::time::sleep(until_next()).await;
        let w = take();
        let settings = Settings::read(&app.store);
        if !settings.keep {
            if std::mem::take(&mut kept) {
                let stats = app.statistics.clone();
                let _ = tokio::task::spawn_blocking(move || stats.write_running()).await;
            }
            // What happened meanwhile is no figure of the first sample once they are kept again.
            (k.held, k.cpu) = (None, None);
            spans.set_cameras(vec![]);
            (k.sent, k.warnings, k.errors) = (SENT.load(Relaxed), WARNINGS.load(Relaxed), ERRORS.load(Relaxed));
            continue;
        }
        kept = true;
        // Read all the time while statistics are kept, not only while somebody looks at the status.
        app.sysstatus.touch();
        if k.failover_read.is_none_or(|at| at.elapsed() >= FAILOVER_EVERY) {
            k.failover_read = Some(Instant::now());
            if let Some(ms) = app.conn.client() {
                if let Ok(all) = crate::api::servers::failover_all(&ms).await {
                    k.failover = failover_hosts(&all);
                }
            }
        }
        let sample = gather(app, w, &mut k, spans);
        let at = chrono::Utc::now().timestamp();
        let at = at - at.rem_euclid(EVERY);
        let prune = pruned.is_none_or(|p| p.elapsed() >= PRUNE_EVERY);
        if prune {
            pruned = Some(Instant::now());
        }
        let stats = app.statistics.clone();
        let wrote = tokio::task::spawn_blocking(move || {
            stats.write(at, sample);
            if prune {
                stats.prune(at, settings.max_mb.saturating_mul(1048576));
            }
        })
        .await;
        if let Err(e) = wrote {
            crate::error!("statistics stopped unexpectedly {}", crate::log::kv("said", &e.to_string()));
        }
    }
}

/// Host name and name of every failover server, out of what `failover_all` answers.
fn failover_hosts(all: &Value) -> Vec<(String, String)> {
    let rows = all["groups"].as_array().into_iter().flatten().flat_map(|g| g["servers"].as_array().into_iter().flatten()).chain(all["ungrouped"].as_array().into_iter().flatten());
    rows.map(|f| (f["hostName"].as_str().unwrap_or("").trim().to_string(), f["name"].as_str().unwrap_or("").to_string())).filter(|(h, _)| !h.is_empty()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_file(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("oxc-stats-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir.join("statistics.db")
    }

    fn temp(name: &str) -> Statistics {
        Statistics::new(temp_file(name))
    }

    /// An instance with points of any second, kept long enough that only `all_for` and the size take them.
    const SECONDS: Keeping = Keeping { name: "data storage", fine: 1, fine_for: 30 * 86400, middle_for: 30 * 86400, all_for: None };

    fn hist(times: &[u64]) -> Hist {
        let mut h = Hist::default();
        times.iter().for_each(|t| h.add(*t, true));
        h
    }

    #[test]
    fn answer_times_add_up_and_give_their_median_and_95th_percentile() {
        let mut h = hist(&[10; 90]);
        h.merge(&hist(&[2000; 10]));
        h.add(40, false);
        assert_eq!((h.total(), h.failed, h.max), (101, 1, 2000));
        let median = h.quantile(0.5).unwrap();
        assert!((7.0..=10.0).contains(&median), "{median}");
        let p95 = h.quantile(0.95).unwrap();
        assert!((1500.0..=2000.0).contains(&p95), "{p95}");
        assert_eq!(Hist::from_bytes(&h.bytes()), Some(h.clone()));
        assert_eq!(Hist::default().quantile(0.5), None);
        assert!(Hist::from_bytes(&[1, 2, 3]).is_none());
    }

    fn point(key: &str, fine: bool, v: f64) -> Point {
        Point { key: key.into(), label: key.into(), fine, sums: true, val: Val::Gauge(v) }
    }

    /// A point of the finest fineness only.
    fn raw(key: &str, v: f64) -> Point {
        Point { sums: false, ..point(key, true, v) }
    }

    /// Time and last value of the points of a series as a reading sees them.
    fn lasts(s: &Statistics, key: &str, res: i64) -> Vec<(i64, f64)> {
        let db = s.lock();
        let c = db.conn.as_ref().unwrap();
        let id = c.query_row("SELECT id FROM series WHERE key = ?1", [key], |r| r.get::<_, i64>(0)).unwrap();
        Statistics::read_rows(c, id, res, 0, i64::MAX).unwrap().iter().map(|r| (r.t, r.last)).collect()
    }

    #[test]
    fn a_series_is_written_fine_and_as_five_minute_and_hourly_averages_with_lowest_and_highest() {
        let s = temp("write");
        let t0: i64 = 1_800_000_000; // a whole hour
        for (i, v) in [10.0, 20.0, 30.0].into_iter().enumerate() {
            s.write(t0 + i as i64 * EVERY, Sample { points: vec![point("svc.people", true, v), point("cam:a.fps", false, v)], states: None });
        }
        let db = s.lock();
        let c = db.conn.as_ref().unwrap();
        let id = |key: &str| c.query_row("SELECT id FROM series WHERE key = ?1", [key], |r| r.get::<_, i64>(0)).unwrap();
        let fine = Statistics::read_rows(c, id("svc.people"), EVERY, t0, t0 + 3600).unwrap();
        assert_eq!(fine.iter().map(|r| r.v).collect::<Vec<_>>(), vec![10.0, 20.0, 30.0]);
        let five = Statistics::read_rows(c, id("svc.people"), 300, t0, t0 + 3600).unwrap();
        assert_eq!(five.len(), 1);
        assert_eq!((five[0].v, five[0].lo, five[0].hi), (20.0, 10.0, 30.0));
        assert_eq!(Statistics::read_rows(c, id("cam:a.fps"), EVERY, t0, t0 + 3600).unwrap().len(), 0, "a single camera has no 30-s points");
        assert_eq!(Statistics::read_rows(c, id("cam:a.fps"), 3600, t0, t0 + 3600).unwrap()[0].hi, 30.0);
    }

    /// Time, value, lowest, highest, samples.
    type Stored = (i64, f64, Option<f64>, Option<f64>, i64);

    /// The points of a series as the file has them, whatever is in memory.
    fn in_file(s: &Statistics, key: &str, res: i64) -> Vec<Stored> {
        let db = s.lock();
        let c: &Connection = db.conn.as_ref().unwrap();
        let mut q = c.prepare("SELECT p.t, p.v, p.lo, p.hi, p.n FROM points p JOIN series s ON s.id = p.series WHERE s.key = ?1 AND p.res = ?2 ORDER BY p.t").unwrap();
        let rows = q.query_map(params![key, res], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))).unwrap();
        rows.collect::<rusqlite::Result<_>>().unwrap()
    }

    #[test]
    fn a_running_point_is_read_from_memory_and_written_once_when_its_five_minutes_are_over() {
        let s = temp("running");
        let t0: i64 = 1_800_000_000; // a whole hour
        let sample = |v: f64| Sample { points: vec![point("svc.people", true, v), point("cam:a.fps", false, v)], states: None };
        s.write(t0, sample(10.0));
        let changed = |s: &Statistics| s.lock().conn.as_ref().unwrap().total_changes();
        let before = changed(&s);
        s.write(t0 + 30, Sample { points: vec![point("cam:a.fps", false, 20.0)], states: None });
        assert_eq!(changed(&s), before, "a sample of a camera within its five minutes changes no row of the file");
        s.write(t0 + 60, sample(30.0));
        for key in ["svc.people", "cam:a.fps"] {
            assert_eq!((in_file(&s, key, 300), in_file(&s, key, 3600)), (vec![], vec![]), "{key}");
        }
        assert_eq!(in_file(&s, "svc.people", EVERY).len(), 2, "the points of 30 s are written at once, as ever");
        {
            let db = s.lock();
            let c = db.conn.as_ref().unwrap();
            let id = c.query_row("SELECT id FROM series WHERE key = 'cam:a.fps'", [], |r| r.get::<_, i64>(0)).unwrap();
            let five = Statistics::read_rows(c, id, 300, t0, t0 + 3600).unwrap();
            assert_eq!((five.len(), five[0].t, five[0].v, five[0].lo, five[0].hi, five[0].n), (1, t0, 20.0, 10.0, 30.0, 3.0), "who reads sees the running point");
        }
        // The next five minutes begin: the point that ran and the hour so far are written, each once.
        s.write(t0 + 300, sample(50.0));
        assert_eq!(in_file(&s, "cam:a.fps", 300), vec![(t0, 20.0, Some(10.0), Some(30.0), 3)]);
        assert_eq!(in_file(&s, "cam:a.fps", 3600), vec![(t0, 20.0, Some(10.0), Some(30.0), 3)]);
        assert_eq!(in_file(&s, "svc.people", 300), vec![(t0, 20.0, Some(10.0), Some(30.0), 2)]);
        let db = s.lock();
        let c = db.conn.as_ref().unwrap();
        let id = c.query_row("SELECT id FROM series WHERE key = 'cam:a.fps'", [], |r| r.get::<_, i64>(0)).unwrap();
        let five = Statistics::read_rows(c, id, 300, t0, t0 + 3600).unwrap();
        assert_eq!(five.iter().map(|r| (r.t, r.v)).collect::<Vec<_>>(), vec![(t0, 20.0), (t0 + 300, 50.0)]);
        let hour = Statistics::read_rows(c, id, 3600, t0, t0 + 3600).unwrap();
        assert_eq!((hour.len(), hour[0].v, hour[0].hi, hour[0].n), (1, 27.5, 50.0, 4.0), "the hour as read holds the sample not written yet");
    }

    #[test]
    fn a_stop_writes_the_running_points_and_an_hour_goes_on_after_the_start_with_what_it_held() {
        let s = Arc::new(temp("stop"));
        let t0: i64 = 1_800_000_000; // a whole hour
        let sample = |v: f64| Sample { points: vec![point("cam:a.fps", false, v)], states: None };
        s.write(t0, sample(4.0));
        s.write(t0 + 30, sample(2.0));
        assert_eq!(in_file(&s, "cam:a.fps", 3600), vec![]);
        // The service stops: its task is dropped.
        drop(AtTheEnd(s.clone()));
        assert_eq!(in_file(&s, "cam:a.fps", 300), vec![(t0, 3.0, Some(2.0), Some(4.0), 2)]);
        assert_eq!(in_file(&s, "cam:a.fps", 3600), vec![(t0, 3.0, Some(2.0), Some(4.0), 2)]);
        // It starts anew in the same hour: what the file holds of the hour counts with what comes.
        let path = s.path.clone();
        drop(s);
        let s = Statistics::new(path);
        s.write(t0 + 330, sample(9.0));
        s.write(t0 + 600, sample(1.0));
        assert_eq!(in_file(&s, "cam:a.fps", 300), vec![(t0, 3.0, Some(2.0), Some(4.0), 2), (t0 + 300, 9.0, Some(9.0), Some(9.0), 1)]);
        assert_eq!(in_file(&s, "cam:a.fps", 3600), vec![(t0, 5.0, Some(2.0), Some(9.0), 3)], "samples added, lowest and highest of both");
        s.write_running();
        assert_eq!(in_file(&s, "cam:a.fps", 3600), vec![(t0, 4.0, Some(1.0), Some(9.0), 4)]);
        assert!(s.lock().conn.as_ref().unwrap().acc.is_empty(), "written and forgotten");
        // Deleted: nothing in memory is written into a new file afterwards.
        s.write(t0 + 630, sample(7.0));
        s.delete_all().unwrap();
        s.write_running();
        assert_eq!(s.usage(), (0, None));
    }

    #[test]
    fn a_clock_set_back_writes_each_point_once_and_loses_none() {
        let s = temp("clock");
        let t0: i64 = 1_800_000_000; // a whole hour
        let sample = |v: f64| Sample { points: vec![point("cam:a.fps", false, v)], states: None };
        s.write(t0 + 300, sample(1.0));
        s.write(t0, sample(3.0));
        assert_eq!(in_file(&s, "cam:a.fps", 300), vec![(t0 + 300, 1.0, Some(1.0), Some(1.0), 1)]);
        s.write(t0 + 300, sample(5.0));
        s.write_running();
        assert_eq!(in_file(&s, "cam:a.fps", 300), vec![(t0, 3.0, Some(3.0), Some(3.0), 1), (t0 + 300, 3.0, Some(1.0), Some(5.0), 2)]);
        assert_eq!(in_file(&s, "cam:a.fps", 3600), vec![(t0, 3.0, Some(1.0), Some(5.0), 3)]);
    }

    #[test]
    fn the_ids_of_a_large_sample_all_stay_and_those_no_sample_names_for_an_hour_are_forgotten() {
        let s = temp("ids");
        let t0: i64 = 1_800_000_000; // a whole hour
        let many = 20_050;
        let states = |list: &[&str]| Some(list.iter().map(|k| (k.to_string(), "X".to_string(), "on".to_string())).collect());
        s.write(t0, Sample { points: (0..many).map(|k| point(&format!("cam:{k}.fps"), false, 1.0)).collect(), states: states(&["cam:x"]) });
        assert_eq!(s.lock().ids.len(), many + 1, "more series than a map used to hold: none is asked of the file again");
        s.write(t0 + 2 * SERIES_FOR, Sample { points: vec![point("cam:0.fps", false, 1.0)], states: states(&["cam:x"]) });
        assert_eq!(s.lock().ids.len(), 1);
        // A thing whose state never changed is gone: its id was forgotten, its end is written all the same.
        s.write(t0 + 2 * SERIES_FOR + 30, Sample { points: vec![], states: states(&[]) });
        let db = s.lock();
        let all = Statistics::states_of(db.conn.as_ref().unwrap(), "cam:", t0, t0 + 3 * SERIES_FOR).unwrap();
        assert_eq!(all[0].2, vec![(t0, "on".to_string()), (t0 + 2 * SERIES_FOR + 30, "gone".to_string())]);
    }

    #[test]
    fn only_the_series_that_have_a_state_are_asked_for_their_changes_and_the_answer_is_the_same() {
        let s = temp("states-asked");
        let t0 = 1_800_000_000;
        let figures = || (0..3).flat_map(|k| ["fps", "bps", "asked", "s:1.fps"].map(|end| point(&format!("cam:{k}.{end}"), false, 1.0))).chain([point("svc.people", true, 1.0)]).collect::<Vec<_>>();
        let states = |list: &[(&str, &str)]| Some(list.iter().map(|(k, v)| (k.to_string(), format!("name of {k}"), v.to_string())).collect());
        s.write(t0, Sample { points: figures(), states: states(&[("cam:0", "on"), ("cam:1", "off"), ("rs:r", "on")]) });
        s.write(t0 + 30, Sample { points: figures(), states: states(&[("cam:0", "off"), ("cam:1", "off"), ("rs:r", "on")]) });
        let db = s.lock();
        let c = db.conn.as_ref().unwrap();
        let keys = |list: Vec<(i64, String, String)>| list.into_iter().map(|(_, key, _)| key).collect::<Vec<_>>();
        // Twelve series of figures and two of states under "cam:": the two are asked.
        assert_eq!(keys(Statistics::series(c, "cam:").unwrap()).len(), 14);
        assert_eq!(keys(Statistics::with_states(c, "cam:").unwrap()), ["cam:0", "cam:1"]);
        assert_eq!(keys(Statistics::with_states(c, "rs:").unwrap()), ["rs:r"]);
        assert_eq!(keys(Statistics::with_states(c, "svc.").unwrap()), Vec::<String>::new());
        // And the answer is what asking every series gives.
        let asked_of_all: Vec<Entity> = Statistics::series(c, "cam:").unwrap().into_iter().filter_map(|(id, key, label)| {
            let mut q = c.prepare("SELECT t, v FROM states WHERE series = ?1 ORDER BY t").unwrap();
            let changes: Vec<(i64, String)> = q.query_map(params![id], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().collect::<rusqlite::Result<_>>().unwrap();
            (!changes.is_empty()).then_some((key, label, changes))
        }).collect();
        let all = Statistics::states_of(c, "cam:", t0, t0 + 100).unwrap();
        assert_eq!(all, asked_of_all);
        assert_eq!(all, vec![("cam:0".to_string(), "name of cam:0".to_string(), vec![(t0, "on".to_string()), (t0 + 30, "off".to_string())]), ("cam:1".to_string(), "name of cam:1".to_string(), vec![(t0, "off".to_string())])]);
    }

    #[test]
    fn a_state_is_written_when_it_changes_and_gone_when_its_thing_is() {
        let s = temp("states");
        let t0 = 1_800_000_000;
        let states = |list: &[(&str, &str)]| Some(list.iter().map(|(k, v)| (k.to_string(), format!("name of {k}"), v.to_string())).collect());
        s.write(t0, Sample { points: vec![], states: states(&[("cam:a", "on"), ("cam:b", "on")]) });
        s.write(t0 + 30, Sample { points: vec![], states: states(&[("cam:a", "on"), ("cam:b", "off")]) });
        s.write(t0 + 60, Sample { points: vec![], states: states(&[("cam:a", "on")]) });
        let db = s.lock();
        let c = db.conn.as_ref().unwrap();
        let all = Statistics::states_of(c, "cam:", t0, t0 + 100).unwrap();
        assert_eq!(all[0].2, vec![(t0, "on".to_string())]);
        assert_eq!(all[1].2, vec![(t0, "on".into()), (t0 + 30, "off".into()), (t0 + 60, "gone".into())]);
    }

    #[test]
    fn after_a_restart_a_point_goes_on_with_what_it_held_and_a_thing_deleted_meanwhile_is_gone() {
        let s = temp("restart");
        let t0: i64 = 1_800_000_000; // a whole hour
        let states = |list: &[(&str, &str)]| Some(list.iter().map(|(k, v)| (k.to_string(), format!("name of {k}"), v.to_string())).collect());
        s.write(t0, Sample { points: vec![point("svc.errors", true, 4.0)], states: states(&[("cam:a", "off"), ("cam:b", "on")]) });
        s.write(t0 + 30, Sample { points: vec![point("svc.errors", true, 2.0)], states: states(&[("cam:a", "off"), ("cam:b", "on")]) });
        // The service stops and starts anew: nothing in memory, the file as it was. Camera a was deleted meanwhile.
        s.write_running();
        let s = Statistics::new(s.path.clone());
        s.write(t0 + 90, Sample { points: vec![point("svc.errors", true, 6.0)], states: states(&[("cam:b", "on")]) });
        let db = s.lock();
        let c = db.conn.as_ref().unwrap();
        let id = c.query_row("SELECT id FROM series WHERE key = 'svc.errors'", [], |r| r.get::<_, i64>(0)).unwrap();
        let hour = Statistics::read_rows(c, id, 3600, t0, t0 + 3600).unwrap();
        assert_eq!((hour.len(), hour[0].total(), hour[0].lo, hour[0].hi), (1, 12.0, 2.0, 6.0), "all three samples, also those before the start");
        // Counts add up whatever the fineness that is read.
        let frame = Frame::of(t0, t0 + 86400, t0 + 86400);
        assert_eq!(frame.merge(Statistics::read_rows(c, id, frame.res, t0, t0 + 86400).unwrap()).iter().map(Row::total).sum::<f64>(), 12.0);
        let all = Statistics::states_of(c, "cam:", t0, t0 + 100).unwrap();
        assert_eq!(all[0].2.last(), Some(&(t0 + 90, "gone".to_string())));
        assert_eq!(all[1].2, vec![(t0, "on".to_string())], "unchanged after the start: nothing written");
    }

    #[test]
    fn the_worst_state_within_a_point_counts_and_names_who_had_it() {
        let frame = Frame { from: 0, to: 300, res: 30, step: 100 };
        let alive: Vec<Row> = [0, 100, 200].iter().map(|t| Row { t: *t, v: 1.0, lo: 1.0, hi: 1.0, last: 1.0, hist: None, n: 1.0 }).collect();
        let entities = vec![
            ("cam:a".to_string(), "Gate".to_string(), vec![(0, "on".to_string()), (150, "off".to_string()), (160, "on".to_string())]),
            ("cam:b".to_string(), "Yard".to_string(), vec![(0, "on".to_string())]),
        ];
        let v = sweep(&frame, &alive[..2], &entities, |n, _| n.to_string());
        assert_eq!(v["bad"], json!([0, 1, null]), "the point without a sample of the service is null");
        assert_eq!(v["good"], json!([2, 1, null]));
        assert_eq!(v["badNames"][1], json!(["Gate"]));
    }

    #[test]
    fn a_point_where_every_state_is_unknown_is_null_and_not_a_count_of_nothing_offline() {
        let frame = Frame { from: 0, to: 200, res: 30, step: 100 };
        let alive: Vec<Row> = [0, 100].iter().map(|t| Row { t: *t, v: 1.0, lo: 1.0, hi: 1.0, last: 1.0, hist: None, n: 1.0 }).collect();
        let entities = vec![
            ("cam:a".to_string(), "Gate".to_string(), vec![(0, "unk".to_string())]),
            ("cam:b".to_string(), "Yard".to_string(), vec![(0, "unk".to_string()), (100, "on".to_string())]),
        ];
        let v = sweep(&frame, &alive, &entities, |n, _| n.to_string());
        assert_eq!((&v["bad"], &v["good"], &v["unknown"]), (&json!([null, 0]), &json!([null, 1]), &json!([null, 1])), "{v}");
    }

    #[test]
    fn outages_are_reckoned_from_the_changes() {
        // Only the time offline, cut to the range.
        let s = |v: &str| v.to_string();
        let seen = vec![(0, s("off")), (100, s("on")), (200, s("off")), (250, s("off")), (300, s("unl")), (400, s("off"))];
        assert_eq!(outages(&seen, "off", 50, 1000, &[], 10), Outages { spans: vec![(50, 100), (200, 300), (400, 1000)], gaps: vec![], cut: false });
        assert_eq!(outages(&seen, "off", 100, 200, &[], 10), Outages::default());
    }

    #[test]
    fn what_is_not_known_is_a_gap_and_no_outage_and_not_online() {
        let s = |v: &str| v.to_string();
        // There from 100 on; unknown from 300, offline from 400, gone from 700; no sample from 500 to 600.
        let seen = vec![(100, s("on")), (300, s("unk")), (400, s("off")), (700, s("gone"))];
        assert_eq!(outages(&seen, "off", 0, 800, &[(500, 600)], 10), Outages { spans: vec![(400, 500), (600, 700)], gaps: vec![(0, 100), (300, 400), (500, 600), (700, 800)], cut: false });
        assert_eq!(outages(&[], "off", 0, 800, &[], 10).gaps, vec![(0, 800)], "nothing was ever written of it");
    }

    #[test]
    fn the_time_without_a_sample_is_what_the_points_leave_free_but_not_the_newest_minute_or_one_late_sample() {
        let frame = Frame { from: 0, to: 300, res: 30, step: 30 };
        let alive: Vec<Row> = [0, 60, 150].iter().map(|t| Row { t: *t, v: 1.0, lo: 1.0, hi: 1.0, last: 1.0, hist: None, n: 1.0 }).collect();
        // Missing: 30 (one, a late sample), 90 and 120, 180 to 300 (of which the last minute does not count).
        assert_eq!(unsampled(&frame, &alive, 300), vec![(90, 150), (180, 240)]);
    }

    #[test]
    fn what_was_left_out_of_the_outages_is_a_gap_and_not_online() {
        let s = |v: &str| v.to_string();
        let many: Vec<(i64, String)> = (0..2 * (OUTAGES_AT_MOST as i64 + 5)).map(|i| (i * 10, s(if i % 2 == 0 { "off" } else { "on" }))).collect();
        let kept = outages(&many, "off", 0, i64::MAX, &[], OUTAGES_AT_MOST);
        assert!(kept.cut && kept.spans.len() == OUTAGES_AT_MOST && kept.spans.last() == Some(&((2 * (OUTAGES_AT_MOST as i64 + 5) - 2) * 10, (2 * (OUTAGES_AT_MOST as i64 + 5) - 1) * 10)));
        assert_eq!(kept.gaps, vec![(0, kept.spans[0].0)]);
        // Gaps are capped the same way.
        let flaps: Vec<(i64, String)> = (0..10).map(|i| (i * 10, s(if i % 2 == 0 { "unk" } else { "on" }))).collect();
        assert_eq!(outages(&flaps, "off", 0, 100, &[], 2), Outages { spans: vec![], gaps: vec![(0, 70), (80, 90)], cut: true });
    }

    #[test]
    fn a_disabled_camera_is_neither_offered_nor_counted() {
        let s = temp("disabled-camera");
        let t0: i64 = 1_800_000_000; // a whole hour
        let states = |b: &str| Some(vec![("cam:a".to_string(), "Gate".to_string(), "on".to_string()), ("cam:b".to_string(), "Yard".to_string(), b.to_string())]);
        let points = vec![point("sys.online", true, 1.0), point("cam:a.bps", false, 100.0), point("cam:b.bps", false, 50.0), point("cam:a.fps", false, 10.0), point("cam:b.fps", false, 30.0)];
        // b was offline, then it was switched off.
        s.write(t0, Sample { points, states: states("off") });
        s.write(t0 + 30, Sample { points: vec![point("svc.people", true, 1.0)], states: states("dis") });
        let ask = |camera: Option<&str>| s.answer(&Ask { part: Part::Cameras, from: t0, to: t0 + 3600, camera: camera.map(str::to_string), each: None }, t0 + 3600).unwrap();
        let all = ask(None);
        assert_eq!(all["cameras"], json!([{ "id": "a", "name": "Gate" }]));
        assert_eq!((&all["total"]["bps"][0], &all["total"]["fps"][0], &all["offline"]["bad"][0]), (&json!(100.0), &json!(10.0), &json!(0)), "{all}");
        assert_eq!(ask(Some("b"))["chosen"], Value::Null);
        assert_eq!(ask(Some("a"))["chosen"]["bps"][0], json!(100.0));
    }

    #[test]
    fn many_cameras_are_read_at_once_each_with_its_line_without_the_disabled_gone_and_unknown_ones() {
        let s = temp("each");
        let t0: i64 = 1_800_000_000; // a whole hour
        let states = |list: &[(&str, &str)]| Some(list.iter().map(|(k, v)| (format!("cam:{k}"), format!("name {k}"), v.to_string())).collect());
        let points = vec![point("sys.online", true, 1.0), point("cam:a.bps", false, 100.0), point("cam:b.bps", false, 50.0), point("cam:c.bps", false, 9.0), point("cam:d.bps", false, 7.0), point("cam:a.s:x", false, 100.0), point("cam:b.s:x", false, 50.0)];
        s.write(t0, Sample { points, states: states(&[("a", "on"), ("b", "off"), ("c", "on"), ("d", "on")]) });
        s.write(t0 + 30, Sample { points: vec![point("sys.online", true, 1.0)], states: states(&[("a", "on"), ("b", "off"), ("c", "dis")]) });
        let ask = |each: &str| {
            let q = HashMap::from([("from".to_string(), (t0 * 1000).to_string()), ("to".to_string(), ((t0 + 60) * 1000).to_string()), ("each".to_string(), each.to_string()), ("ids".to_string(), "b,A,c,d,f".to_string()), ("one".to_string(), "a,z".to_string())]);
            s.answer(&Ask::parse("cameras", &q, t0 + 60).unwrap(), t0 + 60).unwrap()
        };
        // c is switched off, d is gone, f was never there.
        let bps = ask("bps");
        let lines = bps["each"].as_array().unwrap();
        assert_eq!(lines.iter().map(|x| (&x["id"], &x["name"], &x["values"][0])).collect::<Vec<_>>(), [(&json!("b"), &json!("name b"), &json!(50.0)), (&json!("a"), &json!("name a"), &json!(100.0))], "{bps}");
        assert_eq!((&bps["leftOut"], lines[0]["values"].as_array().unwrap().len()), (&json!(0), bps["t"].as_array().unwrap().len()));
        // Only what is switched off or gone is named: not what was never there.
        assert_eq!(bps["off"], json!(["c", "d"]), "{bps}");
        // Only the camera that is a row of its own has what is drawn of one.
        assert_eq!((lines[0].get("streams"), &lines[1]["streams"][0]["bps"][0]), (None, &json!(100.0)), "{bps}");
        let off = ask("outages");
        assert_eq!(off["each"][0], json!({ "id": "b", "name": "name b", "outages": [[t0 * 1000, (t0 + 60) * 1000]], "gaps": [], "cut": false }), "{off}");
        assert_eq!(off["each"][1]["outages"], json!([]));
    }

    #[test]
    fn a_reading_of_many_cameras_takes_three_hundred_says_how_many_more_were_asked_and_thins_its_points() {
        let now = 1_800_000_000;
        let ids = (0..IDS_MOST + 5).map(|i| format!("{i:x}")).chain(["0".to_string(), "x y".to_string()]).collect::<Vec<_>>().join(",");
        let mut q = HashMap::from([("each".to_string(), "bps".to_string()), ("ids".to_string(), ids), ("from".to_string(), ((now - 5 * 86400) * 1000).to_string())]);
        let ask = Ask::parse("cameras", &q, now).unwrap();
        let each = ask.each.as_ref().unwrap();
        assert_eq!((each.ids.len(), each.left_out), (IDS_MOST, 5), "one asked twice counts once, what is no id not at all");
        let s = temp("each-cap");
        s.write(now - 3600, Sample { points: vec![point("svc.people", true, 1.0)], states: None });
        let got = s.answer(&ask, now).unwrap();
        assert_eq!((&got["leftOut"], &got["each"]), (&json!(5), &json!([])), "{got}");
        assert!(got["t"].as_array().unwrap().len() <= (EACH_VALUES as usize / IDS_MOST) + 1, "five days are 721 points of one line, of each of 300 cameras {got}");
        q.insert("each".into(), "streams".into());
        assert!(Ask::parse("cameras", &q, now).is_err(), "no other measure");
        assert!(Ask::parse("service", &q, now).unwrap().each.is_none(), "cameras only");
    }

    #[test]
    fn the_used_space_is_added_up_and_of_the_recording_spans_the_shortest_is_named() {
        let s = temp("used-span");
        let t0: i64 = 1_800_000_000; // a whole hour
        let states = Some(vec![("cam:a".to_string(), "Gate".to_string(), "on".to_string()), ("cam:b".to_string(), "Yard".to_string(), "off".to_string()), ("cam:c".to_string(), "Old".to_string(), "dis".to_string())]);
        let mut sample = Sample { points: vec![point("svc.people", true, 1.0), point("sys.online", true, 1.0), point("sys.unlicensed", true, 0.0), point("cam:a.s:x", false, 9.0)], states };
        camera_storage(&mut sample, "cam:a", "Gate", Some(100), Some(7200.0));
        camera_storage(&mut sample, "cam:b", "Yard", Some(50), Some(600.0));
        camera_storage(&mut sample, "cam:c", "Old", Some(1000), Some(1.0));
        s.write(t0, sample);
        let ask = |camera: Option<&str>| s.answer(&Ask { part: Part::Cameras, from: t0, to: t0 + 3600, camera: camera.map(str::to_string), each: None }, t0 + 3600).unwrap();
        let all = ask(None);
        assert_eq!((&all["total"]["used"][0], &all["total"]["span"][0], &all["total"]["spanOf"][0]), (&json!(150.0), &json!(600.0), &json!("Yard")), "{all}");
        assert_eq!((&all["total"]["online"][0], &all["total"]["unlicensed"][0]), (&json!(1.0), &json!(0.0)));
        let one = ask(Some("a"));
        assert_eq!((&one["chosen"]["used"][0], &one["chosen"]["span"][0], &one["chosen"]["streams"][0]["bps"][0]), (&json!(100.0), &json!(7200.0), &json!(9.0)), "{one}");
    }

    #[test]
    fn a_camera_whose_recording_server_says_nothing_writes_no_used_space_and_no_span() {
        let mut s = Sample::default();
        camera_storage(&mut s, "cam:a", "Gate", None, None);
        assert!(s.points.is_empty());
        camera_storage(&mut s, "cam:a", "Gate", Some(5), None);
        assert_eq!(s.points.iter().map(|p| (p.key.as_str(), p.fine)).collect::<Vec<_>>(), [("cam:a.used", false)]);
    }

    #[test]
    fn the_other_kept_figures_come_with_their_parts() {
        let s = temp("figures");
        let t0: i64 = 1_800_000_000; // a whole hour
        let keys = [("ms.wait", 12.0), ("ms.held", 2.0), ("svc.people", 3.0), ("svc.archive", 2.0), ("svc.exports", 1.0), ("svc.sent", 500.0), ("svc.cpu", 7.0), ("svc.warnings", 1.0), ("svc.errors", 3.0), ("rs:a.online", 4.0), ("rs:a.offline", 1.0)];
        let mut points: Vec<Point> = keys.iter().map(|(k, v)| point(k, true, *v)).collect();
        for key in ["ms.answer", "svc.route", "rs:a.answer"] {
            points.push(Point { key: key.into(), label: key.into(), fine: true, sums: true, val: Val::Hist(hist(&[10, 10])) });
        }
        s.write(t0, Sample { points, states: Some(vec![("rs:a".to_string(), "One".to_string(), "ok".to_string())]) });
        let ask = |part| s.answer(&Ask { part, from: t0, to: t0 + 3600, camera: None, each: None }, t0 + 3600).unwrap();
        let m = ask(Part::Milestone);
        assert_eq!((&m["wait"][0], &m["held"][0], &m["requests"]["total"][0]), (&json!(12.0), &json!(4.0), &json!(4.0)), "{m}");
        let v = ask(Part::Service);
        assert_eq!((&v["viewing"]["archive"][0], &v["viewing"]["exports"][0], &v["people"][0], &v["sent"][0]), (&json!(2.0), &json!(1.0), &json!(3.0), &json!(500.0)), "{v}");
        assert_eq!((&v["cpu"][0], &v["warnings"][0], &v["errors"][0]), (&json!(7.0), &json!(2.0), &json!(6.0)));
        assert!(v["pages"][0].is_number());
        let r = ask(Part::Recorders);
        assert_eq!((&r["recorders"][0]["online"][0], &r["recorders"][0]["offline"][0], &r["total"]["online"][0]), (&json!(4.0), &json!(1.0), &json!(4.0)), "{r}");
        assert!(r["recorders"][0]["answer"][0].is_number());
    }

    #[test]
    fn the_recording_spans_are_asked_one_at_a_time_spread_over_an_hour_and_each_camera_once_in_it() {
        let spans = Spans::default();
        let t0 = Instant::now();
        assert_eq!(spans.next(t0), None, "no cameras yet");
        let cameras = || vec![("a".to_string(), "r".to_string()), ("b".to_string(), "r".to_string())];
        spans.set_cameras(cameras());
        let at = |s: u64| t0 + Duration::from_secs(s);
        assert_eq!(spans.next(at(0)).unwrap().0, "a");
        assert_eq!(spans.next(at(1799)), None, "two cameras: one every half hour");
        assert_eq!(spans.next(at(1800)).unwrap().0, "b");
        // Switched off and on again: nothing is asked sooner.
        spans.set_cameras(vec![]);
        spans.set_cameras(cameras());
        assert_eq!(spans.next(at(3599)), None);
        assert_eq!(spans.next(at(3600)).unwrap().0, "a");
        spans.answered("a", "r", Some(Ok(Some(1_000))), 61_000, at(3600));
        assert_eq!(spans.held("a", at(3600)), Some(60.0));
        assert_eq!(spans.held("a", at(3600) + SPAN_HELD), None);
        spans.answered("a", "r", Some(Err("no".into())), 61_000, at(3601));
        assert_eq!(spans.held("a", at(3601)), None, "a camera that failed has none until its next turn");
        let many: Vec<(String, String)> = (0..SPAN_CAMERAS_AT_MOST + 5).map(|i| (i.to_string(), "r".to_string())).collect();
        spans.set_cameras(many);
        assert_eq!(spans.lock().cameras.len(), SPAN_CAMERAS_AT_MOST);
        assert!(spans.next(at(9000)).is_some());
        assert_eq!(spans.next(at(9000) + Duration::from_millis(499)), None, "never more than two a second");
    }

    #[test]
    fn the_asking_sleeps_what_is_left_of_the_gap_and_not_a_tick_of_its_own() {
        let spans = Spans::default();
        let t0 = Instant::now();
        assert_eq!(spans.wait(t0), SPAN_IDLE, "no cameras");
        spans.set_cameras((0..SPAN_CAMERAS_AT_MOST).map(|i| (i.to_string(), "r".to_string())).collect());
        assert_eq!(spans.wait(t0), Duration::ZERO);
        spans.next(t0).unwrap();
        let gap = SPAN_EVERY / SPAN_CAMERAS_AT_MOST as u32;
        assert_eq!(spans.wait(t0), gap, "720 ms, not two ticks of 500");
        assert_eq!(spans.wait(t0 + Duration::from_millis(100)), gap - Duration::from_millis(100));
        assert!(spans.next(t0 + gap).is_some());
    }

    #[test]
    fn a_recording_server_that_failed_three_cameras_in_a_row_or_is_left_alone_is_skipped_for_the_round() {
        let spans = Spans::default();
        let now = Instant::now();
        spans.set_cameras((0..6).map(|i| (i.to_string(), "r".to_string())).collect());
        let fail = |camera: &str| spans.answered(camera, "r", Some(Err("timed out".into())), 0, now);
        fail("0");
        fail("1");
        assert!(!spans.skips("r", None));
        assert!(spans.skips("r", Some(Duration::from_secs(1))), "left alone after it did not answer");
        fail("2");
        assert!(spans.skips("r", None) && !spans.skips("other", None));
        // The rest of the round is not asked; the next round asks again.
        assert_eq!(spans.answered("3", "r", None, 0, now), None);
        assert_eq!(spans.answered("4", "r", None, 0, now), None);
        assert_eq!(spans.answered("5", "r", None, 0, now), Some(false));
        assert!(!spans.skips("r", None));
    }

    #[test]
    fn the_spans_are_said_to_be_read_again_only_when_a_camera_was_read() {
        let spans = Spans::default();
        let now = Instant::now();
        spans.set_cameras(vec![("a".to_string(), "r".to_string())]);
        assert_eq!(spans.answered("a", "r", None, 0, now), None, "nothing was asked");
        assert_eq!(spans.answered("a", "r", Some(Ok(None)), 0, now), Some(true));
    }

    #[test]
    fn a_disabled_camera_and_one_of_a_disabled_recording_server_are_not_asked_for_their_span_and_count_as_switched_off() {
        let on = HashSet::from(["r1".to_string()]);
        let id = "00000000-0000-0000-0000-000000000001";
        assert!(asked_for_span(CamState::Offline, id, "R1", &on));
        assert!(!asked_for_span(CamState::Disabled, id, "r1", &on));
        assert!(!asked_for_span(CamState::Unknown, id, "r2", &on), "its recording server is off");
        assert_eq!(camera_state(CamState::Unknown, true), "dis");
        assert_eq!(camera_state(CamState::Unknown, false), "unk");
    }

    #[test]
    fn the_newest_requests_a_minute_are_not_read_low_from_a_step_that_is_not_over() {
        let frame = Frame { from: 0, to: 600, res: 300, step: 300 };
        let row = |t: i64| Row { t, v: 10.0, lo: 0.0, hi: 0.0, last: 10.0, hist: Some(hist(&[10; 10])), n: 1.0 };
        assert_eq!(per_minute(&frame, &[row(0), row(300)], 330, Hist::total), vec![Some(2.0), None]);
    }

    #[test]
    fn a_disabled_recording_server_is_left_out_and_a_removed_storage_too() {
        let s = temp("recorders");
        let t0: i64 = 1_800_000_000; // a whole hour
        let states = |a: &str| Some(vec![("rs:a".to_string(), "One".to_string(), a.to_string()), ("rs:b".to_string(), "Two".to_string(), "dis".to_string())]);
        s.write(t0 - 7200, Sample { points: vec![point("st:a:old.pct", true, 90.0), point("st:a:new.pct", true, 10.0)], states: states("ok") });
        s.write(t0, Sample { points: vec![point("sys.online", true, 1.0), point("st:a:new.pct", true, 20.0), point("st:b:x.pct", true, 99.0), point("rs:a.rec", true, 7.0), point("rs:b.rec", true, 1000.0)], states: states("down") });
        let got = s.answer(&Ask { part: Part::Recorders, from: t0, to: t0 + 30, camera: None, each: None }, t0 + 30).unwrap();
        assert_eq!(got["recorders"].as_array().unwrap().len(), 1, "{got}");
        assert_eq!((&got["recorders"][0]["id"], &got["total"]["recorded"][0], &got["state"]["bad"][0]), (&json!("a"), &json!(7.0), &json!(1)));
        assert_eq!(got["recorders"][0]["outages"], json!([[t0 * 1000, (t0 + 30) * 1000]]));
        let mut off: Vec<&str> = got["off"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
        off.sort_unstable();
        assert_eq!(off, ["a:old", "b", "b:x"], "the removed storage, the switched off server and its storage");
        let storages: Vec<&Value> = got["storages"].as_array().unwrap().iter().map(|x| &x["id"]).collect();
        assert_eq!(storages, [&json!("a:new")]);
    }

    #[test]
    fn the_oldest_go_first_once_the_file_is_over_its_size() {
        let s = temp("prune");
        let day = 86400;
        let t0 = 1_800_000_000 - 1_800_000_000 % day;
        for d in 0..5 {
            for i in 0..40 {
                let state = if d == 0 { "on" } else { "off" };
                s.write(t0 + d * day + i * 3600, Sample { points: (0..40).map(|k| point(&format!("cam:{k}.fps"), false, 1.0)).collect(), states: Some(vec![("cam:x".into(), "X".into(), state.into())]) });
            }
        }
        let (before, since) = s.usage();
        assert_eq!(since, Some(t0));
        s.prune(t0 + 5 * day, before / 2);
        let (after, since) = s.usage();
        assert!(after <= before / 2 && since.is_some_and(|s| s > t0), "{before} -> {after}, {since:?}");
        {
            let db = s.lock();
            let c = db.conn.as_ref().unwrap();
            let older: i64 = c.query_row("SELECT COUNT(*) FROM points WHERE t < ?1", [since.unwrap()], |r| r.get(0)).unwrap();
            assert_eq!(older, 0, "nothing of any fineness is left before the cut");
            assert_eq!(c.query_row("PRAGMA freelist_count", [], |r| r.get::<_, i64>(0)).unwrap(), 0, "what was freed is given back to the disk");
            let left = Statistics::states_of(c, "cam:", t0, t0 + 5 * day).unwrap();
            assert_eq!(left[0].2, vec![(t0 + day, "off".to_string())], "the state at the cut stays as the beginning of what follows");
        }
        s.delete_all().unwrap();
        assert_eq!(s.usage(), (0, None));
    }

    #[test]
    fn a_file_that_is_full_before_four_days_loses_its_oldest_part_and_not_most_of_it() {
        let s = temp("prune-day");
        let t0: i64 = 1_800_000_000 - 1_800_000_000 % 86400;
        // Some pages a series: with two or three the file gets smaller in leaps, and how many rounds it takes is chance.
        let hours = 80;
        for i in 0..hours * 12 {
            s.write(t0 + i * 300, Sample { points: (0..40).map(|k| point(&format!("cam:{k}.fps"), false, 1.0)).collect(), states: None });
        }
        let now = t0 + hours * 3600;
        let (before, since) = s.usage();
        assert_eq!(since, Some(t0));
        s.prune(now, before * 3 / 4);
        let (after, since) = s.usage();
        assert!(after <= before * 3 / 4, "{before} -> {after}");
        assert!(since.is_some_and(|s| s > t0 && s <= now - hours * 3600 / 2), "at least half of its time is left: {since:?} of {t0}..{now}");
        let db = s.lock();
        let c = db.conn.as_ref().unwrap();
        assert_eq!(c.query_row("SELECT COUNT(*) FROM points WHERE t < ?1", [since.unwrap()], |r| r.get::<_, i64>(0)).unwrap(), 0);
        assert!(c.query_row("SELECT COUNT(*) FROM points WHERE res = 300", [], |r| r.get::<_, i64>(0)).unwrap() > 0);
    }

    #[test]
    fn a_count_has_its_total_as_count_in_the_csv_and_a_level_has_none() {
        let s = temp("csv");
        let t0: i64 = 1_800_000_000; // a whole hour
        for (i, v) in [4.0, 2.0].into_iter().enumerate() {
            s.write(t0 + i as i64 * EVERY, Sample { points: vec![point("svc.errors", true, v), point("svc.people", true, 3.0)], states: None });
        }
        let ask = Ask { part: Part::Service, from: t0, to: t0 + 86400, camera: None, each: None };
        let (rows, all) = s.csv_rows(&ask, t0 + 86400, 100).unwrap();
        assert_eq!(all, 2, "one five-minute point of each series");
        let row = |name: &str| rows.iter().find(|r| r[1] == name).unwrap().clone();
        assert_eq!(row("Errors in the log")[2], "6", "4 and 2 in two samples");
        assert_eq!(row("People signed in")[2], "", "a level is not counted");
    }

    #[test]
    fn a_range_is_checked_and_its_points_are_at_most_some_hundreds() {
        let now = 1_800_000_000;
        let q = |pairs: &[(&str, &str)]| pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect::<HashMap<_, _>>();
        assert!(Ask::parse("nothing", &q(&[]), now).is_err());
        assert!(Ask::parse("service", &q(&[("from", "2000"), ("to", "1000")]), now).is_err());
        let a = Ask::parse("cameras", &q(&[("camera", "AB-12")]), now).unwrap();
        assert_eq!((a.camera.as_deref(), a.to - a.from), (Some("ab-12"), 86400));
        assert_eq!(Ask::parse("cameras", &q(&[("camera", "x y")]), now).unwrap().camera, None);
        let f = Frame::of(now - 86400, now, now);
        assert_eq!((f.res, f.step), (300, 300));
        assert!(f.count() <= POINTS as usize + 1);
        let f = Frame::of(now - 3600, now, now);
        assert_eq!((f.res, f.step), (EVERY, EVERY));
        let f = Frame::of(now - 200 * 86400, now, now);
        assert_eq!(f.res, 3600);
        assert!(f.count() <= POINTS as usize + 1);
    }

    #[test]
    fn an_instance_of_seconds_writes_a_value_of_any_second_raw_and_into_its_five_minute_and_hourly_point() {
        let s = Statistics::with(temp_file("seconds"), SECONDS);
        let t0: i64 = 1_800_000_000; // a whole hour
        s.write(t0 + 7, Sample { points: vec![point("dp:a", true, 3.0)], states: None });
        s.write_running();
        assert_eq!(in_file(&s, "dp:a", 1), vec![(t0 + 7, 3.0, None, None, 1)]);
        assert_eq!(in_file(&s, "dp:a", 300), vec![(t0, 3.0, Some(3.0), Some(3.0), 1)]);
        assert_eq!(in_file(&s, "dp:a", 3600), vec![(t0, 3.0, Some(3.0), Some(3.0), 1)]);
    }

    #[test]
    fn a_raw_point_has_no_five_minute_point_and_a_summed_one_no_raw_point() {
        let s = Statistics::with(temp_file("raw-or-summed"), SECONDS);
        let t0: i64 = 1_800_000_000; // a whole hour
        s.write(t0 + 7, Sample { points: vec![raw("dp:raw", 1.0), point("dp:sum", false, 2.0)], states: None });
        s.write_running();
        assert_eq!((in_file(&s, "dp:raw", 1).len(), in_file(&s, "dp:raw", 300).len(), in_file(&s, "dp:raw", 3600).len()), (1, 0, 0));
        assert_eq!((in_file(&s, "dp:sum", 1).len(), in_file(&s, "dp:sum", 300).len(), in_file(&s, "dp:sum", 3600).len()), (0, 1, 1));
    }

    #[test]
    fn the_last_value_of_a_five_minute_point_is_the_newest_one_written_also_across_a_restart() {
        let path = temp_file("last");
        let t0: i64 = 1_800_000_000; // a whole hour
        let sample = |v: f64| Sample { points: vec![point("dp:a", false, v)], states: None };
        let s = Statistics::with(path.clone(), SECONDS);
        s.write(t0, sample(10.0));
        s.write(t0 + 7, sample(30.0));
        s.write(t0 + 11, sample(20.0));
        assert_eq!(lasts(&s, "dp:a", 300), vec![(t0, 20.0)], "the running point");
        s.write_running();
        assert_eq!(lasts(&s, "dp:a", 300), vec![(t0, 20.0)], "as written");
        drop(s);
        let s = Statistics::with(path, SECONDS);
        s.write(t0 + 40, sample(5.0));
        assert_eq!(lasts(&s, "dp:a", 300), vec![(t0, 5.0)]);
        s.write_running();
        assert_eq!(lasts(&s, "dp:a", 3600), vec![(t0, 5.0)]);
        assert_eq!(in_file(&s, "dp:a", 300), vec![(t0, 16.25, Some(5.0), Some(30.0), 4)]);
    }

    const T0: i64 = 1_800_000_000; // a whole hour

    /// An instance of seconds with three values of "dp:a": two in the first five minutes, one in the next, which runs.
    fn three_values(name: &str) -> Statistics {
        let s = Statistics::with(temp_file(name), SECONDS);
        for (at, v) in [(7, 10.0), (11, 30.0), (305, 20.0)] {
            s.write(T0 + at, Sample { points: vec![point("dp:a", true, v)], states: None });
        }
        s
    }

    #[test]
    fn the_points_of_a_range_are_read_at_each_fineness_with_the_running_one() {
        let s = three_values("kept");
        let raw_one = |at: i64, v: f64| Kept { t: T0 + at, avg: v, lo: v, hi: v, last: v, n: 1.0 };
        assert_eq!(s.kept("dp:a", 1, 0, i64::MAX, 100), Ok(vec![raw_one(7, 10.0), raw_one(11, 30.0), raw_one(305, 20.0)]));
        assert_eq!(s.kept("dp:a", 1, T0 + 11, T0 + 305, 100), Ok(vec![raw_one(11, 30.0)]), "from counts, to does not");
        assert_eq!(s.kept("dp:a", 300, 0, i64::MAX, 100), Ok(vec![Kept { t: T0, avg: 20.0, lo: 10.0, hi: 30.0, last: 30.0, n: 2.0 }, raw_one(300, 20.0)]));
        assert_eq!(s.kept("dp:a", 3600, 0, i64::MAX, 100), Ok(vec![Kept { t: T0, avg: 20.0, lo: 10.0, hi: 30.0, last: 20.0, n: 3.0 }]));
        assert_eq!(s.kept("dp:a", 0, 0, i64::MAX, 100), Ok(vec![]));
    }

    #[test]
    fn a_reading_of_kept_points_with_an_upper_end_keeps_the_newest() {
        let s = three_values("kept-most");
        let times = |res: i64, most: usize| s.kept("dp:a", res, 0, i64::MAX, most).unwrap().iter().map(|k| k.t - T0).collect::<Vec<_>>();
        assert_eq!(times(1, 2), [11, 305]);
        assert_eq!(times(300, 1), [300], "the running point is the newest");
        assert_eq!(times(300, 0), Vec::<i64>::new());
    }

    #[test]
    fn the_newest_point_before_a_time_is_found_within_its_reach_and_nothing_beyond() {
        let s = three_values("kept-before");
        let found = |res: i64, before: i64, within: i64| s.kept_before("dp:a", res, T0 + before, within).unwrap().map(|k| (k.t - T0, k.last));
        assert_eq!(found(1, 305, 294), Some((11, 30.0)));
        assert_eq!(found(1, 305, 293), None);
        assert_eq!(found(300, 3600, 3600), Some((300, 20.0)), "from the running point");
        assert_eq!(found(300, 300, 300), Some((0, 30.0)));
        assert_eq!(found(300, 900, 500), None);
    }

    #[test]
    fn the_changes_of_a_range_begin_with_the_one_before_it_and_say_when_some_were_left_out() {
        let s = Statistics::with(temp_file("changes"), SECONDS);
        for (at, v) in [(0, "on"), (10, "off"), (20, "on"), (30, "unk")] {
            s.write(T0 + at, Sample { points: vec![], states: Some(vec![("dp:s".to_string(), "S".to_string(), v.to_string())]) });
        }
        let ask = |from: i64, to: i64, most: usize| {
            let (list, cut) = s.changes("dp:s", T0 + from, T0 + to, most).unwrap();
            (list.into_iter().map(|(t, v)| (t - T0, v)).collect::<Vec<_>>(), cut)
        };
        let all = |list: &[(i64, &str)]| list.iter().map(|(t, v)| (*t, v.to_string())).collect::<Vec<_>>();
        assert_eq!(ask(15, 30, 100), (all(&[(10, "off"), (20, "on")]), false));
        assert_eq!(ask(20, 100, 100), (all(&[(10, "off"), (20, "on"), (30, "unk")]), false), "also with a change at the beginning");
        assert_eq!(ask(-5, 100, 100), (all(&[(0, "on"), (10, "off"), (20, "on"), (30, "unk")]), false));
        assert_eq!(ask(15, 100, 3), (all(&[(10, "off"), (20, "on"), (30, "unk")]), false));
        assert_eq!(ask(15, 100, 2), (all(&[(20, "on"), (30, "unk")]), true));
    }

    #[test]
    fn a_series_or_file_that_is_not_there_has_no_points_and_no_changes() {
        let s = Statistics::with(temp_file("kept-nothing"), SECONDS);
        let nothing = |s: &Statistics| {
            assert_eq!(s.kept("none", 1, 0, i64::MAX, 100), Ok(vec![]));
            assert_eq!(s.kept_before("none", 1, T0 + 100, 1000), Ok(None));
            assert_eq!(s.changes("none", 0, i64::MAX, 100), Ok((vec![], false)));
        };
        nothing(&s);
        assert!(!s.path.exists(), "a reading makes no file");
        s.write(T0, Sample { points: vec![point("dp:a", true, 1.0)], states: None });
        nothing(&s);
    }

    #[test]
    fn what_is_older_than_all_for_goes_whatever_the_size() {
        let s = Statistics::with(temp_file("age"), SECONDS);
        let day = 86400;
        let t0: i64 = 1_800_000_000; // a whole hour
        for d in [0, 2, 5] {
            s.write(t0 + d * day, Sample { points: vec![point("dp:a", true, 1.0)], states: None });
        }
        s.write_running();
        let now = t0 + 5 * day + 60;
        s.prune(now, u64::MAX);
        assert_eq!(in_file(&s, "dp:a", 1).len(), 3, "without a limit of time all stay");
        s.keep_for(Some(2 * day));
        s.prune(now, u64::MAX);
        for res in [1, 300, 3600] {
            assert_eq!(in_file(&s, "dp:a", res).iter().map(|r| r.0).collect::<Vec<_>>(), vec![t0 + 5 * day], "{res}");
        }
        assert_eq!(s.usage().1, Some(now - 2 * day), "nothing newer than the limit went");
    }

    #[test]
    fn the_size_of_a_prefix_counts_its_points_and_states_and_names_the_oldest() {
        let s = Statistics::with(temp_file("size-of"), SECONDS);
        assert_eq!((s.keys(), s.size_of("dp:")), (Ok(vec![]), Ok((0, None))), "no file yet");
        let t0: i64 = 1_800_000_000; // a whole hour
        s.write(t0 + 5, Sample { points: vec![raw("dp:a", 1.0), raw("other", 1.0)], states: Some(vec![("dp:s".to_string(), "S".to_string(), "on".to_string())]) });
        s.write(t0 + 9, Sample { points: vec![raw("dp:a", 2.0), raw("dp:b", 3.0)], states: None });
        assert_eq!(s.size_of("dp:"), Ok((4, Some(t0 + 5))));
        assert_eq!(s.size_of("dp:b"), Ok((1, Some(t0 + 9))));
        assert_eq!(s.size_of("none:"), Ok((0, None)));
        assert_eq!(s.keys().unwrap(), ["dp:a", "dp:b", "dp:s", "other"]);
        // A 5-minute and an hourly point begin before the values in them: they name no older time.
        s.write(t0 + 30, Sample { points: vec![point("sum:a", true, 1.0)], states: None });
        s.write(t0 + 7240, Sample { points: vec![point("sum:a", true, 2.0)], states: None });
        s.write_running();
        assert_eq!(s.size_of("sum:"), Ok((6, Some(t0 + 30))));
        // Once the finer points of the first hour are gone, its hourly point is the oldest there is.
        s.lock().conn.as_ref().unwrap().execute("DELETE FROM points WHERE res < 3600 AND t < ?1 AND series = (SELECT id FROM series WHERE key = 'sum:a')", params![t0 + 3600]).unwrap();
        assert_eq!(s.size_of("sum:"), Ok((4, Some(t0))));
    }

    #[test]
    fn forgetting_a_prefix_removes_its_series_leaves_the_others_and_writes_no_running_point_of_them() {
        let s = Statistics::with(temp_file("forget"), SECONDS);
        let t0: i64 = 1_800_000_000; // a whole hour
        let states = Some(vec![("dp:a".to_string(), "A".to_string(), "on".to_string())]);
        s.write(t0, Sample { points: vec![point("dp:a", true, 1.0), point("dp:b", true, 2.0), point("x:c", true, 3.0)], states });
        // More than two pieces of a forgetting.
        {
            let db = s.lock();
            let c = db.conn.as_ref().unwrap();
            c.execute("WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < ?1) INSERT INTO points(series, res, t, v, n) SELECT (SELECT id FROM series WHERE key = 'dp:a'), 1, i, 1.0, 1 FROM n", params![2 * FORGET_ROWS + 5]).unwrap();
        }
        s.forget("dp:").unwrap();
        assert_eq!(s.keys().unwrap(), ["x:c"]);
        s.write_running();
        let left = |sql: &str| s.lock().conn.as_ref().unwrap().query_row(sql, [], |r| r.get::<_, i64>(0)).unwrap();
        assert_eq!(left("SELECT COUNT(*) FROM points WHERE series NOT IN (SELECT id FROM series)"), 0);
        assert_eq!(left("SELECT COUNT(*) FROM states"), 0);
        assert_eq!(left("PRAGMA freelist_count"), 0, "the pages are given back");
        assert_eq!((in_file(&s, "x:c", 1).len(), in_file(&s, "x:c", 300).len()), (1, 1));
        // A series that is named again starts anew.
        s.write(t0 + 1, Sample { points: vec![point("dp:a", true, 4.0)], states: None });
        s.write_running();
        assert_eq!(in_file(&s, "dp:a", 300), vec![(t0, 4.0, Some(4.0), Some(4.0), 1)]);
    }
}

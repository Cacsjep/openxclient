//! Data storage: the history of the data points an administrator chose (setting `dataStorage`), in a file of
//! its own, `datastorage.db`, through an instance of the engine of the statistics. Every second the value that
//! holds is taken from the hub of data points: a point stored on change is written when its value differs from
//! the one written last, one stored every N seconds when a multiple of N has passed. Whether a value is known,
//! and what a switch or a text is, is a state under the key of the point, written when it changes. A chart
//! reads a range of it (`read`).

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use uuid::Uuid;

use crate::api::AppState;
use crate::points::{Now, Point, PointKind, State};
use crate::statistics::{Keeping, Kept, Point as Figure, Sample, Statistics, Val};
use crate::store::Store;

/// The setting: `{rev, maxMb, days, points: [{id, every}]}`.
const KEY: &str = "dataStorage";
pub const STORED_AT_MOST: usize = 200;
/// The intervals in seconds a point may be stored at; 0 beside them is on change.
pub const EVERY_CHOICES: [u32; 8] = [1, 5, 10, 30, 60, 300, 900, 3600];
pub const MB_LEAST: u64 = 100;
pub const MB_MOST: u64 = 100 * 1024;
pub const DEFAULT_MB: u64 = 2048;
pub const DAYS_MOST: u32 = 3660;
pub const DEFAULT_DAYS: u32 = 365;
/// The finest points of the file: every value as it was written.
const FINE: i64 = 1;
/// Every value as it was written is kept this long, the 5-minute points this long; hourly ones as the limits say.
pub const FINE_FOR: i64 = 30 * 86400;
const MIDDLE_FOR: i64 = 366 * 86400;
const TIDY_EVERY: Duration = Duration::from_secs(600);
/// What each stored point takes is counted this often, and never for more than a twentieth of the time.
const COUNT_EVERY: Duration = Duration::from_secs(60);
/// The series that says when the service wrote: the time it did not run is not known, whatever state stood last.
const ALIVE: &str = "alive";
/// A longer range is not read from every value, and one longer than the second from hourly points.
const FINE_SPAN: i64 = 6 * 3600;
const MIDDLE_SPAN: i64 = 30 * 86400;
/// Data points one reading answers at most.
pub const READ_AT_MOST: usize = 8;
/// About how many values of each point a reading may ask for.
pub const VALUES_LEAST: usize = 50;
pub const VALUES_MOST: usize = 1000;
pub const VALUES_DEFAULT: usize = 600;
/// Stretches of a switch or a text in one answer at most; the newest.
const SPANS_AT_MOST: usize = 2000;
/// Positions whose tracks one reading answers at most.
const TRACKS_AT_MOST: usize = 50;
/// About how many positions of each track a reading may ask for.
pub const TRACK_LEAST: usize = 50;
pub const TRACK_MOST: usize = 2000;
pub const TRACK_DEFAULT: usize = 1000;
/// The longest stretch of a track, in seconds.
pub const TRACK_STRETCH: i64 = 24 * 3600;

/// One data point that is stored.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stored {
    pub id: Uuid,
    /// Seconds between two values; 0: on change.
    pub every: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    /// Goes up with every change a person makes: a write names the one it read.
    pub rev: u64,
    pub max_mb: u64,
    pub days: u32,
    pub points: Vec<Stored>,
}

impl Default for Settings {
    fn default() -> Settings {
        Settings { rev: 0, max_mb: DEFAULT_MB, days: DEFAULT_DAYS, points: vec![] }
    }
}

/// How a data point is stored when it is added.
pub fn default_every(kind: PointKind) -> u32 {
    if kind == PointKind::Number { 60 } else { 0 }
}

pub fn valid_every(every: u32) -> bool {
    every == 0 || EVERY_CHOICES.contains(&every)
}

impl Settings {
    /// The setting as stored, kept within the bounds; what is not one is the setting of a new installation.
    fn parse(text: &str) -> Settings {
        let v: Value = serde_json::from_str(text).unwrap_or(Value::Null);
        let mut seen = HashSet::new();
        let points = v["points"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|p| {
                let id = Uuid::parse_str(p["id"].as_str()?).ok()?;
                let every = p["every"].as_u64().and_then(|n| u32::try_from(n).ok()).filter(|n| valid_every(*n)).unwrap_or(0);
                seen.insert(id).then_some(Stored { id, every })
            })
            .take(STORED_AT_MOST)
            .collect();
        let days = v["days"].as_u64().map_or(DEFAULT_DAYS, |d| u32::try_from(d.clamp(1, u64::from(DAYS_MOST))).unwrap_or(DEFAULT_DAYS));
        Settings { rev: v["rev"].as_u64().unwrap_or(0), max_mb: v["maxMb"].as_u64().unwrap_or(DEFAULT_MB).clamp(MB_LEAST, MB_MOST), days, points }
    }

    /// An error is a database that did not give it: never taken for "nothing is stored".
    pub fn read(store: &Store) -> Result<Settings, String> {
        Ok(store.try_setting(KEY)?.map_or_else(Settings::default, |text| Settings::parse(&text)))
    }

    /// Called with `store.editing()` held.
    pub fn write(&self, store: &Store) -> Result<(), String> {
        let points: Vec<Value> = self.points.iter().map(|p| json!({ "id": p.id.to_string(), "every": p.every })).collect();
        store.try_set_setting(KEY, &json!({ "rev": self.rev, "maxMb": self.max_mb, "days": self.days, "points": points }).to_string())
    }

    /// The limit of time in seconds.
    fn all_for(&self) -> i64 {
        i64::from(self.days) * 86400
    }
}

/// `p:` and the 36 characters of an id.
const KEY_LONG: usize = 38;

/// The key of the states of a point; its other series begin with it. Of a fixed length.
fn series(id: Uuid) -> String {
    format!("p:{id}")
}

/// The key of the point a series is of.
fn series_of(key: &str) -> Option<&str> {
    key.get(..KEY_LONG).filter(|k| k.starts_with("p:"))
}

/// The value that holds; none while it is not known.
fn known(p: &Point) -> Option<Now> {
    if p.state != State::Good {
        return None;
    }
    match p.now() {
        Now::Object(_, fields) if fields.is_empty() => None,
        now => Some(now),
    }
}

fn state_of(p: &Point) -> String {
    match known(p) {
        None => "unk".to_string(),
        Some(Now::Switch(on)) => (if on { "on" } else { "off" }).to_string(),
        Some(Now::Text(text)) => format!("={text}"),
        Some(Now::Number(_) | Now::Object(..)) => "ok".to_string(),
    }
}

fn figure(p: &Point, end: &str, value: f64, fine: bool, sums: bool) -> Figure {
    Figure { key: format!("{}{end}", series(p.id)), label: p.shown.clone(), fine, sums, val: Val::Gauge(value) }
}

/// What a value that is due writes: of a switch or a text the state alone says it.
fn figures(to: &mut Vec<Figure>, p: &Point, value: &Now) {
    match value {
        Now::Number(v) => to.push(figure(p, ".v", *v, true, true)),
        Now::Object(_, fields) => {
            if let [lat, lon] = fields[..] {
                to.push(figure(p, ".lat", lat, true, false));
                to.push(figure(p, ".lon", lon, true, false));
            }
        }
        Now::Switch(_) | Now::Text(_) => {}
    }
}

/// What the writer remembers from one second to the next; of the stored points only.
#[derive(Default)]
pub struct Writer {
    seen: HashMap<Uuid, Seen>,
    /// The second of the tick before.
    at: Option<i64>,
    /// The second of the last write.
    wrote: i64,
}

#[derive(Default)]
struct Seen {
    /// The value written last; none before the first and while it is not known.
    last: Option<Now>,
    state: String,
}

impl Writer {
    /// What the second `at` writes, of the stored rows and the points of the hub as they are now; none: nothing.
    pub fn tick(&mut self, at: i64, rows: &[Stored], points: &HashMap<Uuid, Point>) -> Option<Sample> {
        let before = self.at.replace(at);
        // Whether a multiple of `n` was reached since the tick before, also one a late tick went over.
        let passed = |n: i64| before.is_some_and(|b| b.div_euclid(n) != at.div_euclid(n));
        let there: HashSet<Uuid> = rows.iter().map(|r| r.id).filter(|id| points.contains_key(id)).collect();
        let held = self.seen.len();
        self.seen.retain(|id, _| there.contains(id));
        // A point that is not stored any more is a change too: its state is written as gone.
        let mut changed = self.seen.len() != held;
        let mut sample = Sample::default();
        let mut states = vec![];
        for row in rows {
            let Some(p) = points.get(&row.id) else { continue };
            let seen = self.seen.entry(row.id).or_default();
            let state = state_of(p);
            if seen.state != state {
                changed = true;
                seen.state.clone_from(&state);
            }
            states.push((series(p.id), p.shown.clone(), state));
            let Some(value) = known(p) else {
                seen.last = None;
                continue;
            };
            // The first value, and the first after a time it was not known, is written at once: what follows has a beginning.
            let due = if row.every == 0 { seen.last.as_ref() != Some(&value) } else { seen.last.is_none() || passed(i64::from(row.every)) };
            if due {
                figures(&mut sample.points, p, &value);
                seen.last = Some(value);
            } else if let (0, Now::Number(v), true) = (row.every, &value, passed(60)) {
                // So that the average of a number that changes rarely is right.
                sample.points.push(figure(p, ".v", *v, false, true));
            } else if let (Now::Object(..), true) = (&value, passed(86400)) {
                // Only single values are kept of a position, for a month: one that stands still is written again every
                // day, so that it is known where it stood.
                figures(&mut sample.points, p, &value);
            }
        }
        // Once a minute while something is stored, and at once when that begins.
        if !states.is_empty() && (held == 0 || passed(60)) {
            sample.points.push(Figure { key: ALIVE.to_string(), label: ALIVE.to_string(), fine: false, sums: true, val: Val::Gauge(1.0) });
        }
        let write = !sample.points.is_empty() || changed || (!states.is_empty() && at.abs_diff(self.wrote) >= 60);
        write.then(|| {
            self.wrote = at;
            sample.states = Some(states);
            sample
        })
    }
}

pub struct DataStore {
    /// The file of the history. Its calls block.
    pub file: Statistics,
    /// Held while the file is written and while a history is forgotten: nothing is written of what was just forgotten.
    gate: Mutex<()>,
    /// Of every stored point the rows and the oldest time, as counted last; at most `STORED_AT_MOST`.
    sizes: Mutex<HashMap<Uuid, (u64, Option<i64>)>>,
}

impl DataStore {
    pub fn new(path: PathBuf, days: u32) -> DataStore {
        let keeping = Keeping { name: "data storage", fine: FINE, fine_for: FINE_FOR, middle_for: MIDDLE_FOR, all_for: Some(i64::from(days) * 86400) };
        DataStore { file: Statistics::with(path, keeping), gate: Mutex::new(()), sizes: Mutex::new(HashMap::new()) }
    }

    fn gate(&self) -> MutexGuard<'_, ()> {
        self.gate.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn counted(&self) -> MutexGuard<'_, HashMap<Uuid, (u64, Option<i64>)>> {
        self.sizes.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn sizes(&self) -> HashMap<Uuid, (u64, Option<i64>)> {
        self.counted().clone()
    }

    /// The row of a point went: what was counted of it goes with it.
    pub fn uncount(&self, id: Uuid) {
        self.counted().remove(&id);
    }

    /// Deletes the history of a point whose row is gone from the stored setting. Blocks.
    pub fn forget(&self, id: Uuid) -> Result<(), String> {
        let _gate = self.gate();
        self.uncount(id);
        self.file.forget(&series(id))
    }

    /// Writes what is still of a stored point: a row may have gone since the sample was made. Blocks.
    fn write(&self, store: &Store, at: i64, mut sample: Sample) {
        let _gate = self.gate();
        if let Ok(now) = Settings::read(store) {
            let stored: HashSet<String> = now.points.iter().map(|p| series(p.id)).collect();
            sample.points.retain(|f| f.key == ALIVE || series_of(&f.key).is_some_and(|k| stored.contains(k)));
            if let Some(states) = &mut sample.states {
                states.retain(|(key, ..)| stored.contains(key));
            }
        }
        self.file.write(at, sample);
    }
}

/// One second of the writer. A row whose data point is gone goes with its history.
fn second(app: &AppState, writer: &mut Writer, at: i64) {
    let settings = match Settings::read(&app.store) {
        Ok(settings) => settings,
        Err(said) => return crate::log::trouble("datastore", "settings", &format!("the data storage writes nothing {}", crate::log::kv("said", &said))),
    };
    crate::log::recovered("datastore", "settings", "the setting of the data storage");
    let points: HashMap<Uuid, Point> = settings.points.iter().filter_map(|r| app.points.get(r.id).map(|p| (r.id, p))).collect();
    if points.len() < settings.points.len() {
        drop_gone(app);
    }
    if let Some(sample) = writer.tick(at, &settings.points, &points) {
        app.datastore.write(&app.store, at, sample);
    }
}

fn drop_gone(app: &AppState) {
    let gone: Vec<Uuid> = {
        let _editing = app.store.editing();
        let Ok(mut settings) = Settings::read(&app.store) else { return };
        let gone: Vec<Uuid> = settings.points.iter().map(|p| p.id).filter(|id| app.points.get(*id).is_none()).collect();
        settings.points.retain(|p| !gone.contains(&p.id));
        // The store said why in the log: tried again with the next second.
        if gone.is_empty() || settings.write(&app.store).is_err() {
            return;
        }
        gone
    };
    for id in gone {
        forget_said(app, id);
    }
}

fn forget_said(app: &AppState, id: Uuid) {
    if let Err(said) = app.datastore.forget(id) {
        crate::error!("the history of a data point was not deleted {} {}", crate::log::kv("point", &id.to_string()), crate::log::kv("said", &said));
    }
}

/// Keeps the file within its limits, forgets the history of data points that are no more and counts what each
/// stored point takes. Blocks.
pub fn tidy(app: &AppState) {
    let Ok(settings) = Settings::read(&app.store) else { return };
    let store = &app.datastore;
    store.file.keep_for(Some(settings.all_for()));
    store.file.prune(chrono::Utc::now().timestamp(), settings.max_mb.saturating_mul(1048576));
    match store.file.keys() {
        Ok(keys) => {
            let gone: HashSet<Uuid> = keys.iter().filter_map(|k| Uuid::parse_str(series_of(k)?.get(2..)?).ok()).filter(|id| app.points.get(*id).is_none()).collect();
            for id in gone {
                forget_said(app, id);
            }
        }
        Err(said) => crate::error!("the series of the data storage could not be read {}", crate::log::kv("said", &said)),
    }
    count(app);
}

/// Counts what each stored point takes. Blocks.
fn count(app: &AppState) {
    let Ok(settings) = Settings::read(&app.store) else { return };
    let store = &app.datastore;
    let mut sizes = HashMap::new();
    for row in &settings.points {
        match store.file.size_of(&series(row.id)) {
            Ok(size) => {
                sizes.insert(row.id, size);
            }
            Err(said) => crate::error!("the size of the data storage could not be read {}", crate::log::kv("said", &said)),
        }
    }
    *store.counted() = sizes;
}

/// The values a reading answers: `count` steps of `step` seconds from `from`, read from the points of `res` seconds.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Frame {
    from: i64,
    res: i64,
    step: i64,
    count: usize,
}

impl Frame {
    /// The frame of `from..to` with about `most` values.
    fn of(from: i64, to: i64, most: usize, now: i64) -> Frame {
        let span = to.saturating_sub(from).max(0);
        let res = if span <= FINE_SPAN && from >= now - FINE_FOR {
            FINE
        } else if span <= MIDDLE_SPAN && from >= now - MIDDLE_FOR {
            300
        } else {
            3600
        };
        let most = i64::try_from(most).unwrap_or(i64::MAX).clamp(1, VALUES_MOST as i64);
        let step = ((span + most - 1) / most).max(res);
        let step = (step + res - 1) / res * res;
        let from = from - from.rem_euclid(step);
        let count = (to.saturating_sub(from).max(0).saturating_add(step - 1) / step).min(2 * most);
        Frame { from, res, step, count: usize::try_from(count).unwrap_or(0) }
    }
}

/// Stretches [from, to) in order of their beginning, those that touch or overlap made one.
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

/// The stretches of `res` seconds from `from` to `to` in which the service did not write (`alive`: the points that
/// say it did). The running one counts as written when the one before it was: its first mark may be a moment away.
fn silent(alive: &[Kept], res: i64, from: i64, to: i64, now: i64) -> Vec<(i64, i64)> {
    let wrote: HashSet<i64> = alive.iter().map(|k| k.t).collect();
    let running = now - now.rem_euclid(res);
    let mut out = vec![];
    let mut at = from - from.rem_euclid(res);
    while at < to {
        if !wrote.contains(&at) && !(at == running && wrote.contains(&(at - res))) {
            out.push((at, at + res));
        }
        at += res;
    }
    joined(out)
}

/// The stretches from `from` to `to` without a mark of the service writing, for a reading in points of `res` seconds.
fn gaps(file: &Statistics, res: i64, from: i64, to: i64, now: i64) -> Result<Vec<(i64, i64)>, String> {
    // The 5-minute marks are kept as long as the 5-minute points: before that the hourly ones say it.
    let mark = if res < 3600 || from >= now - MIDDLE_FOR { 300 } else { 3600 };
    let alive = file.kept(ALIVE, mark, from - from.rem_euclid(mark) - mark, to, usize::MAX)?;
    Ok(silent(&alive, mark, from, to, now))
}

/// When nothing is known of a point: before its first state, while its state is unknown or it was gone, while the
/// service did not write and after now.
fn unknown(changes: &[(i64, String)], silent: &[(i64, i64)], now: i64) -> Vec<(i64, i64)> {
    let mut all = silent.to_vec();
    all.push((i64::MIN, changes.first().map_or(i64::MAX, |c| c.0)));
    all.push((now.saturating_add(1), i64::MAX));
    let until = |at: usize| changes.get(at + 1).map_or(i64::MAX, |c| c.0);
    all.extend(changes.iter().enumerate().filter(|(_, (_, v))| v == "unk" || v == "gone").map(|(at, (t, _))| (*t, until(at))));
    joined(all)
}

/// Whether nothing is known of the whole of [a, b) (`unknown`: joined stretches).
fn all_unknown(unknown: &[(i64, i64)], a: i64, b: i64) -> bool {
    unknown.get(unknown.partition_point(|u| u.1 < b)).is_some_and(|u| u.0 <= a)
}

/// A value as a chart gets it: six decimals at most, none that is no number.
fn rounded(v: f64) -> Option<f64> {
    v.is_finite().then(|| (v * 1e6).round() / 1e6)
}

type Line = Vec<Option<f64>>;

/// The average, lowest and highest of a number for every step of the frame: of its points (oldest first), and in a
/// step without one the value that held before it (`before` for the first), as long as something is known.
fn number_lines(frame: &Frame, rows: &[Kept], before: Option<f64>, unknown: &[(i64, i64)]) -> [Line; 3] {
    let mut out: [Line; 3] = Default::default();
    let (mut held, mut at) = (before, 0);
    for i in 0..frame.count {
        let start = frame.from + i as i64 * frame.step;
        let end = start + frame.step;
        while rows.get(at).is_some_and(|r| r.t < start) {
            at += 1;
        }
        let (mut sum, mut n, mut lo, mut hi, mut last) = (0.0, 0.0, f64::INFINITY, f64::NEG_INFINITY, None);
        while let Some(r) = rows.get(at).filter(|r| r.t < end) {
            let weight = r.n.max(1.0);
            sum += r.avg * weight;
            n += weight;
            (lo, hi) = (f64::min(lo, r.lo), f64::max(hi, r.hi));
            last = Some(r.last);
            at += 1;
        }
        let values = if last.is_some() {
            held = last;
            [Some(sum / n), Some(lo), Some(hi)]
        } else if all_unknown(unknown, start, end) {
            // What follows an unknown time is written anew: the value from before it does not come back.
            held = None;
            [None; 3]
        } else {
            [held; 3]
        };
        for (line, v) in out.iter_mut().zip(values) {
            line.push(v.and_then(rounded));
        }
    }
    out
}

/// When within [from, to) a switch or a text was what: from its changes, cut where nothing is known.
fn spans(changes: &[(i64, String)], unknown: &[(i64, i64)], from: i64, to: i64) -> Vec<(i64, i64, String)> {
    let mut out: Vec<(i64, i64, String)> = vec![];
    for (at, (t, state)) in changes.iter().enumerate() {
        if state == "unk" || state == "gone" {
            continue;
        }
        let word = state.strip_prefix('=').unwrap_or(state);
        let mut a = (*t).max(from);
        let b = changes.get(at + 1).map_or(to, |c| c.0).min(to);
        let first = unknown.partition_point(|u| u.1 <= a);
        for (x, y) in unknown[first..].iter().copied().take_while(|u| u.0 < b).chain([(b, b)]) {
            let end = x.min(b);
            if end > a {
                match out.last_mut() {
                    Some(last) if last.1 == a && last.2 == word => last.1 = end,
                    _ => out.push((a, end, word.to_string())),
                }
            }
            a = a.max(y);
        }
    }
    out
}

/// The value of a number that held when the frame begins.
fn held_before(file: &Statistics, key: &str, frame: &Frame, all_for: i64) -> Result<Option<f64>, String> {
    let within = match frame.res {
        FINE => FINE_FOR,
        300 => MIDDLE_FOR,
        _ => all_for,
    };
    let mut found = file.kept_before(key, frame.res, frame.from, within)?;
    // A number that did not change for a month has no single value left, but its 5-minute points.
    if found.is_none() && frame.res == FINE {
        found = file.kept_before(key, 300, frame.from - frame.from.rem_euclid(300), MIDDLE_FOR)?;
    }
    Ok(found.map(|k| k.last))
}

/// What a chart asks: these points, from..to in seconds, about `most` values each. Blocks.
pub fn read(app: &AppState, ids: &[Uuid], from: i64, to: i64, most: usize, now: i64) -> Result<Value, String> {
    let settings = Settings::read(&app.store)?;
    let points: Vec<Point> = ids.iter().take(READ_AT_MOST).filter_map(|id| app.points.get(*id)).collect();
    history(&app.datastore.file, &settings, &points, from, to, most, now)
}

fn history(file: &Statistics, settings: &Settings, points: &[Point], from: i64, to: i64, most: usize, now: i64) -> Result<Value, String> {
    let frame = Frame::of(from, to, most, now);
    let silent = gaps(file, frame.res, frame.from, to, now)?;
    let mut all = serde_json::Map::new();
    for p in points {
        let key = series(p.id);
        let stored = settings.points.iter().any(|r| r.id == p.id);
        let mut said = json!({ "name": p.shown, "kind": p.kind, "stored": stored });
        match p.kind {
            PointKind::Number => {
                let (changes, _) = file.changes(&key, frame.from, to, usize::MAX)?;
                let values = format!("{key}.v");
                let rows = file.kept(&values, frame.res, frame.from, to, usize::MAX)?;
                let before = held_before(file, &values, &frame, settings.all_for())?;
                let mut lines = number_lines(&frame, &rows, before, &unknown(&changes, &silent, now));
                if !stored && lines[0].iter().all(Option::is_none) {
                    lines = Default::default();
                }
                let [avg, lo, hi] = lines;
                said["unit"] = json!(p.unit);
                said["avg"] = json!(avg);
                said["lo"] = json!(lo);
                said["hi"] = json!(hi);
            }
            PointKind::Switch | PointKind::Text => {
                let (changes, cut) = file.changes(&key, frame.from, to, usize::MAX)?;
                let mut found = spans(&changes, &unknown(&changes, &silent, now), frame.from, to);
                let over = found.len().saturating_sub(SPANS_AT_MOST);
                found.drain(..over);
                said["spans"] = json!(found.into_iter().map(|(a, b, what)| json!([a * 1000, b * 1000, what])).collect::<Vec<_>>());
                said["more"] = json!(cut || over > 0);
            }
            PointKind::Object(_) => {}
        }
        all.insert(p.id.to_string(), said);
    }
    Ok(json!({ "from": frame.from * 1000, "to": to * 1000, "step": frame.step * 1000, "count": frame.count, "series": all }))
}

/// The values these data points had at `t` (seconds), in the shape `points::values_of` gives the values of now. Blocks.
pub fn values_at(app: &AppState, ids: &[Uuid], t: i64, now: i64) -> Result<Value, String> {
    let settings = Settings::read(&app.store)?;
    let mut seen = HashSet::new();
    let points: Vec<Point> = ids.iter().filter(|id| seen.insert(**id)).filter_map(|id| app.points.get(*id)).collect();
    moment(&app.datastore.file, &settings, points, t, now)
}

/// The latitude and longitude that held at `at`: the ones stored last at or before it, if the point is known then.
/// Only raw values are kept of a position.
fn position_at(file: &Statistics, id: Uuid, at: i64, now: i64) -> Result<Option<[f64; 2]>, String> {
    if at < now - FINE_FOR {
        return Ok(None);
    }
    let (key, to) = (series(id), at.saturating_add(1));
    let (changes, _) = file.changes(&key, at, to, usize::MAX)?;
    if all_unknown(&unknown(&changes, &gaps(file, FINE, at, to, now)?, now), at, to) {
        return Ok(None);
    }
    let Some(lat) = file.kept_before(&format!("{key}.lat"), FINE, to, FINE_FOR)? else { return Ok(None) };
    let lon = file.kept_before(&format!("{key}.lon"), FINE, to, FINE_FOR)?;
    Ok(lon.filter(|lon| lon.t == lat.t).map(|lon| [lat.last, lon.last]))
}

/// The line of one position: `held` at `from`, then every latitude that has a longitude of the same second (both
/// oldest first), with a null where the position was not known in between. More than `most` positions are thinned
/// evenly, the first and the last kept.
fn track(held: Option<[f64; 2]>, lats: &[Kept], lons: &[Kept], unknown: &[(i64, i64)], from: i64, most: usize) -> Vec<Value> {
    // Time, latitude, longitude and whether the line is broken before it.
    let mut all: Vec<(i64, f64, f64, bool)> = held.map(|[lat, lon]| (from, lat, lon, false)).into_iter().collect();
    for lat in lats {
        let Ok(at) = lons.binary_search_by_key(&lat.t, |k| k.t) else { continue };
        let broken = all.last().is_some_and(|p| unknown.get(unknown.partition_point(|u| u.1 <= p.0)).is_some_and(|u| u.0 < lat.t));
        all.push((lat.t, lat.last, lons[at].last, broken));
    }
    let (n, most) = (all.len(), most.max(2));
    let picked: Vec<usize> = if n <= most { (0..n).collect() } else { (0..most).map(|k| k * (n - 1) / (most - 1)).collect() };
    let (mut out, mut next) = (vec![], 0);
    for i in picked {
        // Also a break before a position that was thinned away.
        if all[next..=i].iter().any(|p| p.3) {
            out.push(Value::Null);
        }
        let (t, lat, lon, _) = all[i];
        out.push(json!([t * 1000, lat, lon]));
        next = i + 1;
    }
    out
}

/// Where these position data points were from `from` to `to` (seconds), oldest first. Blocks.
pub fn tracks(app: &AppState, ids: &[Uuid], from: i64, to: i64, most: usize, now: i64) -> Result<Value, String> {
    let mut seen = HashSet::new();
    let points: Vec<Point> = ids.iter().filter(|id| seen.insert(**id)).filter_map(|id| app.points.get(*id)).take(TRACKS_AT_MOST).collect();
    tracks_of(&app.datastore.file, &points, from, to, most.clamp(TRACK_LEAST, TRACK_MOST), now)
}

fn tracks_of(file: &Statistics, points: &[Point], from: i64, to: i64, most: usize, now: i64) -> Result<Value, String> {
    // With what was written in the second `to`.
    let (after, end) = (from.saturating_add(1), to.saturating_add(1));
    let silent = gaps(file, FINE, from, end, now)?;
    let mut all = serde_json::Map::new();
    for p in points.iter().filter(|p| matches!(p.kind, PointKind::Object(_))) {
        let key = series(p.id);
        let (changes, _) = file.changes(&key, from, end, usize::MAX)?;
        let lats = file.kept(&format!("{key}.lat"), FINE, after, end, usize::MAX)?;
        let lons = file.kept(&format!("{key}.lon"), FINE, after, end, usize::MAX)?;
        let held = position_at(file, p.id, from, now)?;
        all.insert(p.id.to_string(), json!(track(held, &lats, &lons, &unknown(&changes, &silent, now), from, most)));
    }
    Ok(json!({ "from": from * 1000, "to": to * 1000, "tracks": all }))
}

/// Read as a chart reads the one second of `t`: the same says what is known. A position has `fields`, its latitude
/// and longitude (`position_at`). A moment just after now (the clock of who asks) is read as now.
fn moment(file: &Statistics, settings: &Settings, mut points: Vec<Point>, t: i64, now: i64) -> Result<Value, String> {
    // At most as many are read as can be stored, the stored ones first; the others are not known.
    points.sort_by_key(|p| !settings.points.iter().any(|r| r.id == p.id));
    let at = t.min(now);
    let read = history(file, settings, &points[..points.len().min(STORED_AT_MOST)], at, at.saturating_add(1), 1, now)?;
    let ms = at.saturating_mul(1000);
    let mut all = serde_json::Map::new();
    for (n, p) in points.iter().enumerate() {
        let id = p.id.to_string();
        let one = &read["series"][&id];
        let held: Option<(f64, String)> = match p.kind {
            PointKind::Number => one["avg"][0].as_f64().map(|v| (v, String::new())),
            PointKind::Switch | PointKind::Text => one["spans"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|s| s[0].as_i64().is_some_and(|a| a <= ms) && s[1].as_i64().is_some_and(|b| ms < b))
                .and_then(|s| s[2].as_str())
                .map(|word| if p.kind == PointKind::Switch { (f64::from(u8::from(word == "on")), String::new()) } else { (0.0, word.to_string()) }),
            PointKind::Object(_) => None,
        };
        let mut said = json!({ "name": p.shown, "unit": p.unit, "kind": p.kind, "state": "unknown", "at": t.saturating_mul(1000) });
        if let Some((value, text)) = held {
            (said["state"], said["value"], said["text"]) = (json!(State::Good), json!(value), json!(text));
        }
        if matches!(p.kind, PointKind::Object(_)) && n < STORED_AT_MOST {
            // As the values of now give one: no number and no text beside its fields.
            if let Some(fields) = position_at(file, p.id, at, now)? {
                (said["state"], said["value"], said["text"], said["fields"]) = (json!(State::Good), json!(0.0), json!(""), json!(fields));
            }
        }
        all.insert(id, said);
    }
    Ok(json!({ "points": all }))
}

/// Writes the running points when it is dropped.
struct AtTheEnd(Arc<AppState>);

impl Drop for AtTheEnd {
    fn drop(&mut self) {
        self.0.datastore.file.write_running();
    }
}

/// Just past the next full second.
fn until_next() -> Duration {
    Duration::from_millis(u64::from(1005 - chrono::Utc::now().timestamp_subsec_millis().min(999)))
}

async fn writing(app: &Arc<AppState>) {
    let mut writer = Writer::default();
    loop {
        tokio::time::sleep(until_next()).await;
        let at = chrono::Utc::now().timestamp();
        let (app, mut held) = (app.clone(), std::mem::take(&mut writer));
        let done = tokio::task::spawn_blocking(move || {
            second(&app, &mut held, at);
            held
        })
        .await;
        match done {
            Ok(held) => writer = held,
            Err(e) => crate::error!("the data storage was not written {}", crate::log::kv("said", &e.to_string())),
        }
    }
}

async fn tidying(app: &Arc<AppState>) {
    let mut tidied: Option<Instant> = None;
    loop {
        let began = Instant::now();
        let whole = tidied.is_none_or(|t| t.elapsed() >= TIDY_EVERY);
        if whole {
            tidied = Some(began);
        }
        let held = app.clone();
        if let Err(e) = tokio::task::spawn_blocking(move || if whole { tidy(&held) } else { count(&held) }).await {
            crate::error!("the data storage was not tidied {}", crate::log::kv("said", &e.to_string()));
        }
        tokio::time::sleep(COUNT_EVERY.max(began.elapsed().saturating_mul(20))).await;
    }
}

/// The writer and the tidying, for as long as the service runs.
pub async fn run(app: Arc<AppState>) {
    // Dropped with this task when the service stops.
    let _at_the_end = AtTheEnd(app.clone());
    // Apart, so that a long tidying takes no seconds from the writer; both in this one task, ended together.
    tokio::join!(writing(&app), tidying(&app));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::points::{Points, What, POSITION};

    fn hub() -> Arc<Points> {
        let path = std::env::temp_dir().join(format!("oxc-datastore-{}.db", Uuid::new_v4().simple()));
        Points::new(Arc::new(Store::open(&path).unwrap()))
    }

    fn all(points: &Points) -> HashMap<Uuid, Point> {
        points.list().into_iter().map(|p| (p.id, p)).collect()
    }

    /// End of the key, fine, sums, value.
    type Figured = (String, bool, bool, f64);

    /// The figures of a sample and its states.
    fn said(sample: Option<Sample>) -> Option<(Vec<Figured>, Vec<String>)> {
        sample.map(|s| {
            let figures = s.points.iter().map(|f| (f.key.get(38..).unwrap_or(&f.key).to_string(), f.fine, f.sums, match f.val { Val::Gauge(v) => v, Val::Hist(_) => f64::NAN })).collect();
            (figures, s.states.unwrap().into_iter().map(|(_, _, state)| state).collect())
        })
    }

    fn one(end: &str, fine: bool, sums: bool, v: f64) -> Figured {
        (end.to_string(), fine, sums, v)
    }

    /// The mark that the service wrote.
    fn mark() -> Figured {
        one("alive", false, true, 1.0)
    }

    #[test]
    fn the_setting_is_kept_within_its_bounds_and_read_as_it_was_written() {
        assert_eq!(Settings::parse("nonsense"), Settings { rev: 0, max_mb: 2048, days: 365, points: vec![] });
        let id = Uuid::new_v4();
        let text = json!({ "rev": 3, "maxMb": 1, "days": 9999, "points": [{ "id": id.to_string(), "every": 7 }, { "id": id.to_string(), "every": 5 }, { "id": "x", "every": 5 }] }).to_string();
        assert_eq!(Settings::parse(&text), Settings { rev: 3, max_mb: 100, days: 3660, points: vec![Stored { id, every: 0 }] });
        let many: Vec<Value> = (0..250).map(|_| json!({ "id": Uuid::new_v4().to_string(), "every": 60 })).collect();
        assert_eq!(Settings::parse(&json!({ "maxMb": 999999999, "days": 0, "points": many }).to_string()).points.len(), STORED_AT_MOST);
        assert_eq!(Settings::parse(r#"{"maxMb":999999999,"days":0}"#), Settings { rev: 0, max_mb: MB_MOST, days: 1, points: vec![] });
        let path = std::env::temp_dir().join(format!("oxc-datastore-{}.db", Uuid::new_v4().simple()));
        let store = Store::open(&path).unwrap();
        let written = Settings { rev: 7, max_mb: 500, days: 30, points: vec![Stored { id, every: 900 }] };
        written.write(&store).unwrap();
        assert_eq!(Settings::read(&store), Ok(written));
    }

    #[test]
    fn a_number_is_stored_every_minute_by_default_and_everything_else_on_change() {
        let kinds = [PointKind::Number, PointKind::Switch, PointKind::Text, PointKind::Object(&POSITION)];
        assert_eq!(kinds.map(default_every), [60, 0, 0, 0]);
    }

    #[test]
    fn a_number_on_change_is_written_when_it_differs_and_once_a_minute_for_the_average() {
        let points = hub();
        let id = points.add("Cars".into(), String::new(), 1.0).unwrap().id;
        let rows = [Stored { id, every: 0 }];
        let mut w = Writer::default();
        assert_eq!(said(w.tick(100, &rows, &all(&points))), Some((vec![one(".v", true, true, 1.0), mark()], vec!["ok".to_string()])));
        assert_eq!(said(w.tick(101, &rows, &all(&points))), None);
        assert_eq!(said(w.tick(120, &rows, &all(&points))), Some((vec![one(".v", false, true, 1.0), mark()], vec!["ok".to_string()])));
        points.change(id, |_| Some(Now::Number(2.0))).unwrap();
        assert_eq!(said(w.tick(180, &rows, &all(&points))), Some((vec![one(".v", true, true, 2.0), mark()], vec!["ok".to_string()])));
    }

    #[test]
    fn every_n_seconds_writes_the_value_that_holds_then_and_nothing_between() {
        let points = hub();
        let id = points.add("Cars".into(), String::new(), 1.0).unwrap().id;
        let rows = [Stored { id, every: 10 }];
        let mut w = Writer::default();
        assert!(w.tick(103, &rows, &all(&points)).is_some(), "its history has a beginning");
        points.change(id, |_| Some(Now::Number(2.0))).unwrap();
        assert!(w.tick(104, &rows, &all(&points)).is_none());
        assert_eq!(said(w.tick(110, &rows, &all(&points))), Some((vec![one(".v", true, true, 2.0)], vec!["ok".to_string()])));
        assert!(w.tick(111, &rows, &all(&points)).is_none());
        // A tick that came late still writes what was due.
        assert_eq!(said(w.tick(121, &rows, &all(&points))).unwrap().0, [one(".v", true, true, 2.0), mark()]);
    }

    #[test]
    fn a_switch_a_text_and_a_position_say_their_state_and_only_a_position_has_figures() {
        let points = hub();
        let door = points.add("A door".into(), String::new(), Now::Switch(true)).unwrap().id;
        let note = points.add("B note".into(), String::new(), Now::Text("Gate 2".into())).unwrap().id;
        let drone = points.add("C drone".into(), String::new(), Now::Object(&POSITION, vec![])).unwrap().id;
        let rows = [door, note, drone].map(|id| Stored { id, every: 0 });
        let mut w = Writer::default();
        assert_eq!(said(w.tick(1, &rows, &all(&points))), Some((vec![mark()], vec!["on".to_string(), "=Gate 2".to_string(), "unk".to_string()])));
        points.change(drone, |_| Some(Now::Object(&POSITION, vec![1.0, 2.0]))).unwrap();
        assert_eq!(said(w.tick(2, &rows, &all(&points))).unwrap().0, [one(".lat", true, false, 1.0), one(".lon", true, false, 2.0)]);
    }

    #[test]
    fn a_position_that_stands_still_is_written_again_once_a_day() {
        let points = hub();
        let drone = points.add("A drone".into(), String::new(), Now::Object(&POSITION, vec![1.0, 2.0])).unwrap().id;
        let rows = [Stored { id: drone, every: 0 }];
        let mut w = Writer::default();
        let day = 86400;
        let fix = [one(".lat", true, false, 1.0), one(".lon", true, false, 2.0)];
        assert_eq!(said(w.tick(day + 10, &rows, &all(&points))).unwrap().0, [&fix[..], &[mark()]].concat());
        // Nothing of it within the day, the mark of the minute aside.
        assert_eq!(said(w.tick(day + 70, &rows, &all(&points))).unwrap().0, [mark()]);
        assert_eq!(w.tick(day + 71, &rows, &all(&points)).map(|s| s.points.len()), None);
        // The next day: the same position once more, so that a month later it is still known where it stood.
        assert_eq!(said(w.tick(2 * day + 1, &rows, &all(&points))).unwrap().0, [&fix[..], &[mark()]].concat());
    }

    #[test]
    fn a_value_that_is_not_known_writes_the_state_unknown_and_no_figure() {
        let points = hub();
        let id = points.make(Uuid::new_v4(), What::Connected).unwrap();
        let rows = [Stored { id, every: 1 }];
        let mut w = Writer::default();
        assert_eq!(said(w.tick(1, &rows, &all(&points))), Some((vec![mark()], vec!["unk".to_string()])));
        assert!(w.tick(2, &rows, &all(&points)).is_none());
        points.tell_value(id, Now::Switch(false));
        assert_eq!(said(w.tick(3, &rows, &all(&points))), Some((vec![], vec!["off".to_string()])));
        points.not_current(id, false);
        assert_eq!(said(w.tick(4, &rows, &all(&points))), Some((vec![], vec!["unk".to_string()])));
    }

    #[test]
    fn a_point_that_is_not_stored_any_more_is_written_once_more_so_that_its_state_ends() {
        let points = hub();
        let id = points.add("Cars".into(), String::new(), 1.0).unwrap().id;
        let mut w = Writer::default();
        assert!(w.tick(1, &[Stored { id, every: 0 }], &all(&points)).is_some());
        assert_eq!(said(w.tick(2, &[], &all(&points))), Some((vec![], vec![])));
        assert!(w.tick(120, &[], &all(&points)).is_none());
    }

    /// A time that begins an hour, as seconds.
    const BASE: i64 = 1_800_000_000;

    fn file() -> DataStore {
        DataStore::new(std::env::temp_dir().join(format!("oxc-datastore-file-{}.db", Uuid::new_v4().simple())), DEFAULT_DAYS)
    }

    /// The writer over the seconds `from..to`, as one run of the service.
    fn run_for(store: &DataStore, rows: &[Stored], points: &Points, from: i64, to: i64) {
        let mut w = Writer::default();
        for at in from..to {
            if let Some(sample) = w.tick(at, rows, &all(points)) {
                store.file.write(at, sample);
            }
        }
    }

    fn read_of(store: &DataStore, rows: &[Stored], points: &Points, id: Uuid, from: i64, to: i64) -> Value {
        let settings = Settings { points: rows.to_vec(), ..Settings::default() };
        history(&store.file, &settings, &[points.get(id).unwrap()], from, to, VALUES_DEFAULT, to).unwrap()
    }

    #[test]
    fn the_frame_of_a_reading_takes_finer_points_for_a_shorter_and_newer_range() {
        let now = BASE;
        let of = |from: i64, to: i64, most| {
            let f = Frame::of(from, to, most, now);
            (f.res, f.step, f.from, f.count)
        };
        assert_eq!(of(now - 3600, now, 600), (1, 6, now - 3600, 600));
        assert_eq!(of(now - FINE_SPAN, now, 600), (1, 36, now - FINE_SPAN, 600));
        assert_eq!(of(now - 86400, now, 600), (300, 300, now - 86400, 288));
        assert_eq!(of(now - MIDDLE_SPAN, now, 1000), (300, 2700, now - MIDDLE_SPAN - 1800, 961));
        assert_eq!(of(now - MIDDLE_SPAN - 1, now, 600).0, 3600);
        // Older than every value is kept.
        assert_eq!(of(now - FINE_FOR - 3600, now - FINE_FOR, 600).0, 300);
        assert_eq!(of(now - MIDDLE_FOR - 3600, now - MIDDLE_FOR, 600).0, 3600);
        assert_eq!(of(now - 10, now, 50), (1, 1, now - 10, 10));
    }

    #[test]
    fn the_service_is_taken_to_have_written_only_where_a_mark_says_so() {
        let mark = |t| Kept { t, avg: 1.0, lo: 1.0, hi: 1.0, last: 1.0, n: 1.0 };
        assert_eq!(silent(&[mark(300), mark(1200)], 300, 0, 1500, 5000), [(0, 300), (600, 1200)]);
        // The running five minutes have no mark yet.
        assert_eq!(silent(&[mark(0)], 300, 0, 301, 301), []);
        assert_eq!(silent(&[mark(0)], 300, 0, 601, 601), [(300, 900)]);
        assert_eq!(silent(&[], 300, 10, 20, 5000), [(0, 300)]);
    }

    #[test]
    fn a_number_stored_every_minute_holds_between_its_values() {
        let (points, store) = (hub(), file());
        let id = points.add("Cars".into(), String::new(), 1.0).unwrap().id;
        let rows = [Stored { id, every: 60 }];
        let mut w = Writer::default();
        for at in BASE..BASE + 3600 {
            if at == BASE + 1800 {
                points.change(id, |_| Some(Now::Number(2.0))).unwrap();
            }
            if let Some(sample) = w.tick(at, &rows, &all(&points)) {
                store.file.write(at, sample);
            }
        }
        let said = read_of(&store, &rows, &points, id, BASE, BASE + 3600);
        let one = &said["series"][id.to_string()];
        assert_eq!((&said["step"], &said["count"], &one["stored"]), (&json!(6000), &json!(600), &json!(true)), "{said}");
        for line in ["avg", "lo", "hi"] {
            let values: Vec<Option<f64>> = one[line].as_array().unwrap().iter().map(Value::as_f64).collect();
            assert_eq!(values, [vec![Some(1.0); 300], vec![Some(2.0); 300]].concat(), "{line}");
        }
        // The value from before the range holds at its beginning.
        let later = read_of(&store, &rows, &points, id, BASE + 1830, BASE + 1850);
        assert_eq!(later["series"][id.to_string()]["avg"][0], json!(2.0), "{later}");
    }

    #[test]
    fn a_time_the_service_did_not_write_is_a_gap_of_a_number_and_of_a_switch() {
        let (points, store) = (hub(), file());
        let cars = points.add("Cars".into(), String::new(), 1.0).unwrap().id;
        let door = points.add("Door".into(), String::new(), Now::Switch(true)).unwrap().id;
        let rows = [Stored { id: cars, every: 60 }, Stored { id: door, every: 0 }];
        run_for(&store, &rows, &points, BASE, BASE + 600);
        run_for(&store, &rows, &points, BASE + 1800, BASE + 2100);
        let said = read_of(&store, &rows, &points, cars, BASE, BASE + 2100);
        let avg = &said["series"][cars.to_string()]["avg"];
        // Steps of 4 seconds: the last one before the stop, the first of it, one in it and the first after it.
        assert_eq!([&avg[149], &avg[150], &avg[300], &avg[450]], [&json!(1.0), &Value::Null, &Value::Null, &json!(1.0)], "{said}");
        let said = read_of(&store, &rows, &points, door, BASE, BASE + 2100);
        let ms = |s: i64| (BASE + s) * 1000;
        assert_eq!(said["series"][door.to_string()]["spans"], json!([[ms(0), ms(600), "on"], [ms(1800), ms(2100), "on"]]), "{said}");
    }

    #[test]
    fn the_value_at_a_moment_is_the_one_that_held_then_and_unknown_where_nothing_is_known() {
        let (points, store) = (hub(), file());
        let cars = points.add("Cars".into(), "cars".into(), 1.0).unwrap().id;
        let door = points.add("Door".into(), String::new(), Now::Switch(true)).unwrap().id;
        let note = points.add("Note".into(), String::new(), Now::Text("Gate 2".into())).unwrap().id;
        let other = points.add("Other".into(), String::new(), 5.0).unwrap().id;
        let drone = points.add("Drone".into(), String::new(), Now::Object(&POSITION, vec![1.0, 2.0])).unwrap().id;
        let rows = [cars, door, note, drone].map(|id| Stored { id, every: 0 });
        let mut w = Writer::default();
        for at in BASE..BASE + 600 {
            if at == BASE + 300 {
                points.change(cars, |_| Some(Now::Number(2.0))).unwrap();
                points.change(door, |_| Some(Now::Switch(false))).unwrap();
                points.change(note, |_| Some(Now::Text("Gate 3".into()))).unwrap();
                points.change(drone, |_| Some(Now::Object(&POSITION, vec![3.0, 4.0]))).unwrap();
            }
            if let Some(sample) = w.tick(at, &rows, &all(&points)) {
                store.file.write(at, sample);
            }
        }
        run_for(&store, &rows, &points, BASE + 1800, BASE + 2100);
        let settings = Settings { points: rows.to_vec(), ..Settings::default() };
        // The value, the text and the state of each of the four at a second after `BASE`.
        let at = |s: i64| {
            let asked = [cars, door, note, other].map(|id| points.get(id).unwrap()).to_vec();
            let said = moment(&store.file, &settings, asked, BASE + s, BASE + 2100).unwrap();
            [cars, door, note, other].map(|id| {
                let one = &said["points"][id.to_string()];
                assert_eq!(one["at"], json!((BASE + s) * 1000), "{said}");
                (one.get("value").cloned(), one.get("text").cloned(), one["state"].as_str().unwrap().to_string())
            })
        };
        let good = |v: f64, t: &str| (Some(json!(v)), Some(json!(t)), "good".to_string());
        let unknown = || (None, None, "unknown".to_string());
        assert_eq!(at(100), [good(1.0, ""), good(1.0, ""), good(0.0, "Gate 2"), unknown()]);
        assert_eq!(at(299), [good(1.0, ""), good(1.0, ""), good(0.0, "Gate 2"), unknown()]);
        assert_eq!(at(300), [good(2.0, ""), good(0.0, ""), good(0.0, "Gate 3"), unknown()]);
        // Before the first value, and while the service did not write.
        assert_eq!(at(-10), [unknown(), unknown(), unknown(), unknown()]);
        assert_eq!(at(1200), [unknown(), unknown(), unknown(), unknown()]);
        // A position between two stored ones is the earlier.
        let flown = |s: i64| moment(&store.file, &settings, vec![points.get(drone).unwrap()], BASE + s, BASE + 2100).unwrap()["points"][drone.to_string()].clone();
        assert_eq!(flown(299), json!({ "name": "Drone", "unit": "", "kind": "position", "state": "good", "value": 0.0, "text": "", "fields": [1.0, 2.0], "at": (BASE + 299) * 1000 }));
        assert_eq!(flown(300)["fields"], json!([3.0, 4.0]));
        for s in [-10, 1200] {
            let one = flown(s);
            assert_eq!((&one["state"], one.get("fields"), one.get("value")), (&json!("unknown"), None, None), "{s}");
        }
    }

    #[test]
    fn a_track_begins_with_the_position_that_held_and_is_broken_where_the_service_did_not_write() {
        let (points, store) = (hub(), file());
        let drone = points.add("Drone".into(), String::new(), Now::Object(&POSITION, vec![1.0, 2.0])).unwrap().id;
        let cars = points.add("Cars".into(), String::new(), 1.0).unwrap().id;
        let rows = [drone, cars].map(|id| Stored { id, every: 0 });
        let mut w = Writer::default();
        for at in BASE..BASE + 600 {
            if at == BASE + 300 {
                points.change(drone, |_| Some(Now::Object(&POSITION, vec![3.0, 4.0]))).unwrap();
            }
            if let Some(sample) = w.tick(at, &rows, &all(&points)) {
                store.file.write(at, sample);
            }
        }
        run_for(&store, &rows, &points, BASE + 1800, BASE + 2100);
        let asked = [drone, cars].map(|id| points.get(id).unwrap());
        let of = |from: i64, to: i64| tracks_of(&store.file, &asked, BASE + from, BASE + to, TRACK_DEFAULT, BASE + 2100).unwrap();
        let at = |s: i64, lat: f64, lon: f64| json!([(BASE + s) * 1000, lat, lon]);
        let said = of(100, 2000);
        assert_eq!(said["tracks"], json!({ drone.to_string(): [at(100, 1.0, 2.0), at(300, 3.0, 4.0), null, at(1800, 3.0, 4.0)] }), "a number has no track: {said}");
        assert_eq!((&said["from"], &said["to"]), (&json!((BASE + 100) * 1000), &json!((BASE + 2000) * 1000)));
        // Not known at its beginning: no break before the first position, and none after the last.
        assert_eq!(of(1200, 2000)["tracks"][drone.to_string()], json!([at(1800, 3.0, 4.0)]));
        assert_eq!(of(100, 1200)["tracks"][drone.to_string()], json!([at(100, 1.0, 2.0), at(300, 3.0, 4.0)]));
        // Nothing stored of it.
        let new = points.add("Other drone".into(), String::new(), Now::Object(&POSITION, vec![5.0, 6.0])).unwrap();
        assert_eq!(tracks_of(&store.file, std::slice::from_ref(&new), BASE, BASE + 600, TRACK_DEFAULT, BASE + 2100).unwrap()["tracks"][new.id.to_string()], json!([]));
    }

    #[test]
    fn a_track_of_too_many_positions_is_thinned_evenly_with_its_ends_and_its_breaks_kept() {
        let row = |t: i64, v: f64| Kept { t, avg: v, lo: v, hi: v, last: v, n: 1.0 };
        let rows: Vec<Kept> = (0..=100).map(|t| row(t, t as f64)).collect();
        let at = |t: i64| json!([t * 1000, t as f64, t as f64]);
        assert_eq!(json!(track(None, &rows, &rows, &[(30, 31)], 0, 5)), json!([at(0), at(25), null, at(50), at(75), at(100)]));
        // A latitude without its longitude is left out, and two stretches that are not known make one break.
        let lons = [row(0, 0.0), row(100, 100.0)];
        assert_eq!(json!(track(None, &rows, &lons, &[(30, 31), (60, 61)], 0, 5)), json!([at(0), null, at(100)]));
    }

    fn changes(of: &[(i64, &str)]) -> Vec<(i64, String)> {
        of.iter().map(|(t, v)| (*t, v.to_string())).collect()
    }

    #[test]
    fn a_value_that_was_unknown_cuts_a_number_and_a_switch() {
        let frame = Frame { from: 0, res: 1, step: 10, count: 5 };
        let row = |t, v| Kept { t, avg: v, lo: v, hi: v, last: v, n: 1.0 };
        let off = unknown(&changes(&[(5, "ok"), (15, "unk"), (40, "ok")]), &[], 45);
        let [avg, ..] = number_lines(&frame, &[row(5, 3.0), row(40, 4.0)], Some(9.0), &off);
        // It holds to the unknown time, and what held before that does not come back after it.
        assert_eq!(avg, [Some(3.0), Some(3.0), None, None, Some(4.0)]);
        let states = changes(&[(5, "on"), (15, "unk"), (40, "on"), (42, "off")]);
        let found = spans(&states, &unknown(&states, &[], 45), 0, 50);
        assert_eq!(found, [(5, 15, "on".to_string()), (40, 42, "on".to_string()), (42, 46, "off".to_string())]);
    }

    #[test]
    fn values_of_a_step_are_merged_by_their_weight() {
        let frame = Frame { from: 0, res: 300, step: 600, count: 2 };
        let rows = [Kept { t: 0, avg: 1.0, lo: 0.5, hi: 2.0, last: 1.5, n: 3.0 }, Kept { t: 300, avg: 2.0, lo: 1.0, hi: 4.0, last: 0.1 + 0.2, n: 1.0 }];
        let known = unknown(&changes(&[(0, "ok")]), &[], 5000);
        assert_eq!(number_lines(&frame, &rows, None, &known), [vec![Some(1.25), Some(0.3)], vec![Some(0.5), Some(0.3)], vec![Some(4.0), Some(0.3)]]);
    }

    #[test]
    fn a_switch_and_a_text_are_stretches_cut_at_the_range_and_where_nothing_is_known() {
        let states = changes(&[(0, "=on"), (20, "=Gate 2"), (30, "gone"), (60, "=x")]);
        let found = spans(&states, &unknown(&states, &[(70, 80)], 1000), 10, 90);
        let said: Vec<(i64, i64, &str)> = found.iter().map(|(a, b, v)| (*a, *b, v.as_str())).collect();
        assert_eq!(said, [(10, 20, "on"), (20, 30, "Gate 2"), (60, 70, "x"), (80, 90, "x")]);
        assert_eq!(spans(&[], &unknown(&[], &[], 1000), 0, 10), []);
    }

    #[test]
    fn a_point_that_is_not_stored_says_so_and_its_kept_history_is_still_read() {
        let (points, store) = (hub(), file());
        let id = points.add("Cars".into(), "cars".into(), 1.0).unwrap().id;
        let none = read_of(&store, &[], &points, id, BASE, BASE + 600);
        assert_eq!(none["series"][id.to_string()], json!({ "name": "Cars", "kind": "number", "unit": "cars", "stored": false, "avg": [], "lo": [], "hi": [] }));
        run_for(&store, &[Stored { id, every: 60 }], &points, BASE, BASE + 600);
        let kept = read_of(&store, &[], &points, id, BASE, BASE + 600);
        let one = &kept["series"][id.to_string()];
        assert_eq!((&one["stored"], &one["avg"][0]), (&json!(false), &json!(1.0)), "{kept}");
    }
}

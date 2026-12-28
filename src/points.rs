//! Data points: named values that are OpenXClient's own, each a number, on or off, or a text
//! (its kind, chosen when it is made and never changed). A rule of XRules writes one and
//! compares it. They are held in memory: a value may change many times a second, so
//! what was counted is written to the database every few seconds and at the stop of the service.
//! What is made, renamed, set by hand or deleted is written at once.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use tokio::sync::watch;
use uuid::Uuid;

use crate::store::Store;

pub const POINTS_AT_MOST: usize = 500;
pub const NAME_MOST: usize = 60;
pub const UNIT_MOST: usize = 16;
pub const TEXT_MOST: usize = 200;
/// A data point's value and every number a rule names with one is from minus this to this.
pub const VALUE_MOST: f64 = 1e12;
/// The same as words, for the sentences that refuse a number.
pub const VALUE_BOUNDS: &str = "from -1000000000000 to 1000000000000";
/// What was counted is written at most this often.
const SAVE_EVERY: Duration = Duration::from_secs(5);

/// What a data point holds. One stored without a kind is a number.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum PointKind {
    #[default]
    Number,
    Switch,
    Text,
}

/// The value of a data point, with its kind.
#[derive(Clone, Debug, PartialEq)]
pub enum Now {
    Number(f64),
    Switch(bool),
    Text(String),
}

impl Now {
    pub fn kind(&self) -> PointKind {
        match self {
            Now::Number(_) => PointKind::Number,
            Now::Switch(_) => PointKind::Switch,
            Now::Text(_) => PointKind::Text,
        }
    }
}

impl From<f64> for Now {
    fn from(value: f64) -> Now {
        Now::Number(value)
    }
}

/// As the run log and Activity say it.
impl fmt::Display for Now {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Now::Number(v) => write!(f, "{v}"),
            Now::Switch(on) => f.write_str(if *on { "on" } else { "off" }),
            Now::Text(text) => write!(f, "“{text}”"),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Point {
    pub id: Uuid,
    pub name: String,
    #[serde(default)]
    pub kind: PointKind,
    /// Only shown; of a number alone.
    #[serde(default)]
    pub unit: String,
    /// A number; of a switch 1 (on) or 0 (off); of a text 0.
    #[serde(default)]
    pub value: f64,
    /// Of a text; else empty.
    #[serde(default)]
    pub text: String,
    /// The last change of name or unit: what two people who edit are compared by.
    pub modified: DateTime<Utc>,
    /// The last change of the value.
    pub changed: DateTime<Utc>,
}

/// Why something was not made or changed.
#[derive(Debug, PartialEq)]
pub enum Refused {
    Gone,
    Full,
    /// Another point has the name.
    Name,
    /// Not a number within the bounds, or a text that is too long or of several lines.
    Value,
    /// A value of another kind than the point's.
    Kind,
    /// The database did not take it: its sentence.
    Store(String),
}

/// Whether a value that was asked for is taken.
pub fn valid(value: f64) -> bool {
    value.is_finite() && value.abs() <= VALUE_MOST
}

/// A value that arithmetic made, as it is kept: within the bounds; what is no number leaves `before`.
fn clamped(value: f64, before: f64) -> f64 {
    if value.is_nan() { before } else { value.clamp(-VALUE_MOST, VALUE_MOST) }
}

/// Whether a value of its kind that was asked for is taken.
fn fits(value: &Now) -> bool {
    match value {
        Now::Number(v) => valid(*v),
        Now::Switch(_) => true,
        Now::Text(t) => t.chars().count() <= TEXT_MOST && !t.chars().any(char::is_control),
    }
}

/// A text as it is kept: one line of at most `TEXT_MOST` characters.
fn one_line(text: &str) -> String {
    text.chars().filter(|c| !c.is_control()).take(TEXT_MOST).collect()
}

impl Point {
    pub fn now(&self) -> Now {
        match self.kind {
            PointKind::Number => Now::Number(self.value),
            PointKind::Switch => Now::Switch(self.value != 0.0),
            PointKind::Text => Now::Text(self.text.clone()),
        }
    }

    /// Takes a value of its own kind, kept within the bounds; false: it is of another kind.
    fn put(&mut self, value: Now) -> bool {
        match (self.kind, value) {
            (PointKind::Number, Now::Number(v)) => self.value = clamped(v, self.value),
            (PointKind::Switch, Now::Switch(on)) => self.value = f64::from(u8::from(on)),
            (PointKind::Text, Now::Text(t)) => self.text = one_line(&t),
            _ => return false,
        }
        true
    }

    /// As it came out of the database.
    fn tidy(&mut self) {
        self.value = match self.kind {
            PointKind::Number => clamped(self.value, 0.0),
            PointKind::Switch => f64::from(u8::from(self.value == 1.0)),
            PointKind::Text => 0.0,
        };
        self.text = if self.kind == PointKind::Text { one_line(&self.text) } else { String::new() };
    }
}

#[derive(Default)]
struct Held {
    points: HashMap<Uuid, Point>,
    /// The points whose value is not in the database yet.
    dirty: HashSet<Uuid>,
}

impl Held {
    fn taken(&self, but: Option<Uuid>, name: &str) -> bool {
        let name = name.to_lowercase();
        self.points.values().any(|p| Some(p.id) != but && p.name.to_lowercase() == name)
    }
}

/// The hub. `add`, `edit` and `remove` are called with `store.editing()` held; `persist` takes it
/// itself. It is always taken before the hub's own lock.
pub struct Points {
    store: Arc<Store>,
    held: Mutex<Held>,
    /// Goes up with every change, for who sends the new values on.
    told: watch::Sender<u64>,
}

impl Points {
    pub fn new(store: Arc<Store>) -> Arc<Points> {
        let points = store.points().into_iter().map(|mut p| {
            p.tidy();
            (p.id, p)
        });
        let held = Held { points: points.collect(), dirty: HashSet::new() };
        Arc::new(Points { store, held: Mutex::new(held), told: watch::Sender::new(0) })
    }

    fn held(&self) -> MutexGuard<'_, Held> {
        self.held.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn tell(&self) {
        self.told.send_modify(|n| *n = n.wrapping_add(1));
    }

    /// Every point, by name.
    pub fn list(&self) -> Vec<Point> {
        let mut all: Vec<Point> = self.held().points.values().cloned().collect();
        all.sort_by(|a, b| crate::report::natural(&a.name, &b.name));
        all
    }

    pub fn get(&self, id: Uuid) -> Option<Point> {
        self.held().points.get(&id).cloned()
    }

    /// Every value by the id of its point, for the comparisons of rules.
    pub fn values(&self) -> HashMap<Uuid, Now> {
        self.held().points.values().map(|p| (p.id, p.now())).collect()
    }

    /// Hears that something changed, without asking again and again.
    pub fn subscribe(&self) -> watch::Receiver<u64> {
        self.told.subscribe()
    }

    /// The value becomes what `f` makes of it, kept within the bounds; `persist` writes it later.
    /// `f` runs under the hub's lock, so it only calculates. `Gone`: there is no such point;
    /// `Kind`: `f` makes nothing of this one's kind, and it stays.
    pub fn change(&self, id: Uuid, f: impl FnOnce(&Now) -> Option<Now>) -> Result<Now, Refused> {
        let value = {
            let mut held = self.held();
            let Held { points, dirty } = &mut *held;
            let p = points.get_mut(&id).ok_or(Refused::Gone)?;
            if !f(&p.now()).is_some_and(|new| p.put(new)) {
                return Err(Refused::Kind);
            }
            p.changed = Utc::now();
            dirty.insert(id);
            p.now()
        };
        self.tell();
        Ok(value)
    }

    /// A new point, of the kind of its first value. Only a number has a unit.
    pub fn add(&self, name: String, unit: String, value: impl Into<Now>) -> Result<Point, Refused> {
        let value = value.into();
        if !fits(&value) {
            return Err(Refused::Value);
        }
        {
            let held = self.held();
            if held.points.len() >= POINTS_AT_MOST {
                return Err(Refused::Full);
            }
            if held.taken(None, &name) {
                return Err(Refused::Name);
            }
        }
        let now = Utc::now();
        let kind = value.kind();
        let unit = if kind == PointKind::Number { unit } else { String::new() };
        let mut p = Point { id: Uuid::new_v4(), name, kind, unit, value: 0.0, text: String::new(), modified: now, changed: now };
        p.put(value);
        self.store.try_save_point(&p).map_err(Refused::Store)?;
        self.held().points.insert(p.id, p.clone());
        self.tell();
        Ok(p)
    }

    /// Name and unit of a point, and its value where one is set by hand.
    pub fn edit(&self, id: Uuid, name: String, unit: String, value: Option<Now>) -> Result<Point, Refused> {
        if value.as_ref().is_some_and(|v| !fits(v)) {
            return Err(Refused::Value);
        }
        let mut p = {
            let held = self.held();
            let Some(p) = held.points.get(&id) else { return Err(Refused::Gone) };
            if held.taken(Some(id), &name) {
                return Err(Refused::Name);
            }
            p.clone()
        };
        let now = Utc::now();
        let unit = if p.kind == PointKind::Number { unit } else { String::new() };
        if p.name != name || p.unit != unit {
            (p.name, p.unit, p.modified) = (name, unit, now);
        }
        let by_hand = value.is_some();
        if let Some(v) = value {
            if !p.put(v) {
                return Err(Refused::Kind);
            }
            p.changed = now;
        }
        self.store.try_save_point(&p).map_err(Refused::Store)?;
        {
            let mut held = self.held();
            let Held { points, dirty } = &mut *held;
            let Some(held_now) = points.get_mut(&id) else { return Err(Refused::Gone) };
            // A rule may have written meanwhile: without a value set by hand what it wrote stays.
            if by_hand {
                dirty.remove(&id);
            } else {
                (p.value, p.text, p.changed) = (held_now.value, held_now.text.clone(), held_now.changed);
            }
            *held_now = p.clone();
        }
        self.tell();
        Ok(p)
    }

    pub fn remove(&self, id: Uuid) -> Result<(), String> {
        self.store.try_delete_point(id)?;
        {
            let mut held = self.held();
            held.points.remove(&id);
            held.dirty.remove(&id);
        }
        self.tell();
        Ok(())
    }

    /// Writes the values that changed. Names and units stay as the database has them, and a point
    /// that is gone there is not made again.
    pub fn persist(&self) {
        if self.held().dirty.is_empty() {
            return;
        }
        let _editing = self.store.editing();
        let due: Vec<(Uuid, f64, String, DateTime<Utc>)> = {
            let mut held = self.held();
            let ids = std::mem::take(&mut held.dirty);
            ids.iter().filter_map(|id| held.points.get(id).map(|p| (p.id, p.value, p.text.clone(), p.changed))).collect()
        };
        let mut stored: HashMap<Uuid, Point> = self.store.points().into_iter().map(|p| (p.id, p)).collect();
        for (id, value, text, changed) in due {
            let Some(mut p) = stored.remove(&id) else { continue };
            (p.value, p.text, p.changed) = (value, text, changed);
            // Not taken (the store said so in the log): tried again with the next round.
            if self.store.try_save_point(&p).is_err() {
                self.held().dirty.insert(id);
            }
        }
    }

    /// The saving: runs as long as the service; `main` calls `persist` once more at its stop.
    pub async fn run(self: Arc<Self>) {
        loop {
            tokio::time::sleep(SAVE_EVERY).await;
            let points = self.clone();
            if let Err(e) = tokio::task::spawn_blocking(move || points.persist()).await {
                crate::error!("the values of the data points could not be saved {}", crate::log::kv("said", &e.to_string()));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hub() -> (Arc<Store>, Arc<Points>) {
        let path = std::env::temp_dir().join(format!("oxc-points-{}.db", Uuid::new_v4().simple()));
        let store = Arc::new(Store::open(&path).unwrap());
        let points = Points::new(store.clone());
        (store, points)
    }

    /// Counts on a number as a rule does.
    fn count(points: &Points, id: Uuid, f: impl FnOnce(f64) -> f64) -> Result<Now, Refused> {
        points.change(id, |old| match old {
            Now::Number(v) => Some(Now::Number(f(*v))),
            _ => None,
        })
    }

    #[test]
    fn a_value_stays_a_number_within_the_bounds() {
        let (_store, points) = hub();
        for refused in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 2e12, -2e12] {
            assert_eq!(points.add("Cars".into(), String::new(), refused), Err(Refused::Value), "{refused}");
        }
        let id = points.add("Cars".into(), String::new(), 5.0).unwrap().id;
        assert_eq!(points.edit(id, "Cars".into(), String::new(), Some(Now::Number(f64::NAN))), Err(Refused::Value));
        assert_eq!(count(&points, id, |v| v + 1.0), Ok(Now::Number(6.0)));
        assert_eq!(count(&points, id, |_| f64::NAN), Ok(Now::Number(6.0)));
        assert_eq!(count(&points, id, |_| f64::INFINITY), Ok(Now::Number(VALUE_MOST)));
        assert_eq!(count(&points, id, |v| -v * 10.0), Ok(Now::Number(-VALUE_MOST)));
        assert_eq!(points.values().get(&id), Some(&Now::Number(-VALUE_MOST)));
    }

    #[test]
    fn counting_on_a_point_that_is_not_there_does_nothing_and_tells_nobody() {
        let (_store, points) = hub();
        let heard = points.subscribe();
        assert_eq!(count(&points, Uuid::new_v4(), |v| v + 1.0), Err(Refused::Gone));
        assert!(!heard.has_changed().unwrap() && points.values().is_empty());
    }

    #[test]
    fn a_count_is_written_later_and_never_undoes_a_rename_or_brings_back_a_deleted_point() {
        let (store, points) = hub();
        let heard = points.subscribe();
        let id = points.add("Cars".into(), String::new(), 0.0).unwrap().id;
        let gone = points.add("Vans".into(), String::new(), 0.0).unwrap().id;
        count(&points, id, |v| v + 3.0).unwrap();
        count(&points, gone, |v| v + 1.0).unwrap();
        assert!(heard.has_changed().unwrap());
        assert!(store.points().iter().all(|p| p.value == 0.0), "a count does not write by itself");
        // Renamed in the database, deleted there: the values go into what is there.
        let mut renamed = store.points().into_iter().find(|p| p.id == id).unwrap();
        renamed.name = "Trucks".into();
        store.try_save_point(&renamed).unwrap();
        store.try_delete_point(gone).unwrap();
        points.persist();
        assert_eq!(store.points().iter().map(|p| (p.name.clone(), p.value)).collect::<Vec<_>>(), [("Trucks".to_string(), 3.0)]);
        assert_eq!(Points::new(store).values().get(&id), Some(&Now::Number(3.0)));
    }

    #[test]
    fn a_switch_and_a_text_keep_their_kind_take_no_unit_and_are_written_and_read_again() {
        let (store, points) = hub();
        let door = points.add("Door".into(), "cars".into(), Now::Switch(true)).unwrap();
        assert_eq!((door.kind, door.value, door.unit.as_str(), door.text.as_str()), (PointKind::Switch, 1.0, "", ""));
        let note = points.add("Note".into(), "cars".into(), Now::Text(String::new())).unwrap();
        assert_eq!((note.kind, note.value, note.unit.as_str(), note.text.as_str()), (PointKind::Text, 0.0, "", ""));
        for refused in ["x".repeat(TEXT_MOST + 1), "a\nb".into()] {
            assert_eq!(points.add("More".into(), String::new(), Now::Text(refused.clone())), Err(Refused::Value));
            assert_eq!(points.edit(note.id, "Note".into(), String::new(), Some(Now::Text(refused))), Err(Refused::Value));
        }
        // A value of another kind is not taken, and nothing changes.
        assert_eq!(points.edit(door.id, "Door".into(), String::new(), Some(Now::Number(1.0))), Err(Refused::Kind));
        assert_eq!(points.change(note.id, |_| Some(Now::Switch(true))), Err(Refused::Kind));
        assert_eq!(points.change(door.id, |_| None), Err(Refused::Kind));
        assert_eq!(points.change(door.id, |_| Some(Now::Switch(false))), Ok(Now::Switch(false)));
        assert_eq!(points.change(note.id, |_| Some(Now::Text("Gate 2".into()))), Ok(Now::Text("Gate 2".into())));
        points.persist();
        let again = Points::new(store);
        assert_eq!((again.values().get(&door.id), again.values().get(&note.id)), (Some(&Now::Switch(false)), Some(&Now::Text("Gate 2".into()))));
    }

    #[test]
    fn a_data_point_stored_without_a_kind_is_a_number() {
        let path = std::env::temp_dir().join(format!("oxc-points-{}.db", Uuid::new_v4().simple()));
        let id = Uuid::new_v4();
        {
            let db = rusqlite::Connection::open(&path).unwrap();
            db.execute("CREATE TABLE points(id TEXT PRIMARY KEY, json TEXT NOT NULL)", []).unwrap();
            let json = format!(r#"{{"id":"{id}","name":"Cars","unit":"cars","value":4.0,"modified":"2026-01-01T00:00:00Z","changed":"2026-01-01T00:00:00Z"}}"#);
            db.execute("INSERT INTO points(id, json) VALUES(?1, ?2)", rusqlite::params![id.to_string(), json]).unwrap();
        }
        let points = Points::new(Arc::new(Store::open(&path).unwrap()));
        let p = points.get(id).unwrap();
        assert_eq!((p.kind, p.value, p.unit.as_str(), p.text.as_str()), (PointKind::Number, 4.0, "cars", ""));
    }

    #[test]
    fn names_are_unique_without_regard_to_case() {
        let (_store, points) = hub();
        points.add("Äpfel".into(), String::new(), 0.0).unwrap();
        assert_eq!(points.add("äPFEL".into(), String::new(), 0.0), Err(Refused::Name));
        let pears = points.add("Pears".into(), String::new(), 0.0).unwrap().id;
        assert_eq!(points.edit(pears, "ÄPFEL".into(), String::new(), None), Err(Refused::Name));
        // Its own name in other letters is not somebody else's.
        assert_eq!(points.edit(pears, "PEARS".into(), String::new(), None).unwrap().name, "PEARS");
    }

    #[test]
    fn there_are_at_most_five_hundred_points() {
        let (_store, points) = hub();
        for n in 0..POINTS_AT_MOST {
            points.add(format!("Point {n}"), String::new(), 0.0).unwrap();
        }
        assert_eq!(points.add("One more".into(), String::new(), 0.0), Err(Refused::Full));
        assert_eq!(points.list().len(), POINTS_AT_MOST);
    }
}

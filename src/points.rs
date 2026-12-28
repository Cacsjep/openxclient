//! Data points: named numbers that are OpenXClient's own. A rule of XRules counts on one and
//! compares it with a number. They are held in memory: a value may change many times a second, so
//! what was counted is written to the database every few seconds and at the stop of the service.
//! What is made, renamed, set by hand or deleted is written at once.

use std::collections::{HashMap, HashSet};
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
/// A data point's value and every number a rule names with one is from minus this to this.
pub const VALUE_MOST: f64 = 1e12;
/// The same as words, for the sentences that refuse a number.
pub const VALUE_BOUNDS: &str = "from -1000000000000 to 1000000000000";
/// What was counted is written at most this often.
const SAVE_EVERY: Duration = Duration::from_secs(5);

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Point {
    pub id: Uuid,
    pub name: String,
    /// Only shown.
    #[serde(default)]
    pub unit: String,
    #[serde(default)]
    pub value: f64,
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
    /// Not a number within the bounds.
    Value,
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
            p.value = clamped(p.value, 0.0);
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
    pub fn values(&self) -> HashMap<Uuid, f64> {
        self.held().points.values().map(|p| (p.id, p.value)).collect()
    }

    /// Hears that something changed, without asking again and again.
    pub fn subscribe(&self) -> watch::Receiver<u64> {
        self.told.subscribe()
    }

    /// The value becomes what `f` makes of it, kept within the bounds; `persist` writes it later.
    /// `f` runs under the hub's lock, so it only calculates. None: there is no such point.
    pub fn change(&self, id: Uuid, f: impl FnOnce(f64) -> f64) -> Option<f64> {
        let value = {
            let mut held = self.held();
            let Held { points, dirty } = &mut *held;
            let p = points.get_mut(&id)?;
            p.value = clamped(f(p.value), p.value);
            p.changed = Utc::now();
            dirty.insert(id);
            p.value
        };
        self.tell();
        Some(value)
    }

    /// A new point.
    pub fn add(&self, name: String, unit: String, value: f64) -> Result<Point, Refused> {
        if !valid(value) {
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
        let p = Point { id: Uuid::new_v4(), name, unit, value, modified: now, changed: now };
        self.store.try_save_point(&p).map_err(Refused::Store)?;
        self.held().points.insert(p.id, p.clone());
        self.tell();
        Ok(p)
    }

    /// Name and unit of a point, and its value where one is set by hand.
    pub fn edit(&self, id: Uuid, name: String, unit: String, value: Option<f64>) -> Result<Point, Refused> {
        if value.is_some_and(|v| !valid(v)) {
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
        if p.name != name || p.unit != unit {
            (p.name, p.unit, p.modified) = (name, unit, now);
        }
        if let Some(v) = value {
            (p.value, p.changed) = (v, now);
        }
        self.store.try_save_point(&p).map_err(Refused::Store)?;
        {
            let mut held = self.held();
            let Held { points, dirty } = &mut *held;
            let Some(held_now) = points.get_mut(&id) else { return Err(Refused::Gone) };
            // A rule may have counted meanwhile: without a value set by hand its count stays.
            if value.is_some() {
                dirty.remove(&id);
            } else {
                (p.value, p.changed) = (held_now.value, held_now.changed);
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
        let due: Vec<(Uuid, f64, DateTime<Utc>)> = {
            let mut held = self.held();
            let ids = std::mem::take(&mut held.dirty);
            ids.iter().filter_map(|id| held.points.get(id).map(|p| (p.id, p.value, p.changed))).collect()
        };
        let mut stored: HashMap<Uuid, Point> = self.store.points().into_iter().map(|p| (p.id, p)).collect();
        for (id, value, changed) in due {
            let Some(mut p) = stored.remove(&id) else { continue };
            (p.value, p.changed) = (value, changed);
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

    #[test]
    fn a_value_stays_a_number_within_the_bounds() {
        let (_store, points) = hub();
        for refused in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 2e12, -2e12] {
            assert_eq!(points.add("Cars".into(), String::new(), refused), Err(Refused::Value), "{refused}");
        }
        let id = points.add("Cars".into(), String::new(), 5.0).unwrap().id;
        assert_eq!(points.edit(id, "Cars".into(), String::new(), Some(f64::NAN)), Err(Refused::Value));
        assert_eq!(points.change(id, |v| v + 1.0), Some(6.0));
        assert_eq!(points.change(id, |_| f64::NAN), Some(6.0));
        assert_eq!(points.change(id, |_| f64::INFINITY), Some(VALUE_MOST));
        assert_eq!(points.change(id, |v| -v * 10.0), Some(-VALUE_MOST));
        assert_eq!(points.values().get(&id), Some(&-VALUE_MOST));
    }

    #[test]
    fn counting_on_a_point_that_is_not_there_does_nothing_and_tells_nobody() {
        let (_store, points) = hub();
        let heard = points.subscribe();
        assert_eq!(points.change(Uuid::new_v4(), |v| v + 1.0), None);
        assert!(!heard.has_changed().unwrap() && points.values().is_empty());
    }

    #[test]
    fn a_count_is_written_later_and_never_undoes_a_rename_or_brings_back_a_deleted_point() {
        let (store, points) = hub();
        let heard = points.subscribe();
        let id = points.add("Cars".into(), String::new(), 0.0).unwrap().id;
        let gone = points.add("Vans".into(), String::new(), 0.0).unwrap().id;
        points.change(id, |v| v + 3.0);
        points.change(gone, |v| v + 1.0);
        assert!(heard.has_changed().unwrap());
        assert!(store.points().iter().all(|p| p.value == 0.0), "a count does not write by itself");
        // Renamed in the database, deleted there: the values go into what is there.
        let mut renamed = store.points().into_iter().find(|p| p.id == id).unwrap();
        renamed.name = "Trucks".into();
        store.try_save_point(&renamed).unwrap();
        store.try_delete_point(gone).unwrap();
        points.persist();
        assert_eq!(store.points().iter().map(|p| (p.name.clone(), p.value)).collect::<Vec<_>>(), [("Trucks".to_string(), 3.0)]);
        assert_eq!(Points::new(store).values().get(&id), Some(&3.0));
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

//! The XRules node "System health" (xrules.rs): what it is stored as, its check, and the judgement: which of what it
//! watches has a problem, what is newly so and what is over, and what a run says of it. Only data and logic: the engine
//! (`xengine\health.rs`) hands in what the system status and the reading of the recordings say, and the time.
//!
//! An item is one recording server, camera or storage. Items that have a problem when a node first knows of them are
//! taken as known: they start nothing, also not when it is over.

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::wall::{self, Link};
use crate::xhttp::{self, Picked};

pub const SOURCES_AT_MOST: usize = 200;
pub const MINUTES_MOST: u32 = 1440;
pub const BELOW_MOST: u32 = 50;
pub const DAYS_MOST: u32 = 3650;
pub const HOURS_MOST: u32 = 720;
const NAMES_AT_MOST: usize = 20;
const NAMES_LONG_AT_MOST: usize = 1000;
const DAY_MS: i64 = 86_400_000;
/// The oldest recording is looked for 400 days back (`command.rs`): a longer retention cannot be seen.
const SEEN_BACK_MS: i64 = 399 * DAY_MS;
/// The values a run of the node carries.
pub const PICKS: [&str; 4] = ["state", "count", "names", "first"];

/// What a node watches.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum What {
    Recorder,
    Camera,
    Storage,
    Retention,
    Recordings,
}

impl What {
    /// Of the cameras, else of the recording servers.
    fn of_cameras(self) -> bool {
        matches!(self, What::Camera | What::Retention | What::Recordings)
    }

    /// Whether it is judged by the reading of the recordings.
    pub fn reads_recordings(self) -> bool {
        matches!(self, What::Retention | What::Recordings)
    }
}

/// Which changes start the rule.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum On {
    Begins,
    Ends,
    #[default]
    Both,
}

/// The parameters of a "System health" node. Of the numbers only those `what` goes by are kept.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Watch {
    pub what: What,
    /// Cameras and camera groups, or recording servers, as the "Event" node names its sources; empty: all.
    #[serde(default)]
    pub sources: Vec<Link>,
    /// Minutes a problem of a recording server, camera or storage lasts before it counts.
    #[serde(rename = "for", default, skip_serializing_if = "Option::is_none")]
    pub for_m: Option<u32>,
    /// Of a storage: the free space in percent under which it counts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub below: Option<u32>,
    /// Of "retention"; none: what the storage of the camera keeps, less a tenth.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub days: Option<u32>,
    /// Of "recordings".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hours: Option<u32>,
    #[serde(default)]
    pub on: On,
}

/// `value`, or `usual` where none is given, when it is in range.
fn ranged(value: Option<u32>, usual: u32, least: u32, most: u32) -> Option<Option<u32>> {
    let value = value.unwrap_or(usual);
    (least..=most).contains(&value).then_some(Some(value))
}

impl Watch {
    pub fn tidy_and_check(&mut self, node: &str) -> Result<(), String> {
        if self.sources.len() > SOURCES_AT_MOST {
            return Err(format!("\"{node}\" watches at most {SOURCES_AT_MOST}."));
        }
        let (kinds, said): (&[&str], &str) = if self.what.of_cameras() { (&["cameras", "cameraGroups"], "cameras and camera groups") } else { (&["recordingServers"], "recording servers") };
        for source in &mut self.sources {
            if !kinds.contains(&source.kind.as_str()) {
                return Err(format!("\"{node}\" watches {said}."));
            }
            if let Some(id) = &mut source.id {
                *id = id.trim().to_lowercase();
                if !wall::guid(id) {
                    return Err(format!("A source of \"{node}\" is not valid."));
                }
            }
        }
        let mut seen = HashSet::new();
        self.sources.retain(|s| seen.insert((s.kind.clone(), s.id.clone())));
        let lasts = matches!(self.what, What::Recorder | What::Camera | What::Storage);
        self.for_m = if lasts { ranged(self.for_m, 5, 1, MINUTES_MOST).ok_or_else(|| format!("The minutes of \"{node}\" are from 1 to {MINUTES_MOST}."))? } else { None };
        self.below = if self.what == What::Storage { ranged(self.below, 10, 1, BELOW_MOST).ok_or_else(|| format!("The free space of \"{node}\" is from 1 to {BELOW_MOST} percent."))? } else { None };
        self.hours = if self.what == What::Recordings { ranged(self.hours, 24, 1, HOURS_MOST).ok_or_else(|| format!("The hours of \"{node}\" are from 1 to {HOURS_MOST}."))? } else { None };
        self.days = self.days.filter(|_| self.what == What::Retention);
        if self.days.is_some_and(|d| !(1..=DAYS_MOST).contains(&d)) {
            return Err(format!("The days of \"{node}\" are from 1 to {DAYS_MOST}."));
        }
        Ok(())
    }

    /// Whether the device groups the sources name were all read.
    fn groups_read(&self, members: &HashMap<String, HashSet<String>>) -> bool {
        self.sources.iter().filter(|s| s.kind.ends_with("Groups")).filter_map(|s| s.id.as_ref()).all(|id| members.contains_key(id))
    }

    /// Whether the camera or recording server (`id` in small letters) is watched.
    pub fn covers(&self, kind: &str, id: &str, members: &HashMap<String, HashSet<String>>) -> bool {
        self.sources.is_empty() || wall::from_sources(&self.sources, kind, id, members)
    }
}

// ---------- what is handed in

/// How something is, as far as is known.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Health {
    Good,
    Bad,
    /// Nobody can say: what was counted stays counted.
    Unknown,
    /// Switched off: it counts no more.
    Off,
}

/// What the reading of the recordings said of a camera. An outer none: that was not asked.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Span {
    /// When this was read, and when the camera was read first, in ms since 1970.
    pub at: i64,
    pub first: i64,
    pub oldest: Option<Option<i64>>,
    /// The oldest recording at the reading before.
    pub before: Option<i64>,
    pub newest: Option<Option<i64>>,
}

#[derive(Clone, Debug)]
pub struct Recorder {
    /// In small letters, as every id here.
    pub id: String,
    pub name: String,
    pub health: Health,
}

#[derive(Clone, Debug)]
pub struct Camera {
    pub id: String,
    pub name: String,
    pub recorder_id: String,
    pub health: Health,
    /// What its recording storage, or the last archive of it, keeps.
    pub kept_minutes: Option<u64>,
    pub span: Option<Span>,
}

/// A recording storage or archive of a recording server that is on.
#[derive(Clone, Debug)]
pub struct Storage {
    pub id: String,
    pub name: String,
    pub recorder_id: String,
    pub recorder_name: String,
    /// `Unknown` while its recording server does not say.
    pub health: Health,
    pub available: bool,
    /// Free space in percent; none: it has no size.
    pub free: Option<f64>,
}

#[derive(Clone, Debug, Default)]
pub struct Reading {
    /// Tells one connection to Milestone from another: what was remembered is of one.
    pub of: usize,
    pub recorders: Vec<Recorder>,
    pub cameras: Vec<Camera>,
    pub storages: Vec<Storage>,
}

// ---------- the judgement

#[derive(Clone, Copy)]
enum Verdict {
    Good,
    Bad,
    /// Short of recordings without new deleting: not a new problem, and not the end of one.
    Still,
    Unknown,
    Off,
}

fn plain(health: Health) -> Verdict {
    match health {
        Health::Good => Verdict::Good,
        Health::Bad => Verdict::Bad,
        Health::Unknown => Verdict::Unknown,
        Health::Off => Verdict::Off,
    }
}

impl Watch {
    /// Of a camera for "retention" and "recordings", by what was read of its recordings.
    fn recordings_of(&self, camera: &Camera) -> Verdict {
        match camera.health {
            Health::Unknown => return Verdict::Unknown,
            Health::Off => return Verdict::Off,
            Health::Good | Health::Bad => {}
        }
        let Some(span) = camera.span else { return Verdict::Unknown };
        if self.what == What::Recordings {
            let limit = i64::from(self.hours.unwrap_or(24)) * 3_600_000;
            return match span.newest {
                None => Verdict::Unknown,
                Some(Some(newest)) if span.at.saturating_sub(newest) > limit => Verdict::Bad,
                Some(Some(_)) => Verdict::Good,
                // Never recorded: it counts once it was followed for so long.
                Some(None) if span.at.saturating_sub(span.first) >= limit => Verdict::Bad,
                Some(None) => Verdict::Still,
            };
        }
        let expected = match self.days {
            Some(days) => i64::from(days) * DAY_MS,
            None => match camera.kept_minutes.and_then(|m| i64::try_from(m).ok()) {
                Some(minutes) => minutes.saturating_mul(54_000),
                None => return Verdict::Unknown,
            },
        };
        let Some(Some(oldest)) = span.oldest else { return Verdict::Unknown };
        if span.at.saturating_sub(oldest) >= expected.min(SEEN_BACK_MS) {
            return Verdict::Good;
        }
        match span.before {
            // The first reading cannot say whether recordings are being deleted.
            None => Verdict::Unknown,
            // What went away had its time: the recordings after it are younger because nothing was recorded between.
            Some(before) if oldest > before && span.at.saturating_sub(before) >= expected.min(SEEN_BACK_MS) => Verdict::Good,
            Some(before) if oldest > before => Verdict::Bad,
            Some(_) => Verdict::Still,
        }
    }

    /// Every item the node watches: its key, its name and how it is.
    fn items(&self, reading: &Reading, members: &HashMap<String, HashSet<String>>) -> Vec<(String, String, Verdict)> {
        match self.what {
            What::Recorder => reading.recorders.iter().filter(|r| self.covers("recordingServers", &r.id, members)).map(|r| (r.id.clone(), r.name.clone(), plain(r.health))).collect(),
            What::Camera => reading.cameras.iter().filter(|c| self.covers("cameras", &c.id, members)).map(|c| (c.id.clone(), c.name.clone(), plain(c.health))).collect(),
            What::Retention | What::Recordings => reading.cameras.iter().filter(|c| self.covers("cameras", &c.id, members)).map(|c| (c.id.clone(), c.name.clone(), self.recordings_of(c))).collect(),
            What::Storage => {
                let below = f64::from(self.below.unwrap_or(10));
                let watched = reading.storages.iter().filter(|s| self.covers("recordingServers", &s.recorder_id, members));
                watched
                    .map(|s| {
                        let verdict = match s.health {
                            Health::Good if !s.available || s.free.is_some_and(|free| free < below) => Verdict::Bad,
                            health => plain(health),
                        };
                        (format!("{}/{}", s.recorder_id, s.id), format!("{} on {}", s.name, s.recorder_name), verdict)
                    })
                    .collect()
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Is {
    Fine,
    /// A problem since then that has not lasted long enough.
    Since(i64),
    /// A problem that was there when the item was first known: it started nothing.
    Known,
    /// A problem that started a run, or would have.
    Counts,
}

#[derive(Clone, Debug)]
struct Item {
    name: String,
    is: Is,
}

/// What one node remembers from one reading to the next: at most one entry for each item it watches.
#[derive(Clone, Debug, Default)]
pub struct Memory {
    of: usize,
    items: HashMap<String, Item>,
}

/// What one reading changed: the names of what newly counts and of what no longer does.
#[derive(Debug, Default, PartialEq)]
pub struct Changed {
    pub begun: Vec<String>,
    pub ended: Vec<String>,
}

impl Memory {
    /// Judges one reading at `now`; none: a camera group it watches was not read, and nothing changes.
    pub fn judge(&mut self, watch: &Watch, reading: &Reading, members: &HashMap<String, HashSet<String>>, now: i64) -> Option<Changed> {
        if !watch.groups_read(members) {
            return None;
        }
        if self.of != reading.of {
            self.of = reading.of;
            self.items.clear();
        }
        let lasting = i64::from(watch.for_m.unwrap_or(0)) * 60_000;
        let mut changed = Changed::default();
        let mut there = HashSet::new();
        for (key, name, verdict) in watch.items(reading, members) {
            if matches!(verdict, Verdict::Off) {
                continue;
            }
            there.insert(key.clone());
            let Some(item) = self.items.get_mut(&key) else {
                match verdict {
                    Verdict::Good | Verdict::Still => drop(self.items.insert(key, Item { name, is: Is::Fine })),
                    Verdict::Bad => drop(self.items.insert(key, Item { name, is: Is::Known })),
                    Verdict::Unknown | Verdict::Off => {}
                }
                continue;
            };
            item.name = name;
            match (verdict, item.is) {
                // Not known to go on without a break.
                (Verdict::Unknown, Is::Since(_)) => item.is = Is::Fine,
                (Verdict::Good, Is::Counts) => {
                    changed.ended.push(item.name.clone());
                    item.is = Is::Fine;
                }
                (Verdict::Good, _) => item.is = Is::Fine,
                (Verdict::Bad, Is::Fine | Is::Since(_)) => {
                    // A clock that was set back counts from now.
                    let since = match item.is {
                        Is::Since(since) => since.min(now),
                        _ => now,
                    };
                    if now.saturating_sub(since) >= lasting {
                        changed.begun.push(item.name.clone());
                        item.is = Is::Counts;
                    } else {
                        item.is = Is::Since(since);
                    }
                }
                _ => {}
            }
        }
        // Gone, switched off or no longer watched: a problem of it is over.
        self.items.retain(|key, item| {
            let stays = there.contains(key);
            if !stays && item.is == Is::Counts {
                changed.ended.push(item.name.clone());
            }
            stays
        });
        Some(changed)
    }

    /// The names of what has a problem now.
    pub fn counting(&self) -> Vec<String> {
        self.items.values().filter(|i| matches!(i.is, Is::Known | Is::Counts)).map(|i| i.name.clone()).collect()
    }
}

// ---------- what a run says

/// The names in their order, at most 20 and then "and N more", and the first of them.
pub fn listed(names: &[String]) -> (String, String) {
    let mut names: Vec<String> = names.iter().map(|n| xhttp::picked(n)).collect();
    names.sort_by(|a, b| crate::report::natural(a, b));
    let first = names.first().cloned().unwrap_or_default();
    let more = names.len().saturating_sub(NAMES_AT_MOST);
    let rest = if more > 0 { format!(" and {more} more") } else { String::new() };
    let mut list = names.into_iter().take(NAMES_AT_MOST).collect::<Vec<_>>().join(", ");
    let room = NAMES_LONG_AT_MOST.saturating_sub(rest.chars().count());
    if list.chars().count() > room {
        list = crate::models::cut(&list, room.saturating_sub(1));
    }
    (list + &rest, first)
}

/// The values a run carries, under the names of `PICKS`.
pub fn picks(problem: bool, names: &[String]) -> Vec<Picked> {
    let (list, first) = listed(names);
    let values = [if problem { "problem" } else { "ok" }.to_string(), names.len().to_string(), list, first];
    PICKS.iter().zip(values).map(|(name, value)| (name.to_string(), Some(value))).collect()
}

/// `{event}` of a run: what begins or is over, of `count` items.
pub fn sentence(what: What, begins: bool, count: usize) -> String {
    let (one, many) = match (what, begins) {
        (What::Recorder, true) => ("Recording server does not answer", "recording servers do not answer"),
        (What::Recorder, false) => ("Recording server answers again", "recording servers answer again"),
        (What::Camera, true) => ("Camera has a problem", "cameras have a problem"),
        (What::Camera, false) => ("Camera is fine again", "cameras are fine again"),
        (What::Storage, true) => ("Storage has a problem", "storages have a problem"),
        (What::Storage, false) => ("Storage is fine again", "storages are fine again"),
        (What::Retention, true) => ("Recordings are kept too short", "cameras keep their recordings too short"),
        (What::Retention, false) => ("Recordings are kept long enough again", "cameras keep their recordings long enough again"),
        (What::Recordings, true) => ("No new recordings", "cameras have no new recordings"),
        (What::Recordings, false) => ("Recording again", "cameras record again"),
    };
    if count > 1 { format!("{count} {many}") } else { one.to_string() }
}

#[cfg(test)]
mod tests {
    use serde_json::{json, Value};

    use super::*;

    const GROUP: &str = "0a7b1c2d-1111-4222-8333-444455556666";
    const MINUTE: i64 = 60_000;

    fn watch(value: Value) -> Watch {
        let mut watch: Watch = serde_json::from_value(value).unwrap();
        watch.tidy_and_check("Health").unwrap();
        watch
    }

    fn camera(id: &str, health: Health) -> Camera {
        Camera { id: id.into(), name: format!("Camera {id}"), recorder_id: "r".into(), health, kept_minutes: None, span: None }
    }

    fn cameras(list: Vec<Camera>) -> Reading {
        Reading { of: 1, cameras: list, ..Reading::default() }
    }

    fn judge(memory: &mut Memory, watch: &Watch, reading: &Reading, now: i64) -> (Vec<String>, Vec<String>) {
        let changed = memory.judge(watch, reading, &HashMap::new(), now).unwrap();
        (changed.begun, changed.ended)
    }

    const NOTHING: (Vec<String>, Vec<String>) = (Vec::new(), Vec::new());

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|n| n.to_string()).collect()
    }

    #[test]
    fn a_camera_counts_after_its_minutes_without_a_break_in_one_run_and_one_for_the_way_back() {
        let (watch, mut memory) = (watch(json!({ "what": "camera", "for": 5 })), Memory::default());
        let all = |a, b| cameras(vec![camera("1", a), camera("2", b)]);
        assert_eq!(judge(&mut memory, &watch, &all(Health::Good, Health::Good), 0), NOTHING);
        assert_eq!(judge(&mut memory, &watch, &all(Health::Bad, Health::Bad), MINUTE), NOTHING);
        assert_eq!(judge(&mut memory, &watch, &all(Health::Bad, Health::Bad), 6 * MINUTE - 1), NOTHING);
        assert_eq!(judge(&mut memory, &watch, &all(Health::Bad, Health::Bad), 6 * MINUTE), (names(&["Camera 1", "Camera 2"]), vec![]));
        assert_eq!(judge(&mut memory, &watch, &all(Health::Bad, Health::Bad), 60 * MINUTE), NOTHING, "once");
        assert_eq!(judge(&mut memory, &watch, &all(Health::Good, Health::Good), 61 * MINUTE), (vec![], names(&["Camera 1", "Camera 2"])));
        // A short break, known or not, begins the minutes anew.
        for between in [Health::Good, Health::Unknown] {
            assert_eq!(judge(&mut memory, &watch, &all(Health::Bad, Health::Good), 100 * MINUTE), NOTHING);
            assert_eq!(judge(&mut memory, &watch, &all(between, Health::Good), 103 * MINUTE), NOTHING);
            assert_eq!(judge(&mut memory, &watch, &all(Health::Bad, Health::Good), 104 * MINUTE), NOTHING);
            assert_eq!(judge(&mut memory, &watch, &all(Health::Bad, Health::Good), 108 * MINUTE), NOTHING, "{between:?}");
            assert_eq!(judge(&mut memory, &watch, &all(Health::Good, Health::Good), 109 * MINUTE), NOTHING);
        }
    }

    #[test]
    fn what_has_a_problem_when_it_is_first_known_starts_nothing_and_its_end_neither() {
        let (watch, mut memory) = (watch(json!({ "what": "camera", "for": 1 })), Memory::default());
        let one = |health| cameras(vec![camera("1", health)]);
        assert_eq!(judge(&mut memory, &watch, &one(Health::Unknown), 0), NOTHING);
        assert_eq!(judge(&mut memory, &watch, &one(Health::Bad), MINUTE), NOTHING);
        assert_eq!(memory.counting(), ["Camera 1"], "it counts all the same");
        assert_eq!(judge(&mut memory, &watch, &one(Health::Bad), 60 * MINUTE), NOTHING);
        assert_eq!(judge(&mut memory, &watch, &one(Health::Good), 61 * MINUTE), NOTHING);
        assert!(memory.counting().is_empty());
        judge(&mut memory, &watch, &one(Health::Bad), 62 * MINUTE);
        assert_eq!(judge(&mut memory, &watch, &one(Health::Bad), 63 * MINUTE), (names(&["Camera 1"]), vec![]), "the next time it counts");
        // Another connection to Milestone is a new beginning.
        let other = Reading { of: 2, ..one(Health::Bad) };
        assert_eq!(judge(&mut memory, &watch, &other, 64 * MINUTE), NOTHING);
    }

    #[test]
    fn an_unknown_camera_stays_as_it_was_and_a_disabled_or_gone_one_counts_no_more() {
        let (watch, mut memory) = (watch(json!({ "what": "camera", "for": 1 })), Memory::default());
        let all = |a, b| cameras(vec![camera("1", a), camera("2", b)]);
        judge(&mut memory, &watch, &all(Health::Good, Health::Good), 0);
        judge(&mut memory, &watch, &all(Health::Bad, Health::Bad), MINUTE);
        judge(&mut memory, &watch, &all(Health::Bad, Health::Bad), 2 * MINUTE);
        // Their recording server does not answer: nothing is said of them.
        assert_eq!(judge(&mut memory, &watch, &all(Health::Unknown, Health::Unknown), 3 * MINUTE), NOTHING);
        assert_eq!(memory.counting().len(), 2);
        assert_eq!(judge(&mut memory, &watch, &cameras(vec![camera("1", Health::Off)]), 4 * MINUTE).1.len(), 2);
        assert!(memory.counting().is_empty());
        // Disabled from the start, it never counts.
        let mut memory = Memory::default();
        for at in [0, 5 * MINUTE] {
            assert_eq!(judge(&mut memory, &watch, &all(Health::Off, Health::Off), at), NOTHING);
        }
        assert!(memory.counting().is_empty());
    }

    #[test]
    fn a_recording_server_and_a_storage_count_by_their_own_state() {
        let recorder = |health| Reading { of: 1, recorders: vec![Recorder { id: "r".into(), name: "North".into(), health }], ..Reading::default() };
        let (node, mut memory) = (watch(json!({ "what": "recorder", "for": 1 })), Memory::default());
        judge(&mut memory, &node, &recorder(Health::Good), 0);
        judge(&mut memory, &node, &recorder(Health::Bad), MINUTE);
        assert_eq!(judge(&mut memory, &node, &recorder(Health::Bad), 2 * MINUTE), (names(&["North"]), vec![]));
        assert_eq!(judge(&mut memory, &node, &recorder(Health::Off), 3 * MINUTE), (vec![], names(&["North"])), "a disabled one does not count");

        let storage = |health, available, free| Reading { of: 1, storages: vec![Storage { id: "s".into(), name: "Local".into(), recorder_id: "r".into(), recorder_name: "North".into(), health, available, free }], ..Reading::default() };
        let (node, mut memory) = (watch(json!({ "what": "storage", "for": 1, "below": 10 })), Memory::default());
        let mut at = 0;
        let mut after = |reading: Reading| {
            at += 2 * MINUTE;
            let first = judge(&mut memory, &node, &reading, at);
            let second = judge(&mut memory, &node, &reading, at + MINUTE);
            (first.0.into_iter().chain(second.0).collect::<Vec<_>>(), first.1.into_iter().chain(second.1).collect::<Vec<_>>())
        };
        assert_eq!(after(storage(Health::Good, true, Some(10.0))), NOTHING, "10 % free is not under 10 %");
        assert_eq!(after(storage(Health::Good, true, Some(9.9))), (names(&["Local on North"]), vec![]));
        assert_eq!(after(storage(Health::Unknown, true, Some(90.0))), NOTHING);
        assert_eq!(after(storage(Health::Good, true, None)), (vec![], names(&["Local on North"])));
        assert_eq!(after(storage(Health::Good, false, Some(90.0))).0, names(&["Local on North"]), "one that is not available counts");
    }

    /// A camera whose recordings were read `at`, with its oldest and that of the reading before.
    fn kept(at: i64, oldest: i64, before: Option<i64>) -> Reading {
        let span = Span { at, first: 0, oldest: Some(Some(oldest)), before, newest: None };
        cameras(vec![Camera { kept_minutes: Some(10 * 1440), span: Some(span), ..camera("1", Health::Good) }])
    }

    #[test]
    fn recordings_that_go_after_their_time_are_not_kept_too_short_though_the_next_ones_are_younger() {
        let watch = watch(json!({ "what": "retention" }));
        let mut memory = Memory::default();
        let now = 20 * DAY_MS;
        assert_eq!(judge(&mut memory, &watch, &kept(now - 3_600_000, now - 10 * DAY_MS, None), now - 3_600_000), NOTHING);
        // Nothing was recorded for six days: the oldest is four days old once those of ten days ago are gone.
        assert_eq!(judge(&mut memory, &watch, &kept(now, now - 4 * DAY_MS, Some(now - 10 * DAY_MS)), now), NOTHING);
        assert_eq!(judge(&mut memory, &watch, &kept(now + 3_600_000, now - 4 * DAY_MS, Some(now - 4 * DAY_MS)), now + 3_600_000), NOTHING);
        assert!(memory.counting().is_empty());
    }

    #[test]
    fn a_camera_keeps_too_short_only_while_its_oldest_recording_moves_forward() {
        let watch = watch(json!({ "what": "retention" }));
        // A new camera: its oldest recording stands still while the span grows.
        let mut memory = Memory::default();
        for day in 1..6 {
            let before = (day > 1).then_some(0);
            assert_eq!(judge(&mut memory, &watch, &kept(day * DAY_MS, 0, before), day * DAY_MS), NOTHING);
        }
        assert!(memory.counting().is_empty());
        // Then recordings are deleted before their time: 10 days are kept, less a tenth.
        let now = 20 * DAY_MS;
        assert_eq!(judge(&mut memory, &watch, &kept(now, now - 8 * DAY_MS, Some(now - 8 * DAY_MS - 3_600_000)), now), (names(&["Camera 1"]), vec![]));
        assert_eq!(judge(&mut memory, &watch, &kept(now, now - 8 * DAY_MS, Some(now - 8 * DAY_MS)), now), NOTHING, "standing still does not end it");
        assert_eq!(judge(&mut memory, &watch, &kept(now, now - 9 * DAY_MS, Some(0)), now), (vec![], names(&["Camera 1"])), "nine of ten days are enough");
        // Short and moving when first judged: known.
        let mut memory = Memory::default();
        assert_eq!(judge(&mut memory, &watch, &kept(now, now - DAY_MS, None), now), NOTHING);
        assert!(memory.counting().is_empty(), "one reading cannot say");
        assert_eq!(judge(&mut memory, &watch, &kept(now, now - DAY_MS, Some(now - 2 * DAY_MS)), now), NOTHING);
        assert_eq!(memory.counting(), ["Camera 1"]);
    }

    #[test]
    fn the_days_of_the_node_are_taken_as_they_are_and_without_a_retention_nothing_is_said() {
        let now = 30 * DAY_MS;
        let reading = kept(now, now - 9 * DAY_MS, Some(now - 9 * DAY_MS - 3_600_000));
        let short = |days: u32| {
            let watch = watch(json!({ "what": "retention", "days": days }));
            let mut memory = Memory::default();
            judge(&mut memory, &watch, &reading, now);
            !memory.counting().is_empty()
        };
        assert_eq!((short(9), short(10)), (false, true));
        let mut unknown = reading.clone();
        unknown.cameras[0].kept_minutes = None;
        let mut memory = Memory::default();
        judge(&mut memory, &watch(json!({ "what": "retention" })), &unknown, now);
        assert!(memory.counting().is_empty());
    }

    #[test]
    fn a_camera_that_never_recorded_counts_only_once_it_was_followed_for_the_hours() {
        let watch = watch(json!({ "what": "recordings", "hours": 2 }));
        const HOUR: i64 = 60 * MINUTE;
        let read = |at: i64, newest: Option<i64>, health| cameras(vec![Camera { span: Some(Span { at, newest: Some(newest), ..Span::default() }), ..camera("1", health) }]);
        let mut memory = Memory::default();
        assert_eq!(judge(&mut memory, &watch, &read(0, None, Health::Bad), 0), NOTHING);
        assert!(memory.counting().is_empty(), "not at once");
        assert_eq!(judge(&mut memory, &watch, &read(2 * HOUR - 1, None, Health::Bad), 2 * HOUR), NOTHING);
        assert_eq!(judge(&mut memory, &watch, &read(2 * HOUR, None, Health::Bad), 2 * HOUR), (names(&["Camera 1"]), vec![]));
        assert_eq!(judge(&mut memory, &watch, &read(3 * HOUR, Some(3 * HOUR), Health::Good), 3 * HOUR), (vec![], names(&["Camera 1"])));
        // By the time of the reading, not of the judging.
        assert_eq!(judge(&mut memory, &watch, &read(3 * HOUR, Some(3 * HOUR), Health::Good), 9 * HOUR), NOTHING);
        assert_eq!(judge(&mut memory, &watch, &read(6 * HOUR, Some(3 * HOUR), Health::Good), 6 * HOUR), (names(&["Camera 1"]), vec![]));
        // A recording server that does not answer says nothing.
        assert_eq!(judge(&mut memory, &watch, &read(7 * HOUR, Some(7 * HOUR), Health::Unknown), 7 * HOUR), NOTHING);
        assert_eq!(memory.counting(), ["Camera 1"]);
    }

    #[test]
    fn only_what_the_sources_name_is_watched_and_an_unread_group_changes_nothing() {
        let watch = watch(json!({ "what": "camera", "for": 1, "sources": [{ "type": "cameraGroups", "id": GROUP.to_uppercase() }] }));
        let all = |health| cameras(vec![camera("1", health), camera("2", health)]);
        let mut memory = Memory::default();
        assert_eq!(memory.judge(&watch, &all(Health::Bad), &HashMap::new(), 0), None);
        let members = HashMap::from([(GROUP.to_string(), HashSet::from(["2".to_string()]))]);
        memory.judge(&watch, &all(Health::Bad), &members, 0).unwrap();
        assert_eq!(memory.counting(), ["Camera 2"]);
    }

    #[test]
    fn a_run_carries_the_count_and_the_names_by_name_cut_after_twenty() {
        let many: Vec<String> = (1..=23).rev().map(|n| format!("Cam {n}")).collect();
        let picked = picks(true, &many);
        let value = |name: &str| picked.iter().find(|(n, _)| n == name).and_then(|(_, v)| v.clone()).unwrap();
        assert_eq!((value("state").as_str(), value("count").as_str(), value("first").as_str()), ("problem", "23", "Cam 1"));
        assert!(value("names").starts_with("Cam 1, Cam 2, Cam 3, ") && value("names").ends_with("Cam 20 and 3 more"), "{}", value("names"));
        let long: Vec<String> = (0..25).map(|n| format!("{n} {}", "x".repeat(150))).collect();
        let (list, _) = listed(&long);
        assert!(list.chars().count() <= NAMES_LONG_AT_MOST && list.ends_with(" and 5 more"), "{list}");
        let none: Vec<String> = picks(false, &[]).into_iter().filter_map(|(_, v)| v).collect();
        assert_eq!(none, ["ok", "0", "", ""]);
        assert_eq!(sentence(What::Camera, true, 1), "Camera has a problem");
        assert_eq!(sentence(What::Camera, true, 40), "40 cameras have a problem");
        assert_eq!(sentence(What::Recorder, false, 3), "3 recording servers answer again");
        assert_eq!(sentence(What::Recordings, false, 5), "5 cameras record again");
    }

    #[test]
    fn a_node_keeps_only_the_fields_of_what_it_watches_and_refuses_what_is_out_of_range() {
        let all = |what: &str| serde_json::to_value(watch(json!({ "what": what, "for": 7, "below": 20, "days": 3, "hours": 48 }))).unwrap();
        assert_eq!(all("camera"), json!({ "what": "camera", "sources": [], "for": 7, "on": "both" }));
        assert_eq!(all("storage"), json!({ "what": "storage", "sources": [], "for": 7, "below": 20, "on": "both" }));
        assert_eq!(all("retention"), json!({ "what": "retention", "sources": [], "days": 3, "on": "both" }));
        assert_eq!(all("recordings"), json!({ "what": "recordings", "sources": [], "hours": 48, "on": "both" }));
        let usual = serde_json::to_value(watch(json!({ "what": "storage" }))).unwrap();
        assert_eq!(usual, json!({ "what": "storage", "sources": [], "for": 5, "below": 10, "on": "both" }));
        let chosen = watch(json!({ "what": "camera", "sources": [{ "type": "cameras" }, { "type": "cameras" }] }));
        assert_eq!(serde_json::to_value(&chosen).unwrap()["sources"], json!([{ "type": "cameras" }]));
        let refused = |value: Value| serde_json::from_value::<Watch>(value).unwrap().tidy_and_check("Health").unwrap_err();
        assert_eq!(refused(json!({ "what": "camera", "for": 0 })), "The minutes of \"Health\" are from 1 to 1440.");
        assert_eq!(refused(json!({ "what": "recorder", "for": 1441 })), "The minutes of \"Health\" are from 1 to 1440.");
        assert_eq!(refused(json!({ "what": "storage", "below": 51 })), "The free space of \"Health\" is from 1 to 50 percent.");
        assert_eq!(refused(json!({ "what": "retention", "days": 3651 })), "The days of \"Health\" are from 1 to 3650.");
        assert_eq!(refused(json!({ "what": "recordings", "hours": 721 })), "The hours of \"Health\" are from 1 to 720.");
        assert_eq!(refused(json!({ "what": "camera", "sources": [{ "type": "recordingServers" }] })), "\"Health\" watches cameras and camera groups.");
        assert_eq!(refused(json!({ "what": "storage", "sources": [{ "type": "cameras" }] })), "\"Health\" watches recording servers.");
        assert_eq!(refused(json!({ "what": "camera", "sources": [{ "type": "cameras", "id": "x" }] })), "A source of \"Health\" is not valid.");
        assert_eq!(refused(json!({ "what": "camera", "sources": vec![json!({ "type": "cameras" }); 201] })), "\"Health\" watches at most 200.");
        assert!(serde_json::from_value::<Watch>(json!({ "what": "camera", "extra": 1 })).is_err());
        assert!(serde_json::from_value::<Watch>(json!({})).is_err());
    }
}

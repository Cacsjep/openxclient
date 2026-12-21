//! Work schedules: a calendar of shifts. Each day names the users and user groups on shift; a
//! shift runs from its start to its end (an end that is not after the start is on the next day).
//! Basic users on a work schedule can only log in to Milestone during their shifts: outside of
//! them the service locks them, and unlocks them when a shift starts. Only users this service
//! locked are ever unlocked by it.

use std::collections::{BTreeMap, HashMap, HashSet};

use chrono::{DateTime, Duration, NaiveDate, NaiveDateTime, NaiveTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::milestone::MsError;
use crate::models::{MemberKind, UserGroup, UserRef};
use crate::store::Store;
use crate::sync::Conn;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ShiftDay {
    pub group_ids: Vec<Uuid>,
    pub users: Vec<UserRef>,
    /// Other times for this day only, "HH:MM".
    pub start: Option<String>,
    pub end: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct WorkSchedule {
    pub id: Uuid,
    pub name: String,
    pub description: String,
    /// The shift of every day, "HH:MM". The same start and end is a whole day, to the next day.
    pub start: String,
    pub end: String,
    pub enabled: bool,
    /// The day a shift starts on ("YYYY-MM-DD") and who is on it.
    pub days: BTreeMap<String, ShiftDay>,
    pub modified: DateTime<Utc>,
}

impl Default for WorkSchedule {
    fn default() -> Self {
        WorkSchedule { id: Uuid::new_v4(), name: String::new(), description: String::new(), start: "07:00".into(), end: "07:00".into(), enabled: true, days: BTreeMap::new(), modified: Utc::now() }
    }
}

fn time(text: &str) -> Option<NaiveTime> {
    NaiveTime::parse_from_str(text, "%H:%M").ok()
}

impl WorkSchedule {
    /// Why it cannot be saved, if it cannot.
    pub fn error(&self) -> Option<String> {
        if self.name.trim().is_empty() {
            return Some("Give the work schedule a name".into());
        }
        if time(&self.start).is_none() || time(&self.end).is_none() {
            return Some("The shift times must be like 07:00".into());
        }
        for (date, day) in &self.days {
            use chrono::Datelike;
            if !NaiveDate::parse_from_str(date, "%Y-%m-%d").is_ok_and(|d| (2000..2200).contains(&d.year())) {
                return Some(format!("'{date}' is not a day"));
            }
            if day.start.as_deref().is_some_and(|t| time(t).is_none()) || day.end.as_deref().is_some_and(|t| time(t).is_none()) {
                return Some(format!("The shift times of {date} must be like 07:00"));
            }
        }
        None
    }

    /// Drops days nobody is on, so the file does not grow with empty ones.
    pub fn tidy(&mut self) {
        self.days.retain(|_, d| !d.group_ids.is_empty() || !d.users.is_empty());
    }

    /// From when to when the shift of a day runs.
    pub fn shift(&self, date: &str, day: &ShiftDay) -> Option<(NaiveDateTime, NaiveDateTime)> {
        let date = NaiveDate::parse_from_str(date, "%Y-%m-%d").ok()?;
        let start = time(day.start.as_deref().unwrap_or(&self.start))?;
        let end = time(day.end.as_deref().unwrap_or(&self.end))?;
        let from = date.and_time(start);
        let to = if end > start { date.and_time(end) } else { (date + Duration::days(1)).and_time(end) };
        Some((from, to))
    }
}

/// The SIDs (capitals) a day names, groups resolved to their members of this moment.
fn people(day: &ShiftDay, groups: &HashMap<Uuid, &UserGroup>) -> Vec<UserRef> {
    let mut all = day.users.clone();
    for id in &day.group_ids {
        if let Some(g) = groups.get(id) {
            all.extend(g.members.iter().cloned());
        }
    }
    all
}

pub struct Duty {
    /// Everyone an enabled work schedule names on any day: these are locked outside their shifts.
    pub controlled: HashMap<String, UserRef>,
    /// Who is on shift now, and on which work schedule.
    pub on_duty: HashMap<String, String>,
    /// The next start or end of a shift.
    pub next_change: Option<NaiveDateTime>,
}

pub fn duty(schedules: &[WorkSchedule], groups: &[UserGroup], now: NaiveDateTime) -> Duty {
    let by_id: HashMap<Uuid, &UserGroup> = groups.iter().map(|g| (g.id, g)).collect();
    let mut duty = Duty { controlled: HashMap::new(), on_duty: HashMap::new(), next_change: None };
    for ws in schedules.iter().filter(|w| w.enabled) {
        for (date, day) in &ws.days {
            let who = people(day, &by_id);
            let Some((from, to)) = ws.shift(date, day) else { continue };
            for edge in [from, to] {
                if edge > now && duty.next_change.is_none_or(|n| edge < n) && !who.is_empty() {
                    duty.next_change = Some(edge);
                }
            }
            let active = from <= now && now < to;
            for u in who {
                let sid = u.sid.to_uppercase();
                if active {
                    duty.on_duty.entry(sid.clone()).or_insert_with(|| ws.name.clone());
                }
                duty.controlled.entry(sid).or_insert(u);
            }
        }
    }
    duty
}

/// A lock or an unlock Milestone did not take: which it was, why it was due, and the status of the
/// answer. It is tried again with every pass and written down once, until one of these changes.
pub(crate) type Refused = (bool, String, Option<u16>);

#[derive(Debug, PartialEq, Eq)]
pub struct LockChange {
    pub sid: String,
    pub lock: bool,
    pub why: String,
}

/// What must change so that controlled users are locked exactly while they are off shift.
/// `enabled` says for every basic user of Milestone whether it can log in now. `ours` are the
/// users this service locked. `protected` are never locked (the login of the service itself and
/// the members of administrator roles), and are let in again should this service have locked them.
/// The second list are the entries of `ours` to forget: a user that can log in is not locked by
/// us, whatever was written down before a lock call that then failed. Otherwise a lock that an
/// administrator sets by hand later would be taken for ours and lifted when the shift starts.
pub fn plan(duty: &Duty, enabled: &HashMap<String, bool>, ours: &HashSet<String>, protected: &HashSet<String>) -> (Vec<LockChange>, Vec<String>) {
    let mut changes = Vec::new();
    let mut forget = Vec::new();
    for (sid, user) in &duty.controlled {
        let Some(can_log_in) = enabled.get(sid) else {
            // A Windows account, or a user that is gone: nothing of ours is left to lift.
            if ours.contains(sid) {
                forget.push(sid.clone());
            }
            continue;
        };
        if user.kind == MemberKind::Windows {
            continue;
        }
        let is_ours = ours.contains(sid);
        if protected.contains(sid) {
            match (can_log_in, is_ours) {
                (false, true) => changes.push(LockChange { sid: sid.clone(), lock: false, why: "administrators are never deactivated".into() }),
                (true, true) => forget.push(sid.clone()),
                _ => {}
            }
            continue;
        }
        match duty.on_duty.get(sid) {
            Some(schedule) if !can_log_in && is_ours => changes.push(LockChange { sid: sid.clone(), lock: false, why: format!("shift started ({schedule})") }),
            // On shift and able to log in: our lock never came to be, or someone lifted it by hand.
            Some(_) if is_ours => forget.push(sid.clone()),
            None if *can_log_in => changes.push(LockChange { sid: sid.clone(), lock: true, why: "not on shift".into() }),
            _ => {}
        }
    }
    for sid in ours {
        if duty.controlled.contains_key(sid) {
            continue;
        }
        match enabled.get(sid) {
            // No work schedule names the user any more: back to how it was.
            Some(false) => changes.push(LockChange { sid: sid.clone(), lock: false, why: "no longer on a work schedule".into() }),
            _ => forget.push(sid.clone()), // someone unlocked it by hand, or the user is gone
        }
    }
    changes.sort_by(|a, b| a.sid.cmp(&b.sid));
    forget.sort();
    (changes, forget)
}

pub fn locked_by_us(store: &Store) -> HashSet<String> {
    store.setting("shiftLocked").and_then(|json| serde_json::from_str(&json).ok()).unwrap_or_default()
}

/// The same for the worker: a list that cannot be read, or is not one, is not "nobody".
fn try_locked_by_us(store: &Store) -> Result<HashSet<String>, String> {
    match store.try_setting("shiftLocked")? {
        Some(json) => serde_json::from_str(&json).map_err(|e| format!("The list of the users this service locked cannot be read: {e}")),
        None => Ok(HashSet::new()),
    }
}

fn remember(store: &Store, ours: &HashSet<String>) {
    let mut list: Vec<&String> = ours.iter().collect();
    list.sort();
    store.set_setting("shiftLocked", &serde_json::to_string(&list).unwrap_or_default());
}

/// Brings the basic users in Milestone in line with the shifts. Answers how many were changed
/// and how many changes failed (those are tried again on the next pass).
pub async fn apply(store: &Store, conn: &Conn, now: NaiveDateTime) -> Result<(usize, usize), MsError> {
    apply_at(store, conn, now, chrono::Utc::now()).await
}

/// How far apart the two readings that do not name a user of ours must be before its lock is
/// forgotten: two lists that came short within seconds of each other (an edit wakes the worker
/// right after a pass) are one hiccup of the management server, not two words of it.
const MISSES_APART: chrono::Duration = chrono::Duration::seconds(60);

/// The users of ours that a reading did not name, with the time of the first such reading. An
/// earlier version wrote a list without times: those count from now.
fn missed_so_far(store: &Store, clock: chrono::DateTime<chrono::Utc>) -> HashMap<String, chrono::DateTime<chrono::Utc>> {
    let Some(json) = store.setting("shiftMissed") else { return HashMap::new() };
    serde_json::from_str(&json).unwrap_or_else(|_| serde_json::from_str::<Vec<String>>(&json).unwrap_or_default().into_iter().map(|sid| (sid, clock)).collect())
}

/// `apply`, with the time of the clock (`now` is the time on the wall, which the shifts go by).
async fn apply_at(store: &Store, conn: &Conn, now: NaiveDateTime, clock: chrono::DateTime<chrono::Utc>) -> Result<(usize, usize), MsError> {
    // What cannot be read of the own database is not "nobody is on a work schedule" and not "nobody was locked by
    // this service": the round is left out, as when Milestone does not answer, and nothing is locked, unlocked or forgotten.
    let unread = |e: String| MsError::new(format!("{e}. No user is activated or deactivated for work schedules until it can be read."));
    let schedules = store.try_work_schedules().map_err(unread)?;
    let mut ours = try_locked_by_us(store).map_err(unread)?;
    if schedules.is_empty() && ours.is_empty() {
        return Ok((0, 0));
    }
    let groups = store.try_groups().map_err(unread)?;
    let client = conn.need()?;
    let duty = duty(&schedules, &groups, now);
    let states = client.basic_user_states().await?;
    let enabled: HashMap<String, bool> = states.iter().map(|(sid, (_, on))| (sid.clone(), *on)).collect();
    let own_login = conn.settings().map(|s| s.username.to_lowercase()).unwrap_or_default();
    let mut protected: HashSet<String> = states.iter().filter(|(_, (name, _))| name.to_lowercase() == own_login).map(|(sid, _)| sid.clone()).collect();
    // Administrators are never locked out, whatever a work schedule says: read fresh on every pass,
    // so someone who was just made an administrator is safe at once.
    for role in client.roles().await?.iter().filter(|r| r.role_type != "UserDefined") {
        protected.extend(client.role_members(&role.id).await?.into_iter().map(|m| m.sid.to_uppercase()));
    }
    let (changes, forget) = plan(&duty, &enabled, &ours, &protected);
    // A user of ours that the list does not name is gone, or the list came short (a management
    // server that is out of breath): forgotten only when a list at least a minute before did not
    // name it either. Else the user would stay locked for good when the shift starts: nobody's lock to lift.
    let missed_before = missed_so_far(store, clock);
    let mut missed: std::collections::BTreeMap<String, chrono::DateTime<chrono::Utc>> = Default::default();
    let mut dirty = false;
    for sid in forget {
        if !enabled.contains_key(&sid) {
            let first = missed_before.get(&sid).copied();
            if first.is_none_or(|first| (clock - first).abs() < MISSES_APART) {
                if first.is_none() {
                    crate::warn!("a user this service locked is not in the list of basic users: kept as locked by it until a reading a minute from now {}", crate::log::kv("sid", &sid));
                }
                missed.insert(sid, first.unwrap_or(clock));
                continue;
            }
        }
        dirty |= ours.remove(&sid);
    }
    if missed.len() != missed_before.len() || missed.iter().any(|(sid, first)| missed_before.get(sid) != Some(first)) || store.setting("shiftMissed").is_some_and(|json| json.starts_with('[')) {
        store.set_setting("shiftMissed", &serde_json::to_string(&missed).unwrap_or_default());
    }
    conn.refused_shifts.lock().await.retain(|sid, _| changes.iter().any(|c| c.sid == *sid));
    let (mut done, mut failed) = (0, 0);
    let mut not_locked: Vec<String> = vec![];
    for change in changes {
        let name = states.get(&change.sid).map(|(n, _)| n.clone()).unwrap_or_else(|| change.sid.clone());
        let what = format!("{name}: {}", change.why);
        let action = if change.lock { "User deactivated" } else { "User activated" };
        // A lock is written down before it is set: whatever happens in between, the service
        // knows the lock is its own and lifts it again.
        if change.lock && ours.insert(change.sid.clone()) {
            remember(store, &ours);
        }
        match client.set_basic_user_enabled(&change.sid, !change.lock).await {
            Ok(()) => {
                if !change.lock {
                    ours.remove(&change.sid);
                    remember(store, &ours);
                }
                done += 1;
                conn.refused_shifts.lock().await.remove(&change.sid);
                store.audit("", action, &what, true);
            }
            Err(e) => {
                failed += 1;
                if change.lock {
                    not_locked.push(change.sid.clone());
                }
                let refused: Refused = (change.lock, change.why, e.status);
                let line = format!("work schedule change failed {} {} {}", crate::log::kv("action", action), crate::log::kv("user", &what), crate::log::kv("said", &e.message));
                if conn.refused_shifts.lock().await.insert(change.sid, refused.clone()) != Some(refused) {
                    store.audit("", action, &format!("{what}: {}", e.message), false);
                    crate::error!("{line} (said once while it stays so)");
                } else {
                    crate::debug!("{line}");
                }
            }
        }
    }
    // A lock call that failed may have locked the user all the same (the answer got lost), so
    // Milestone is asked: who can still log in was not locked by us and is not kept as ours.
    // Without an answer the entries stay, and the next pass sorts them out the same way.
    if !not_locked.is_empty() {
        if let Ok(after) = client.basic_user_states().await {
            for sid in not_locked {
                if after.get(&sid).is_none_or(|(_, can_log_in)| *can_log_in) {
                    dirty |= ours.remove(&sid);
                }
            }
        }
    }
    if dirty {
        remember(store, &ours);
    }
    if done > 0 {
        crate::info!("work schedules applied changed={done} failed={failed}");
    }
    Ok((done, failed))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn user(sid: &str) -> UserRef {
        UserRef { sid: sid.into(), display_name: sid.into(), account: sid.into(), kind: MemberKind::Basic }
    }

    fn at(day: u32, hour: u32) -> NaiveDateTime {
        NaiveDate::from_ymd_opt(2026, 12, day).unwrap().and_hms_opt(hour, 0, 0).unwrap()
    }

    fn schedule() -> WorkSchedule {
        let mut ws = WorkSchedule { name: "Guards".into(), ..Default::default() };
        ws.days.insert("2026-12-07".into(), ShiftDay { users: vec![user("A")], ..Default::default() });
        ws.days.insert("2026-12-08".into(), ShiftDay { users: vec![user("B")], ..Default::default() });
        ws
    }

    #[test]
    fn a_shift_runs_to_the_next_morning() {
        let all = [schedule()];
        let d = duty(&all, &[], at(8, 6)); // Tuesday 06:00: Monday's shift still runs
        assert!(d.on_duty.contains_key("A") && !d.on_duty.contains_key("B"));
        assert_eq!(d.next_change, Some(at(8, 7)));
        let d = duty(&all, &[], at(8, 7));
        assert!(!d.on_duty.contains_key("A") && d.on_duty.contains_key("B"));
        assert_eq!(d.controlled.len(), 2);
    }

    #[test]
    fn users_are_locked_off_shift_and_only_ours_are_unlocked() {
        let all = [schedule()];
        let d = duty(&all, &[], at(7, 12)); // A on shift, B not
        let enabled: HashMap<String, bool> = [("A".to_string(), false), ("B".to_string(), true), ("C".to_string(), false)].into();
        // A is locked, but not by us: left alone. B is locked. C was locked by us and is on no schedule: unlocked.
        let ours: HashSet<String> = ["C".to_string()].into();
        let (changes, _) = plan(&d, &enabled, &ours, &HashSet::new());
        assert_eq!(changes, vec![LockChange { sid: "B".into(), lock: true, why: "not on shift".into() }, LockChange { sid: "C".into(), lock: false, why: "no longer on a work schedule".into() }]);
        // Locked by us and now on shift: unlocked. The service's own login is never locked.
        let ours: HashSet<String> = ["A".to_string()].into();
        let (changes, _) = plan(&d, &enabled, &ours, &["B".to_string()].into());
        assert_eq!(changes, vec![LockChange { sid: "A".into(), lock: false, why: "shift started (Guards)".into() }]);
    }

    #[test]
    fn a_user_that_can_log_in_is_not_kept_as_locked_by_us() {
        let all = [schedule()];
        let d = duty(&all, &[], at(7, 12)); // A on shift, B not
        // A was written down before a lock call that failed, and can log in: forgotten, nothing changed.
        let ours: HashSet<String> = ["A".to_string()].into();
        let enabled: HashMap<String, bool> = [("A".to_string(), true), ("B".to_string(), false)].into();
        assert_eq!(plan(&d, &enabled, &ours, &HashSet::new()), (vec![], vec!["A".to_string()]));
        // So a lock an administrator sets by hand afterwards is not ours to lift when the shift runs.
        let enabled: HashMap<String, bool> = [("A".to_string(), false), ("B".to_string(), false)].into();
        assert_eq!(plan(&d, &enabled, &HashSet::new(), &HashSet::new()), (vec![], vec![]));
        // Off shift and able to log in, the lock is tried again and stays written down meanwhile.
        let ours: HashSet<String> = ["B".to_string()].into();
        let enabled: HashMap<String, bool> = [("A".to_string(), true), ("B".to_string(), true)].into();
        assert_eq!(plan(&d, &enabled, &ours, &HashSet::new()), (vec![LockChange { sid: "B".into(), lock: true, why: "not on shift".into() }], vec![]));
        // An administrator that can log in, and a user that is gone from Milestone, are forgotten too.
        let ours: HashSet<String> = ["A".to_string(), "B".to_string()].into();
        let enabled: HashMap<String, bool> = [("B".to_string(), true)].into();
        assert_eq!(plan(&d, &enabled, &ours, &["B".to_string()].into()), (vec![], vec!["A".to_string(), "B".to_string()]));
    }

    /// A Milestone with the basic users A (on shift) and B (off shift), whose lock call fails.
    /// `locked`: whether the failed call locked B all the same.
    fn milestone_that_refuses_locks(locked: bool) -> String {
        let tried = std::sync::atomic::AtomicBool::new(false);
        crate::recorders::tests::stand_in(move |head, _| {
            let line = head.lines().next().unwrap_or("").to_string();
            let state = |on: bool| if on { "Enabled" } else { "LockedOutByAdmin" };
            if line.contains("connect/token") {
                (200, r#"{"access_token":"t","expires_in":3600}"#.to_string())
            } else if line.starts_with("PATCH") {
                tried.store(true, std::sync::atomic::Ordering::Relaxed);
                (400, r#"{"error":{"httpCode":400,"details":[{"errorText":"no"}]}}"#.to_string())
            } else if line.contains("/basicUsers") {
                let b = !(locked && tried.load(std::sync::atomic::Ordering::Relaxed));
                (200, format!(r#"{{"array":[{{"sid":"A","name":"a","status":"Enabled"}},{{"sid":"B","name":"b","status":"{}"}}]}}"#, state(b)))
            } else {
                (200, r#"{"array":[]}"#.to_string())
            }
        })
    }

    async fn after_a_failed_lock(locked: bool) -> HashSet<String> {
        let store = crate::recorders::tests::temp_store("shifts");
        let mut ws = schedule();
        store.save_work_schedule(&mut ws);
        let conn = Conn::new(store.clone());
        let settings = crate::models::ConnectionSettings { server_url: milestone_that_refuses_locks(locked), username: "svc".into(), password: Some("pw".into()), ..Default::default() };
        conn.connect(settings).await.unwrap();
        assert_eq!(apply(&store, &conn, at(7, 12)).await.unwrap(), (0, 1));
        let ours = locked_by_us(&store);
        // Tried again with every pass, written down once.
        apply(&store, &conn, at(7, 12)).await.unwrap();
        apply(&store, &conn, at(7, 12)).await.unwrap();
        assert_eq!(store.audit_page("User deactivated", 0, 10).0.len(), 1);
        ours
    }

    #[tokio::test]
    async fn a_lock_call_that_failed_leaves_no_user_written_down_as_locked_by_us() {
        assert!(after_a_failed_lock(false).await.is_empty());
    }

    #[tokio::test]
    async fn a_lock_call_that_failed_but_locked_the_user_keeps_the_lock_as_ours() {
        assert_eq!(after_a_failed_lock(true).await, ["B".to_string()].into());
    }

    #[tokio::test]
    async fn a_user_we_locked_is_forgotten_only_when_two_lists_in_a_row_do_not_name_it() {
        // The list of basic users as each reading gets it: A is on shift and locked by us.
        let lists = std::sync::Arc::new(std::sync::Mutex::new(std::collections::VecDeque::from([false, true, false, false])));
        let (next, patched) = (lists.clone(), std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0)));
        let count = patched.clone();
        let base = crate::recorders::tests::stand_in(move |head, _| {
            let line = head.lines().next().unwrap_or("").to_string();
            if line.contains("connect/token") {
                (200, r#"{"access_token":"t","expires_in":3600}"#.to_string())
            } else if line.starts_with("PATCH") {
                count.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                (200, r#"{"data":{}}"#.to_string())
            } else if line.contains("/basicUsers") {
                let named = next.lock().unwrap().pop_front().unwrap_or(false);
                (200, if named { r#"{"array":[{"sid":"A","name":"a","status":"LockedOutByAdmin"}]}"#.to_string() } else { r#"{"array":[]}"#.to_string() })
            } else {
                (200, r#"{"array":[]}"#.to_string())
            }
        });
        let store = crate::recorders::tests::temp_store("shifts-missed");
        let mut ws = schedule();
        store.save_work_schedule(&mut ws);
        let conn = Conn::new(store.clone());
        conn.connect(crate::models::ConnectionSettings { server_url: base, username: "svc".into(), password: Some("pw".into()), ..Default::default() }).await.unwrap();
        let ours = |sids: &[&str]| sids.iter().map(|s| s.to_string()).collect::<HashSet<String>>();
        remember(&store, &ours(&["A"]));
        let clock = chrono::Utc::now();
        let after = |seconds: i64| clock + chrono::Duration::seconds(seconds);
        // A list that came short: the lock stays ours, and the full list after it lets A in for the shift.
        assert_eq!((apply_at(&store, &conn, at(7, 12), clock).await.unwrap(), locked_by_us(&store)), ((0, 0), ours(&["A"])));
        assert_eq!((apply_at(&store, &conn, at(7, 12), after(61)).await.unwrap(), locked_by_us(&store)), ((1, 0), ours(&[])));
        assert_eq!(patched.load(std::sync::atomic::Ordering::Relaxed), 1);
        assert_eq!(store.setting("shiftMissed").as_deref(), Some("{}"));
        // Not named by two readings seconds apart (an edit wakes the worker right after a pass):
        // that is one hiccup, the lock stays ours. A minute after the first the user is gone, and so is the note.
        remember(&store, &ours(&["A"]));
        assert_eq!((apply_at(&store, &conn, at(7, 12), clock).await.unwrap(), locked_by_us(&store)), ((0, 0), ours(&["A"])));
        assert_eq!((apply_at(&store, &conn, at(7, 12), after(2)).await.unwrap(), locked_by_us(&store)), ((0, 0), ours(&["A"])));
        assert_eq!((apply_at(&store, &conn, at(7, 12), after(59)).await.unwrap(), locked_by_us(&store)), ((0, 0), ours(&["A"])));
        assert_eq!(missed_so_far(&store, after(59)).get("A"), Some(&clock), "the first reading that did not name it counts");
        assert_eq!((apply_at(&store, &conn, at(7, 12), after(60)).await.unwrap(), locked_by_us(&store)), ((0, 0), ours(&[])));
        assert_eq!(store.setting("shiftMissed").as_deref(), Some("{}"));
        // The list an earlier version wrote had no times: it counts from the reading that finds it.
        remember(&store, &ours(&["A"]));
        store.set_setting("shiftMissed", "[\"A\"]");
        assert_eq!((apply_at(&store, &conn, at(7, 12), clock).await.unwrap(), locked_by_us(&store)), ((0, 0), ours(&["A"])));
        assert_eq!((apply_at(&store, &conn, at(7, 12), after(60)).await.unwrap(), locked_by_us(&store)), ((0, 0), ours(&[])));
    }

    #[tokio::test]
    async fn a_round_whose_own_database_cannot_be_read_changes_nobody_and_forgets_nobody() {
        // B is off shift and locked by us; A is on shift.
        let patched = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let count = patched.clone();
        let base = crate::recorders::tests::stand_in(move |head, _| {
            let line = head.lines().next().unwrap_or("").to_string();
            if line.contains("connect/token") {
                (200, r#"{"access_token":"t","expires_in":3600}"#.to_string())
            } else if line.starts_with("PATCH") {
                count.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                (200, r#"{"data":{}}"#.to_string())
            } else if line.contains("/basicUsers") {
                (200, r#"{"array":[{"sid":"A","name":"a","status":"Enabled"},{"sid":"B","name":"b","status":"LockedOutByAdmin"}]}"#.to_string())
            } else {
                (200, r#"{"array":[]}"#.to_string())
            }
        });
        let store = crate::recorders::tests::temp_store("shifts-unread");
        let mut ws = schedule();
        store.save_work_schedule(&mut ws);
        let conn = Conn::new(store.clone());
        conn.connect(crate::models::ConnectionSettings { server_url: base, username: "svc".into(), password: Some("pw".into()), ..Default::default() }).await.unwrap();
        store.set_setting("shiftLocked", "[\"B\"]");
        let patches = || patched.load(std::sync::atomic::Ordering::Relaxed);
        assert_eq!((apply(&store, &conn, at(7, 12)).await.unwrap(), patches()), ((0, 0), 0));
        // The work schedules, then the user groups cannot be read: that is not "nobody is on a work schedule".
        for table in ["work_schedules", "groups"] {
            store.run_sql(&format!("ALTER TABLE {table} RENAME TO broken"));
            let said = apply(&store, &conn, at(7, 12)).await.unwrap_err().message;
            assert!(said.starts_with("The database of the service did not give the ") && said.ends_with("until it can be read."), "{said}");
            store.run_sql(&format!("ALTER TABLE broken RENAME TO {table}"));
        }
        // The list of whom this service locked is not one: nobody is forgotten, and it is not written over.
        store.set_setting("shiftLocked", "[\"B\"");
        assert!(apply(&store, &conn, at(7, 12)).await.unwrap_err().message.starts_with("The list of the users this service locked cannot be read"));
        assert_eq!((store.setting("shiftLocked").as_deref(), patches(), store.audit_page("User activated", 0, 10).0.len()), (Some("[\"B\""), 0, 0));
        // It reads again and the work schedule is deleted for good: now B is let in again.
        store.set_setting("shiftLocked", "[\"B\"]");
        store.try_delete_work_schedule(ws.id).unwrap();
        assert_eq!((apply(&store, &conn, at(7, 12)).await.unwrap(), patches(), locked_by_us(&store).len()), ((1, 0), 1, 0));
    }

    #[test]
    fn administrators_are_never_locked_and_are_let_in_again() {
        let all = [schedule()];
        let d = duty(&all, &[], at(7, 12)); // A on shift, B off shift
        let protected: HashSet<String> = ["B".to_string()].into();
        // B can log in: left alone. B was locked by us before becoming an administrator: unlocked.
        let enabled: HashMap<String, bool> = [("A".to_string(), true), ("B".to_string(), true)].into();
        assert!(plan(&d, &enabled, &HashSet::new(), &protected).0.is_empty());
        let enabled: HashMap<String, bool> = [("A".to_string(), true), ("B".to_string(), false)].into();
        let (changes, _) = plan(&d, &enabled, &["B".to_string()].into(), &protected);
        assert_eq!(changes, vec![LockChange { sid: "B".into(), lock: false, why: "administrators are never deactivated".into() }]);
        // Locked by someone else: not ours to unlock.
        assert!(plan(&d, &enabled, &HashSet::new(), &protected).0.is_empty());
    }

    #[test]
    fn a_disabled_schedule_controls_nobody() {
        let mut ws = schedule();
        ws.enabled = false;
        assert!(duty(&[ws], &[], at(7, 12)).controlled.is_empty());
    }
}

//! The overall security of every role, for the lens "Areas" of the Roles page (AGENTS.md 6.5).
//! Milestone answers it per role and area (the task ChangeOverallSecurityPermissions without
//! values, a 400 with `params`), so for all roles that is roles × areas readings. They are read
//! in the background, one at a time, paced for the whole service (`EVERY`), with the user's own
//! login (Milestone decides who may read them), and kept per management server and login. The
//! route answers at once with what is known and how far the reading is.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex, Weak};
use std::time::{Duration, Instant};

use serde_json::{json, Map, Value};

use crate::catalog;
use crate::milestone::Milestone;

/// One reading every 250 ms for the whole service, whoever reads: measured harmless at five a
/// second for three minutes (900 readings, all within 0.25 s), so four a second stays inside it.
const EVERY: Duration = Duration::from_millis(if cfg!(test) { 1 } else { 250 });
/// What was read whole is kept this long, then read again (the old values stay meanwhile).
/// A reading of a hundred roles takes about a quarter of an hour.
const KEEP: Duration = Duration::from_secs(30 * 60);
/// A reading nobody asks about any more (the page was closed) pauses; the next question goes on.
const UNWATCHED: Duration = Duration::from_secs(120);
/// After Milestone did not answer, the reading is not begun again before this.
const AFTER_TROUBLE: Duration = Duration::from_secs(30);
/// When the first roles all refuse and none could be read, the login may read none.
const REFUSALS_ENOUGH: usize = 3;
/// An area is taken for one Milestone does not have only when this many roles of one
/// pass answered without it: one role's odd answer must not hide an area for every role.
const ABSENT_ENOUGH: usize = 2;

pub(crate) const CANNOT: &str = "Milestone does not allow you to read the overall security of this role.";

/// Area id → its permissions, or None when Milestone has no overall security of this area for the role.
type Areas = HashMap<&'static str, Option<BTreeMap<String, String>>>;

/// What is known for one login.
#[derive(Default)]
struct Known {
    /// Role id (small letters) → what it has in every area read so far.
    cells: HashMap<String, Areas>,
    /// Roles Milestone did not let this login read, with the sentence.
    cannot: HashMap<String, String>,
    /// Areas Milestone does not have at all (`ABSENT_ENOUGH` roles answered without them and none
    /// with them). Asked again at every reading of everything (`again`).
    missing: HashSet<&'static str>,
    /// Areas at least one role answered with values.
    seen: HashSet<&'static str>,
    done: usize,
    total: usize,
    running: bool,
    /// Something was forgotten since the last reading began (a role or its overall security changed).
    stale: bool,
    /// Until when what was read whole counts as current.
    fresh_until: Option<Instant>,
    asked: Option<Instant>,
    trouble: Option<(String, Instant)>,
    /// Counts what was forgotten: a reading that began before does not write what it read.
    forgotten: u64,
}

struct Reading {
    known: Mutex<Known>,
}

/// Every login's reading, and the one line all of them take their turns in.
pub(crate) struct Readings {
    every: Duration,
    line: tokio::sync::Mutex<Option<tokio::time::Instant>>,
    all: Mutex<HashMap<String, Arc<Reading>>>,
    /// Readings sent to Milestone, for the tests.
    sent: AtomicU64,
}

pub(crate) static READINGS: LazyLock<Readings> = LazyLock::new(|| Readings::new(EVERY));

fn areas() -> impl Iterator<Item = &'static str> {
    catalog::NAMESPACES.iter().map(|n| n.0)
}

impl Readings {
    pub(crate) fn new(every: Duration) -> Readings {
        Readings { every, line: tokio::sync::Mutex::new(None), all: Mutex::new(HashMap::new()), sent: AtomicU64::new(0) }
    }

    /// What is known for the login of `client`, and the reading begun or carried on when it is
    /// not whole, was made stale, or has grown old.
    pub(crate) fn answer(&'static self, client: Arc<Milestone>, user: &str) -> Value {
        let now = Instant::now();
        let reading = {
            let mut all = self.all.lock().unwrap_or_else(|e| e.into_inner());
            all.retain(|_, r| r.known.lock().is_ok_and(|k| k.running || k.asked.is_some_and(|a| now.duration_since(a) < KEEP)));
            all.entry(client.login_key()).or_insert_with(|| Arc::new(Reading { known: Mutex::new(Known::default()) })).clone()
        };
        let mut k = reading.known.lock().unwrap_or_else(|e| e.into_inner());
        k.asked = Some(now);
        let old = k.fresh_until.is_some_and(|until| now >= until);
        let whole = k.fresh_until.is_some() && !k.stale;
        let troubled = k.trouble.as_ref().is_some_and(|(_, at)| now.duration_since(*at) < AFTER_TROUBLE);
        if !k.running && !troubled && (!whole || old) {
            k.running = true;
            k.trouble = None;
            // Held weakly: once the session that asked is over (signed out, ended), its client is
            // dropped and the reading stops at its next step instead of reading on with it.
            let (client, user) = (Arc::downgrade(&client), user.to_string());
            let reading = reading.clone();
            // Shared by every request of this login: no request's id, its lines are background.
            tokio::spawn(async move { self.read(&reading, client, &user, old).await });
        }
        said(&k)
    }

    /// Forgets what was read of one role (its overall security changed, it was made or deleted),
    /// for every login at the management server of `client`: the next question reads it again,
    /// and the list of roles.
    pub(crate) fn forget_role(&self, client: &Milestone, role_id: &str) {
        let server = format!("{}|", client.base().to_lowercase());
        let all = self.all.lock().unwrap_or_else(|e| e.into_inner());
        for (_, reading) in all.iter().filter(|(login, _)| login.starts_with(&server)) {
            let mut k = reading.known.lock().unwrap_or_else(|e| e.into_inner());
            k.cells.remove(&role_id.to_lowercase());
            k.cannot.remove(&role_id.to_lowercase());
            k.stale = true;
            k.forgotten += 1;
        }
    }

    /// Makes what was read whole old, as thirty minutes would.
    #[cfg(test)]
    fn age(&self) {
        for reading in self.all.lock().unwrap().values() {
            reading.known.lock().unwrap().fresh_until = Some(Instant::now());
        }
    }

    #[cfg(test)]
    fn sent(&self) -> u64 {
        self.sent.load(Ordering::Relaxed)
    }

    /// Waits for the turn of one reading: for the areas of plug-ins in the role editor too, which may be
    /// more than those of XProtect.
    pub(crate) async fn turn(&self) {
        crate::milestone::turn(&self.line, self.every).await;
    }

    /// One pass: the roles, then every area of every role not known yet (`again`: every one,
    /// the roles that could not be read and the areas taken for missing too), one at a time in
    /// the line of the whole service. Ends when the session whose client it reads with is over.
    async fn read(&self, reading: &Reading, client: Weak<Milestone>, user: &str, again: bool) {
        let started = Instant::now();
        crate::info!("overall security of the roles: reading begun {} again={again}", crate::log::kv("for", user));
        let Some(first) = client.upgrade() else {
            reading.known.lock().unwrap_or_else(|e| e.into_inner()).running = false;
            return;
        };
        // Counted before the roles are read: a role made meanwhile is not in their list.
        let forgotten = reading.known.lock().unwrap_or_else(|e| e.into_inner()).forgotten;
        let roles = first.roles().await;
        drop(first);
        let roles = match roles {
            Ok(roles) => roles,
            Err(e) => {
                let mut k = reading.known.lock().unwrap_or_else(|e| e.into_inner());
                k.running = false;
                k.trouble = Some((trouble_of(&e), Instant::now()));
                crate::warn!("overall security of the roles: the roles could not be read {} {}", crate::log::kv("for", user), crate::log::kv("said", &e.message));
                return;
            }
        };
        // The Administrators role has no overall security: it may do everything.
        let mut roles: Vec<_> = roles.into_iter().filter(|r| r.role_type == "UserDefined").collect();
        roles.sort_by_key(|r| r.name.to_lowercase());
        let ids: Vec<String> = roles.iter().map(|r| r.id.to_lowercase()).collect();
        let todo = {
            let mut k = reading.known.lock().unwrap_or_else(|e| e.into_inner());
            k.cells.retain(|id, _| ids.contains(id));
            k.cannot.retain(|id, _| ids.contains(id));
            k.stale = k.forgotten != forgotten;
            if again {
                // Asked anew: a refusal or an area's absence may have changed meanwhile. What was
                // read stays shown until it is read again.
                k.missing.clear();
                k.seen.clear();
            }
            let todo: Vec<(String, &'static str)> = ids.iter().filter(|id| again || !k.cannot.contains_key(*id)).flat_map(|id| areas().map(move |ns| (id.clone(), ns)))
                .filter(|(id, ns)| !k.missing.contains(ns) && (again || !k.cells.get(id).is_some_and(|c| c.contains_key(ns)))).collect();
            k.total = ids.len() * catalog::NAMESPACES.len();
            k.done = k.total - todo.len();
            todo
        };
        let (mut read, mut refused_in_a_row, mut skip_role): (usize, usize, Option<String>) = (0, 0, None);
        // Area → roles of this pass that answered without it.
        let mut absent: HashMap<&'static str, usize> = HashMap::new();
        let mut ended = "whole";
        for (id, ns) in todo {
            if skip_role.as_ref() == Some(&id) || reading.known.lock().unwrap_or_else(|e| e.into_inner()).missing.contains(ns) {
                self.count(reading);
                continue;
            }
            {
                let k = reading.known.lock().unwrap_or_else(|e| e.into_inner());
                if k.forgotten != forgotten {
                    ended = "forgotten";
                    break;
                }
                if k.asked.is_none_or(|a| a.elapsed() >= UNWATCHED) {
                    ended = "paused";
                    break;
                }
            }
            self.turn().await;
            let Some(now) = client.upgrade().filter(|c| !c.gave_up()) else {
                ended = "signed out";
                break;
            };
            self.sent.fetch_add(1, Ordering::Relaxed);
            let answer = now.overall_quietly(&id, ns).await;
            drop(now);
            let mut k = reading.known.lock().unwrap_or_else(|e| e.into_inner());
            if k.forgotten != forgotten {
                ended = "forgotten";
                break;
            }
            k.done += 1;
            match answer {
                Ok(values) => {
                    read += 1;
                    k.cannot.remove(&id);
                    if values.is_some() {
                        k.seen.insert(ns);
                        k.missing.remove(ns);
                        absent.remove(ns);
                        refused_in_a_row = 0;
                    } else {
                        absent_in(&mut k, &mut absent, ns);
                    }
                    k.cells.entry(id).or_default().insert(ns, values);
                }
                // The role is gone (deleted meanwhile), not the area: the next reading of the
                // roles leaves it out.
                Err(e) if e.status == Some(404) => {
                    k.cells.remove(&id);
                    k.cannot.remove(&id);
                    skip_role = Some(id);
                }
                // The login itself is over: that says nothing about the role.
                Err(e) if e.bad_login => {
                    k.done -= 1;
                    ended = "signed out";
                    break;
                }
                Err(e) if matches!(e.status, Some(401 | 403)) => {
                    k.cannot.insert(id.clone(), CANNOT.into());
                    k.cells.remove(&id);
                    skip_role = Some(id);
                    refused_in_a_row += 1;
                    if refused_in_a_row >= REFUSALS_ENOUGH && k.seen.is_empty() {
                        for other in &ids {
                            k.cannot.entry(other.clone()).or_insert_with(|| CANNOT.into());
                        }
                        k.cells.clear();
                        k.done = k.total;
                        ended = "refused";
                        break;
                    }
                }
                // A refusal of the request (400): the role has no overall security of this area.
                Err(e) if e.status == Some(400) && e.retry_in().is_none() => {
                    k.cannot.remove(&id);
                    absent_in(&mut k, &mut absent, ns);
                    k.cells.entry(id).or_default().insert(ns, None);
                }
                Err(e) => {
                    k.done -= 1;
                    k.trouble = Some((trouble_of(&e), Instant::now()));
                    ended = "trouble";
                    break;
                }
            }
        }
        let mut k = reading.known.lock().unwrap_or_else(|e| e.into_inner());
        k.running = false;
        if ended == "whole" || ended == "refused" {
            k.fresh_until = Some(Instant::now() + KEEP);
            k.done = k.total;
        }
        let line = format!("overall security of the roles: reading ended {} ended={ended} roles={} read={read} done={} of={} cannot={} missing={} ms={}",
            crate::log::kv("for", user), ids.len(), k.done, k.total, k.cannot.len(), k.missing.len(), started.elapsed().as_millis());
        match &k.trouble {
            Some((why, _)) if ended == "trouble" => crate::warn!("{line} {}", crate::log::kv("said", why)),
            _ => crate::info!("{line}"),
        }
    }

    fn count(&self, reading: &Reading) {
        reading.known.lock().unwrap_or_else(|e| e.into_inner()).done += 1;
    }
}

/// One more role of this pass answered without the area `ns`: once `ABSENT_ENOUGH` did, and no
/// role had it, the area is one Milestone does not have.
fn absent_in(k: &mut Known, absent: &mut HashMap<&'static str, usize>, ns: &'static str) {
    let n = absent.entry(ns).or_default();
    *n += 1;
    if *n >= ABSENT_ENOUGH && !k.seen.contains(ns) {
        k.missing.insert(ns);
    }
}

/// `{roles: {id: {area: {key: value} | null}}, cannot: {id: sentence}, areas: [{id, name}], labels,
/// done, total, reading, error}`. An area a role has no entry for is not read yet; null: the role
/// has no overall security of it.
fn said(k: &Known) -> Value {
    let mut labels = Map::new();
    let roles: Map<String, Value> = k.cells.iter().map(|(id, cells)| {
        let areas: Map<String, Value> = cells.iter().map(|(ns, values)| {
            if let Some(values) = values {
                for key in values.keys() {
                    labels.entry(key.clone()).or_insert_with(|| catalog::label(key).into());
                }
            }
            (ns.to_string(), json!(values))
        }).collect();
        (id.clone(), Value::Object(areas))
    }).collect();
    json!({
        "roles": roles,
        "cannot": k.cannot,
        "areas": catalog::NAMESPACES.iter().filter(|n| !k.missing.contains(n.0)).map(|n| json!({ "id": n.0, "name": n.1 })).collect::<Vec<_>>(),
        "labels": labels,
        "done": k.done.min(k.total),
        "total": k.total,
        "reading": k.running,
        "error": k.trouble.as_ref().map(|(why, _)| why.clone()),
    })
}

/// What went wrong, as the page says it: Milestone's own sentence without the request it was.
fn trouble_of(e: &crate::milestone::MsError) -> String {
    let why = e.message.split_once("): ").map_or(e.message.as_str(), |(_, why)| why).trim();
    format!("The overall security of the roles could not be read: {}", why.trim_end_matches('.')) + "."
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::ConnectionSettings;
    use crate::recorders::tests::stand_in;
    use std::sync::Mutex as Plain;

    const ADMINS: &str = "aaaaaaaa-0000-4000-8000-000000000000";

    /// The readings a stand-in answered: role, area, when.
    type Seen = Arc<Plain<Vec<(String, String, Instant)>>>;

    /// A stand-in Milestone with the Administrators role and `roles` user-defined ones; `area`
    /// answers a reading of (role, area) and every reading is noted with its moment.
    fn milestone(roles: &[&'static str], area: impl Fn(&str, &str) -> (u16, String) + Send + 'static) -> (Arc<Milestone>, Seen) {
        let seen: Seen = Arc::default();
        let noted = seen.clone();
        let list: Vec<Value> = std::iter::once(json!({ "id": ADMINS, "name": "Administrators", "roleType": "Adminstrative" }))
            .chain(roles.iter().enumerate().map(|(n, id)| json!({ "id": id, "name": format!("Role {n}"), "roleType": "UserDefined" }))).collect();
        let base = stand_in(move |head, body| {
            let line = head.lines().next().unwrap_or("").to_string();
            if line.contains("/IDP/connect/token") {
                return (200, "{\"access_token\":\"t\",\"expires_in\":3600}".into());
            }
            let path = line.split(' ').nth(1).unwrap_or("").trim_start_matches("/api/rest/v1/").to_string();
            if path == "roles" {
                return (200, json!({ "array": list }).to_string());
            }
            if let Some(role) = path.strip_prefix("roles/").and_then(|p| p.strip_suffix("?task=ChangeOverallSecurityPermissions")) {
                let ns = serde_json::from_str::<Value>(body).unwrap_or_default()["securityNamespace"].as_str().unwrap_or("").to_string();
                noted.lock().unwrap().push((role.to_string(), ns.clone(), Instant::now()));
                return area(role, &ns);
            }
            (404, String::new())
        });
        let client = Milestone::for_user(&ConnectionSettings { server_url: base, username: "anna".into(), password: Some("x".into()), ..Default::default() }).unwrap();
        (Arc::new(client), seen)
    }

    fn values(ns: &str) -> (u16, String) {
        (400, json!({ "params": { "securityNamespace": ns, "GENERIC_READ": "Allow", "GENERIC_WRITE": "None" } }).to_string())
    }

    /// Asks until the reading has ended, as the page does.
    async fn until_read(readings: &'static Readings, client: &Arc<Milestone>) -> Value {
        for _ in 0..2000 {
            let said = readings.answer(client.clone(), "anna");
            if !said["reading"].as_bool().unwrap_or(true) && said["done"] == said["total"] && said["total"].as_u64() > Some(0) {
                return said;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("the reading did not end");
    }

    fn readings(every_ms: u64) -> &'static Readings {
        Box::leak(Box::new(Readings::new(Duration::from_millis(every_ms))))
    }

    const A: &str = "bbbbbbbb-0000-4000-8000-00000000000a";
    const B: &str = "bbbbbbbb-0000-4000-8000-00000000000b";
    const C: &str = "bbbbbbbb-0000-4000-8000-00000000000c";
    const D: &str = "bbbbbbbb-0000-4000-8000-00000000000d";

    #[tokio::test]
    async fn the_overall_security_of_all_roles_is_read_one_at_a_time_paced_and_once_for_two_questions() {
        let readings = readings(20);
        let (client, seen) = milestone(&[A, B], |_, ns| values(ns));
        // Two questions (two tabs) while it is read: one reading.
        let first = readings.answer(client.clone(), "anna");
        let second = readings.answer(client.clone(), "anna");
        assert_eq!((first["reading"].as_bool(), second["reading"].as_bool()), (Some(true), Some(true)));
        let said = until_read(readings, &client).await;
        let areas = catalog::NAMESPACES.len();
        let calls = seen.lock().unwrap().clone();
        assert_eq!((calls.len(), readings.sent()), (2 * areas, 2 * areas as u64), "every area of every role once, the Administrators role never");
        assert!(calls.iter().all(|(role, _, _)| role != ADMINS));
        // Paced: never two closer than the pace allows (give or take the clock), and all of them no faster.
        let span = calls.last().unwrap().2 - calls[0].2;
        assert!(span >= Duration::from_millis(20) * (calls.len() as u32 - 2), "{} readings in {span:?}", calls.len());
        // When a request arrives jitters while every test runs at once: a burst would bring most of them together, the pace keeps nearly all apart.
        let close = calls.windows(2).filter(|w| w[1].2 - w[0].2 < Duration::from_millis(8)).count();
        assert!(close * 10 <= calls.len(), "{close} of {} readings came right after another", calls.len());
        assert_eq!(said["roles"][A][catalog::MANAGEMENT_SERVER], json!({ "GENERIC_READ": "Allow", "GENERIC_WRITE": "None" }));
        assert_eq!((said["done"].as_u64(), said["total"].as_u64(), said["labels"]["GENERIC_READ"].as_str()), (Some(2 * areas as u64), Some(2 * areas as u64), Some("Read")));
        // Asked again later: what was read is kept, nothing is read again.
        readings.answer(client.clone(), "anna");
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(seen.lock().unwrap().len(), 2 * areas);
    }

    #[tokio::test]
    async fn a_role_milestone_refuses_is_a_role_that_cannot_be_read_and_the_others_are_read() {
        let readings = readings(1);
        let (client, seen) = milestone(&[A, B], |role, ns| if role == B { (403, "{\"error\":{\"httpCode\":403}}".into()) } else { values(ns) });
        let said = until_read(readings, &client).await;
        let areas = catalog::NAMESPACES.len();
        assert_eq!(said["cannot"][B].as_str(), Some(CANNOT));
        assert_eq!(said["roles"][A].as_object().map(|o| o.len()), Some(areas));
        assert!(said["roles"][B].is_null() && said["error"].is_null());
        assert_eq!(seen.lock().unwrap().iter().filter(|c| c.0 == B).count(), 1, "a refused role is not asked again for each area");
    }

    #[tokio::test]
    async fn a_login_whose_first_roles_are_all_refused_reads_no_further() {
        let readings = readings(1);
        let (client, seen) = milestone(&[A, B, C, D], |_, _| (403, String::new()));
        let said = until_read(readings, &client).await;
        assert_eq!(seen.lock().unwrap().len(), REFUSALS_ENOUGH);
        assert!([A, B, C, D].iter().all(|id| said["cannot"][id].as_str() == Some(CANNOT)), "{said}");
    }

    const BAD: &str = "{\"error\":{\"httpCode\":400,\"details\":[{\"errorText\":\"Bad request\"}]}}";

    #[tokio::test]
    async fn an_area_milestone_does_not_have_is_left_out_after_two_roles_agree() {
        let readings = readings(1);
        let gone = catalog::NAMESPACES.last().unwrap().0;
        let (client, seen) = milestone(&[A, B, C], move |_, ns| if ns == gone { (400, BAD.into()) } else { values(ns) });
        let said = until_read(readings, &client).await;
        assert_eq!(seen.lock().unwrap().iter().filter(|c| c.1 == gone).count(), ABSENT_ENOUGH);
        assert!(!said["areas"].as_array().unwrap().iter().any(|a| a["id"] == gone));
        assert_eq!(said["areas"].as_array().unwrap().len(), catalog::NAMESPACES.len() - 1);
    }

    #[tokio::test]
    async fn one_role_without_an_area_or_a_role_gone_meanwhile_hides_the_area_for_nobody() {
        let readings = readings(1);
        let odd = catalog::NAMESPACES.last().unwrap().0;
        // A (Role 0) answers 400 for one area, B (Role 1) was deleted meanwhile (404), C has it.
        let (client, _) = milestone(&[A, B, C], move |role, ns| if role == A && ns == odd { (400, BAD.into()) } else if role == B { (404, String::new()) } else { values(ns) });
        let said = until_read(readings, &client).await;
        assert_eq!(said["areas"].as_array().unwrap().len(), catalog::NAMESPACES.len(), "{said}");
        assert!(said["roles"][A][odd].is_null() && said["roles"][C][odd].is_object());
        assert!(said["roles"][B].is_null() && said["cannot"][B].is_null(), "a role gone is no role that cannot be read");
    }

    #[tokio::test]
    async fn the_reading_of_everything_again_asks_refused_roles_and_missing_areas_anew() {
        let readings = readings(1);
        let gone = catalog::NAMESPACES.last().unwrap().0;
        let open = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let now_open = open.clone();
        let (client, seen) = milestone(&[A, B, C, D], move |_, ns| {
            if !now_open.load(Ordering::Relaxed) { (403, String::new()) } else if ns == gone { (400, BAD.into()) } else { values(ns) }
        });
        let said = until_read(readings, &client).await;
        assert!([A, B, C, D].iter().all(|id| said["cannot"][id].as_str() == Some(CANNOT)), "{said}");
        // Milestone lets the login read them now; thirty minutes later everything is read anew.
        open.store(true, Ordering::Relaxed);
        readings.age();
        readings.answer(client.clone(), "anna");
        let said = until_read(readings, &client).await;
        assert!(said["cannot"].as_object().unwrap().is_empty(), "{said}");
        assert_eq!(said["roles"][D].as_object().map(|o| o.len()), Some(catalog::NAMESPACES.len() - 1), "{said}");
        assert!(!said["areas"].as_array().unwrap().iter().any(|a| a["id"] == gone));
        // Once more: the missing area is asked again (of two roles), then left out again.
        let before = seen.lock().unwrap().iter().filter(|c| c.1 == gone).count();
        readings.age();
        readings.answer(client.clone(), "anna");
        until_read(readings, &client).await;
        assert_eq!(seen.lock().unwrap().iter().filter(|c| c.1 == gone).count() - before, ABSENT_ENOUGH);
    }

    #[tokio::test]
    async fn a_reading_ends_when_the_session_that_asked_is_over() {
        let readings = readings(5);
        let (client, seen) = milestone(&[A, B, C, D], |_, ns| values(ns));
        readings.answer(client.clone(), "anna");
        tokio::time::sleep(Duration::from_millis(30)).await;
        drop(client);
        tokio::time::sleep(Duration::from_millis(100)).await;
        let after = seen.lock().unwrap().len();
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(seen.lock().unwrap().len(), after);
        assert!(after < 4 * catalog::NAMESPACES.len());
    }

    #[tokio::test]
    async fn a_forgotten_role_is_read_again_and_only_that_role() {
        let readings = readings(1);
        let (client, seen) = milestone(&[A, B], |_, ns| values(ns));
        until_read(readings, &client).await;
        let before = seen.lock().unwrap().len();
        readings.forget_role(&client, &A.to_uppercase());
        let said = readings.answer(client.clone(), "anna");
        assert!(said["roles"][A].is_null(), "what was read of the role is gone at once");
        until_read(readings, &client).await;
        let again: Vec<_> = seen.lock().unwrap()[before..].to_vec();
        assert_eq!(again.len(), catalog::NAMESPACES.len());
        assert!(again.iter().all(|c| c.0 == A));
    }

    #[tokio::test]
    async fn a_role_forgotten_while_the_roles_are_read_makes_the_reading_old() {
        let readings = readings(1);
        let (client, _) = milestone(&[A], |_, ns| values(ns));
        readings.answer(client.clone(), "anna");
        // The task that reads now waits for the list of roles.
        tokio::task::yield_now().await;
        readings.forget_role(&client, B);
        for _ in 0..1000 {
            if !readings.all.lock().unwrap().values().next().unwrap().known.lock().unwrap().running { break; }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        assert!(readings.all.lock().unwrap().values().next().unwrap().known.lock().unwrap().stale, "the next question reads the roles again");
    }

    #[tokio::test]
    async fn a_login_that_is_over_says_nothing_about_the_roles() {
        let readings = readings(1);
        let refused = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let now_refused = refused.clone();
        let base = stand_in(move |head, body| {
            if head.contains("/IDP/connect/token") {
                return if now_refused.load(Ordering::Relaxed) { (400, "{\"error\":\"invalid_grant\"}".into()) } else { (200, "{\"access_token\":\"t\",\"expires_in\":3600}".into()) };
            }
            if body.is_empty() {
                return (200, json!({ "array": [{ "id": A, "name": "Role", "roleType": "UserDefined" }] }).to_string());
            }
            // The token is not taken any more, and the password was changed.
            now_refused.store(true, Ordering::Relaxed);
            (401, String::new())
        });
        let client = Arc::new(Milestone::for_user(&ConnectionSettings { server_url: base, username: "berta".into(), password: Some("x".into()), ..Default::default() }).unwrap());
        readings.answer(client.clone(), "berta");
        for _ in 0..1000 {
            if !readings.all.lock().unwrap().values().next().unwrap().known.lock().unwrap().running { break; }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        assert!(client.gave_up());
        let reading = readings.all.lock().unwrap().values().next().unwrap().clone();
        let k = reading.known.lock().unwrap();
        // The refusal of the login is a 400, as that of an area a role does not have is.
        assert!(k.cannot.is_empty() && k.cells.is_empty(), "neither a role that cannot be read nor an area without security");
    }

    #[tokio::test]
    async fn no_answer_of_milestone_ends_the_reading_with_a_sentence_and_keeps_what_was_read() {
        let readings = readings(1);
        let (client, _) = milestone(&[A, B], |role, ns| if role == B { (404, String::new()) } else if ns == catalog::NAMESPACES[3].0 { (500, "<html><title>Down</title></html>".into()) } else { values(ns) });
        let mut said = readings.answer(client.clone(), "anna");
        for _ in 0..1000 {
            if said["error"].is_string() { break; }
            tokio::time::sleep(Duration::from_millis(10)).await;
            said = readings.answer(client.clone(), "anna");
        }
        assert!(said["error"].as_str().unwrap().starts_with("The overall security of the roles could not be read"), "{said}");
        assert_eq!(said["roles"][A].as_object().map(|o| o.len()), Some(3));
        assert_eq!(said["reading"], false);
    }
}

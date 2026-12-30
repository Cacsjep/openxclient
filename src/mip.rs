//! What Milestone offers only through its .NET library (MIP SDK), through the sub service `openxclient-mip.exe`
//! (`services\mip`, 2.10). Here: who is connected to the Event Server (`GET /api/status/online`, administrators
//! only, 6.20). An export in the XProtect format runs the same program for itself (xprotect.rs).
//!
//! The sub service is started when somebody looks and ended when nobody did for ten minutes, when the connection changes and
//! at the stop. It gets the access token of the service account, never the login, and a new one before the old one ends. While
//! somebody looks (a request in the last 90 s) the list is read every minute, and soon after Milestone says that it changed.
//!
//! Milestone does not know who uses OpenXClient: those rows come from the sessions of the service (`AppState::here`).
//!
//! What is kept: the last list, for everybody, while it is looked at. Names never go into the log.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use axum::extract::State;
use axum::{Extension, Json};
use serde::Serialize;
use serde_json::{json, Value};
use tokio::sync::Notify;
use tokio::time::Instant;

use crate::api::{AppState, Me};
use crate::subservice::{program, Sub};

const PART: &str = "mip";
const WATCHED_FOR: Duration = Duration::from_secs(90);
const KEPT_FOR: Duration = Duration::from_secs(600);
const EVERY: Duration = Duration::from_secs(60);
/// After Milestone says that somebody came or went, at most this often.
const CHANGED_EVERY: Duration = Duration::from_secs(2);
const RETRY_FIRST: Duration = Duration::from_secs(5);
const RETRY_MOST: Duration = Duration::from_secs(300);
const CONNECT_WITHIN: Duration = Duration::from_secs(60);
const ASK_WITHIN: Duration = Duration::from_secs(10);
const END_WITHIN: Duration = Duration::from_secs(3);
const ROWS_AT_MOST: usize = 500;
/// One that ran this long was well: when it fails after that, the waits begin anew.
const WELL_AFTER: Duration = Duration::from_secs(30);
/// An older list is not shown as the one of now (it is read every minute), and an error not after the longest wait.
const LIST_HOLDS: Duration = Duration::from_secs(150);
const ERROR_HOLDS: Duration = Duration::from_secs(390);
/// The `Release` of .NET Framework 4.7.2 in the registry.
const FRAMEWORK: u32 = 461_808;

/// One line of the list: what has the same name, kind and address is one with a count.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Client {
    /// None where Milestone does not know it.
    pub name: Option<String>,
    pub kind: String,
    pub address: Option<String>,
    pub count: usize,
}

/// Milestone's name of an entry is "name  (address)", with two spaces; both may hold brackets themselves, and an IPv6
/// address its zone.
fn name_and_address(identity: &str) -> (Option<String>, Option<String>) {
    let identity = identity.trim();
    let (name, address) = identity.strip_suffix(')').and_then(|i| i.split_once("  (")).unwrap_or((identity, ""));
    let address = address.split([' ', '%']).next().unwrap_or_default();
    let name = Some(name.trim()).filter(|n| !n.is_empty() && !n.eq_ignore_ascii_case("Unknown OAuth user"));
    (name.map(str::to_string), Some(address).filter(|a| !a.is_empty()).map(str::to_string))
}

/// The people, by name: who uses the Smart Client or the Management Client. Services and integrations, our own sub service
/// among them, are left out (owner's decision).
fn clients_of(list: &Value) -> Vec<Client> {
    let mut all: Vec<Client> = vec![];
    for entry in list["clients"].as_array().into_iter().flatten() {
        let kind = match entry["type"].as_str() {
            Some("SmartClient") => "Smart Client",
            Some("Administration") => "Management Client",
            _ => continue,
        };
        let (name, address) = name_and_address(entry["name"].as_str().unwrap_or_default());
        // Milestone names the address it was reached from, often an IPv6 one: the IPv4 one where Windows could tell it.
        let address = entry["ipv4"].as_str().map(str::to_string).or(address);
        match all.iter_mut().find(|c| c.name == name && c.kind == kind && c.address == address) {
            Some(same) => same.count += 1,
            None => all.push(Client { name, kind: kind.to_string(), address, count: 1 }),
        }
    }
    sort(&mut all);
    all
}

/// The rows of who uses OpenXClient now, out of a name and an address for each session.
fn ours_of(here: Vec<(String, Option<String>)>) -> Vec<Client> {
    let mut all: Vec<Client> = vec![];
    for (name, address) in here {
        match all.iter_mut().find(|c| c.name.as_ref() == Some(&name) && c.address == address) {
            Some(same) => same.count += 1,
            None => all.push(Client { name: Some(name), kind: "OpenXClient".to_string(), address, count: 1 }),
        }
    }
    all
}

/// By name, who has none last.
fn sort(all: &mut [Client]) {
    let low = |c: &Client| c.name.as_ref().map(|n| n.to_lowercase());
    all.sort_by(|a, b| low(a).is_none().cmp(&low(b).is_none()).then_with(|| low(a).cmp(&low(b))).then_with(|| (&a.kind, &a.address).cmp(&(&b.kind, &b.address))));
}

/// What the library says, as a sentence for the page. Its exceptions often have a name only.
fn sentence(said: &str) -> String {
    if said.starts_with("ServerNotFoundMIPException") {
        "The management server did not answer Milestone's library, or Windows does not trust its certificate.".into()
    } else if said.starts_with("InvalidCredentialsMIPException") {
        "Milestone's library was refused with the login of the service.".into()
    } else {
        format!("Milestone's library could not tell who is connected: {}", said.strip_prefix("TimeoutException: ").unwrap_or(said))
    }
}

/// How long until the next try after `failures` in a row.
fn rest_after(failures: u32) -> Duration {
    (RETRY_FIRST * 2u32.pow(failures.saturating_sub(1).min(8))).min(RETRY_MOST)
}

/// When the next try is, and which connection it counts for.
struct Pace {
    key: Option<String>,
    failures: u32,
    due: Instant,
    /// Since when the sub service runs.
    since: Option<Instant>,
}

impl Pace {
    fn new(key: Option<String>, now: Instant) -> Pace {
        Pace { key, failures: 0, due: now, since: None }
    }

    /// The failures of another connection say nothing about this one: it is tried at once.
    fn of(&mut self, key: &Option<String>, now: Instant) {
        if self.key != *key {
            *self = Pace::new(key.clone(), now);
        }
    }

    fn well(&self, now: Instant) -> bool {
        self.since.is_some_and(|at| now.saturating_duration_since(at) >= WELL_AFTER)
    }

    /// It failed or ended. One good list right after the start is no reason to begin the waits anew: one that ends after each
    /// list would be started every few seconds for ever.
    fn failed(&mut self, now: Instant) {
        self.failures = if self.well(now) { 1 } else { self.failures.saturating_add(1) };
        self.since = None;
        self.due = now + rest_after(self.failures);
    }
}

#[derive(Default)]
struct Reading {
    /// The connection it is of.
    key: String,
    ready: bool,
    error: Option<String>,
    at: Option<String>,
    /// The same moment, to tell how old it is; none: nothing is kept.
    since: Option<Instant>,
    clients: Vec<Client>,
}

impl Reading {
    fn holds(&self, now: Instant) -> bool {
        let long = if self.error.is_some() { ERROR_HOLDS } else { LIST_HOLDS };
        self.since.is_some_and(|at| now.saturating_duration_since(at) <= long)
    }
}

#[derive(Default)]
pub struct Mip {
    asked: Mutex<Option<Instant>>,
    wake: Notify,
    changed: Notify,
    reading: Mutex<Reading>,
    stopping: AtomicBool,
    stop: Notify,
    running: AtomicBool,
    ended: Notify,
}

impl Mip {
    /// Somebody looks: the list is read for another 90 seconds, or from now on.
    fn touch(&self) {
        let now = Instant::now();
        let was = self.asked.lock().unwrap_or_else(|e| e.into_inner()).replace(now);
        if !was.is_some_and(|at| now.saturating_duration_since(at) <= WATCHED_FOR) {
            self.wake.notify_one();
        }
    }

    /// Another connection was set: whatever is under way is of the old one.
    pub fn connection_changed(&self) {
        self.changed.notify_one();
    }

    fn looked_at_within(&self, time: Duration) -> bool {
        self.asked.lock().unwrap_or_else(|e| e.into_inner()).is_some_and(|at| at.elapsed() <= time)
    }

    fn set(&self, reading: Reading) {
        *self.reading.lock().unwrap_or_else(|e| e.into_inner()) = reading;
    }

    /// What `GET /api/status/online` answers for the connection `key`. `ours`, who uses OpenXClient, is in it whatever
    /// Milestone says; `ready` and `error` are about Milestone's list.
    fn answer(&self, key: Option<&str>, now: Instant, ours: Vec<Client>) -> Value {
        let r = self.reading.lock().unwrap_or_else(|e| e.into_inner());
        let current = key == Some(r.key.as_str()) && r.holds(now);
        let mut all = ours;
        if current {
            all.extend(r.clients.iter().cloned());
        }
        sort(&mut all);
        let more = all.len().saturating_sub(ROWS_AT_MOST);
        all.truncate(ROWS_AT_MOST);
        if !current {
            return json!({ "ready": false, "error": null, "at": null, "clients": all, "more": more });
        }
        json!({ "ready": r.ready, "error": r.error, "at": r.at, "clients": all, "more": more })
    }

    fn keeps_a_reading(&self) -> bool {
        self.reading.lock().unwrap_or_else(|e| e.into_inner()).since.is_some()
    }

    /// For the server report: how it is, in numbers; and the names, so that the report can take them out.
    pub fn figures(&self) -> (Value, Vec<String>) {
        let r = self.reading.lock().unwrap_or_else(|e| e.into_inner());
        let figures = json!({ "running": self.running.load(Ordering::SeqCst), "at": r.at, "error": r.error, "people": r.clients.len() });
        (figures, r.clients.iter().filter_map(|c| c.name.clone()).collect())
    }

    /// At the stop of the service: ends the sub service, within `wait`.
    pub async fn close_all(&self, wait: Duration) {
        self.stopping.store(true, Ordering::SeqCst);
        self.stop.notify_one();
        let ended = tokio::time::timeout(wait, async {
            loop {
                let ended = self.ended.notified();
                if !self.running.load(Ordering::SeqCst) {
                    break;
                }
                ended.await;
            }
        });
        if ended.await.is_err() {
            crate::warn!("the sub service did not end in time");
        }
    }

    fn set_running(&self, running: bool) {
        self.running.store(running, Ordering::SeqCst);
        if !running {
            self.ended.notify_waiters();
        }
    }
}

/// Which connection the sub service belongs to.
fn key_of(app: &AppState) -> Option<String> {
    let s = app.conn.settings()?;
    Some(format!("{}|{}|{}", s.server_url.trim().to_lowercase(), s.username.to_lowercase(), s.accept_invalid_certificates))
}

struct Held {
    sub: Sub,
    key: String,
    token: String,
}

/// The program of the sub service, when it is there and this computer can run it. `what`: what it is needed for.
pub(crate) fn helper(what: &str) -> Result<PathBuf, String> {
    let program = program("mip", "openxclient-mip.exe").ok_or_else(|| format!("The part of OpenXClient that is needed to {what} is missing: run the installer again to repair the installation."))?;
    // Without it Windows would show a message nobody sees, and the program would hang.
    if crate::win::dotnet_framework().is_none_or(|release| release < FRAMEWORK) {
        return Err(format!("The computer of OpenXClient needs .NET Framework 4.7.2 or newer to {what}. Everything else works without it."));
    }
    Ok(program)
}

/// Started, signed in and registered for the messages it needs.
async fn start(app: &AppState, key: &str) -> Result<Held, String> {
    let program = helper("tell who is connected")?;
    let settings = app.conn.settings().ok_or("OpenXClient is not connected to Milestone.")?;
    let token = app.conn.need().map_err(|e| e.message)?.token(false).await.map_err(|e| e.message)?;
    let mut sub = Sub::start(&program, PART, env!("CARGO_PKG_VERSION")).await.map_err(|e| format!("The part of OpenXClient that asks for it does not run. {e}"))?;
    let started = Instant::now();
    sub.ask("connect", json!({ "server": settings.server_url.trim(), "token": token, "untrusted": settings.accept_invalid_certificates }), CONNECT_WITHIN).await.map_err(|e| sentence(&e))?;
    crate::info!("sub service signed in ms={}", started.elapsed().as_millis());
    Ok(Held { sub, key: key.to_string(), token })
}

/// The library cannot renew its token: it gets ours whenever we have a new one. No new one just now is no reason to end what
/// works: the old one holds for another while, and when it does not the list says so.
async fn renew(app: &AppState, held: &mut Held) -> Result<(), String> {
    let Ok(client) = app.conn.need() else { return Ok(()) };
    let Ok(token) = client.token(false).await else { return Ok(()) };
    if token != held.token {
        held.sub.ask("token", json!({ "token": token }), ASK_WITHIN).await.map_err(|e| sentence(&e))?;
        held.token = token;
        crate::debug!("sub service has a new token");
    }
    Ok(())
}

/// Keeps the sub service as it is needed: started when `look`, with a token that holds, and the list when `look`.
async fn work(app: &AppState, held: &mut Option<Held>, key: &str, look: bool) -> Result<Option<Vec<Client>>, String> {
    if held.is_none() {
        if !look {
            return Ok(None);
        }
        app.mip.set_running(true);
        *held = Some(start(app, key).await?);
    }
    let Some(held) = held else { return Ok(None) };
    renew(app, held).await?;
    if !look {
        return Ok(None);
    }
    let list = held.sub.ask("online.list", json!({}), ASK_WITHIN).await.map_err(|e| sentence(&e))?;
    Ok(Some(clients_of(&list)))
}

/// Runs for as long as the service does.
pub async fn run(app: std::sync::Arc<AppState>) {
    let mip = &app.mip;
    let mut held: Option<Held> = None;
    let mut pace = Pace::new(None, Instant::now());
    let mut read_at: Option<Instant> = None; // the last list
    loop {
        let key = key_of(&app);
        pace.of(&key, Instant::now());
        let ends = if mip.stopping.load(Ordering::SeqCst) {
            Some("the service is stopping")
        } else if held.as_ref().is_some_and(|h| Some(&h.key) != key.as_ref()) {
            Some("the connection changed")
        } else if !mip.looked_at_within(KEPT_FOR) {
            Some("nobody looks")
        } else {
            None
        };
        if let Some(why) = ends {
            if let Some(h) = held.take() {
                h.sub.stop(END_WITHIN, why).await;
            }
            mip.set_running(false);
            mip.set(Reading::default());
            pace = Pace::new(key.clone(), Instant::now());
            if mip.stopping.load(Ordering::SeqCst) {
                return;
            }
        }
        let now = Instant::now();
        let look = mip.looked_at_within(WATCHED_FOR) && now >= pace.due;
        if let Some(key) = key.as_ref().filter(|_| look || held.is_some()) {
            let done = tokio::select! {
                done = work(&app, &mut held, key, look) => done,
                _ = mip.stop.notified() => continue,
                _ = mip.changed.notified() => {
                    // Dropped, it is killed: what it was asked is half done.
                    held = None;
                    pace.since = None;
                    mip.set_running(false);
                    continue;
                }
            };
            let now = Instant::now();
            if held.is_some() {
                pace.since.get_or_insert(now);
            }
            match done {
                Ok(None) => {}
                Ok(Some(clients)) => {
                    if pace.well(now) {
                        crate::log::recovered(PART, "online", "who is connected");
                    }
                    mip.set(Reading { key: key.clone(), ready: true, error: None, at: Some(chrono::Utc::now().to_rfc3339()), since: Some(now), clients });
                    read_at = Some(now);
                    pace.due = now + EVERY;
                }
                Err(e) => {
                    // Whatever went wrong, the next try starts from nothing.
                    if let Some(h) = held.take() {
                        h.sub.stop(END_WITHIN, "it failed").await;
                    }
                    mip.set_running(false);
                    pace.failed(now);
                    crate::log::trouble(PART, "online", &format!("who is connected could not be read {}", crate::log::kv("said", &e)));
                    mip.set(Reading { key: key.clone(), ready: true, error: Some(e), since: Some(now), ..Default::default() });
                }
            }
        }
        // Not looked at: with a sub service its token is seen to every minute, without one there is nothing to do, but
        // to forget the last list in time.
        let now = Instant::now();
        let next = if mip.looked_at_within(WATCHED_FOR) { Some(if key.is_some() { pace.due.max(now) } else { now + Duration::from_secs(1) }) } else if held.is_some() || mip.keeps_a_reading() { Some(now + EVERY) } else { None };
        let rest = async {
            match next {
                Some(at) => tokio::time::sleep_until(at.min(now + EVERY)).await,
                None => std::future::pending().await,
            }
        };
        let said = async {
            match held.as_mut() {
                Some(h) => h.sub.next().await,
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            _ = mip.wake.notified() => {}
            _ = mip.stop.notified() => {}
            _ = mip.changed.notified() => {}
            _ = rest => {}
            said = said => match said {
                Some(what) if what == "online.changed" => pace.due = pace.due.min(read_at.map_or(now, |at| at + CHANGED_EVERY)),
                Some(_) => {}
                None => {
                    // It ended by itself: started again when somebody looks, soon at first.
                    let how = match held.take() {
                        Some(h) => h.sub.gone().await,
                        None => String::new(),
                    };
                    mip.set_running(false);
                    pace.failed(Instant::now());
                    crate::log::trouble(PART, "online", &format!("the sub service ended by itself {how}"));
                }
            },
        }
    }
}

/// `GET /api/status/online`: who is connected to Milestone or uses OpenXClient; asking counts as looking for 90 seconds.
pub async fn get_online(State(app): State<std::sync::Arc<AppState>>, Extension(_me): Extension<Me>) -> Json<Value> {
    app.mip.touch();
    let ours = ours_of(app.here(std::time::Instant::now()));
    Json(app.mip.answer(key_of(&app).as_deref(), Instant::now(), ours))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str, kind: &str, endpoint: &str) -> Value {
        json!({ "name": name, "type": kind, "endpoint": endpoint })
    }

    #[test]
    fn the_list_has_only_people() {
        let list = json!({ "clients": [
            entry("network service  (192.0.2.10)", "Standalone", "a1"),
            entry("NT AUTHORITY\\NETWORK SERVICE  (127.0.0.1 (EventServer in-process))", "Service", "a2"),
            entry("network service  (192.0.2.10)", "Standalone", "a3"),
            entry("Unknown OAuth user  (2001:db8::7%23)", "SmartClient", "a4"),
            json!({ "name": "bert  (2001:db8::9%23)", "type": "SmartClient", "ipv4": "192.0.2.14" }),
            entry("bert  (192.0.2.14)", "SmartClient", "a9"),
            entry("Unknown OAuth user  (2001:db8::7%23)", "Standalone", "a7"),
            entry("anna", "Administration", "a8"),
            entry("VMS\\Zoe (night)  (192.0.2.12)", "SmartClient", "a5"),
            entry("anna", "Administration", "a6"),
            json!({ "name": null, "type": null, "endpoint": null }),
        ] });
        let rows: Vec<String> = clients_of(&list).iter().map(|c| format!("{}|{}|{}|{}", c.name.as_deref().unwrap_or("-"), c.kind, c.address.as_deref().unwrap_or("-"), c.count)).collect();
        assert_eq!(rows, ["anna|Management Client|-|2", "bert|Smart Client|192.0.2.14|2", "VMS\\Zoe (night)|Smart Client|192.0.2.12|1", "-|Smart Client|2001:db8::7|1"]);
        assert!(clients_of(&json!({})).is_empty());
    }

    #[test]
    fn a_failure_waits_longer_each_time_but_not_for_ever() {
        assert_eq!([1, 2, 3, 6, 7, 1000].map(|n| rest_after(n).as_secs()), [5, 10, 20, 160, 300, 300]);
    }

    #[test]
    fn one_good_list_does_not_begin_the_waits_anew_but_a_good_while_and_another_connection_do() {
        let at = Instant::now();
        let after = |s: u64| at + Duration::from_secs(s);
        let mut pace = Pace::new(Some("one".into()), at);
        let mut waits = vec![];
        for _ in 0..4 {
            pace.since = Some(at); // started, one list, and it ended after 3 s
            pace.failed(after(3));
            waits.push((pace.due - after(3)).as_secs());
        }
        assert_eq!(waits, [5, 10, 20, 40]);
        pace.since = Some(at);
        pace.failed(after(31));
        assert_eq!(((pace.due - after(31)).as_secs(), pace.failures), (5, 1));
        pace.failed(after(32));
        pace.of(&Some("one".into()), after(33));
        assert_eq!((pace.failures, pace.due), (2, after(42)));
        pace.of(&Some("two".into()), after(33));
        assert_eq!((pace.failures, pace.due), (0, after(33)));
    }

    #[test]
    fn this_computer_has_the_framework_the_sub_service_needs() {
        assert!(crate::win::dotnet_framework().is_some_and(|release| release >= FRAMEWORK));
    }

    #[test]
    fn an_old_list_is_not_the_one_of_now() {
        let mip = Mip::default();
        let at = Instant::now();
        let ready = |s: u64| mip.answer(Some("one"), at + Duration::from_secs(s), vec![])["ready"].clone();
        let clients = clients_of(&json!({ "clients": [entry("anna", "SmartClient", "a")] }));
        mip.set(Reading { key: "one".into(), ready: true, since: Some(at), clients, ..Default::default() });
        assert_eq!((ready(100), ready(151)), (json!(true), json!(false)));
        assert_eq!(mip.answer(Some("one"), at + Duration::from_secs(151), vec![])["clients"], json!([]));
        mip.set(Reading { key: "one".into(), ready: true, error: Some("no".into()), since: Some(at), ..Default::default() });
        assert_eq!((ready(300), ready(400)), (json!(true), json!(false))); // an error is there until the next try
    }

    #[test]
    fn who_uses_openxclient_is_in_the_list_whatever_milestone_says() {
        let ours = || ours_of(vec![("Bert".into(), Some("192.0.2.7".into())), ("anna".into(), None), ("Bert".into(), Some("192.0.2.7".into())), ("Bert".into(), Some("192.0.2.8".into()))]);
        let rows = |said: &Value| said["clients"].as_array().unwrap().iter().map(|c| format!("{}|{}|{}|{}", c["name"].as_str().unwrap_or("-"), c["kind"].as_str().unwrap(), c["address"].as_str().unwrap_or("-"), c["count"])).collect::<Vec<_>>();
        let mip = Mip::default();
        let now = Instant::now();
        let alone = mip.answer(Some("one"), now, ours());
        assert_eq!((alone["ready"].clone(), rows(&alone)), (json!(false), vec!["anna|OpenXClient|-|1".to_string(), "Bert|OpenXClient|192.0.2.7|2".into(), "Bert|OpenXClient|192.0.2.8|1".into()]));
        let clients = clients_of(&json!({ "clients": [entry("bert  (192.0.2.7)", "SmartClient", "a"), entry("Unknown OAuth user", "SmartClient", "b")] }));
        mip.set(Reading { key: "one".into(), ready: true, since: Some(now), clients, ..Default::default() });
        assert_eq!(rows(&mip.answer(Some("one"), now, ours())), ["anna|OpenXClient|-|1", "Bert|OpenXClient|192.0.2.7|2", "Bert|OpenXClient|192.0.2.8|1", "bert|Smart Client|192.0.2.7|1", "-|Smart Client|-|1"]);
        mip.set(Reading { key: "one".into(), ready: true, error: Some("no".into()), since: Some(now), ..Default::default() });
        let failed = mip.answer(Some("one"), now, ours());
        assert_eq!((failed["error"].clone(), rows(&failed).len()), (json!("no"), 3));
    }

    #[test]
    fn the_list_of_another_connection_is_not_shown() {
        let mip = Mip::default();
        let clients = clients_of(&json!({ "clients": [entry("anna", "SmartClient", "a")] }));
        mip.set(Reading { key: "one".into(), ready: true, error: None, at: None, since: Some(Instant::now()), clients });
        let now = Instant::now();
        assert_eq!((mip.answer(Some("one"), now, vec![])["clients"][0]["name"].clone(), mip.answer(Some("two"), now, vec![])["ready"].clone(), mip.answer(None, now, vec![])["clients"].clone()), (json!("anna"), json!(false), json!([])));
    }
}

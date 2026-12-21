//! What Milestone offers only through its .NET library (MIP SDK), through the sub service `openxclient-mip.exe`
//! (`services\mip`, 2.10). For now one thing: who is connected to the Event Server (`GET /api/status/online`,
//! administrators only, 6.20).
//!
//! The sub service is started when somebody looks and ended when nobody did for ten minutes, when the connection changes and
//! at the stop. It gets the access token of the service account, never the login, and a new one before the old one ends. While
//! somebody looks (a request in the last 90 s) the list is read every minute, and soon after Milestone says that it changed.
//!
//! What is kept: the last list, for everybody, while it is looked at. Names never go into the log.

use std::collections::VecDeque;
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
/// Entries of our own that Milestone may still list after they ended.
const OWN_AT_MOST: usize = 64;

/// One line of the list: what has the same name, kind and address is one with a count.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Client {
    /// None where Milestone does not know it (who came with a token of the identity server).
    pub name: Option<String>,
    pub kind: String,
    pub address: Option<String>,
    pub count: usize,
    pub person: bool,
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

/// The people first, then the rest, each by name. `own`: the endpoints of this service.
fn clients_of(list: &Value, own: &VecDeque<String>) -> Vec<Client> {
    let mut all: Vec<Client> = vec![];
    for entry in list["clients"].as_array().into_iter().flatten() {
        if entry["endpoint"].as_str().is_some_and(|e| own.iter().any(|o| o.eq_ignore_ascii_case(e))) {
            continue;
        }
        let (name, address) = name_and_address(entry["name"].as_str().unwrap_or_default());
        let (kind, person) = match entry["type"].as_str().unwrap_or_default() {
            "SmartClient" => ("Smart Client", true),
            "Administration" => ("Management Client", true),
            "ManagementServer" => ("Management server", false),
            "Service" => ("Service", false),
            "Standalone" => ("Integration", false),
            "" => ("Unknown", false),
            other => (other, false),
        };
        match all.iter_mut().find(|c| c.name == name && c.kind == kind && c.address == address) {
            Some(same) => same.count += 1,
            None => all.push(Client { name, kind: kind.to_string(), address, count: 1, person }),
        }
    }
    let low = |c: &Client| c.name.as_ref().map(|n| n.to_lowercase());
    all.sort_by(|a, b| b.person.cmp(&a.person).then_with(|| low(a).is_none().cmp(&low(b).is_none())).then_with(|| low(a).cmp(&low(b))).then_with(|| (&a.kind, &a.address).cmp(&(&b.kind, &b.address))));
    all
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

#[derive(Default)]
struct Reading {
    /// The connection it is of.
    key: String,
    ready: bool,
    error: Option<String>,
    at: Option<String>,
    clients: Vec<Client>,
}

#[derive(Default)]
pub struct Mip {
    asked: Mutex<Option<Instant>>,
    wake: Notify,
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

    fn looked_at_within(&self, time: Duration) -> bool {
        self.asked.lock().unwrap_or_else(|e| e.into_inner()).is_some_and(|at| at.elapsed() <= time)
    }

    fn set(&self, reading: Reading) {
        *self.reading.lock().unwrap_or_else(|e| e.into_inner()) = reading;
    }

    /// What `GET /api/status/online` answers for the connection `key`.
    fn answer(&self, key: Option<&str>) -> Value {
        let r = self.reading.lock().unwrap_or_else(|e| e.into_inner());
        if key != Some(r.key.as_str()) {
            return json!({ "ready": false, "error": null, "at": null, "clients": [], "more": 0 });
        }
        json!({ "ready": r.ready, "error": r.error, "at": r.at, "clients": &r.clients[..r.clients.len().min(ROWS_AT_MOST)], "more": r.clients.len().saturating_sub(ROWS_AT_MOST) })
    }

    /// For the server report: how it is, in numbers; and the names, so that the report can take them out.
    pub fn figures(&self) -> (Value, Vec<String>) {
        let r = self.reading.lock().unwrap_or_else(|e| e.into_inner());
        let figures = json!({ "running": self.running.load(Ordering::SeqCst), "at": r.at, "error": r.error, "people": r.clients.iter().filter(|c| c.person).count(), "others": r.clients.iter().filter(|c| !c.person).count() });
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

/// Started, signed in and registered for the messages it needs.
async fn start(app: &AppState, key: &str, own: &mut VecDeque<String>) -> Result<Held, String> {
    let program = program("mip", "openxclient-mip.exe").ok_or("The part of OpenXClient that asks for it is missing: run the installer again to repair the installation.")?;
    let settings = app.conn.settings().ok_or("OpenXClient is not connected to Milestone.")?;
    let token = app.conn.need().map_err(|e| e.message)?.token(false).await.map_err(|e| e.message)?;
    let mut sub = Sub::start(&program, PART, env!("CARGO_PKG_VERSION")).await.map_err(|e| format!("The part of OpenXClient that asks for it does not run. {e}"))?;
    let started = Instant::now();
    let connected = sub.ask("connect", json!({ "server": settings.server_url.trim(), "token": token, "untrusted": settings.accept_invalid_certificates }), CONNECT_WITHIN).await.map_err(|e| sentence(&e))?;
    crate::info!("sub service signed in ms={}", started.elapsed().as_millis());
    if let Some(me) = connected["me"].as_str() {
        own.push_front(me.to_string());
        own.truncate(OWN_AT_MOST);
    }
    Ok(Held { sub, key: key.to_string(), token })
}

/// The library cannot renew its token: it gets ours whenever we have a new one.
async fn renew(app: &AppState, held: &mut Held) -> Result<(), String> {
    let token = app.conn.need().map_err(|e| e.message)?.token(false).await.map_err(|e| e.message)?;
    if token != held.token {
        held.sub.ask("token", json!({ "token": token }), ASK_WITHIN).await.map_err(|e| sentence(&e))?;
        held.token = token;
        crate::debug!("sub service has a new token");
    }
    Ok(())
}

/// Keeps the sub service as it is needed: started when `look`, with a token that holds, and the list when `look`.
async fn work(app: &AppState, held: &mut Option<Held>, key: &str, look: bool, own: &mut VecDeque<String>) -> Result<Option<Vec<Client>>, String> {
    if held.is_none() {
        if !look {
            return Ok(None);
        }
        app.mip.set_running(true);
        *held = Some(start(app, key, own).await?);
    }
    let Some(held) = held else { return Ok(None) };
    renew(app, held).await?;
    if !look {
        return Ok(None);
    }
    let list = held.sub.ask("online.list", json!({}), ASK_WITHIN).await.map_err(|e| sentence(&e))?;
    Ok(Some(clients_of(&list, own)))
}

/// Runs for as long as the service does.
pub async fn run(app: std::sync::Arc<AppState>) {
    let mip = &app.mip;
    let mut held: Option<Held> = None;
    let mut own: VecDeque<String> = VecDeque::new();
    let mut failures = 0;
    let mut read_at: Option<Instant> = None; // the last list
    let mut due = Instant::now(); // the next one
    loop {
        let key = key_of(&app);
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
            (failures, due) = (0, Instant::now());
            if mip.stopping.load(Ordering::SeqCst) {
                return;
            }
        }
        let now = Instant::now();
        let look = mip.looked_at_within(WATCHED_FOR) && now >= due;
        if let Some(key) = key.as_ref().filter(|_| look || held.is_some()) {
            let done = tokio::select! {
                done = work(&app, &mut held, key, look, &mut own) => done,
                _ = mip.stop.notified() => continue,
            };
            match done {
                Ok(None) => {}
                Ok(Some(clients)) => {
                    crate::log::recovered(PART, "online", "who is connected");
                    mip.set(Reading { key: key.clone(), ready: true, error: None, at: Some(chrono::Utc::now().to_rfc3339()), clients });
                    failures = 0;
                    read_at = Some(Instant::now());
                    due = Instant::now() + EVERY;
                }
                Err(e) => {
                    // Whatever went wrong, the next try starts from nothing.
                    if let Some(h) = held.take() {
                        h.sub.stop(END_WITHIN, "it failed").await;
                    }
                    mip.set_running(false);
                    failures += 1;
                    due = Instant::now() + rest_after(failures);
                    crate::log::trouble(PART, "online", &format!("who is connected could not be read {}", crate::log::kv("said", &e)));
                    mip.set(Reading { key: key.clone(), ready: true, error: Some(e), ..Default::default() });
                }
            }
        }
        // Not looked at: with a sub service its token is seen to every minute, without one there is nothing to do.
        let now = Instant::now();
        let next = if mip.looked_at_within(WATCHED_FOR) { Some(due.max(now)) } else if held.is_some() { Some(now + EVERY) } else { None };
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
            _ = rest => {}
            said = said => match said {
                Some(what) if what == "online.changed" => due = due.min(read_at.map_or(now, |at| at + CHANGED_EVERY)),
                Some(_) => {}
                None => {
                    // It ended by itself: started again when somebody looks, soon at first.
                    held = None;
                    mip.set_running(false);
                    failures += 1;
                    due = Instant::now() + rest_after(failures);
                    crate::log::trouble(PART, "online", "the sub service ended by itself");
                }
            },
        }
    }
}

/// `GET /api/status/online`: who is connected; asking counts as looking for 90 seconds.
pub async fn get_online(State(app): State<std::sync::Arc<AppState>>, Extension(_me): Extension<Me>) -> Json<Value> {
    app.mip.touch();
    Json(app.mip.answer(key_of(&app).as_deref()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str, kind: &str, endpoint: &str) -> Value {
        json!({ "name": name, "type": kind, "endpoint": endpoint })
    }

    #[test]
    fn the_list_has_people_first_and_not_ourselves() {
        let list = json!({ "clients": [
            entry("network service  (192.0.2.10)", "Standalone", "a1"),
            entry("NT AUTHORITY\\NETWORK SERVICE  (127.0.0.1 (EventServer in-process))", "Service", "a2"),
            entry("network service  (192.0.2.10)", "Standalone", "a3"),
            entry("Unknown OAuth user  (fe80::1%23)", "Standalone", "OWN"),
            entry("Unknown OAuth user  (2001:db8::7%23)", "Standalone", "a4"),
            entry("VMS\\Zoe (night)  (192.0.2.12)", "SmartClient", "a5"),
            entry("anna", "Administration", "a6"),
            json!({ "name": null, "type": null, "endpoint": null }),
        ] });
        let rows: Vec<String> = clients_of(&list, &VecDeque::from(["own".to_string()])).iter().map(|c| format!("{}|{}|{}|{}|{}", c.name.as_deref().unwrap_or("-"), c.kind, c.address.as_deref().unwrap_or("-"), c.count, c.person)).collect();
        assert_eq!(rows, ["anna|Management Client|-|1|true", "VMS\\Zoe (night)|Smart Client|192.0.2.12|1|true", "network service|Integration|192.0.2.10|2|false", "NT AUTHORITY\\NETWORK SERVICE|Service|127.0.0.1|1|false", "-|Integration|2001:db8::7|1|false", "-|Unknown|-|1|false"]);
        assert!(clients_of(&json!({}), &VecDeque::new()).is_empty());
    }

    #[test]
    fn a_failure_waits_longer_each_time_but_not_for_ever() {
        assert_eq!([1, 2, 3, 6, 7, 1000].map(|n| rest_after(n).as_secs()), [5, 10, 20, 160, 300, 300]);
    }

    #[test]
    fn the_list_of_another_connection_is_not_shown() {
        let mip = Mip::default();
        let clients = clients_of(&json!({ "clients": [entry("anna", "SmartClient", "a")] }), &VecDeque::new());
        mip.set(Reading { key: "one".into(), ready: true, error: None, at: None, clients });
        assert_eq!((mip.answer(Some("one"))["clients"][0]["name"].clone(), mip.answer(Some("two"))["ready"].clone(), mip.answer(None)["clients"].clone()), (json!("anna"), json!(false), json!([])));
    }
}

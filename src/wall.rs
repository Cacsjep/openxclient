//! XVideo-Wall: entries of OpenXClient's own ("when this event happens, show that to these
//! users"), the sockets of the pages that follow them (`/api/wall`), and the events socket of the
//! management server they listen to (events.rs).
//!
//! An entry names an event type of Milestone (and, if it wants, the sources it must come from),
//! users and user groups, and what their Viewing mode then shows: a view of XProtect,
//! cameras (into a cell of what is shown, if it wants), nothing, or what was shown before. The
//! service listens with its own login, one events socket for the management server, and only
//! while an entry is on and one of its users has a Viewing mode open. What a page then shows it
//! reads with the user's own login, as always: the wall adds no right.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use chrono::{DateTime, Utc};
use futures::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::events::{BackOff, Came, Event, Socket};
use crate::live::{self, Allowed, Browser, GOING_AWAY, STOPPING};
use crate::milestone::Milestone;
use crate::store::Store;
use crate::sync::Conn;

/// At most this many entries, links of sources, targets and cameras of one entry.
pub const ENTRIES_AT_MOST: usize = 200;
pub const SOURCES_AT_MOST: usize = 64;
pub const TARGETS_AT_MOST: usize = 500;
pub const CAMERAS_AT_MOST: usize = 16;
/// "For": from 5 s to a day.
pub const FOR_LEAST: u32 = 5;
pub const FOR_MOST: u32 = 86_400;
/// Wall sockets one user may hold (tabs and browsers together).
pub const SOCKETS_PER_USER: usize = 8;
/// An entry fires at most once in this time; what comes meanwhile is the same burst (motion).
const ONCE_PER: Duration = Duration::from_secs(2);
/// The session and the rights of an open wall socket are asked again this often.
const RECHECK: Duration = Duration::from_secs(20);
/// How often an open events socket looks whether the connection is still the one it was opened
/// with, and whether the device groups are due.
const LOOK_EVERY: Duration = Duration::from_millis(if cfg!(test) { 100 } else { 15_000 });
/// What is resolved of device groups that entries name as sources is read again this often,
/// and after a reading that failed this much later.
const GROUPS_FOR: Duration = Duration::from_secs(300);
const GROUPS_RETRY: Duration = Duration::from_secs(30);
/// The waits after a failed connection: 1, 2, 4 … 60 s.
const BACK_OFF_MOST: Duration = Duration::from_secs(60);
/// Event ids remembered, so an event a resumed session sends again is not taken twice.
const SEEN_KEPT: usize = 512;

/// What a link names: `{type, id}` as Milestone writes it; no id is "all of this kind".
#[derive(Clone, Debug, Serialize, Deserialize, Default, PartialEq)]
pub struct Link {
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct When {
    /// The event group the event was chosen in (the page's tree), as the rule look-ahead names it.
    pub group: String,
    /// The id of the event type, in small letters.
    pub event: String,
    /// Empty: from any source.
    pub sources: Vec<Link>,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Who {
    /// SIDs of Milestone users.
    pub users: Vec<String>,
    /// OpenXClient's user groups.
    pub groups: Vec<Uuid>,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Show {
    /// "xview" (a view of XProtect), "cameras", "blank" or "back". An entry of an earlier version
    /// may hold "view", an own view: they are gone, so it shows that, and it is not saved again so.
    pub kind: String,
    /// The id of the view.
    pub id: String,
    pub cameras: Vec<String>,
    /// Cameras into this cell (from 1) of what is shown, else a grid of their own.
    pub cell: Option<u32>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Entry {
    pub id: Uuid,
    pub name: String,
    pub enabled: bool,
    pub when: When,
    pub who: Who,
    pub show: Show,
    /// Seconds the wall shows it, then what was shown before is back; none: until something else.
    #[serde(rename = "for")]
    pub for_s: Option<u32>,
    pub modified: DateTime<Utc>,
}

impl Default for Entry {
    fn default() -> Self {
        Entry { id: Uuid::new_v4(), name: String::new(), enabled: true, when: When::default(), who: Who::default(), show: Show::default(), for_s: None, modified: Utc::now() }
    }
}

/// The kinds a source may be of: what Milestone offers as sources of a rule's event.
pub const SOURCE_KINDS: &[&str] = &[
    "cameras", "microphones", "speakers", "metadata", "inputEvents", "outputs", "hardware", "recordingServers", "sites", "userDefinedEvents", "genericEvents", "analyticsEvents",
    "externals", "cameraGroups", "microphoneGroups", "speakerGroups", "metadataGroups", "inputEventGroups", "outputGroups",
];
const KINDS_OF_SHOW: &[&str] = &["xview", "cameras", "blank", "back"];

pub(crate) fn guid(text: &str) -> bool {
    Uuid::parse_str(text.trim()).is_ok()
}

/// A SID or the like: letters, digits and "-", as Milestone writes them.
pub(crate) fn sid_like(text: &str) -> bool {
    !text.is_empty() && text.len() <= 200 && text.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

// The checks of an entry's parts, which a rule of XRules (xrules.rs) holds too; `what` is the word
// for who holds the part, one that takes "an". `may_be_unchosen`: a draft may still lack what is
// chosen from a list, what is there is checked all the same.

impl When {
    pub(crate) fn tidy_and_check(&mut self, what: &str, may_be_unchosen: bool) -> Result<(), String> {
        self.event = self.event.trim().to_lowercase();
        if !(may_be_unchosen && self.event.is_empty()) && !guid(&self.event) {
            return Err("Choose the event.".into());
        }
        if self.group.chars().count() > 100 || self.group.chars().any(char::is_control) {
            return Err("The event group is not valid.".into());
        }
        if self.sources.len() > SOURCES_AT_MOST {
            return Err(format!("An {what} names at most {SOURCES_AT_MOST} sources."));
        }
        for s in &mut self.sources {
            if !SOURCE_KINDS.contains(&s.kind.as_str()) {
                return Err(format!("{} cannot be a source here.", s.kind.chars().take(40).collect::<String>()));
            }
            if let Some(id) = &s.id {
                if !guid(id) {
                    return Err("A source is not valid.".into());
                }
                s.id = Some(id.trim().to_lowercase());
            }
        }
        self.sources.dedup();
        Ok(())
    }
}

impl Who {
    pub(crate) fn tidy_and_check(&mut self, what: &str, may_be_unchosen: bool) -> Result<(), String> {
        self.users = self.users.iter().map(|u| u.trim().to_uppercase()).collect();
        self.users.sort();
        self.users.dedup();
        self.groups.sort();
        self.groups.dedup();
        if self.users.iter().any(|u| !sid_like(u)) {
            return Err(format!("A user of this {what} is not valid."));
        }
        if !may_be_unchosen && self.users.is_empty() && self.groups.is_empty() {
            return Err("Choose who sees it: users or user groups.".into());
        }
        if self.users.len() + self.groups.len() > TARGETS_AT_MOST {
            return Err(format!("An {what} names at most {TARGETS_AT_MOST} users and user groups."));
        }
        Ok(())
    }
}

impl Show {
    pub(crate) fn tidy_and_check(&mut self, what: &str, may_be_unchosen: bool) -> Result<(), String> {
        if self.kind == "view" {
            return Err(format!("The own view this {what} showed is gone. Choose what it shows."));
        }
        if !(may_be_unchosen && self.kind.is_empty()) && !KINDS_OF_SHOW.contains(&self.kind.as_str()) {
            return Err("Choose what it shows.".into());
        }
        self.id = self.id.trim().to_lowercase();
        self.cameras = self.cameras.iter().map(|c| c.trim().to_lowercase()).collect();
        match self.kind.as_str() {
            "xview" if !(may_be_unchosen && self.id.is_empty()) && !guid(&self.id) => return Err("Choose the view.".into()),
            "xview" => { self.cameras.clear(); self.cell = None; }
            "cameras" => {
                self.id.clear();
                if !may_be_unchosen && self.cameras.is_empty() {
                    return Err("Choose at least one camera.".into());
                }
                if self.cameras.len() > CAMERAS_AT_MOST {
                    return Err(format!("An {what} shows at most {CAMERAS_AT_MOST} cameras."));
                }
                if self.cameras.iter().any(|c| !guid(c)) {
                    return Err("A camera is not valid.".into());
                }
                if self.cell.is_some_and(|c| !(1..=64).contains(&c)) {
                    return Err("The cell is a number from 1 to 64.".into());
                }
            }
            _ => { self.id.clear(); self.cameras.clear(); self.cell = None; }
        }
        Ok(())
    }
}

/// "For" of what is shown: "back" has no time of its own.
pub(crate) fn tidy_for(show: &Show, for_s: &mut Option<u32>) -> Result<(), String> {
    if show.kind == "back" {
        *for_s = None;
    }
    if for_s.is_some_and(|f| !(FOR_LEAST..=FOR_MOST).contains(&f)) {
        return Err(format!("“For” is from {FOR_LEAST} seconds to a day."));
    }
    Ok(())
}

impl Entry {
    /// What is wrong with an entry as the page sent it, as a sentence; ids are made small.
    pub fn tidy_and_check(&mut self) -> Result<(), String> {
        self.name = self.name.trim().to_string();
        if self.name.is_empty() {
            return Err("A name is needed.".into());
        }
        if self.name.chars().count() > 200 || self.name.chars().any(char::is_control) {
            return Err("The name is at most 200 characters, on one line.".into());
        }
        self.when.tidy_and_check("entry", false)?;
        self.who.tidy_and_check("entry", false)?;
        self.show.tidy_and_check("entry", false)?;
        tidy_for(&self.show, &mut self.for_s)
    }

    /// The SIDs (in capitals) of who sees it: its users and the members of its user groups.
    pub fn targets(&self, groups: &[crate::models::UserGroup]) -> HashSet<String> {
        let mut out: HashSet<String> = self.who.users.iter().map(|u| u.to_uppercase()).collect();
        for g in groups.iter().filter(|g| self.who.groups.contains(&g.id)) {
            out.extend(g.members.iter().map(|m| m.sid.to_uppercase()));
        }
        out
    }

    /// Whether `event` is what this entry waits for. `members` are the devices of the device
    /// groups its sources name, by group id (all in small letters).
    pub fn matches(&self, event: &Event, members: &HashMap<String, HashSet<String>>) -> bool {
        if !self.enabled || event.kind != self.when.event {
            return false;
        }
        if self.when.sources.is_empty() {
            return true;
        }
        let (kind, id) = event.source.split_once('/').unwrap_or((event.source.as_str(), ""));
        self.when.sources.iter().any(|s| match (&s.id, s.kind.as_str()) {
            // "external": the source of a user-defined event in a rule; the event itself is the type.
            (_, "externals") => true,
            (None, k) => k == kind,
            (Some(sid), k) if k == kind => sid == id,
            (Some(group), k) if k.ends_with("Groups") => {
                // The built-in "All cameras" and the like stand for every device of their kind.
                let all = ALL_GROUPS.iter().any(|(g, of)| g == group && *of == kind);
                all || (group_of(k) == Some(kind) && members.get(group).is_some_and(|m| m.contains(id)))
            }
            _ => false,
        })
    }
}

/// The built-in groups "All cameras" and the like, with the kind of their devices (the same ids in
/// every system, measured on 2026 R2: see `ALL_GROUPS` in fields.js).
const ALL_GROUPS: &[(&str, &str)] = &[
    ("0e1b0ad3-f67c-4d5f-b792-4bd6c3cf52f8", "cameras"),
    ("76d123cb-1e0e-4a2a-bdd5-e4b4b2894614", "microphones"),
    ("d92e5c68-f712-49d7-a99d-f88256645d5a", "speakers"),
    ("875b442c-9e07-4359-8a70-4b64f21e356e", "metadata"),
];

/// The kind of device a kind of device group holds.
fn group_of(kind: &str) -> Option<&'static str> {
    Some(match kind {
        "cameraGroups" => "cameras",
        "microphoneGroups" => "microphones",
        "speakerGroups" => "speakers",
        "metadataGroups" => "metadata",
        "inputEventGroups" => "inputEvents",
        "outputGroups" => "outputs",
        _ => return None,
    })
}

/// What a page is told when an entry fires (or is shown now): the entry and why.
#[derive(Clone, Debug)]
pub struct Fired {
    pub entry: Entry,
    /// "event" or "now" (an administrator pressed "Show now").
    pub why: &'static str,
}

/// Fits a firing to the user of one socket: the cameras the user may not see are left out of
/// their cell. Given by the route, which knows the user (`Me::sees`).
pub type Shape = Arc<dyn Fn(Fired) -> live::Asking<Value> + Send + Sync>;

/// One open page.
struct Page {
    sid: String,
    viewing: Arc<AtomicBool>,
    to: tokio::sync::mpsc::Sender<Fired>,
}

/// How the events socket is, for the log and the server report.
#[derive(Default)]
struct Listening {
    open: bool,
    events: u64,
    matched: u64,
    since: Option<Instant>,
}

/// What is known of the events sockets before, for the next one.
#[derive(Default)]
struct Past {
    /// The management server all of this belongs to.
    server: String,
    session: String,
    subscription: String,
    last_event: String,
    /// When the last one ended, and whether it was still listened for then (a break that loses events).
    closed: Option<Instant>,
    listened_for: bool,
    seen: VecDeque<String>,
    /// The members of the device groups `named`, by group id, and when they are read again.
    members: HashMap<String, HashSet<String>>,
    named: Vec<Link>,
    resolve_at: Option<Instant>,
}

/// How an events socket ended.
#[derive(Clone, Copy, PartialEq)]
enum End {
    Stopping,
    NothingToListenFor,
    Closed,
}

pub struct Wall {
    store: Arc<Store>,
    conn: Arc<Conn>,
    pages: Mutex<HashMap<u64, Page>>,
    number: AtomicU64,
    /// Something changed that decides whether to listen and to what: entries, pages, a mode.
    changed: tokio::sync::Notify,
    fired: Mutex<HashMap<Uuid, Instant>>,
    sockets: live::Sockets,
    listening: Mutex<Listening>,
    /// Tests put the address of a stand-in events socket here.
    at: Mutex<Option<String>>,
    /// How often an open page socket is pinged and its session asked about (`RECHECK`; tests make it short).
    every: Mutex<Duration>,
}

impl Wall {
    pub fn new(store: Arc<Store>, conn: Arc<Conn>) -> Arc<Wall> {
        Arc::new(Wall { store, conn, pages: Mutex::new(HashMap::new()), number: AtomicU64::new(0), changed: tokio::sync::Notify::new(), fired: Mutex::new(HashMap::new()), sockets: live::Sockets::default(), listening: Mutex::new(Listening::default()), at: Mutex::new(None), every: Mutex::new(RECHECK) })
    }

    #[cfg(test)]
    pub(crate) fn listen_at(&self, address: &str) {
        *self.at.lock().unwrap() = Some(address.to_string());
    }

    /// The entries were changed: what is listened to is worked out again.
    pub fn entries_changed(&self) {
        self.changed.notify_one();
    }

    /// Open wall sockets and whether the events socket is open, for the log and the server report.
    pub fn figures(&self) -> Value {
        let pages = self.pages.lock().unwrap();
        let l = self.listening.lock().unwrap();
        json!({ "pages": pages.len(), "viewing": pages.values().filter(|p| p.viewing.load(Ordering::Relaxed)).count(), "listening": l.open, "events": l.events, "matched": l.matched, "openS": l.since.map(|s| s.elapsed().as_secs()) })
    }

    /// Tells every page of the entry's users; an administrator's "Show now" (`now`) is not held
    /// back by `ONCE_PER`. Answers how many pages were told.
    pub fn fire(&self, entry: &Entry, now: bool) -> usize {
        if !now {
            let mut fired = self.fired.lock().unwrap();
            let at = Instant::now();
            fired.retain(|_, t| at.saturating_duration_since(*t) < ONCE_PER);
            if fired.contains_key(&entry.id) {
                return 0;
            }
            fired.insert(entry.id, at);
        }
        let targets = entry.targets(&self.store.groups());
        let pages = self.pages.lock().unwrap();
        pages.values().filter(|p| targets.contains(&p.sid)).filter(|p| p.to.try_send(Fired { entry: entry.clone(), why: if now { "now" } else { "event" } }).is_ok()).count()
    }

    /// The enabled entries one of whose users has a Viewing mode open: only for these is listened.
    fn watched(&self) -> Vec<Entry> {
        let viewing: HashSet<String> = self.pages.lock().unwrap().values().filter(|p| p.viewing.load(Ordering::Relaxed)).map(|p| p.sid.clone()).collect();
        if viewing.is_empty() {
            return vec![];
        }
        let groups = self.store.groups();
        self.store.walls().into_iter().filter(|e| e.enabled && e.targets(&groups).iter().any(|t| viewing.contains(t))).collect()
    }

    /// For the stop of the service: every wall socket ends (code 1001). Answers how many are left.
    pub async fn close_all(&self, limit: Duration) -> usize {
        let left = self.sockets.close_all("wall", limit, None).await;
        self.changed.notify_one();
        left
    }

    /// The listening: runs as long as the service, opening the events socket only while there
    /// is something to listen for, and closing it when there is not.
    pub async fn run(self: Arc<Self>) {
        let mut door = self.sockets.enter();
        let mut past = Past::default();
        let mut back_off = BackOff::new(BACK_OFF_MOST);
        loop {
            let entries = self.watched();
            let (Some(client), false) = (self.conn.client(), entries.is_empty()) else {
                tokio::select! {
                    _ = self.changed.notified() => {}
                    _ = tokio::time::sleep(Duration::from_secs(30)) => {}
                    _ = door.stopping() => return,
                }
                continue;
            };
            let started = Instant::now();
            let wait = match self.listen(&client, entries, &mut past, &mut door).await {
                Ok(End::Stopping) => return,
                // A page that came and went: the next one does not wait for it.
                Ok(End::NothingToListenFor) => Duration::ZERO,
                Ok(End::Closed) => back_off.after(started.elapsed()),
                Err(e) => {
                    let wait = back_off.after(Duration::ZERO);
                    crate::log::trouble("wall", "events", &format!("the events socket of the management server {e} retry_s={}", wait.as_secs()));
                    wait
                }
            };
            tokio::select! { _ = tokio::time::sleep(wait) => {}, _ = door.stopping() => return }
        }
    }

    /// One events socket, from its opening to its end. An error: it could not be opened.
    async fn listen(&self, client: &Arc<Milestone>, mut entries: Vec<Entry>, past: &mut Past, door: &mut live::Door) -> Result<End, String> {
        let started = Instant::now();
        if past.server != client.base() {
            *past = Past { server: client.base().to_string(), ..Past::default() };
        }
        let accept = self.conn.settings().is_some_and(|s| s.accept_invalid_certificates);
        let at = self.at.lock().unwrap().clone();
        let mut types = types_of(&entries);
        let opening = async {
            let (mut socket, renew_at) = crate::events::connect(client, accept, at).await.map_err(|e| format!("could not be opened {}", crate::log::kv("said", &e.message)))?;
            // A break shorter than Milestone keeps a session for (30 s) loses nothing: the session is taken up.
            let gap = past.closed.map(|at| at.elapsed());
            let (session, last) = if gap.is_some_and(|gap| gap < Duration::from_secs(30)) { (past.session.as_str(), past.last_event.as_str()) } else { ("", "") };
            let (id, resumed) = socket.start_session(session, last).await.map_err(|e| format!("took no session {}", crate::log::kv("said", &e)))?;
            if let Some(gap) = gap.filter(|_| !resumed && past.listened_for) {
                crate::warn!("events socket: the earlier session could not be taken up, events of the break are lost gap_s={}", gap.as_secs());
            }
            past.session = id;
            let subscription = match socket.subscribe(&types).await {
                Ok(s) => s,
                Err(e) => {
                    past.closed = Some(Instant::now());
                    return Err(format!("took no subscription {}", crate::log::kv("said", &e)));
                }
            };
            // A session taken up still has its subscription of before: without this they would add up.
            if resumed {
                drop_subscription(&mut socket, &past.subscription).await;
            }
            past.subscription = subscription;
            Ok((socket, renew_at, resumed))
        };
        let (mut socket, renew_at, resumed) = tokio::select! { opened = opening => opened?, _ = door.stopping() => return Ok(End::Stopping) };
        crate::log::recovered("wall", "events", "the events socket of the management server");
        crate::info!("events socket open resumed={resumed} event_types={} entries={} ms={}", types.len(), entries.len(), started.elapsed().as_millis());
        *self.listening.lock().unwrap() = Listening { open: true, since: Some(Instant::now()), ..Default::default() };
        let mut look = tokio::time::interval(LOOK_EVERY);
        let (end, reason) = loop {
            // Device groups that entries name as sources, resolved with the service's login.
            let named: Vec<Link> = entries.iter().flat_map(|e| e.when.sources.iter()).filter(|s| s.kind.ends_with("Groups") && s.id.is_some()).cloned().collect();
            if !named.is_empty() && (past.named != named || past.resolve_at.is_none_or(|at| Instant::now() >= at)) {
                let (read, whole) = tokio::select! { read = resolve_groups(client, &named) => read, _ = door.stopping() => break (End::Stopping, "the service is stopping".to_string()) };
                // A group that could not be read keeps the members it had.
                past.members.extend(read);
                past.members.retain(|id, _| named.iter().any(|l| l.id.as_ref() == Some(id)));
                past.resolve_at = Some(Instant::now() + if whole { GROUPS_FOR } else { GROUPS_RETRY });
                past.named = named;
            }
            tokio::select! {
                came = socket.next() => match came {
                    Came::Closed(why) => break (End::Closed, if why.is_empty() { "the management server closed it".to_string() } else { why }),
                    Came::Events(list) => {
                        for event in list {
                            if !event.id.is_empty() {
                                if past.seen.contains(&event.id) {
                                    continue;
                                }
                                past.seen.push_back(event.id.clone());
                                if past.seen.len() > SEEN_KEPT {
                                    past.seen.pop_front();
                                }
                                past.last_event = event.id.clone();
                            }
                            self.listening.lock().unwrap().events += 1;
                            self.take(&event, &entries, &past.members);
                        }
                    }
                },
                _ = self.changed.notified() => {
                    entries = self.watched();
                    if entries.is_empty() {
                        break (End::NothingToListenFor, "nothing to listen for".to_string());
                    }
                    let now = types_of(&entries);
                    if now != types {
                        match socket.subscribe(&now).await {
                            Ok(next) => {
                                drop_subscription(&mut socket, &past.subscription).await;
                                past.subscription = next;
                                types = now;
                                crate::info!("events socket subscribed anew event_types={}", types.len());
                            }
                            Err(e) => break (End::Closed, format!("no new subscription: {e}")),
                        }
                    }
                }
                // Also goes round for the device groups, which grow old while no event comes.
                _ = look.tick() => {
                    if !self.conn.client().is_some_and(|c| Arc::ptr_eq(&c, client)) {
                        break (End::Closed, "the connection to Milestone was changed".to_string());
                    }
                }
                _ = tokio::time::sleep_until(renew_at.into()) => break (End::Closed, "the token is due for renewal".to_string()),
                _ = door.stopping() => break (End::Stopping, "the service is stopping".to_string()),
            }
        };
        socket.close().await;
        past.closed = Some(Instant::now());
        past.listened_for = end == End::Closed;
        self.closed(&reason);
        Ok(end)
    }

    fn closed(&self, reason: &str) {
        let l = std::mem::take(&mut *self.listening.lock().unwrap());
        if l.open {
            crate::info!("events socket closed s={} events={} matched={} {}", l.since.map_or(0, |s| s.elapsed().as_secs()), l.events, l.matched, crate::log::kv("reason", reason));
        }
    }

    /// One event: every entry listened for that it matches fires, with one line each (a firing is
    /// no Activity entry).
    fn take(&self, event: &Event, entries: &[Entry], members: &HashMap<String, HashSet<String>>) {
        for entry in entries.iter().filter(|e| e.matches(event, members)) {
            let delivered = self.fire(entry, false);
            self.listening.lock().unwrap().matched += 1;
            let lag = DateTime::parse_from_rfc3339(&event.time).ok().map(|t| (Utc::now() - t.with_timezone(&Utc)).num_milliseconds());
            crate::info!("wall fired {} event={} {} id={} lag_ms={} delivered={delivered}", crate::log::kv("entry", &entry.name), event.kind, crate::log::kv("source", &event.source), event.id, lag.map_or("-".to_string(), |l| l.to_string()));
        }
    }

    // ---------- the sockets of the pages

    fn join(&self, sid: &str, user: &str, viewing: Arc<AtomicBool>) -> Result<(u64, tokio::sync::mpsc::Receiver<Fired>), String> {
        let mut pages = self.pages.lock().unwrap();
        if pages.values().filter(|p| p.sid == sid).count() >= SOCKETS_PER_USER {
            return Err(format!("At most {SOCKETS_PER_USER} pages of one user follow XVideo-Wall at once."));
        }
        let (to, from) = tokio::sync::mpsc::channel(16);
        let n = self.number.fetch_add(1, Ordering::Relaxed);
        pages.insert(n, Page { sid: sid.to_string(), viewing, to });
        drop(pages);
        crate::debug!("wall page joined {}", crate::log::kv("user", user));
        self.changed.notify_one();
        Ok((n, from))
    }

    fn leave(&self, n: u64) {
        self.pages.lock().unwrap().remove(&n);
        self.changed.notify_one();
    }
}

/// The event types the entries wait for, sorted, once each.
fn types_of(entries: &[Entry]) -> Vec<String> {
    let mut types: Vec<String> = entries.iter().map(|e| e.when.event.clone()).collect();
    types.sort();
    types.dedup();
    types
}

/// Ends a subscription that another one took the place of.
async fn drop_subscription(socket: &mut Socket, id: &str) {
    if let Err(e) = socket.unsubscribe(id).await {
        crate::debug!("events socket: the old subscription was not removed {}", crate::log::kv("said", &e));
    }
}

/// The devices in each named device group and in the groups below it, by group id, and whether
/// every kind of group could be read.
async fn resolve_groups(client: &Milestone, named: &[Link]) -> (HashMap<String, HashSet<String>>, bool) {
    let (mut out, mut whole) = (HashMap::new(), true);
    let mut kinds: Vec<&str> = named.iter().map(|l| l.kind.as_str()).collect();
    kinds.sort();
    kinds.dedup();
    for kind in kinds {
        let Some(devices) = group_of(kind) else { continue };
        let Ok(tree) = client.group_tree(kind, devices).await else {
            whole = false;
            continue;
        };
        for link in named.iter().filter(|l| l.kind == kind) {
            let Some(top) = &link.id else { continue };
            let (inside, all) = devices_below(&tree, top);
            if !all {
                crate::log::trouble("wall", &format!("groups {top}"), &format!("device group not followed to its end, what was found is used group={top} kind={kind} groups={} depth_at_most={GROUP_DEPTH} groups_at_most={GROUPS_WALKED}", tree.len()));
            }
            out.insert(top.clone(), inside);
        }
    }
    (out, whole)
}

/// How deep the groups below a device group are followed, and how many of them at most.
const GROUP_DEPTH: usize = 32;
const GROUPS_WALKED: usize = 10_000;

/// The devices in the group `top` and in the groups below it, and whether they were followed to their end. A group is
/// looked at once, so a group that is below itself (which Milestone should never say) ends the walk there; what lies
/// deeper than `GROUP_DEPTH` or beyond `GROUPS_WALKED` groups is left out, with what was found until then.
fn devices_below(tree: &[crate::milestone::GroupNode], top: &str) -> (HashSet<String>, bool) {
    let (mut inside, mut seen, mut all) = (HashSet::new(), HashSet::new(), true);
    let mut ids = vec![(top, 0usize)];
    while let Some((id, depth)) = ids.pop() {
        if !seen.insert(id) {
            all = false;
            continue;
        }
        if seen.len() > GROUPS_WALKED {
            return (inside, false);
        }
        for g in tree.iter().filter(|g| g.id == id || g.parent == id) {
            if g.id == id {
                inside.extend(g.devices.iter().cloned());
            } else if depth < GROUP_DEPTH {
                ids.push((g.id.as_str(), depth + 1));
            } else {
                all = false;
            }
        }
    }
    (inside, all)
}

/// `GET /api/wall`: the socket a page holds while its user is signed in, to be told what an entry
/// shows. It only receives, but for the word of the page about its mode
/// (`{"type":"mode","viewing":true}`); no route lets anyone push to somebody else.
#[allow(clippy::too_many_arguments)] // what the route knows and the socket needs
pub fn upgrade(wall: Arc<Wall>, user: String, sid: String, headers: &HeaderMap, secure: bool, allowed: Allowed, shape: Shape, ws: WebSocketUpgrade) -> Response {
    let fail = |status: StatusCode, sentence: &str| (status, Json(json!({ "error": sentence }))).into_response();
    if !crate::api::same_origin(headers, None, secure) {
        return fail(StatusCode::FORBIDDEN, "This request did not come from the page of this service");
    }
    let viewing = Arc::new(AtomicBool::new(false));
    let (n, from) = match wall.join(&sid.to_uppercase(), &user, viewing.clone()) {
        Ok(x) => x,
        Err(said) => return fail(StatusCode::TOO_MANY_REQUESTS, &said),
    };
    let rid = crate::log::rid();
    let left = Leaving(wall.clone(), n);
    ws.max_message_size(1024).max_frame_size(1024).on_upgrade(move |socket| crate::log::with(rid, serve(wall, socket, user, viewing, from, allowed, shape, left)))
}

/// Takes the page off the list however its socket ends (also when the upgrade never happens).
struct Leaving(Arc<Wall>, u64);

impl Drop for Leaving {
    fn drop(&mut self) {
        self.0.leave(self.1);
    }
}

/// The close code that tells a page its session is over: it does not connect again.
const SIGNED_OUT: (u16, &str) = (4401, "signed out");

#[allow(clippy::too_many_arguments)] // what the route knows and the socket needs
async fn serve(wall: Arc<Wall>, socket: WebSocket, user: String, viewing: Arc<AtomicBool>, mut from: tokio::sync::mpsc::Receiver<Fired>, allowed: Allowed, shape: Shape, _left: Leaving) {
    let (sink, mut source) = socket.split();
    let mut page = Browser::new(sink, Duration::from_secs(10));
    let mut door = wall.sockets.enter();
    let started = Instant::now();
    crate::info!("wall socket open {}", crate::log::kv("user", &user));
    // As a live socket (`live::serve`): whether the user still may is asked beside the socket with every ping, never awaited
    // in its loop (Milestone can take a minute over it, and what an entry shows does not wait for that), and a page that
    // sent nothing for three pings, their answers neither, is let go.
    let every = *wall.every.lock().unwrap();
    let mut ping = tokio::time::interval_at(tokio::time::Instant::now() + every, every);
    let mut check = live::Recheck::new(allowed, every * 3);
    let mut heard = Instant::now();
    let reason = loop {
        tokio::select! {
            fired = from.recv() => {
                let Some(fired) = fired else { break "the service let go of it" };
                let word = shape(fired).await;
                if !page.say(word.to_string()).await {
                    break "the page did not take it";
                }
            }
            came = source.next() => match came {
                Some(Ok(Message::Text(text))) => {
                    heard = Instant::now();
                    let said: Value = serde_json::from_str(text.as_str()).unwrap_or(Value::Null);
                    if said["type"] == "mode" {
                        let now = said["viewing"].as_bool().unwrap_or(false);
                        if viewing.swap(now, Ordering::Relaxed) != now {
                            wall.changed.notify_one();
                        }
                    }
                }
                Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break "the page closed it",
                Some(Ok(_)) => heard = Instant::now(),
            },
            _ = ping.tick() => {
                // A page that went without a goodbye (a laptop that sleeps, another network) is only
                // found out by sending something; else it would keep its place among the user's eight.
                if heard.elapsed() > every * 3 {
                    break "the page no longer answers";
                }
                check.begin();
                if !page.ping().await {
                    break "the page is gone";
                }
            }
            still = check.answer() => {
                if !still {
                    page.close(Some(SIGNED_OUT), &mut source).await;
                    break "the session is over";
                }
            }
            _ = door.stopping() => {
                page.close(Some(GOING_AWAY), &mut source).await;
                break STOPPING;
            }
        }
    };
    crate::info!("wall socket closed {} s={} sent={} {}", crate::log::kv("user", &user), started.elapsed().as_secs(), page.sent, crate::log::kv("reason", reason));
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures::SinkExt;

    fn ev(kind: &str, source: &str) -> Event {
        Event { id: "1".into(), kind: kind.into(), source: source.into(), time: String::new() }
    }

    const MOTION: &str = "6eb95dd6-7ccc-4bce-99f8-af0d0b582d77";
    const CAM: &str = "11111111-2222-3333-4444-555555555555";

    fn entry(sources: Vec<Link>) -> Entry {
        Entry { name: "Door".into(), when: When { group: "DevicePredefined".into(), event: MOTION.into(), sources }, who: Who { users: vec!["S-1-2".into()], groups: vec![] }, show: Show { kind: "blank".into(), ..Default::default() }, ..Default::default() }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_page_socket_is_told_while_milestone_does_not_say_whether_its_user_still_may_and_is_let_go_when_it_no_longer_answers() {
        use tokio_tungstenite::tungstenite::Message as Sent;
        let store = crate::recorders::tests::temp_store("wall-socket");
        let wall = Wall::new(store.clone(), Arc::new(Conn::new(store.clone())));
        // A ping every 100 ms: a page may be silent for 300 ms.
        *wall.every.lock().unwrap() = Duration::from_millis(100);
        let mut e = entry(vec![]);
        store.try_save_wall(&mut e).unwrap();
        // What the question whether the user still may is answered with: never (0), no (1).
        let says = Arc::new(AtomicU64::new(0));
        let (hub, says_of) = (wall.clone(), says.clone());
        let route = move |headers: HeaderMap, ws: WebSocketUpgrade| {
            let (hub, says) = (hub.clone(), says_of.clone());
            async move {
                let allowed: Allowed = Arc::new(move || { let says = says.clone(); Box::pin(async move { if says.load(Ordering::SeqCst) == 0 { std::future::pending::<()>().await } false }) });
                upgrade(hub, "anna".into(), "S-1-2".into(), &headers, false, allowed, Arc::new(|fired| Box::pin(async move { json!({ "entry": fired.entry.name }) })), ws)
            }
        };
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let at = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, axum::Router::new().route("/wall", axum::routing::get(route))).await });
        let pages = || wall.pages.lock().unwrap().len();

        // Milestone never says whether the user still may: after several pings (each a question) what an entry shows still comes.
        let (mut ws, _) = tokio_tungstenite::connect_async(format!("ws://{at}/wall")).await.unwrap();
        let (mut pings, mut told) = (0, 0);
        let began = Instant::now();
        while told == 0 {
            assert!(began.elapsed() < Duration::from_secs(20), "pings {pings}");
            match tokio::time::timeout(Duration::from_secs(8), ws.next()).await {
                Ok(Some(Ok(Sent::Ping(_)))) => {
                    pings += 1;
                    if pings == 4 {
                        assert_eq!(wall.fire(&e, true), 1);
                    }
                }
                Ok(Some(Ok(Sent::Text(text)))) => {
                    assert_eq!(text.as_str(), json!({ "entry": "Door" }).to_string());
                    told += 1;
                }
                other => panic!("the socket ended after {pings} pings: {other:?}"),
            }
        }
        // It says no: the socket is closed with the code that tells the page not to come back.
        says.store(1, Ordering::SeqCst);
        let closed = loop {
            match tokio::time::timeout(Duration::from_secs(8), ws.next()).await {
                Ok(Some(Ok(Sent::Close(frame)))) => break frame.map(|f| u16::from(f.code)),
                Ok(Some(Ok(_))) => {}
                other => panic!("no close frame: {other:?}"),
            }
        };
        assert_eq!(closed, Some(SIGNED_OUT.0));
        drop(ws);
        for _ in 0..200 { if pages() == 0 { break; } tokio::time::sleep(Duration::from_millis(10)).await; }
        assert_eq!(pages(), 0);

        // A page that reads nothing answers no ping: it is let go, and its place among the user's is free again.
        says.store(0, Ordering::SeqCst);
        let (silent, _) = tokio_tungstenite::connect_async(format!("ws://{at}/wall")).await.unwrap();
        for _ in 0..100 { if pages() == 1 { break; } tokio::time::sleep(Duration::from_millis(10)).await; }
        assert_eq!(pages(), 1);
        for _ in 0..300 { if pages() == 0 { break; } tokio::time::sleep(Duration::from_millis(10)).await; }
        assert_eq!(pages(), 0, "a page that answers nothing keeps no place");
        drop(silent);
    }

    #[test]
    fn the_groups_below_a_device_group_are_followed_once_and_not_without_end() {
        let node = |id: &str, parent: &str, devices: &[&str]| crate::milestone::GroupNode { id: id.into(), name: id.into(), path: id.into(), parent: parent.into(), depth: 0, devices: devices.iter().map(|d| d.to_string()).collect() };
        let set = |ids: &[&str]| ids.iter().map(|d| d.to_string()).collect::<HashSet<String>>();
        // On a thread of its own, with a time limit: a walk that does not end fails the test, it does not hang it.
        let walk = |tree: Vec<crate::milestone::GroupNode>, top: &'static str| {
            let (tell, told) = std::sync::mpsc::channel();
            std::thread::spawn(move || tell.send(devices_below(&tree, top)));
            told.recv_timeout(Duration::from_secs(5)).expect("the walk ends")
        };
        // A tree as Milestone gives it: the group, what is below it, and nothing beside it.
        let tree = vec![node("a", "", &["c1"]), node("b", "a", &["c2", "c3"]), node("c", "b", &[]), node("d", "c", &["c4"]), node("other", "", &["c9"]), node("e", "other", &["c8"])];
        assert_eq!(walk(tree.clone(), "a"), (set(&["c1", "c2", "c3", "c4"]), true));
        assert_eq!(walk(tree.clone(), "c"), (set(&["c4"]), true));
        assert_eq!(walk(tree, "none"), (set(&[]), true));
        // A group that is below itself: what was found, and the word that it was cut short.
        assert_eq!(walk(vec![node("a", "b", &["c1"]), node("b", "a", &["c2"])], "a"), (set(&["c1", "c2"]), false));
        assert_eq!(walk(vec![node("a", "a", &["c1"])], "a"), (set(&["c1"]), true), "one that names itself as its own parent has nothing below it");
        // Deeper than the limit: the levels down to it.
        let deep: Vec<_> = (0..40).map(|n| node(&format!("g{n}"), &if n == 0 { String::new() } else { format!("g{}", n - 1) }, &[&format!("c{n}")])).collect();
        let (found, all) = walk(deep, "g0");
        assert_eq!((found.len(), found.contains("c32"), found.contains("c33"), all), (GROUP_DEPTH + 1, true, false, false));
        // More groups than are walked.
        let wide: Vec<_> = std::iter::once(node("top", "", &[])).chain((0..GROUPS_WALKED + 5).map(|n| node(&format!("g{n}"), "top", &[]))).collect();
        assert!(!walk(wide, "top").1);
    }

    #[test]
    fn an_entry_matches_its_event_from_the_sources_it_names() {
        let link = |kind: &str, id: Option<&str>| Link { kind: kind.into(), id: id.map(String::from) };
        let none = HashMap::new();
        // Any source.
        assert!(entry(vec![]).matches(&ev(MOTION, &format!("cameras/{CAM}")), &none));
        // Another event type: never.
        assert!(!entry(vec![]).matches(&ev("other", &format!("cameras/{CAM}")), &none));
        // One camera, all cameras, another camera.
        assert!(entry(vec![link("cameras", Some(CAM))]).matches(&ev(MOTION, &format!("cameras/{CAM}")), &none));
        assert!(entry(vec![link("cameras", None)]).matches(&ev(MOTION, &format!("cameras/{CAM}")), &none));
        assert!(!entry(vec![link("cameras", Some(CAM))]).matches(&ev(MOTION, "cameras/99999999-2222-3333-4444-555555555555"), &none));
        assert!(!entry(vec![link("microphones", None)]).matches(&ev(MOTION, &format!("cameras/{CAM}")), &none));
        // The built-in group "All cameras", and a device group with its members.
        assert!(entry(vec![link("cameraGroups", Some("0e1b0ad3-f67c-4d5f-b792-4bd6c3cf52f8"))]).matches(&ev(MOTION, &format!("cameras/{CAM}")), &none));
        let g = "aaaaaaaa-0000-0000-0000-000000000001";
        let members = HashMap::from([(g.to_string(), HashSet::from([CAM.to_string()]))]);
        assert!(entry(vec![link("cameraGroups", Some(g))]).matches(&ev(MOTION, &format!("cameras/{CAM}")), &members));
        assert!(!entry(vec![link("cameraGroups", Some(g))]).matches(&ev(MOTION, &format!("cameras/{CAM}")), &none));
        // "external" is the source a rule names for a user-defined event: any.
        assert!(entry(vec![link("externals", Some("e8bd6cee-1119-4296-ba91-e3803e2c591e"))]).matches(&ev(MOTION, "userDefinedEvents/x"), &none));
        // An entry that is off waits for nothing.
        let mut off = entry(vec![]);
        off.enabled = false;
        assert!(!off.matches(&ev(MOTION, &format!("cameras/{CAM}")), &none));
    }

    #[test]
    fn an_entry_is_checked_before_it_is_kept() {
        let mut e = entry(vec![]);
        e.when.event = MOTION.to_uppercase();
        e.who.users = vec!["s-1-2".into(), "S-1-2".into()];
        assert_eq!(e.tidy_and_check(), Ok(()));
        assert_eq!((e.when.event.as_str(), e.who.users.clone()), (MOTION, vec!["S-1-2".to_string()]));
        let wrong = |change: &dyn Fn(&mut Entry), said: &str| {
            let mut e = entry(vec![]);
            change(&mut e);
            assert_eq!(e.tidy_and_check(), Err(said.to_string()));
        };
        wrong(&|e| e.name = "  ".into(), "A name is needed.");
        wrong(&|e| e.when.event = "motion".into(), "Choose the event.");
        wrong(&|e| e.who = Who::default(), "Choose who sees it: users or user groups.");
        wrong(&|e| e.who.users = vec!["S-1; DROP".into()], "A user of this entry is not valid.");
        wrong(&|e| e.show.kind = "everything".into(), "Choose what it shows.");
        wrong(&|e| e.show = Show { kind: "xview".into(), id: "x".into(), ..Default::default() }, "Choose the view.");
        wrong(&|e| e.show = Show { kind: "view".into(), id: CAM.into(), ..Default::default() }, "The own view this entry showed is gone. Choose what it shows.");
        wrong(&|e| e.show = Show { kind: "cameras".into(), ..Default::default() }, "Choose at least one camera.");
        wrong(&|e| e.show = Show { kind: "cameras".into(), cameras: vec![CAM.into(); 17], ..Default::default() }, "An entry shows at most 16 cameras.");
        wrong(&|e| e.show = Show { kind: "cameras".into(), cameras: vec![CAM.into()], cell: Some(65), ..Default::default() }, "The cell is a number from 1 to 64.");
        wrong(&|e| e.for_s = Some(2), "“For” is from 5 seconds to a day.");
        wrong(&|e| e.when.sources = vec![Link { kind: "alarms".into(), id: None }], "alarms cannot be a source here.");
        // "Back" has no time of its own; a view drops cameras it was sent with.
        let mut back = entry(vec![]);
        back.show.kind = "back".into();
        back.for_s = Some(10);
        assert_eq!(back.tidy_and_check(), Ok(()));
        assert_eq!(back.for_s, None);
    }

    #[test]
    fn the_targets_are_the_users_and_the_members_of_the_user_groups() {
        let g = crate::models::UserGroup { name: "Night".into(), members: vec![crate::models::UserRef { sid: "s-1-9".into(), ..Default::default() }], ..Default::default() };
        let mut e = entry(vec![]);
        e.who.groups = vec![g.id];
        assert_eq!(e.targets(&[g]), HashSet::from(["S-1-2".to_string(), "S-1-9".to_string()]));
    }

    /// A stand-in of Milestone's events socket: answers the commands as 2026 R2 does and sends
    /// what the test hands it. Every command it got goes to `seen`.
    async fn events_stand_in() -> (String, tokio::sync::mpsc::UnboundedReceiver<Value>, tokio::sync::mpsc::UnboundedSender<String>) {
        use tokio_tungstenite::tungstenite::Message as M;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = format!("ws://{}/api/ws/events/v1", listener.local_addr().unwrap());
        let (seen, commands) = tokio::sync::mpsc::unbounded_channel::<Value>();
        let (send, mut to_send) = tokio::sync::mpsc::unbounded_channel::<String>();
        tokio::spawn(async move {
            let mut sessions = 0;
            while let Ok((tcp, _)) = listener.accept().await {
                let Ok(mut ws) = tokio_tungstenite::accept_async(tcp).await else { continue };
                loop {
                    tokio::select! {
                        m = ws.next() => match m {
                            Some(Ok(M::Text(t))) => {
                                let c: Value = serde_json::from_str(t.as_str()).unwrap();
                                let answer = match c["command"].as_str() {
                                    Some("startSession") if c["sessionId"] == "s-1" => json!({ "commandId": c["commandId"], "status": 200, "sessionId": "s-1", "inactiveTimeoutSeconds": 30 }),
                                    Some("startSession") => { sessions += 1; json!({ "commandId": c["commandId"], "status": 201, "sessionId": format!("s-{sessions}"), "inactiveTimeoutSeconds": 30 }) }
                                    Some("addSubscription") => json!({ "commandId": c["commandId"], "status": 200, "subscriptionId": "sub" }),
                                    _ => json!({ "commandId": c["commandId"], "status": 200 }),
                                };
                                let _ = seen.send(c);
                                let _ = ws.send(M::Text(answer.to_string().into())).await;
                            }
                            Some(Ok(M::Close(_))) | None | Some(Err(_)) => { let _ = seen.send(json!({ "closed": true })); break; }
                            _ => {}
                        },
                        out = to_send.recv() => match out.as_deref() {
                            Some("close") => { let _ = ws.close(None).await; let _ = seen.send(json!({ "closed": true })); break; }
                            Some(text) => { let _ = ws.send(M::Text(text.to_string().into())).await; }
                            None => return,
                        },
                    }
                }
            }
        });
        (address, commands, send)
    }

    async fn next_command(commands: &mut tokio::sync::mpsc::UnboundedReceiver<Value>) -> Value {
        tokio::time::timeout(Duration::from_secs(10), commands.recv()).await.expect("the stand-in was asked in time").unwrap()
    }

    #[tokio::test]
    async fn the_wall_listens_while_a_user_of_an_entry_views_and_tells_their_pages_once_per_event() {
        let base = crate::recorders::tests::stand_in(|head, _| {
            if head.contains("/API/IDP/connect/token") { (200, "{\"access_token\":\"events-token-1\",\"expires_in\":3600}".into()) } else { (200, "{\"array\":[{\"name\":\"stand-in\",\"version\":\"26.2\"}]}".into()) }
        });
        let store = crate::recorders::tests::temp_store("wall-listen");
        let conn = Arc::new(Conn::new(store.clone()));
        let settings = crate::models::ConnectionSettings { server_url: base, username: "service".into(), password: Some("x".into()), ..Default::default() };
        conn.connect(settings.clone()).await.ok().unwrap();
        let mut e = entry(vec![Link { kind: "cameras".into(), id: Some(CAM.into()) }]);
        store.try_save_wall(&mut e).unwrap();
        let wall = Wall::new(store.clone(), conn.clone());
        let (address, mut commands, send) = events_stand_in().await;
        wall.listen_at(&address);
        tokio::spawn(wall.clone().run());
        // A page of the user is open in the Configuration: nothing is listened to yet.
        let viewing = Arc::new(AtomicBool::new(false));
        let (n, mut told) = wall.join("S-1-2", "anna", viewing.clone()).unwrap();
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(commands.try_recv().is_err(), "nothing is asked while nobody views");
        // The Viewing mode opens: a session and a subscription to the entry's event type only.
        viewing.store(true, Ordering::Relaxed);
        wall.changed.notify_one();
        let start = next_command(&mut commands).await;
        assert_eq!((start["command"].as_str(), start["sessionId"].as_str()), (Some("startSession"), Some("")));
        let sub = next_command(&mut commands).await;
        assert_eq!(sub["filters"], json!([{ "modifier": "include", "resourceTypes": ["*"], "sourceIds": ["*"], "eventTypes": [MOTION] }]));
        // An event of another source, the event, and the same event again (a resumed session repeats one).
        let event = |id: &str, source: &str| json!({ "events": [{ "specversion": "1.0", "type": MOTION.to_uppercase(), "source": source, "id": id, "time": Utc::now().to_rfc3339() }] }).to_string();
        send.send(event("e0", "cameras/99999999-2222-3333-4444-555555555555")).unwrap();
        send.send(event("e1", &format!("cameras/{}", CAM.to_uppercase()))).unwrap();
        send.send(event("e1", &format!("cameras/{CAM}"))).unwrap();
        let fired = tokio::time::timeout(Duration::from_secs(5), told.recv()).await.unwrap().unwrap();
        assert_eq!((fired.entry.id, fired.why), (e.id, "event"));
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(told.try_recv().is_err(), "one event, one word to the page");
        // Milestone closes the socket: it is opened again and the session taken up from the last event.
        send.send("close".into()).unwrap();
        assert_eq!(next_command(&mut commands).await, json!({ "closed": true }));
        let again = next_command(&mut commands).await;
        assert_eq!((again["command"].as_str(), again["sessionId"].as_str(), again["eventId"].as_str()), (Some("startSession"), Some("s-1"), Some("e1")));
        assert_eq!(next_command(&mut commands).await["command"], "addSubscription");
        // The session taken up still had its subscription: it goes, else one more would be added every hour.
        let old = next_command(&mut commands).await;
        assert_eq!((old["command"].as_str(), old["subscriptionId"].as_str()), (Some("removeSubscription"), Some("sub")));
        // Another connection was set: the socket of the old one is closed and one opened with the new client.
        conn.connect(settings).await.ok().unwrap();
        assert_eq!(next_command(&mut commands).await, json!({ "closed": true }));
        for command in ["startSession", "addSubscription", "removeSubscription"] {
            assert_eq!(next_command(&mut commands).await["command"], command);
        }
        // "Show now" reaches the page whatever the events do, and is not held back by the two seconds.
        assert_eq!(wall.fire(&e, true), 1);
        assert_eq!(told.recv().await.unwrap().why, "now");
        // Nobody views any more: the socket is closed.
        viewing.store(false, Ordering::Relaxed);
        wall.changed.notify_one();
        assert_eq!(next_command(&mut commands).await, json!({ "closed": true }));
        wall.leave(n);
        assert!(crate::log::seen().iter().any(|l| l.contains("wall fired entry=Door")), "a firing is a line of the log");
    }
}

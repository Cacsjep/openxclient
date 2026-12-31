//! A thin client for the XProtect configuration REST API (/api/rest/v1) with a token of the
//! identity server. At most six calls run at once, for the whole service (its own login and the
//! logins of everyone who is signed in together): a burst of hundreds exhausts the management
//! server's SQL connection pool (seen on 2025 R3).

use std::collections::{BTreeMap, HashMap};
use std::error::Error as _;
use std::time::{Duration, Instant};

use base64::Engine;
use reqwest::Method;
use serde_json::{json, Map, Value};
use tokio::sync::{Mutex, Semaphore};

use crate::catalog::{ALWAYS_TIME_PROFILE, NO_TIME_PROFILE};
use crate::models::*;

const CLIENT_ID: &str = "GrantValidatorClient";
/// The parts of a hardware that are read with their definitions, and the kinds of devices on it.
const HARDWARE_PARTS: [&str; 3] = ["hardwareDriverSettings", "hardwarePtzSettings", "hardwareDeviceEvents"];
/// What `may_edit` answers about, in its order.
pub(crate) const MAY: [&str; 15] = ["cameras", "hardware", "recorders", "management", "addHardware", "rules", "alarmDefinitions", "userEvents", "trigger", "microphones", "speakers", "metadata", "inputs", "outputs", "switchOutputs"];
/// What Milestone's namespace of the outputs calls the right to switch one by hand.
const SWITCH_OUTPUT: &[&str] = &["GENERIC_READ", "ACTIVATE"];
const HARDWARE_DEVICES: [&str; 6] = ["cameras", "microphones", "speakers", "metadata", "inputEvents", "outputs"];
const MAX_PARALLEL: usize = 6;
/// The slots for requests to Milestone. One line for all clients: every signed-in user has a
/// client of their own, and together with the service they get no more than one client got before.
static SLOTS: Semaphore = Semaphore::const_new(MAX_PARALLEL);
/// No login holds more of the slots than this at once: the page of one user (or the service's own
/// background reading) cannot keep every slot busy while the others wait.
const PER_LOGIN: usize = 4;
/// So many permission tasks of one login may wait for their turn (one a second: ten minutes of
/// them). One more is refused at once instead of joining a line everyone else stands in too.
const PACED_WAITING_AT_MOST: u64 = 600;

/// What one login has under way, shared by every client of it (a user has one per session).
struct Share {
    slots: Semaphore,
    paced_waiting: AtomicU64,
}

static SHARES: std::sync::LazyLock<std::sync::Mutex<HashMap<String, std::sync::Arc<Share>>>> = std::sync::LazyLock::new(|| std::sync::Mutex::new(HashMap::new()));

/// The share of the login `key`; the shares nobody holds any more go.
fn share_of(key: &str) -> std::sync::Arc<Share> {
    let mut all = SHARES.lock().unwrap_or_else(|e| e.into_inner());
    all.retain(|_, share| std::sync::Arc::strong_count(share) > 1);
    all.entry(key.to_lowercase()).or_insert_with(|| std::sync::Arc::new(Share { slots: Semaphore::new(PER_LOGIN), paced_waiting: AtomicU64::new(0) })).clone()
}

/// A slot for a request that goes to the management server by another way than this client
/// (the SOAP login for the recorder token): it counts among the six like every other.
pub(crate) async fn slot() -> Option<tokio::sync::SemaphorePermit<'static>> {
    SLOTS.acquire().await.ok()
}

/// The HTTP clients, one per way of checking certificates, shared by every login: a sign-in
/// builds none of its own. None follows a redirect: a 307 from the address of the token would
/// send the password on to wherever it points.
static HTTP: std::sync::LazyLock<std::sync::Mutex<[Option<reqwest::Client>; 2]>> = std::sync::LazyLock::new(|| std::sync::Mutex::new([None, None]));

fn http_client(accept_invalid_certificates: bool) -> Res<reqwest::Client> {
    let mut kept = HTTP.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(client) = &kept[usize::from(accept_invalid_certificates)] {
        return Ok(client.clone());
    }
    let client = reqwest::Client::builder()
        .danger_accept_invalid_certs(accept_invalid_certificates)
        .danger_accept_invalid_hostnames(accept_invalid_certificates)
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(60))
        .connect_timeout(Duration::from_secs(10))
        .build()
        .map_err(|e| MsError::new(format!("Could not set up the connection: {e}")))?;
    kept[usize::from(accept_invalid_certificates)] = Some(client.clone());
    Ok(client)
}

/// Why a server was not reached, as `unreachable` puts it in brackets into its sentence and the
/// General page tells the administrator (`why_not` in api.rs).
pub const NO_SUCH_NAME: &str = "its name does not resolve";
pub const CONNECTION_REFUSED: &str = "the connection was refused";
pub const NOT_IN_TIME: &str = "no answer in time";
pub const UNTRUSTED: &str = "its certificate is not trusted";

/// What Windows (Schannel) answers for a certificate it does not take, whatever language its
/// sentence is in: the root is not trusted, the chain does not lead to one, the name is another,
/// it has run out, its signature is wrong, it was revoked or that cannot be asked, it is not
/// for this use. An error carries the number signed ("os error -2146762487") or in hex.
const NOT_TRUSTED: [u32; 14] = [0x800B_0109, 0x800B_010A, 0x800B_010F, 0x800B_0114, 0x800B_0101, 0x800B_010C, 0x800B_0110, 0x8009_6004, 0x8009_0325, 0x8009_0328, 0x8009_0322, 0x8009_2010, 0x8009_2012, 0x8009_2013];

/// The cause of a request that got no answer, from everything its error says (`chain`). Told by
/// the numbers of Windows where there are some: its sentences come in the language of the system.
fn cause_of(timed_out: bool, chain: &str) -> Option<&'static str> {
    let low = chain.to_lowercase();
    let os = |numbers: &[u32]| numbers.iter().any(|n| low.contains(&format!("os error {n})")));
    if low.contains("dns error") || low.contains("failed to lookup address") || os(&[11001, 11002, 11003, 11004]) {
        Some(NO_SUCH_NAME)
    } else if os(&[10061]) || low.contains("connection refused") || low.contains("actively refused") {
        Some(CONNECTION_REFUSED)
    } else if low.contains("certificate") || low.contains("trust") || NOT_TRUSTED.iter().any(|code| low.contains(&format!("os error {})", *code as i32)) || low.contains(&format!("{code:#010x}"))) {
        Some(UNTRUSTED)
    } else if timed_out || os(&[10060]) || low.contains("timed out") {
        Some(NOT_IN_TIME)
    } else {
        None
    }
}

/// Whether a request failed because the certificate of the server is not trusted.
pub(crate) fn is_untrusted(e: &reqwest::Error) -> bool {
    let mut why = vec![];
    let mut source = std::error::Error::source(e);
    while let Some(inner) = source {
        why.push(inner.to_string());
        source = inner.source();
    }
    cause_of(e.is_timeout(), &why.join(" | ")) == Some(UNTRUSTED)
}

/// Whether what a TLS handshake said is about the certificate.
pub(crate) fn says_untrusted(said: &str) -> bool {
    cause_of(false, said) == Some(UNTRUSTED)
}

/// What a server that answers a request with a redirect is to be told as: "This address sends on
/// to https://other.example. Type that address." Of `location` only scheme, host, port and path,
/// never a query; the part of the path that is this service's own request (`asked`) is left off.
/// The requests themselves never follow a redirect (a password would go where it points).
pub(crate) fn sends_on(from: &reqwest::Url, location: &str, asked: &str) -> Option<String> {
    let to = from.join(location.trim()).ok().filter(|to| matches!(to.scheme(), "http" | "https"))?;
    let path = to.path().trim_end_matches('/');
    let path = if path.len() >= asked.len() && path.is_char_boundary(path.len() - asked.len()) && path[path.len() - asked.len()..].eq_ignore_ascii_case(asked) { &path[..path.len() - asked.len()] } else { path };
    let shown: String = format!("{}://{}{}{path}", to.scheme(), to.host_str()?, to.port().map(|p| format!(":{p}")).unwrap_or_default()).chars().filter(|c| !c.is_control()).take(200).collect();
    Some(format!("This address sends on to {shown}. Type that address."))
}

/// What a login is told whose permission tasks already fill the line.
pub const TOO_MANY_PACED: &str = "Too many permission changes of this login are waiting for their turn at Milestone (one a second). Wait until they are through.";
/// The password is right, but Milestone takes it only for setting a new one (`forcePasswordChange` of a basic user).
pub const NEW_PASSWORD_FIRST: &str = "Milestone asks you to set a new password first.";
/// The same as `LOGIN_OVER` for who signed in through an external identity provider: they typed no password here.
pub const EXTERNAL_LOGIN_OVER: &str = "Milestone no longer renews your sign-in through the identity provider. Sign in again.";
/// What a client of a signed-in user says once Milestone refused its login.
pub const LOGIN_OVER: &str = "Milestone no longer accepts your login: the password was changed or the account is deactivated. Sign in again.";

/// What one login may read, by id in small letters: asked with its own token.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Visible {
    pub cameras: std::collections::HashSet<String>,
    /// The cameras it may watch live.
    pub live: std::collections::HashSet<String>,
    /// The cameras whose recordings it may play back, whose sequences it may read, whose
    /// recordings it may export, which it may move (PTZ) and send to a preset.
    pub playback: std::collections::HashSet<String>,
    pub sequences: std::collections::HashSet<String>,
    pub export: std::collections::HashSet<String>,
    pub ptz: std::collections::HashSet<String>,
    pub preset: std::collections::HashSet<String>,
    /// Whose presets it may make, change and delete, and lock.
    pub preset_edit: std::collections::HashSet<String>,
    pub preset_lock: std::collections::HashSet<String>,
    /// Whose bookmarks it may see, add, change and delete.
    pub bookmarks: std::collections::HashSet<String>,
    pub bookmark_add: std::collections::HashSet<String>,
    pub bookmark_edit: std::collections::HashSet<String>,
    pub bookmark_delete: std::collections::HashSet<String>,
    /// Whose evidence locks it may see, set (and extend), and lift (and reduce).
    pub locks: std::collections::HashSet<String>,
    pub lock_add: std::collections::HashSet<String>,
    pub lock_delete: std::collections::HashSet<String>,
    /// Whose liftable privacy masks it may lift (`LIFT_PRIVACY_MASKING`).
    pub lift: std::collections::HashSet<String>,
    /// Whose recordings it may have fetched from the camera's own storage ("Retrieve remote recordings").
    pub retrieve: std::collections::HashSet<String>,
    /// Whose manual recording it may start, and stop.
    pub record_start: std::collections::HashSet<String>,
    pub record_stop: std::collections::HashSet<String>,
    pub hardware: std::collections::HashSet<String>,
    pub recorders: std::collections::HashSet<String>,
    /// The inputs and outputs it may read (an Inputs and outputs widget of a dashboard shows no other).
    pub inputs: std::collections::HashSet<String>,
    pub outputs: std::collections::HashSet<String>,
}

/// Reading or writing the permissions of a device (the task ChangeSecurityPermissions) keeps a
/// SQL connection of the management server busy for about a minute after the answer. Measured
/// on 2026 R2: 100 of them one after the other empty its pool of 100 and it answers nobody; one
/// a second holds, two a second do not. So these go out one at a time, a second apart, for the
/// whole service: whoever asks, in whatever tab.
/// Milestone's answer to this (forum, 2026): the task is not meant for reading. What a role can
/// do on all devices of a kind is read with "effectivePermissions" (below), one quick request
/// that is not held back. The task still reads what is set on the one device about to be
/// changed, and writes it.
/// Reading the overall security of a role (ChangeOverallSecurityPermissions without values) was
/// measured too and does not do this: 900 in three minutes, five a second, all answered within
/// 0.25 s. It is not held back. Writing it was not measured, so that waits for its turn as well.
const PERMISSION_EVERY: Duration = Duration::from_millis(1000);
static PERMISSION_LAST: std::sync::LazyLock<Mutex<Option<tokio::time::Instant>>> = std::sync::LazyLock::new(|| Mutex::new(None));

fn is_permission_task(path: &str, reading: bool) -> bool {
    // The two Clear tasks work on the same tables, for a whole group at once, and their preview
    // counts through them: not measured by themselves, so they wait for their turn as well.
    path.contains("task=ChangeSecurityPermissions") || path.contains("task=ClearDeviceMemberPermissions") || path.contains("task=ClearHierarchyMembersPermissions") || (path.contains("task=ChangeOverallSecurityPermissions") && !reading)
}

// ---------- what the requests to Milestone add up to, for the server report

use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

/// Counted for the whole service since it started.
#[derive(Default)]
struct Stats {
    calls: AtomicU64,
    failed: AtomicU64,
    retries: AtomicU64,
    /// Requests that are at Milestone now, and requests that wait for a free slot.
    in_flight: AtomicU64,
    in_flight_most: AtomicU64,
    queued: AtomicU64,
    queued_most: AtomicU64,
    wait_ms: AtomicU64,
    wait_ms_most: AtomicU64,
    /// Permission tasks: sent, waiting for their turn now, and how long they waited.
    paced: AtomicU64,
    pace_queued: AtomicU64,
    pace_queued_most: AtomicU64,
    pace_ms: AtomicU64,
    pace_ms_most: AtomicU64,
    /// Requests that were not sent because Milestone was not answering.
    held_back: AtomicU64,
}

static STATS: std::sync::LazyLock<Stats> = std::sync::LazyLock::new(Stats::default);

/// One more in a line, with the longest the line ever was; dropped, one less.
struct InLine<'a>(&'a AtomicU64);

impl<'a> InLine<'a> {
    fn new(now: &'a AtomicU64, most: &AtomicU64) -> InLine<'a> {
        most.fetch_max(now.fetch_add(1, Relaxed) + 1, Relaxed);
        InLine(now)
    }
}

impl Drop for InLine<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Relaxed);
    }
}

/// How often a kind of request failed, and of the last time: when, the status, what was said.
type LastError = (u64, String, Option<u16>, String);
/// The last failure of every kind of request ("GET cameras/{id}/streams"), at most a hundred kinds.
static LAST_ERRORS: std::sync::LazyLock<std::sync::Mutex<BTreeMap<String, LastError>>> = std::sync::LazyLock::new(|| std::sync::Mutex::new(BTreeMap::new()));

/// A request without what is particular to it: ids are "{id}", the values of a query are left out
/// except the name of a task.
pub(crate) fn endpoint(method: &Method, path: &str) -> String {
    let (way, query) = path.split_once('?').unwrap_or((path, ""));
    let id = |part: &str| (part.len() >= 8 && part.bytes().any(|c| c.is_ascii_digit()) && part.bytes().all(|c| c.is_ascii_hexdigit() || c == b'-')) || (!part.is_empty() && part.bytes().all(|c| c.is_ascii_digit()));
    let way: Vec<&str> = way.split('/').map(|part| if id(part) { "{id}" } else { part }).collect();
    let query: Vec<&str> = query.split('&').filter(|q| !q.is_empty()).map(|q| if q.starts_with("task=") { q } else { q.split('=').next().unwrap_or("") }).collect();
    format!("{method} {}{}", way.join("/"), if query.is_empty() { String::new() } else { format!("?{}", query.join("&")) })
}

fn note_failure(method: &Method, path: &str, e: &MsError) {
    let mut all = LAST_ERRORS.lock().unwrap_or_else(|e| e.into_inner());
    let key = endpoint(method, path);
    if all.len() >= 100 && !all.contains_key(&key) {
        return;
    }
    let entry = all.entry(key).or_insert((0, String::new(), None, String::new()));
    *entry = (entry.0 + 1, chrono::Local::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, false), e.status, cut(&e.message));
}

/// The figures of the requests to Milestone: slots, lines, waits, the pacing of the permission
/// tasks, whether Milestone is being left alone, and the last failure per kind of request.
pub fn stats() -> Value {
    let n = |a: &AtomicU64| a.load(Relaxed);
    let calls = n(&STATS.calls).max(1);
    let paced = n(&STATS.paced).max(1);
    let breakers: Vec<Value> = BREAKERS.lock().unwrap_or_else(|e| e.into_inner()).values().map(|b| b.state()).collect();
    let errors: Vec<Value> = LAST_ERRORS.lock().unwrap_or_else(|e| e.into_inner()).iter().map(|(k, (count, at, status, said))| json!({ "request": k, "count": count, "last": at, "status": status, "said": said })).collect();
    json!({
        "slots": { "atMost": MAX_PARALLEL, "inUse": n(&STATS.in_flight), "inUseMost": n(&STATS.in_flight_most), "waiting": n(&STATS.queued), "waitingMost": n(&STATS.queued_most), "waitMsAverage": n(&STATS.wait_ms) / calls, "waitMsMost": n(&STATS.wait_ms_most) },
        "requests": { "sent": n(&STATS.calls), "failed": n(&STATS.failed), "triedAgain": n(&STATS.retries), "heldBack": n(&STATS.held_back) },
        "permissionTasks": { "everyMs": PERMISSION_EVERY.as_millis() as u64, "sent": n(&STATS.paced), "waiting": n(&STATS.pace_queued), "waitingMost": n(&STATS.pace_queued_most), "waitMsAverage": n(&STATS.pace_ms) / paced, "waitMsMost": n(&STATS.pace_ms_most) },
        "breakers": breakers,
        "lastErrors": errors,
    })
}

// ---------- leaving a Milestone alone that does not answer

/// After this many failures in a row (no answer, a fault of the server, no SQL connection) nothing
/// is sent for a while.
const TRIP_AFTER: u32 = 5;
/// How long nothing is sent: longer every time the one request that tries again fails too.
const HOLD: [u64; 5] = [5, 10, 20, 40, 60];
/// What everyone is told meanwhile. The page shows it with the seconds counting down.
pub const NOT_ANSWERING: &str = "Milestone is not answering, trying again in ";
/// And what the requests for alarms and events are told while only those are left alone: another
/// sentence, so that the page holds nothing else back for it (`MsError::retry_in`).
pub const ALARMS_NOT_ANSWERING: &str = "Milestone is not answering requests for alarms and events, trying again in ";
/// The name of the breaker of alarms and events after the address of its server.
const ALARMS_AND_EVENTS: &str = " (alarms and events)";

/// Whether a request of the configuration API is one for alarms or stored events: `alarms…` (6.16:
/// "the alarm service") and `events…` (the Events REST API, 6.14). They have a breaker of their own,
/// so that their faults stop only them. Decided here for every request, by its first word.
fn alarms_or_events(path: &str) -> bool {
    matches!(path.trim_start_matches('/').split(['/', '?']).next(), Some("alarms" | "events"))
}

#[derive(Default)]
struct Trip {
    fails: u32,
    step: usize,
    open_until: Option<Instant>,
    /// The one request that tries again is under way since then.
    probing: Option<Instant>,
    why: String,
    opened: u64,
    last_opened: String,
}

/// The circuit breaker of one management server, shared by the login of the service and the
/// logins of everyone who is signed in: a server that is out of breath is not asked by all of
/// them again and again (each request would wait a minute and be tried three more times), but by
/// one request after 5, 10, 20, 40 and then every 60 seconds, until it answers.
pub struct Breaker {
    /// The address of the server; that of alarms and events ends with `ALARMS_AND_EVENTS`.
    base: String,
    trip: std::sync::Mutex<Trip>,
}

static BREAKERS: std::sync::LazyLock<std::sync::Mutex<HashMap<String, std::sync::Arc<Breaker>>>> = std::sync::LazyLock::new(|| std::sync::Mutex::new(HashMap::new()));

/// The breaker of the server at `base`.
pub fn breaker(base: &str) -> std::sync::Arc<Breaker> {
    BREAKERS.lock().unwrap_or_else(|e| e.into_inner()).entry(base.to_lowercase()).or_insert_with(|| std::sync::Arc::new(Breaker { base: base.to_string(), trip: Default::default() })).clone()
}

/// A request that may go out: says how it ended with `leave`. Dropped without it (its tab closed,
/// a time limit around it) it lets the next request try instead, so that a trial nobody waits for
/// any more does not keep the door shut.
#[must_use]
pub(crate) struct Entered<'a> {
    breaker: &'a Breaker,
    /// This is the one request that tries again, since then.
    probe: Option<Instant>,
}

impl Entered<'_> {
    /// How the request ended: `failed` is why Milestone could not be said to have answered.
    pub(crate) fn leave(mut self, failed: Option<&str>) {
        self.probe = None;
        self.breaker.leave(failed);
    }
}

impl Drop for Entered<'_> {
    fn drop(&mut self) {
        if self.probe.is_some() {
            let mut trip = self.breaker.trip.lock().unwrap_or_else(|e| e.into_inner());
            if trip.probing == self.probe {
                trip.probing = None;
            }
        }
    }
}

impl Breaker {
    fn held(&self, seconds: u64) -> MsError {
        let sentence = if self.base.ends_with(ALARMS_AND_EVENTS) { ALARMS_NOT_ANSWERING } else { NOT_ANSWERING };
        MsError { message: format!("{sentence}{} s.", seconds.max(1)), status: Some(503), bad_login: false }
    }

    /// The seconds until the next request goes out, while nothing is sent.
    pub fn wait(&self) -> Option<u64> {
        let trip = self.trip.lock().unwrap_or_else(|e| e.into_inner());
        let left = trip.open_until?.saturating_duration_since(Instant::now());
        (!left.is_zero()).then(|| left.as_secs_f64().ceil().max(1.0) as u64)
    }

    /// Before a request goes out. An error while nothing is sent; once the time is over, one
    /// request passes and the others wait for how it ends.
    pub(crate) fn enter(&self) -> Res<Entered<'_>> {
        let mut trip = self.trip.lock().unwrap_or_else(|e| e.into_inner());
        let Some(until) = trip.open_until else { return Ok(Entered { breaker: self, probe: None }) };
        let now = Instant::now();
        if now < until {
            STATS.held_back.fetch_add(1, Relaxed);
            return Err(self.held(until.saturating_duration_since(now).as_secs_f64().ceil() as u64));
        }
        // One that takes longer than any request may is not waited for.
        if trip.probing.is_some_and(|since| since.elapsed() < Duration::from_secs(90)) {
            STATS.held_back.fetch_add(1, Relaxed);
            return Err(self.held(2));
        }
        trip.probing = Some(now);
        Ok(Entered { breaker: self, probe: Some(now) })
    }

    /// See `Entered::leave`.
    fn leave(&self, failed: Option<&str>) {
        let mut trip = self.trip.lock().unwrap_or_else(|e| e.into_inner());
        match failed {
            None => {
                let was_open = trip.open_until.is_some();
                *trip = Trip { opened: trip.opened, last_opened: std::mem::take(&mut trip.last_opened), ..Trip::default() };
                drop(trip);
                if was_open {
                    crate::log::recovered("milestone", &format!("breaker {}", self.base), &format!("{} answers again: sending requests", self.base));
                }
            }
            Some(why) => {
                trip.fails += 1;
                trip.why = cut(why);
                if trip.probing.take().is_some() || (trip.fails >= TRIP_AFTER && trip.open_until.is_none()) {
                    let hold = HOLD[trip.step.min(HOLD.len() - 1)];
                    trip.step += 1;
                    trip.open_until = Some(Instant::now() + Duration::from_secs(hold));
                    trip.opened += 1;
                    trip.last_opened = chrono::Local::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, false);
                    let (fails, why) = (trip.fails, trip.why.clone());
                    drop(trip);
                    crate::log::trouble("milestone", &format!("breaker {}", self.base), &format!("{} is not answering: nothing is sent for hold_s={hold} failures={fails} {}", self.base, crate::log::kv("said", &why)));
                }
            }
        }
    }

    pub fn state(&self) -> Value {
        let trip = self.trip.lock().unwrap_or_else(|e| e.into_inner());
        json!({ "server": self.base, "open": trip.open_until.is_some(), "retryInSeconds": trip.open_until.map(|u| u.saturating_duration_since(Instant::now()).as_secs()), "failuresInARow": trip.fails, "lastReason": trip.why, "timesOpened": trip.opened, "lastOpened": trip.last_opened })
    }
}

/// How long the login of the service is not tried again after Milestone refused it: longer with
/// every further refusal, the last step again and again.
const LOGIN_HOLD: [u64; 4] = [60, 120, 300, 600];

/// The login of the service after Milestone refused it (wrong name or password, a new password
/// first, no role for the Windows account): until when it is not sent again, the step of the next
/// wait, and what the refusal said. Every try is an entry in Milestone's audit log and enough of
/// them lock the account, as with the mobile servers (`mobilestatus::Held`). Owned by `Conn`, so
/// it holds for each client the service makes of its stored login; a session has `gave_up`.
#[derive(Default)]
pub(crate) struct LoginHold {
    refused: std::sync::Mutex<Option<(tokio::time::Instant, usize, MsError)>>,
}

impl LoginHold {
    /// Before the login is sent: the refusal again, while it is held.
    fn enter(&self) -> Res<()> {
        match self.refused.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            Some((until, _, why)) if tokio::time::Instant::now() < *until => Err(why.clone()),
            _ => Ok(()),
        }
    }

    /// Milestone refused the login. `server`: for the log.
    fn refuse(&self, server: &str, why: &MsError) {
        let mut refused = self.refused.lock().unwrap_or_else(|e| e.into_inner());
        let step = refused.as_ref().map_or(0, |(_, step, _)| (step + 1).min(LOGIN_HOLD.len() - 1));
        let hold = LOGIN_HOLD[step];
        *refused = Some((tokio::time::Instant::now() + Duration::from_secs(hold), step, why.clone()));
        drop(refused);
        crate::log::trouble("milestone", &format!("login {server}"), &format!("the login of the service was refused by {server}: not sent again for hold_s={hold} {}", crate::log::kv("said", &why.message)));
    }

    /// The login was taken, or the connection is set anew: the next one goes out at once.
    pub(crate) fn clear(&self, server: &str) {
        if self.refused.lock().unwrap_or_else(|e| e.into_inner()).take().is_some() {
            crate::log::recovered("milestone", &format!("login {server}"), &format!("the login of the service at {server}"));
        }
    }
}

/// The login time profile of a role as one word: "always" is no profile to Milestone.
fn log_on_time(id: &str) -> String {
    if id.is_empty() || id == ALWAYS_TIME_PROFILE { NO_TIME_PROFILE.to_string() } else { id.to_string() }
}

/// What a save of a role sends: only what was changed where it was edited.
#[derive(Debug, Default, PartialEq)]
pub struct RoleWrite {
    /// The properties of the PATCH, as Milestone names them.
    pub patch: Map<String, Value>,
    /// The Smart Client profile is set by its task.
    pub client_profile: bool,
    /// And the time profile of the log-on by its own.
    pub log_on_time: bool,
}

impl RoleWrite {
    /// `wanted`: the role as it is to be; `read`: as whoever edited it had read it (None: all of it
    /// is wanted, a role that was just made); `now`: as Milestone has it. A property is written when
    /// it differs from what was read: what somebody else changed meanwhile is not written over by a
    /// value that was only shown. A profile is set by its task when it was changed and is not what
    /// Milestone has already.
    pub fn of(wanted: &RoleDetails, read: Option<&RoleDetails>, now: &RoleDetails) -> RoleWrite {
        let default_time = |r: &RoleDetails| if r.default_time_profile_id.is_empty() { ALWAYS_TIME_PROFILE.to_string() } else { r.default_time_profile_id.clone() };
        let mut patch = Map::new();
        let mut put = |key: &str, new: Value, was: Option<Value>| {
            if was.as_ref() != Some(&new) {
                patch.insert(key.to_string(), new);
            }
        };
        put("name", json!(wanted.name), read.map(|r| json!(r.name)));
        put("description", json!(wanted.description), read.map(|r| json!(r.description)));
        put("allowSmartClientLogOn", json!(wanted.allow_smart_client_log_on), read.map(|r| json!(r.allow_smart_client_log_on)));
        put("allowWebClientLogOn", json!(wanted.allow_web_client_log_on), read.map(|r| json!(r.allow_web_client_log_on)));
        put("allowMobileClientLogOn", json!(wanted.allow_mobile_client_log_on), read.map(|r| json!(r.allow_mobile_client_log_on)));
        put("dualAuthorizationRequired", json!(wanted.dual_authorization_required), read.map(|r| json!(r.dual_authorization_required)));
        put("makeUsersAnonymousDuringPTZSession", json!(wanted.make_users_anonymous_during_ptz_session), read.map(|r| json!(r.make_users_anonymous_during_ptz_session)));
        // An id is the same in capitals and small letters: what a control gives back is not a change by its spelling.
        if read.is_none_or(|r| !default_time(r).eq_ignore_ascii_case(&default_time(wanted))) {
            put("roleDefaultTimeProfile", json!({ "type": "timeProfiles", "id": default_time(wanted) }), None);
        }
        let client_profile = !wanted.client_profile_id.is_empty() && read.is_none_or(|r| !r.client_profile_id.eq_ignore_ascii_case(&wanted.client_profile_id)) && !now.client_profile_id.eq_ignore_ascii_case(&wanted.client_profile_id);
        let time = log_on_time(&wanted.log_on_time_profile_id);
        let log_on_time = read.is_none_or(|r| !log_on_time(&r.log_on_time_profile_id).eq_ignore_ascii_case(&time)) && !log_on_time(&now.log_on_time_profile_id).eq_ignore_ascii_case(&time);
        RoleWrite { patch, client_profile, log_on_time }
    }

    pub fn is_empty(&self) -> bool {
        self.patch.is_empty() && !self.client_profile && !self.log_on_time
    }
}

/// Whether what Milestone said is no answer at all: a fault of the server, or its database gave
/// it no connection (which it says with any status).
fn no_answer(status: u16, text: &str) -> bool {
    status >= 500 || text.contains("connection from the pool") || text.contains("error occurred while establishing a connection to SQL Server")
}

/// Waits for the turn of one permission request. Whoever gives up while waiting (a closed tab)
/// just leaves the line: the turn is only taken at the moment the request goes out.
async fn permission_turn() {
    // The tests speak to stand-ins, all at once: their line is tested by itself (`turn`).
    if cfg!(test) {
        return;
    }
    turn(&PERMISSION_LAST, PERMISSION_EVERY).await
}

/// One turn in a line whose turns are `every` apart; `last` is when the turn before was taken.
pub(crate) async fn turn(last: &Mutex<Option<tokio::time::Instant>>, every: Duration) {
    let mut last = last.lock().await;
    if let Some(at) = *last {
        tokio::time::sleep_until(at + every).await;
    }
    *last = Some(tokio::time::Instant::now());
}

/// How long the permission requests waiting now will take, for a page that wants to say so.
pub fn permission_seconds(requests: usize) -> u64 {
    (requests as u64 * PERMISSION_EVERY.as_millis() as u64).div_ceil(1000)
}

/// A kind of thing permissions are given on (cameras, outputs, …) as Milestone describes it
/// under "securitynamespaces": its actions, and the bits of each in a permission mask.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SecurityNamespace {
    pub id: String,
    /// As Milestone shows it ("Smart Wall").
    pub name: String,
    /// The REST resource it is about ("cameras"). Empty for the many that have none.
    pub resource_type: String,
    pub actions: Vec<(String, u64)>,
    /// The actions Milestone marks as not shown ("visible": false).
    pub hidden: Vec<String>,
    /// Action to the name Milestone shows for it: a plug-in says "Manage" where a camera says "Edit".
    pub shown: BTreeMap<String, String>,
}

/// A kind of item of a plug-in (MIP), as far as permissions need it.
#[derive(Clone, Debug, PartialEq)]
pub struct MipKind {
    /// In small letters. Where its items take permissions it is the id of their namespace too.
    pub id: String,
    pub name: String,
    pub plugin: String,
    /// Its items take permissions: Milestone names actions for the kind (measured on 2026 R2: of
    /// 54 kinds with items exactly these offer the task, also where a namespace exists without).
    pub permissions: bool,
}

impl SecurityNamespace {
    /// A mask in the shape the task read gives: every action by name, and whether it is granted.
    /// A grant has every bit of the action.
    #[cfg(test)]
    pub fn granted(&self, mask: u64) -> BTreeMap<String, bool> {
        self.actions.iter().map(|(name, bits)| (name.clone(), mask & bits == *bits)).collect()
    }

    /// The same for the permissions that can be set on a device, which only the task knows
    /// (`settable`: its keys, as read once for this kind of device). The namespace has actions
    /// the task does not take (ADMIN_SECURITY, DELETE_RECORDINGS: they would be columns nobody
    /// can change), and the task spells one of them in other letters ("ptz_CONTROL"): the
    /// spelling of the task is the one that is written. As long as the task was not read, the
    /// actions Milestone hides are left out.
    pub fn granted_of(&self, mask: u64, settable: Option<&[String]>) -> BTreeMap<String, bool> {
        self.actions.iter().filter_map(|(name, bits)| {
            let key = match settable {
                Some(keys) => keys.iter().find(|k| k.eq_ignore_ascii_case(name))?.clone(),
                None if self.hidden.contains(name) => return None,
                None => name.clone(),
            };
            Some((key, mask & bits == *bits))
        }).collect()
    }
}

/// A view group of XProtect as far as making, renaming and deleting one needs it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ViewGroup {
    pub id: String,
    pub name: String,
    /// The group it is in, in small letters; empty at the top level.
    pub parent: String,
    /// At the top level: it is in no other group. Milestone makes one there with every role.
    /// Measured on 2026 R2: a group at the top has no `relations.parent`, in the list and read
    /// by its id alike; a group inside another names that one there, in both too.
    pub top: bool,
    /// The private group of a user (`is_private_group`).
    pub private: bool,
    /// The groups directly in it, and the views in it and in those.
    pub groups: usize,
    pub views: usize,
    /// The groups directly in it: (id in small letters, name).
    pub inner: Vec<(String, String)>,
}

impl ViewGroup {
    pub fn empty(&self) -> bool {
        self.groups == 0 && self.views == 0
    }
}

/// The private view group of a user, which Milestone shows as "Private". Measured on 2026 R2: it
/// is named `[BASIC]\anna` for a basic user and `DOMAIN\anna` for a Windows user; every other
/// group is shown by its name, also one whose name has a backslash in it. It is at the top
/// (`top`): a folder inside another named like `[BASIC]\bob` is a folder like any other.
pub(crate) fn is_private_group(g: &Value, top: bool) -> bool {
    let (name, shown) = (s(g, "name"), s(g, "displayName"));
    top && ((name.starts_with('[') && name.contains("]\\")) || (name.contains('\\') && !shown.is_empty() && shown != name))
}

fn view_group(g: &Value) -> ViewGroup {
    fn views(g: &Value) -> usize {
        g["views"].as_array().map_or(0, Vec::len) + g["viewGroups"].as_array().map_or(0, |inner| inner.iter().map(views).sum())
    }
    let name = s(g, "name");
    let parent = g["relations"]["parent"]["id"].as_str().unwrap_or("").to_lowercase();
    let inner = g["viewGroups"].as_array().map(|a| a.iter().map(|i| (s(i, "id").to_lowercase(), s(i, "name"))).collect()).unwrap_or_default();
    ViewGroup { id: s(g, "id").to_lowercase(), top: parent.is_empty(), private: is_private_group(g, parent.is_empty()), groups: g["viewGroups"].as_array().map_or(0, Vec::len), views: views(g), name, parent, inner }
}

/// A device group in the list of all groups of its kind.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GroupNode {
    pub id: String,
    pub name: String,
    /// With the groups above it: "Building A / Floor 1".
    pub path: String,
    /// The group it is in; empty at the top.
    pub parent: String,
    pub depth: usize,
    /// The ids of the devices that are in the group itself, in small letters.
    pub devices: Vec<String>,
}

/// What a Clear task said: whether it cleared, and how many devices and groups it is about.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cleared {
    pub done: bool,
    pub devices: u64,
    pub groups: u64,
}

/// The groups of the answer to "groups with their groups and devices", flat, parents first.
fn group_nodes(answer: &Value, group_resource: &str, device_resource: &str) -> Vec<GroupNode> {
    fn walk(list: &[Value], parent: &GroupNode, kinds: (&str, &str), out: &mut Vec<GroupNode>) {
        let mut list: Vec<&Value> = list.iter().collect();
        list.sort_by_key(|g| s(g, "name").to_lowercase());
        for g in list {
            let name = s(g, "name");
            let node = GroupNode {
                id: s(g, "id").to_lowercase(),
                path: if parent.path.is_empty() { name.clone() } else { format!("{} / {name}", parent.path) },
                name,
                parent: parent.id.clone(),
                depth: if parent.id.is_empty() { 0 } else { parent.depth + 1 },
                devices: g[kinds.1].as_array().map(|a| a.iter().map(|d| s(d, "id").to_lowercase()).filter(|id| !id.is_empty()).collect()).unwrap_or_default(),
            };
            out.push(node.clone());
            walk(g[kinds.0].as_array().map(|a| a.as_slice()).unwrap_or(&[]), &node, kinds, out);
        }
    }
    let mut out = vec![];
    walk(list(answer), &GroupNode::default(), (group_resource, device_resource), &mut out);
    out
}

/// A mask as Milestone writes it: a number up to 2^31 (ADMIN_SECURITY of a camera). Should it
/// ever come as a negative 32-bit number, the same bits are meant.
fn mask_of(v: &Value) -> u64 {
    v.as_u64().or_else(|| v.as_i64().map(|n| u64::from(n as u32))).unwrap_or(0)
}

fn namespaces_of(answer: &Value) -> Vec<SecurityNamespace> {
    let actions = |n: &Value| n["securityActions"].as_array().map(|a| a.iter().map(|x| (s(x, "name"), mask_of(&x["securityMask"]))).filter(|(name, bits)| !name.is_empty() && *bits != 0).collect()).unwrap_or_default();
    let hidden = |n: &Value| n["securityActions"].as_array().map(|a| a.iter().filter(|x| x["visible"].as_bool() == Some(false)).map(|x| s(x, "name")).collect()).unwrap_or_default();
    let shown = |n: &Value| n["securityActions"].as_array().map(|a| a.iter().map(|x| (s(x, "name"), s(x, "displayName"))).filter(|(name, shown)| !name.is_empty() && !shown.is_empty()).collect()).unwrap_or_default();
    list(answer).iter().map(|n| SecurityNamespace { id: s(n, "id").to_lowercase(), name: shown_name(n), resource_type: s(n, "resourceType"), actions: actions(n), hidden: hidden(n), shown: shown(n) }).collect()
}

/// The name of a thing as Milestone shows it.
fn shown_name(v: &Value) -> String {
    let shown = s(v, "displayName");
    if shown.is_empty() { s(v, "name") } else { shown }
}

/// Everything of one kind in a list whose groups have their own in them, whatever the depth.
fn within(answer: &Value, groups: &str, kind: &str) -> Vec<NamedRef> {
    fn walk(list: &[Value], groups: &str, kind: &str, out: &mut Vec<NamedRef>) {
        for x in list {
            if let Some(own) = x[kind].as_array() {
                out.extend(own.iter().map(|u| NamedRef { id: s(u, "id"), name: shown_name(u) }));
                walk(own, groups, kind, out);
            }
            if let Some(inner) = x[groups].as_array().filter(|_| groups != kind) {
                walk(inner, groups, kind, out);
            }
        }
    }
    let mut out = vec![];
    walk(list(answer), groups, kind, &mut out);
    let mut seen = std::collections::HashSet::new();
    out.retain(|x| seen.insert(x.id.to_lowercase()));
    out
}

/// The answer of "effectivePermissions": id in small letters (Milestone mixes the case) to mask.
fn masks_of(answer: &Value) -> HashMap<String, u64> {
    let data = answer.get("data").unwrap_or(answer);
    data["objectPermissions"].as_array().map(|a| a.iter().map(|o| (s(o, "id").to_lowercase(), mask_of(&o["mask"]))).collect()).unwrap_or_default()
}

/// The mask of each of `devices`, in their order; 0 for a device the answer does not name. The
/// answer also lists what is no device (the namespace itself, device groups): that is left out.
pub fn masks_for<'a>(devices: impl IntoIterator<Item = &'a str>, masks: &HashMap<String, u64>) -> Vec<u64> {
    devices.into_iter().map(|id| masks.get(&id.to_lowercase()).copied().unwrap_or(0)).collect()
}

/// A failed call. `message` is a sentence that can be shown; `status` is the HTTP status when there was one.
#[derive(Debug, Clone)]
pub struct MsError {
    pub message: String,
    pub status: Option<u16>,
    /// The identity server refused the user name or the password.
    pub bad_login: bool,
}

impl MsError {
    pub(crate) fn new(message: impl Into<String>) -> MsError {
        MsError { message: message.into(), status: None, bad_login: false }
    }

    /// The seconds until Milestone is asked again, when this is the word of the breaker
    /// (`NOT_ANSWERING`) and not an answer of Milestone.
    pub fn retry_in(&self) -> Option<u64> {
        if self.status != Some(503) {
            return None;
        }
        self.message.strip_prefix(NOT_ANSWERING)?.split(' ').next()?.parse().ok()
    }
}

impl MsError {
    /// When Milestone understood the request and refused a value (400): what it said about it,
    /// as it goes on after "Milestone did not accept this: ": without the request line, without
    /// its word "Property:", without a code or a full stop at its end, and starting with a small
    /// letter. None for every other failure.
    pub fn refusal(&self) -> Option<String> {
        if self.status != Some(400) {
            return None;
        }
        let said = self.message.split_once("failed (400): ").map(|(_, said)| said)?;
        let said: Vec<String> = said.split("; ").map(reason).filter(|one| !one.is_empty()).collect();
        (!said.is_empty()).then(|| said.join("; "))
    }

    /// Whether this is the refusal of something that was to be made or changed (not of a reading).
    pub fn refused_write(&self) -> bool {
        self.status == Some(400) && ["POST ", "PATCH ", "PUT ", "DELETE "].iter().any(|method| self.message.starts_with(method))
    }
}

/// `said` without a secret. One of up to three characters goes only where it stands as a word: a refused
/// password "a" would leave nothing readable of Milestone's reason.
fn without(said: &str, secret: &str) -> String {
    if secret.is_empty() || secret.chars().count() > 3 {
        return if secret.is_empty() { said.to_string() } else { said.replace(secret, "***") };
    }
    let mut out = String::with_capacity(said.len());
    let mut from = 0;
    for (at, found) in said.match_indices(secret) {
        let goes_on = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
        if !goes_on(said[..at].chars().next_back()) && !goes_on(said[at + found.len()..].chars().next()) {
            out.push_str(&said[from..at]);
            out.push_str("***");
            from = at + found.len();
        }
    }
    out + &said[from..]
}

/// One reason of Milestone inside a sentence of this service: "Password not complex enough
/// (VMO61014)." is "password not complex enough". A first word in capitals ("PTZ") stays.
fn reason(one: &str) -> String {
    let mut one = one.trim().trim_start_matches("Property:").trim().trim_end_matches('.').trim_end();
    if let Some((before, last)) = one.rsplit_once(' ') {
        let code = last.trim_matches(['(', ')', '[', ']']);
        let letters = code.bytes().take_while(u8::is_ascii_uppercase).count();
        if (2..=4).contains(&letters) && code.len() >= letters + 3 && code.bytes().skip(letters).all(|c| c.is_ascii_digit()) {
            one = before.trim_end().trim_end_matches(['.', ':', ',']).trim_end();
        }
    }
    let mut chars = one.chars();
    match (chars.next(), chars.clone().next()) {
        (Some(first), Some(second)) if first.is_uppercase() && (second.is_lowercase() || second == ' ') => first.to_lowercase().chain(chars).collect(),
        _ => one.to_string(),
    }
}

/// Whether a name says that its value is a secret: a password, a credential, the key of some
/// service. Only when the password was last changed is none.
pub fn secret_name(key: &str) -> bool {
    let k = key.to_lowercase();
    k != "passwordlastmodified" && ["password", "credential", "passphrase", "secret", "token", "community", "apikey", "api_key", "accesskey", "privatekey", "private_key"].iter().any(|word| k.contains(word))
}

/// Takes out everything named like a secret, however deep: nothing about the login of a device
/// leaves the service.
pub fn without_secrets(v: &mut Value) {
    match v {
        Value::Object(o) => {
            o.retain(|k, _| !secret_name(k));
            o.values_mut().for_each(without_secrets);
        }
        Value::Array(a) => a.iter_mut().for_each(without_secrets),
        _ => {}
    }
}

/// Whether `changes` (in the shape of a part) names anything `without_secrets` would take out.
pub fn names_a_secret(changes: &Value) -> bool {
    let mut clean = changes.clone();
    without_secrets(&mut clean);
    clean != *changes
}

impl std::fmt::Display for MsError {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

type Res<T> = Result<T, MsError>;

pub struct Milestone {
    http: reqwest::Client,
    base: String,
    username: String,
    /// The same user as Milestone names them, once it did (`signed_in_as`): for the log and for
    /// what is kept or counted per login, whatever way the name was typed.
    known_as: String,
    /// A Windows account (local or of a domain): its token comes another way (windows_login.rs).
    windows: bool,
    accept_untrusted: bool,
    /// Overwritten when the client goes (the session ended and its last request is through).
    password: zeroize::Zeroizing<String>,
    /// Who signed in through an external identity provider has no password here but this: the
    /// refresh token, good for one use, each answer bringing the next. `None` inside when it is used up.
    refresh: Option<std::sync::Mutex<Option<zeroize::Zeroizing<String>>>>,
    /// What this login has under way, with every other client of the same login.
    share: std::sync::Arc<Share>,
    /// The login of a signed-in user, kept in memory for the session: named in the log, and its
    /// password is tried once more at most (`gave_up`).
    session: bool,
    /// Milestone refused the login of this session: it is not sent again, so a password that was
    /// changed meanwhile cannot lock the account.
    gave_up: std::sync::atomic::AtomicBool,
    /// The client of the service's stored login: a refused login is not sent again for a while.
    hold: Option<std::sync::Arc<LoginHold>>,
    /// Shared with every other client of the same server.
    breaker: std::sync::Arc<Breaker>,
    /// The same for its requests for alarms and events (`alarms_or_events`).
    alarms: std::sync::Arc<Breaker>,
    /// The token, until when it is used, and when it runs out.
    token: Mutex<Option<(String, Instant, Instant)>>,
    /// Read once per connection: they change with a new version of Milestone, if at all.
    namespaces: tokio::sync::OnceCell<Vec<SecurityNamespace>>,
    mip_kinds: tokio::sync::OnceCell<Vec<MipKind>>,
    /// Per kind of device ("cameras") or item the permissions the task takes: every one a reading named so far.
    settable: std::sync::Mutex<HashMap<String, Vec<String>>>,
}

fn s(v: &Value, key: &str) -> String {
    v[key].as_str().unwrap_or("").to_string()
}

fn list(v: &Value) -> &[Value] {
    v["array"].as_array().map(|a| a.as_slice()).unwrap_or(&[])
}

/// An answer of Milestone in an error text: the first 300 characters.
fn cut(text: &str) -> String {
    crate::models::cut(text, 300)
}

/// The most of Milestone's own sentences about a failure: they go into answers, the log and Activity.
const SENTENCES_AT_MOST: usize = 1000;

/// What Milestone said about a failure: its own sentences when it gave some. Otherwise the start
/// of the answer without the values of the request it may repeat (`params`) and without anything
/// named like a secret; for a request that may carry a login (`quiet`) only how long it was.
fn error_text(body: &str, quiet: bool) -> String {
    let said = serde_json::from_str::<Value>(body).ok();
    if let Some(details) = said.as_ref().and_then(|v| v["error"]["details"].as_array()) {
        return crate::models::cut(&details.iter().filter_map(|d| d["errorText"].as_str()).collect::<Vec<_>>().join("; "), SENTENCES_AT_MOST);
    }
    match said {
        _ if quiet && body.trim().is_empty() => String::new(),
        _ if quiet => format!("an answer of {} bytes without a reason", body.len()),
        // A refusal of the web framework of the newer APIs (alarms, measured on 2026 R2):
        // `{"errors":{"field":["sentence"]}}` or the fields at the top, `{"field":["sentence"]}`.
        Some(v) if validation(&v).is_some() => validation(&v).unwrap_or_default(),
        Some(mut v) if v.is_object() || v.is_array() => {
            if let Some(o) = v.as_object_mut() {
                o.remove("params");
            }
            without_secrets(&mut v);
            cut(&v.to_string())
        }
        // An error page of the web server in front of Milestone (its own timeouts come like this): its title says it.
        _ if body.trim_start().get(..15).is_some_and(|start| start.to_ascii_lowercase().starts_with("<!doctype html") || start.to_ascii_lowercase().starts_with("<html")) => {
            let low = body.to_ascii_lowercase();
            let title = low.find("<title>").and_then(|from| low[from..].find("</title>").map(|to| body[from + 7..from + to].trim().trim_end_matches('.').to_string())).filter(|t| !t.is_empty());
            title.map_or_else(|| "the server answered with an error page".to_string(), |t| format!("the server answered with an error page: {}", cut(&t)))
        }
        _ => cut(body),
    }
}

/// The sentences of a refusal by field, "field: sentence; …", when the answer is nothing but that.
fn validation(v: &Value) -> Option<String> {
    let fields = v.get("errors").filter(|e| e.is_object()).unwrap_or(v).as_object()?;
    // A field named like a secret is not said: its sentence may repeat what was sent.
    let said: Vec<String> = fields.iter().filter(|(field, _)| !secret_name(field)).map(|(field, list)| {
        let sentences: Vec<&str> = list.as_array()?.iter().map(|s| s.as_str()).collect::<Option<_>>()?;
        (!sentences.is_empty()).then(|| format!("{}: {}", field.trim_start_matches("$."), sentences.join(" ")))
    }).collect::<Option<_>>()?;
    (!said.is_empty()).then(|| cut(&said.join("; ")))
}

/// The values of everything in a request that is named like a secret, the longest first.
/// What a request must not bring back in an error or a log line: its secrets, and for an online licence activation the
/// user name of My Milestone too (5.5), should Milestone repeat it. The longest first, so none is cut by a shorter one.
fn secrets_of(path: &str, body: Option<&Value>) -> Vec<String> {
    let mut secrets = body.map(secret_values).unwrap_or_default();
    if path.contains("task=ActivateLicense") {
        secrets.extend(body.and_then(|b| b["userName"].as_str()).filter(|u| !u.is_empty()).map(str::to_string));
        secrets.sort_by_key(|text| std::cmp::Reverse(text.len()));
    }
    secrets
}

pub(crate) fn secret_values(body: &Value) -> Vec<String> {
    fn walk(v: &Value, out: &mut Vec<String>) {
        match v {
            Value::Object(o) => o.iter().for_each(|(k, v)| match v.as_str() {
                Some(text) if secret_name(k) && !text.is_empty() => out.push(text.to_string()),
                _ => walk(v, out),
            }),
            Value::Array(a) => a.iter().for_each(|v| walk(v, out)),
            _ => {}
        }
    }
    let mut out = vec![];
    walk(body, &mut out);
    out.sort_by_key(|text| std::cmp::Reverse(text.len()));
    out
}

/// A path as this service builds them: nothing that climbs out of its place, cuts the address
/// short or starts a second query. The last check before a request goes out.
fn path_ok(path: &str) -> bool {
    !path.contains("..") && path.matches('?').count() <= 1 && !path.chars().any(|c| c == '#' || c == '\\' || c.is_control() || c.is_whitespace())
}

/// Whether a request may go out again after Milestone answered with a fault (5xx, no SQL
/// connection): reading and changing values may, and the tasks that set values or tidy up.
/// Creating, deleting and every other task may not: done twice they make two things, or the
/// second try fails on what the first one did.
fn may_repeat(method: &Method, path: &str) -> bool {
    match *method {
        Method::GET | Method::PATCH => true,
        Method::POST => ["task=ChangeSecurityPermissions", "task=ChangeOverallSecurityPermissions", "task=TaskCleanup"].iter().any(|task| path.ends_with(task)),
        _ => false,
    }
}

/// How a request goes out. `params`: a 400 with values is the answer (a task read). `again`: a
/// fault of Milestone is tried again. `quiet`: it may carry a login. `silent`: polled, detail in the log.
#[derive(Clone, Copy)]
struct How {
    params: bool,
    again: bool,
    quiet: bool,
    silent: bool,
    /// A 400 that carries `params` is the answer: the template of a rule or of an alarm definition.
    draft: bool,
    /// A 404 is an answer the caller expects ("not known"): detail in the log, not a warning.
    missing_ok: bool,
    /// A list is wanted whole: where the answer of a GET says that more follows, the further pages are
    /// read too (`further_pages`). Not for a caller that pages by itself (`page_of`, `poll`).
    whole: bool,
}

/// Where the answer of a list says that more of it follows (`_links.next`; [M] for alarms and events,
/// 6.16, 6.14: null on the last page), as it stands there. An error: it says so in a form nobody has seen.
fn next_of(answer: &Value) -> Result<Option<&str>, MsError> {
    match &answer["_links"]["next"] {
        Value::Null => Ok(None),
        Value::String(next) if next.is_empty() => Ok(None),
        Value::String(next) => Ok(Some(next)),
        _ => Err(MsError::new("Milestone gave a part of a list and named the rest in a way OpenXClient does not know, so the list was not read.")),
    }
}

/// The path of the further page `next` names, for a list asked as `asked` at `base`: only when it leads to
/// the same server and the same list with nothing changed but `page` and `size`. Anything else is not followed.
fn next_path(base: &str, asked: &str, next: &str) -> Option<String> {
    const REST: &str = "/api/rest/v1/";
    // The whole address of this server, or the path at it.
    let at_server = match next.get(..base.len()) {
        Some(server) if server.eq_ignore_ascii_case(base) => next.get(base.len()..)?,
        _ if next.starts_with('/') && !next.starts_with("//") => next,
        _ => return None,
    };
    let rest = at_server.get(..REST.len()).filter(|rest| rest.eq_ignore_ascii_case(REST)).and_then(|_| at_server.get(REST.len()..))?;
    let parts = |path: &str| -> (String, Vec<(String, String)>) {
        let (resource, query) = path.split_once('?').unwrap_or((path, ""));
        let decoded = |text: &str| percent_decoded(text).to_lowercase();
        let mut pairs: Vec<(String, String)> = query.split('&').filter(|pair| !pair.is_empty()).map(|pair| pair.split_once('=').unwrap_or((pair, ""))).map(|(key, value)| (decoded(key), decoded(value))).collect();
        pairs.sort();
        (resource.trim_matches('/').to_lowercase(), pairs)
    };
    let ((list, wanted), (named, mut got)) = (parts(asked), parts(rest));
    got.retain(|(key, _)| key != "page" && key != "size");
    (list == named && wanted == got && path_ok(rest)).then(|| rest.to_string())
}

/// `%41` as `A`; what is no such pair of digits stays as it is.
fn percent_decoded(text: &str) -> String {
    let bytes = text.as_bytes();
    let (mut out, mut at) = (Vec::with_capacity(bytes.len()), 0);
    while at < bytes.len() {
        let pair = bytes.get(at + 1..at + 3).and_then(|pair| std::str::from_utf8(pair).ok()).and_then(|pair| u8::from_str_radix(pair, 16).ok());
        match (bytes[at], pair) {
            (b'%', Some(byte)) => {
                out.push(byte);
                at += 3;
            }
            (byte, _) => {
                out.push(byte);
                at += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The upper end of a list read in pages: generous for a system of 20,000 cameras, and an end all the same.
const PAGES_AT_MOST: usize = 500;
const LISTED_AT_MOST: usize = 500_000;

fn ensure_success(result: &Value, what: &str) -> Res<()> {
    match result["result"]["state"].as_str() {
        Some(state) if !state.eq_ignore_ascii_case("Success") => Err(MsError::new(format!("{what}: state {state} {}", result["result"]["errorText"].as_str().unwrap_or("")))),
        _ => Ok(()),
    }
}

/// Where the identity server gives tokens to a page that signs in through it, and the client
/// Milestone has for web pages: both as its own Web Client uses them (measured on 2026 R2).
pub(crate) const TOKEN_ENDPOINT: &str = "/idp/connect/token";
pub(crate) const WEB_CLIENT_ID: &str = "VmsWebClient";

/// What a token says, read without checking it: Milestone checks its own tokens with every request.
pub(crate) fn claims_of(token: &str) -> Value {
    token
        .split('.')
        .nth(1)
        .and_then(|p| base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(p.trim_end_matches('=')).ok())
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        .unwrap_or(Value::Null)
}

/// The access token of an answer of the identity server, with the seconds it is good for.
pub struct Access {
    pub token: String,
    expires: u64,
}

impl Access {
    /// As a client keeps it: renewed two minutes before it runs out.
    fn kept(self) -> (String, Instant, Instant) {
        let now = Instant::now();
        (self.token, now + Duration::from_secs(self.expires.saturating_sub(120).max(30)), now + Duration::from_secs(self.expires))
    }
}

/// An answer of the identity server that gives tokens.
pub struct TokenAnswer {
    pub access: Access,
    refresh: Option<zeroize::Zeroizing<String>>,
}

impl TokenAnswer {
    pub fn read(json: &Value) -> Res<TokenAnswer> {
        let token = json["access_token"].as_str().ok_or_else(|| MsError::new("The identity server gave no token"))?.to_string();
        let refresh = json["refresh_token"].as_str().filter(|r| !r.is_empty()).map(|r| zeroize::Zeroizing::new(r.to_string()));
        Ok(TokenAnswer { access: Access { token, expires: json["expires_in"].as_u64().unwrap_or(3600).min(24 * 3600) }, refresh })
    }
}

/// The token goes as the password does (`Zeroizing`): overwritten, not just given back.
impl Drop for Milestone {
    fn drop(&mut self) {
        if let Some((token, ..)) = self.token.get_mut() {
            zeroize::Zeroize::zeroize(token);
        }
    }
}

/// The streams of a camera: in use, in their order; offered as (reference, name); the recordings one can go to.
pub struct CameraStreams {
    pub used: Vec<Value>,
    pub offered: Vec<(String, String)>,
    pub tracks: Vec<String>,
}

impl Milestone {
    /// A client with the login of a signed-in user. It has its own token, never that of the service.
    pub fn for_user(settings: &ConnectionSettings) -> Res<Milestone> {
        let mut client = Milestone::new(settings)?;
        client.session = true;
        client.share = share_of(&format!("user {}", settings.username.trim()));
        Ok(client)
    }

    /// The client of a user who signed in at Milestone's own page, with the tokens that came of
    /// it (api/external.rs). `name`: as Milestone names the user.
    pub fn for_external(settings: &ConnectionSettings, name: &str, answer: TokenAnswer) -> Res<Milestone> {
        let mut client = Milestone::for_user(&ConnectionSettings { username: name.to_string(), password: None, windows: false, ..settings.clone() })?;
        client.windows = false; // whatever the provider calls the user
        client.refresh = Some(std::sync::Mutex::new(answer.refresh));
        *client.token.get_mut() = Some(answer.access.kept());
        Ok(client)
    }

    /// The client the service keeps for its stored login (`Conn`): see `LoginHold`.
    pub(crate) fn held_by(mut self, hold: std::sync::Arc<LoginHold>) -> Milestone {
        self.hold = Some(hold);
        self
    }

    /// Why a session whose login was refused is over, for its user.
    pub fn over_because(&self) -> &'static str {
        if self.refresh.is_some() { EXTERNAL_LOGIN_OVER } else { LOGIN_OVER }
    }

    /// Whether the user signed in through an external identity provider.
    pub fn is_external(&self) -> bool {
        self.refresh.is_some()
    }

    /// The name Milestone knows the user of this client by: OpenXClient's own name for a user of
    /// an external identity provider says the provider too (api/external.rs).
    pub fn milestone_name(&self) -> &str {
        if self.refresh.is_some() { &self.username } else { &self.known_as }
    }

    /// Whether Milestone refused the login of this session: the session is over.
    pub fn gave_up(&self) -> bool {
        self.gave_up.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Whose login a request goes out with, for the log: "as=service" or "as=<user name>".
    pub(crate) fn tag(&self) -> String {
        if self.session { crate::log::kv("as", &self.known_as) } else { "as=service".to_string() }
    }

    /// The user as Milestone named them: one person is one login to the slots, the kept lists
    /// and the log, whether `.\anna`, `PC\anna` or `anna@corp.example` was typed.
    pub fn signed_in_as(&mut self, name: &str) {
        self.known_as = name.to_string();
        self.share = share_of(&format!("user {}", name.trim()));
    }

    /// The places a request of this login to the management server needs when it goes by another
    /// way than `go` (the SOAP calls of `recorders::server_command`): one of the login's share
    /// first, then one of all six, as `go` takes them. Held until dropped.
    pub(crate) async fn places(&self) -> Res<(tokio::sync::SemaphorePermit<'_>, tokio::sync::SemaphorePermit<'static>)> {
        let own = self.share.slots.acquire().await.map_err(|_| MsError::new("The connection was closed"))?;
        Ok((own, SLOTS.acquire().await.map_err(|_| MsError::new("The connection was closed"))?))
    }

    /// The breaker of this client's server.
    pub fn breaker(&self) -> &Breaker {
        &self.breaker
    }

    /// The breaker a request of the configuration API is counted by: the one place that decides it.
    fn breaker_of(&self, path: &str) -> &Breaker {
        if alarms_or_events(path) { &self.alarms } else { &self.breaker }
    }

    pub fn new(settings: &ConnectionSettings) -> Res<Milestone> {
        let base = settings.server_url.trim().trim_end_matches('/').to_string();
        if !base.starts_with("https://") && !base.starts_with("http://") {
            return Err(MsError::new("The server address must start with https:// or http://"));
        }
        let http = http_client(settings.accept_invalid_certificates)?;
        Ok(Milestone {
            http,
            base,
            username: settings.username.clone(),
            known_as: settings.username.clone(),
            windows: settings.is_windows(),
            accept_untrusted: settings.accept_invalid_certificates,
            password: zeroize::Zeroizing::new(settings.password.clone().unwrap_or_default()),
            refresh: None,
            share: share_of("service"),
            session: false,
            gave_up: std::sync::atomic::AtomicBool::new(false),
            hold: None,
            breaker: breaker(settings.server_url.trim().trim_end_matches('/')),
            alarms: breaker(&format!("{}{ALARMS_AND_EVENTS}", settings.server_url.trim().trim_end_matches('/'))),
            token: Mutex::new(None),
            namespaces: tokio::sync::OnceCell::new(),
            mip_kinds: tokio::sync::OnceCell::new(),
            settable: std::sync::Mutex::new(HashMap::new()),
        })
    }

    /// What this client holds that must never be written anywhere: the password of its login and
    /// its token, for the last look over a server report before it leaves the service.
    pub(crate) fn secrets(&self) -> Vec<String> {
        let token = self.token.try_lock().ok().and_then(|kept| kept.as_ref().map(|t| t.0.clone()));
        let refresh = self.refresh.as_ref().and_then(|r| r.lock().unwrap_or_else(|e| e.into_inner()).as_ref().map(|r| r.to_string()));
        [Some(self.password.to_string()), token, refresh].into_iter().flatten().filter(|s| s.len() >= 4).collect()
    }

    /// What the reading of Milestone's own logs (mslogs.rs) works with: the address and the HTTP client.
    pub(crate) fn base(&self) -> &str {
        &self.base
    }

    pub(crate) fn http(&self) -> &reqwest::Client {
        &self.http
    }

    /// Why a request did not reach the server, as a sentence.
    pub(crate) fn unreachable(&self, e: &reqwest::Error) -> MsError {
        let mut why = vec![];
        let mut source = e.source();
        while let Some(inner) = source {
            why.push(inner.to_string());
            source = inner.source();
        }
        self.did_not_answer(e.is_timeout(), &why.join(" | "), &why.last().cloned().unwrap_or_else(|| e.to_string()))
    }

    /// `chain`: everything the error says, for its cause; `why`: what is told of it.
    fn did_not_answer(&self, timed_out: bool, chain: &str, why: &str) -> MsError {
        let cause = cause_of(timed_out, chain);
        let hint = if cause == Some(UNTRUSTED) { " Its certificate is not trusted by this computer: accept untrusted certificates to connect anyway." } else { "" };
        MsError::new(format!("{} did not answer{}: {}.{hint}", self.base, cause.map(|c| format!(" ({c})")).unwrap_or_default(), why.trim_end_matches('.')))
    }

    // ---------- login

    pub(crate) async fn token(&self, force: bool) -> Res<String> {
        Ok(self.token_expiring(force).await?.0)
    }

    /// The token with the moment it runs out, for what has to be renewed along with it
    /// (the token for the recording servers, recorders.rs).
    pub(crate) async fn token_expiring(&self, force: bool) -> Res<(String, Instant)> {
        self.token_for(force, false).await
    }

    /// `entered`: the request this is for has passed the breaker already.
    async fn token_for(&self, force: bool, entered: bool) -> Res<(String, Instant)> {
        let mut kept = self.token.lock().await;
        if self.gave_up() {
            return Err(MsError { message: self.over_because().into(), status: Some(401), bad_login: true });
        }
        if !force {
            if let Some((token, until, expires)) = kept.as_ref() {
                if Instant::now() < *until {
                    return Ok((token.clone(), *expires));
                }
            }
        }
        if let Some(hold) = &self.hold {
            hold.enter()?;
        }
        let ours = if entered { None } else { Some(self.breaker.enter()?) };
        let started = Instant::now();
        let asked = if self.windows { crate::windows_login::TOKEN_PATH } else if self.refresh.is_some() { TOKEN_ENDPOINT } else { "/API/IDP/connect/token" };
        let answer = if self.windows { self.ask_as_windows_user().await } else if self.refresh.is_some() { self.ask_with_refresh_token().await } else { self.ask_as_basic_user(asked).await };
        let (status, location, body) = match answer {
            Ok(answer) => answer,
            Err(e) => {
                // A refusal is an answer; what has no status is none.
                let refused = e.status.is_some();
                if let Some(ours) = ours {
                    ours.leave((!refused).then_some(e.message.as_str()));
                }
                if self.session && (e.bad_login || e.message == crate::windows_login::NO_ROLE) {
                    *kept = None;
                    self.gave_up.store(true, std::sync::atomic::Ordering::Relaxed);
                }
                if let Some(hold) = self.hold.as_ref().filter(|_| e.bad_login || e.message == crate::windows_login::NO_ROLE) {
                    hold.refuse(&self.base, &e);
                }
                crate::warn!("token {} {} ms={} {}", if refused { "refused" } else { "not renewed" }, self.tag(), started.elapsed().as_millis(), crate::log::kv("said", &e.message));
                return Err(e);
            }
        };
        // http://… that answers "go to https://…": said as that, to whoever sets the address.
        let elsewhere = location.filter(|_| (300..400).contains(&status)).and_then(|l| reqwest::Url::parse(&format!("{}{asked}", self.base)).ok().and_then(|from| sends_on(&from, &l, asked)));
        if let Some(ours) = ours {
            ours.leave(no_answer(status, &body).then_some("the identity server answered with a fault"));
        }
        if !(200..300).contains(&status) {
            let said: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
            let bad_login = said["error"] == "invalid_grant";
            if bad_login && self.session {
                *kept = None;
                self.gave_up.store(true, std::sync::atomic::Ordering::Relaxed);
            }
            // The identity server names no password, but whatever else answers at an address typed wrong may repeat the form.
            // Measured on 2026 R2: "ChangePassword" comes only with the right password, a wrong one is "InvalidCredentials".
            let new_one = bad_login && said["error_code"] == "ChangePassword";
            let mut message = if new_one { NEW_PASSWORD_FIRST.to_string() } else if bad_login { if self.is_external() { EXTERNAL_LOGIN_OVER.to_string() } else { "Wrong user name or password".to_string() } } else { format!("Login failed ({status}): {}", elsewhere.unwrap_or_else(|| error_text(&body, self.windows || self.is_external()))) };
            if !bad_login && !self.password.is_empty() {
                // As it is, and as the form carried it ("%21" for "!").
                let in_form = reqwest::Url::parse_with_params("http://localhost/", [("", self.password.as_str())]).ok().and_then(|u| u.query().map(|q| q.trim_start_matches('=').to_string()));
                for form in [Some(self.password.to_string()), in_form].into_iter().flatten().filter(|f| !f.is_empty()) {
                    message = message.replace(&form, "***");
                }
            }
            crate::warn!("token refused {} status={status} ms={} {}", self.tag(), started.elapsed().as_millis(), crate::log::kv("said", if new_one { "a new password has to be set first" } else if bad_login && self.is_external() { "the refresh token is no longer taken" } else if bad_login { "the user name or the password is wrong, or the account is locked" } else { &message }));
            let e = MsError { message, status: Some(status), bad_login };
            if let Some(hold) = self.hold.as_ref().filter(|_| bad_login) {
                hold.refuse(&self.base, &e);
            }
            return Err(e);
        }
        let json: Value = serde_json::from_str(&body).map_err(|_| MsError::new("The identity server gave an answer that is not JSON. Is this a Milestone management server?"))?;
        let TokenAnswer { access, refresh } = TokenAnswer::read(&json)?;
        if let Some(kept) = &self.refresh {
            *kept.lock().unwrap_or_else(|e| e.into_inner()) = refresh;
        }
        let expires = access.expires;
        let now = access.kept();
        let answer = (now.0.clone(), now.2);
        *kept = Some(now);
        if let Some(hold) = &self.hold {
            hold.clear(&self.base);
        }
        crate::debug!("token renewed {} ms={} expires_in_s={expires}", self.tag(), started.elapsed().as_millis());
        Ok(answer)
    }

    /// The answer to the request for a token: (status, where it sends on to, body).
    async fn ask_as_basic_user(&self, path: &str) -> Res<(u16, Option<String>, String)> {
        let form = [("grant_type", "password"), ("client_id", CLIENT_ID), ("username", self.username.as_str()), ("password", self.password.as_str())];
        self.ask_identity_server(path, &form).await
    }

    /// The same for who signed in through an external identity provider (measured on 2026 R2: the
    /// refresh token is good once, the answer brings the next; a used one is `invalid_grant`).
    /// Without one (Milestone gave none, or the answer to the last one got lost) the sign-in is over.
    async fn ask_with_refresh_token(&self) -> Res<(u16, Option<String>, String)> {
        let refresh = self.refresh.as_ref().and_then(|r| r.lock().unwrap_or_else(|e| e.into_inner()).clone());
        let Some(refresh) = refresh else { return Err(MsError { message: EXTERNAL_LOGIN_OVER.into(), status: Some(400), bad_login: true }) };
        let form = [("grant_type", "refresh_token"), ("client_id", WEB_CLIENT_ID), ("refresh_token", refresh.as_str())];
        self.ask_identity_server(TOKEN_ENDPOINT, &form).await
    }

    /// A form to the identity server: (status, where it sends on to, body). Nothing of it is logged.
    async fn ask_identity_server(&self, path: &str, form: &[(&str, &str)]) -> Res<(u16, Option<String>, String)> {
        let resp = self.http.post(format!("{}{path}", self.base)).form(form).send().await.map_err(|e| self.unreachable(&e))?;
        let (status, location) = (resp.status().as_u16(), resp.headers().get(reqwest::header::LOCATION).and_then(|l| l.to_str().ok()).map(str::to_string));
        Ok((status, location, resp.text().await.unwrap_or_default()))
    }

    /// A request to the identity server that needs no login, through the breaker: what it offers,
    /// its keys, the exchange of a code (`form`). Nothing of it is logged but that it failed.
    pub(crate) async fn identity(&self, path: &str, form: Option<&[(&str, &str)]>) -> Res<(u16, Option<String>, String)> {
        let ours = self.breaker.enter()?;
        let answer = match form {
            Some(form) => self.ask_identity_server(path, form).await,
            None => async {
                let resp = self.http.get(format!("{}{path}", self.base)).send().await.map_err(|e| self.unreachable(&e))?;
                let (status, location) = (resp.status().as_u16(), resp.headers().get(reqwest::header::LOCATION).and_then(|l| l.to_str().ok()).map(str::to_string));
                Ok((status, location, resp.text().await.unwrap_or_default()))
            }.await,
        };
        match &answer {
            Ok((status, _, body)) => ours.leave(no_answer(*status, body).then_some("the identity server answered with a fault")),
            Err(e) => ours.leave(Some(e.message.as_str())),
        }
        answer
    }

    /// The same for a Windows account. What has a status is a refusal, with the sentence for the user.
    async fn ask_as_windows_user(&self) -> Res<(u16, Option<String>, String)> {
        use crate::windows_login::{ask, Failed, NO_ROLE};
        let refused = |message: String, status: u16, bad_login: bool| MsError { message, status: Some(status), bad_login };
        match ask(&self.base, &self.username, &self.password, self.accept_untrusted, &format!("grant_type=windows_credentials&client_id={CLIENT_ID}")).await {
            Ok(a) => Ok((a.status, a.location, a.body)),
            Err(Failed::Unreachable { timed_out, why }) => Err(self.did_not_answer(timed_out, &why, &why)),
            Err(Failed::Refused(sentence)) => Err(refused(sentence.into(), 401, true)),
            Err(Failed::NoRole) => Err(refused(NO_ROLE.into(), 403, false)),
            Err(Failed::Not(sentence)) => Err(refused(sentence, 403, false)),
        }
    }

    /// Logs in and says who this is: (name, SID). The SID is the `sub` of the token.
    pub async fn who_am_i(&self) -> Res<(String, String)> {
        let token = self.token(true).await?;
        let claims = claims_of(&token);
        let name = claims["name"].as_str().unwrap_or(&self.username).to_string();
        Ok((name, s(&claims, "sub").to_uppercase()))
    }

    /// Whether the user of this client is a built-in administrator, asked with that user's own
    /// token. Milestone says so itself with the user's own effective permissions (measured on
    /// 2026 R2: "isAdministrator", also for someone who is in the role through a Windows group);
    /// where it does not, the members of the built-in administrative roles are looked through.
    /// A user who may not even read the roles is not one.
    pub async fn is_administrator(&self, sid: &str) -> Res<bool> {
        if let Ok(own) = self.get(&format!("effectivePermissions/{}", crate::catalog::MANAGEMENT_SERVER)).await {
            if own.get("data").unwrap_or(&own)["isAdministrator"] == true {
                return Ok(true);
            }
        }
        if sid.trim().is_empty() {
            return Ok(false);
        }
        let roles = match self.roles().await {
            Ok(r) => r,
            Err(e) if matches!(e.status, Some(401 | 403)) => return Ok(false),
            Err(e) => return Err(e),
        };
        // A role whose members Milestone does not let this login read is not one it is in charge
        // of; a reading that got no answer is not "no": it is the error, unless another role says yes.
        let mut unread = None;
        for role in roles.iter().filter(|r| r.role_type != "UserDefined") {
            match self.role_members(&role.id).await {
                Ok(members) if members.iter().any(|m| m.sid.eq_ignore_ascii_case(sid)) => return Ok(true),
                Err(e) if !matches!(e.status, Some(400..=499)) => unread = Some(e),
                _ => {}
            }
        }
        unread.map_or(Ok(false), Err)
    }

    /// Whether this login is a built-in administrator now, for a session that asks again: what
    /// Milestone says itself. A refusal (401, 403) is "no": who may not even ask is none. No
    /// answer at all (nothing, a 5xx) is an error, never "no": a moment without an answer must
    /// not take an administrator's rights away. A Milestone that does not say (no such field,
    /// no such address) is asked the long way.
    pub async fn administrator_now(&self, sid: &str) -> Res<bool> {
        match self.get(&format!("effectivePermissions/{}", crate::catalog::MANAGEMENT_SERVER)).await {
            Ok(own) => match own.get("data").unwrap_or(&own)["isAdministrator"].as_bool() {
                Some(said) => Ok(said),
                None => self.is_administrator(sid).await,
            },
            Err(e) if matches!(e.status, Some(401 | 403)) => Ok(false),
            Err(e) if matches!(e.status, Some(400..=499)) && !no_answer(e.status.unwrap_or(0), &e.message) => self.is_administrator(sid).await,
            Err(e) => Err(e),
        }
    }

    // ---------- transport

    /// Every call is one line in the log: what was asked, with whose login, how it ended, how long
    /// it waited (for its turn as a permission task, for a free slot), how long Milestone took and
    /// how often it was tried again, under the id of the request of the page that caused it.
    async fn send(&self, method: Method, path: &str, body: Option<Value>, accept_params: bool) -> Res<Value> {
        let again = may_repeat(&method, path);
        self.go(method, path, body, How { params: accept_params, again, quiet: false, silent: false, draft: false, missing_ok: false, whole: true }, "").await
    }

    /// One request, and for a list that is wanted whole the further pages Milestone names.
    async fn go(&self, method: Method, path: &str, body: Option<Value>, how: How, note: &str) -> Res<Value> {
        let whole = how.whole && method == Method::GET;
        let first = self.go_once(method, path, body, how, note).await?;
        if whole && first["array"].is_array() { self.further_pages(path, first, how, note).await } else { Ok(first) }
    }

    /// The pages after the first one of the list `path`, each a request like any other (the same login, slots,
    /// breaker, time limit and tries), until Milestone names no further one: the caller gets the whole `array`.
    /// A page that fails, a further page that is not of this list at this server, one named twice, or more
    /// than `PAGES_AT_MOST` pages or `LISTED_AT_MOST` items: an error, never a part of the list as the whole.
    /// [U] whether Config REST pages a configuration list at all (6.2): the first list that needed it says so in the log.
    async fn further_pages(&self, path: &str, mut first: Value, how: How, note: &str) -> Res<Value> {
        let Some(mut next) = next_of(&first)?.map(str::to_string) else { return Ok(first) };
        let list = path.split('?').next().unwrap_or(path).to_string();
        let mut items = first["array"].as_array_mut().map(std::mem::take).unwrap_or_default();
        let mut pages = 1;
        let failed = |pages: usize, why: &str| {
            crate::error!("a list of Milestone was not read to its end and is not used {} pages={pages} {} {}", crate::log::kv("list", &list), crate::log::kv("why", why), self.tag());
            MsError::new(format!("Milestone gave only a part of the list ({list}), and the rest could not be read: {why}."))
        };
        loop {
            let Some(follow) = next_path(&self.base, path, &next) else { return Err(failed(pages, "the further page it names is not of this list at this server")) };
            if pages >= PAGES_AT_MOST || items.len() >= LISTED_AT_MOST {
                return Err(failed(pages, "it has more pages or items than OpenXClient reads of one list"));
            }
            let mut page = self.go_once(Method::GET, &follow, None, how, note).await?;
            let mut got = page["array"].as_array_mut().map(std::mem::take).unwrap_or_default();
            pages += 1;
            let more = next_of(&page)?.map(str::to_string);
            // An empty page ends the list, whatever it names.
            if got.is_empty() {
                break;
            }
            items.append(&mut got);
            match more {
                Some(again) if again == next => return Err(failed(pages, "the same further page was named twice")),
                Some(further) => next = further,
                None => break,
            }
        }
        crate::info!("a list of Milestone came in pages {} pages={pages} items={} {}", crate::log::kv("list", &list), items.len(), self.tag());
        first["array"] = Value::Array(items);
        first["_links"]["next"] = Value::Null;
        Ok(first)
    }

    async fn go_once(&self, method: Method, path: &str, body: Option<Value>, how: How, note: &str) -> Res<Value> {
        if !path_ok(path) {
            crate::error!("{method} {} not sent: not an address this service builds {}", crate::log::kv("path", &cut(path)), self.tag());
            return Err(MsError::new("The address of this request is not one OpenXClient sends, so it was not sent."));
        }
        // A Milestone that does not answer is not asked by everyone at once: said before any waiting.
        // The server itself first, whatever the request is for: while it is left alone, so are its alarms.
        let counted = self.breaker_of(path);
        if let Some((held, seconds)) = [&*self.breaker, counted].into_iter().find_map(|b| b.wait().map(|seconds| (b, seconds))) {
            STATS.held_back.fetch_add(1, Relaxed);
            crate::debug!("{method} {path} not sent: Milestone is not answering retry_in_s={seconds} {}", self.tag());
            return Err(held.held(seconds));
        }
        // Waited for before a slot is taken, so that a line of these does not hold up everything else.
        let asked = Instant::now();
        let paced = is_permission_task(path, how.params);
        if paced {
            if self.share.paced_waiting.load(Relaxed) >= PACED_WAITING_AT_MOST {
                return Err(MsError { message: TOO_MANY_PACED.into(), status: Some(429), bad_login: false });
            }
            self.share.paced_waiting.fetch_add(1, Relaxed);
            let (_mine, _line) = (InLine(&self.share.paced_waiting), InLine::new(&STATS.pace_queued, &STATS.pace_queued_most));
            permission_turn().await;
        }
        let pace_ms = asked.elapsed().as_millis() as u64;
        if paced {
            STATS.paced.fetch_add(1, Relaxed);
            STATS.pace_ms.fetch_add(pace_ms, Relaxed);
            STATS.pace_ms_most.fetch_max(pace_ms, Relaxed);
        }
        let lined_up = Instant::now();
        // The login's own share first: its fifth request waits there, not in a slot of all.
        let (mut own, mut slot) = {
            let _line = InLine::new(&STATS.queued, &STATS.queued_most);
            let own = self.share.slots.acquire().await.map_err(|_| MsError::new("The connection was closed"))?;
            (Some(own), Some(SLOTS.acquire().await.map_err(|_| MsError::new("The connection was closed"))?))
        };
        let waited = lined_up.elapsed().as_millis() as u64;
        STATS.calls.fetch_add(1, Relaxed);
        STATS.wait_ms.fetch_add(waited, Relaxed);
        STATS.wait_ms_most.fetch_max(waited, Relaxed);
        // What a request with a login may bring back in an error: taken out before anything is said
        // (Activity names the reason of every refusal).
        let secrets = secrets_of(path, body.as_ref());
        let started = Instant::now();
        let (mut tries, mut status) = (0u32, None);
        let result = {
            let _flying = InLine::new(&STATS.in_flight, &STATS.in_flight_most);
            match counted.enter() {
                Ok(entered) => self.send_now(entered, method.clone(), path, body, how, &mut tries, &mut status, (&mut own, &mut slot)).await,
                Err(e) => Err(e),
            }
        }
        .map_err(|mut e| {
            secrets.iter().for_each(|secret| e.message = without(&e.message, secret));
            e
        });
        drop((own, slot));
        let ms = started.elapsed().as_millis();
        if tries > 0 {
            STATS.retries.fetch_add(u64::from(tries), Relaxed);
        }
        let line = format!("{method} {path} status={} ms={ms} wait_ms={waited}{} retries={tries} {}{note}", status.or(result.as_ref().err().and_then(|e| e.status)).map_or("-".to_string(), |s| s.to_string()), if paced { format!(" turn_ms={pace_ms}") } else { String::new() }, self.tag());
        // What the service asks by itself again and again: its first failure and when it works again, not every repeat.
        let background = crate::log::rid().is_empty();
        let again = endpoint(&method, path);
        crate::statistics::milestone_call(ms as u64, waited, result.is_ok());
        if result.is_ok() {
            crate::log::recovered("milestone", &again, &again);
        }
        match &result {
            Ok(_) if ms >= 3000 => crate::warn!("{line} slow=true"),
            // What is polled, and what the service reads by itself in the background, is detail.
            Ok(_) if how.silent || (method == Method::GET && crate::log::rid().is_empty()) => crate::debug!("{line}"),
            Ok(_) => crate::info!("{line}"),
            Err(e) => {
                STATS.failed.fetch_add(1, Relaxed);
                note_failure(&method, path, e);
                // Its own sentence without the request line, which the line has already.
                let said = crate::log::kv("said", e.message.split_once("): ").map_or(e.message.as_str(), |(_, said)| said));
                match e.status {
                    _ if e.retry_in().is_some() => crate::debug!("{line} {said}"),
                    Some(404) if how.missing_ok => crate::debug!("{line} {said}"),
                    // What Milestone does not have (any more), does not allow or does not take is an answer, not a fault.
                    Some(400..=499) if !no_answer(400, &e.message) => crate::warn!("{line} {said}"),
                    _ if background => crate::log::trouble("milestone", &again, &format!("{line} {said}")),
                    _ => crate::error!("{line} {said}"),
                }
            }
        }
        result
    }

    /// `how.again`: whether a fault of Milestone is tried again (a token that ran out always is).
    /// `how.quiet`: the request may carry a login, so nothing of a raw answer gets into the error.
    /// Counts in `tries` how often it was sent again and leaves the last status in `last`. Every
    /// answer and every lack of one is told to the breaker, which the caller has `entered`.
    /// `slots`: the login's own share and the slot of the request, both given back while it waits
    /// to be tried again: four requests of one login that wait would hold up all its others.
    #[allow(clippy::too_many_arguments)] // one request on its way, taken apart by its one caller
    async fn send_now<'a>(&'a self, mut entered: Entered<'a>, method: Method, path: &str, body: Option<Value>, how: How, tries: &mut u32, last: &mut Option<u16>, slots: (&mut Option<tokio::sync::SemaphorePermit<'a>>, &mut Option<tokio::sync::SemaphorePermit<'static>>)) -> Res<Value> {
        let (own, slot) = slots;
        let url = format!("{}/api/rest/v1/{}", self.base, path.trim_start_matches('/'));
        let mut fresh_token = false;
        let mut attempt = 0u32;
        loop {
            // The token is the server's own business: for a request for alarms or events it is counted there, not here.
            let of_server = !alarms_or_events(path);
            let token = match self.token_for(fresh_token, of_server).await {
                Ok((token, _)) => token,
                Err(e) => {
                    // No answer of the identity server, or a fault of it (5xx, no SQL connection), counts like
                    // no answer of the server; a refused login does not. Else a server that is out of
                    // breath while the token has run out would close the breaker with every request.
                    if of_server {
                        entered.leave(e.status.is_none_or(|status| no_answer(status, &e.message)).then_some(e.message.as_str()));
                    }
                    return Err(e);
                }
            };
            let mut request = self.http.request(method.clone(), &url).bearer_auth(token);
            if let Some(b) = &body {
                request = request.json(b);
            }
            let resp = match request.send().await {
                Ok(resp) => resp,
                Err(e) => {
                    let e = self.unreachable(&e);
                    entered.leave(Some(&e.message));
                    return Err(e);
                }
            };
            let status = resp.status().as_u16();
            *last = Some(status);
            let text = match resp.text().await {
                Ok(text) => text,
                // Milestone did it, and what it said about it is lost: not the same as an empty answer.
                Err(_) if (200..300).contains(&status) => {
                    entered.leave(None);
                    return Err(MsError::new(format!("{method} {path}: Milestone answered {status}, but the answer could not be read. Look in Management Client for what came of it.")));
                }
                Err(_) => String::new(),
            };
            let faulty = no_answer(status, &text);
            entered.leave(faulty.then(|| format!("{status} {}", error_text(&text, true))).as_deref());
            if (200..300).contains(&status) {
                return if text.trim().is_empty() { Ok(json!({})) } else { serde_json::from_str(&text).map_err(|_| MsError::new(format!("{method} {path}: the answer is not JSON"))) };
            }
            fresh_token = status == 401;
            let transient = status == 401 || faulty;
            if transient && attempt < 3 && (how.again || status == 401) {
                crate::warn!("{method} {path} status={status} trying again attempt={} of=3 {}", attempt + 1, self.tag());
                // Waiting is done without a slot: six requests that wait for another try (and, as
                // permission tasks, for their turn) would hold up every other request meanwhile.
                slot.take();
                own.take();
                tokio::time::sleep(Duration::from_millis(500 * 2u64.pow(attempt))).await;
                attempt += 1;
                *tries = attempt;
                if is_permission_task(path, how.params) {
                    permission_turn().await;
                }
                *own = Some(self.share.slots.acquire().await.map_err(|_| MsError::new("The connection was closed"))?);
                *slot = Some(SLOTS.acquire().await.map_err(|_| MsError::new("The connection was closed"))?);
                // Not once more when Milestone was given up on meanwhile.
                entered = self.breaker_of(path).enter()?;
                continue;
            }
            if how.draft && status == 400 {
                if let Ok(answer) = serde_json::from_str::<Value>(&text) {
                    if answer["params"].is_object() {
                        return Ok(answer);
                    }
                }
            }
            if how.params && status == 400 {
                if let Ok(bad) = serde_json::from_str::<Value>(&text) {
                    // A Clear task that was sent other numbers than Milestone counts names a property
                    // and still gives the numbers as they are now.
                    if bad["params"].is_object() && (bad["error"]["details"][0]["property"].is_null() || bad["params"]["clearedDeviceCount"].is_number() || bad["params"]["clearedDeviceCount"].is_string()) {
                        return Ok(bad);
                    }
                }
            }
            return Err(MsError { message: format!("{method} {path} failed ({status}): {}", error_text(&text, how.quiet)), status: Some(status), bad_login: false });
        }
    }

    /// Any request of the configuration API, for the parts of the service that speak to further
    /// resources (device groups, tasks of a recording server).
    pub(crate) async fn call(&self, method: Method, path: &str, body: Option<Value>) -> Res<Value> {
        self.send(method, path, body, false).await
    }

    /// As `call`, for a request that does no harm when it goes out twice (a device into a group,
    /// or out of it): tried again after a fault of Milestone, like reading is.
    pub(crate) async fn call_again(&self, method: Method, path: &str, body: Option<Value>) -> Res<Value> {
        self.go(method, path, body, How { params: false, again: true, quiet: false, silent: false, draft: false, missing_ok: false, whole: false }, "").await
    }

    /// A request that must not go out twice (adding a hardware): sent once, and again only when the
    /// token had run out. It may hold the password of a device, so its body is never logged, what
    /// Milestone said about it only as far as it is its own sentence, and the error it gives (and
    /// the line in the log) has every secret of the body taken out, should Milestone have repeated one.
    pub(crate) async fn call_once(&self, method: Method, path: &str, body: Value) -> Res<Value> {
        self.go(method, path, Some(body), How { params: false, again: false, quiet: true, silent: false, draft: false, missing_ok: false, whole: false }, "").await
    }

    /// A change that must not go out twice (a comment on an alarm would stand twice in its
    /// history), and that carries no login: sent once, and again only when the token had run out.
    pub(crate) async fn change_once(&self, method: Method, path: &str, body: Value) -> Res<Value> {
        self.go(method, path, Some(body), How { params: false, again: false, quiet: false, silent: false, draft: false, missing_ok: false, whole: false }, "").await
    }

    /// A request to Milestone's template of a rule or an alarm definition (`POST rules?definitions`):
    /// its 400 with `params` (what it still asks for, with `definitions` and an `error`) is the
    /// answer, as is a 201 when the body was complete. Sent once: it may create.
    pub(crate) async fn template(&self, path: &str, body: Value) -> Res<Value> {
        self.go(Method::POST, path, Some(body), How { params: false, again: false, quiet: false, silent: false, draft: true, missing_ok: false, whole: false }, "").await
    }

    /// Reads how far a task is while it is followed, several times a second, or what changed of the
    /// alarms, every few seconds: detail in the log. Whoever asks says what went wrong. Not sent
    /// again after a fault of Milestone: the next reading comes anyway.
    /// One page of a list whose caller pages by itself (`page`, `size` in `path`; alarms, the event log):
    /// what Milestone answers, with its `_links`, and nothing read beyond it.
    pub(crate) async fn page_of(&self, path: &str) -> Res<Value> {
        self.go(Method::GET, path, None, How { params: false, again: true, quiet: false, silent: false, draft: false, missing_ok: false, whole: false }, "").await
    }

    pub(crate) async fn poll(&self, path: &str) -> Res<Value> {
        self.go(Method::GET, path, None, How { params: false, again: false, quiet: true, silent: true, draft: false, missing_ok: false, whole: false }, "").await
    }

    /// Reads something that may well not exist (the name of an event type a rule names): a 404
    /// is detail in the log, as the caller takes it for "not known".
    pub(crate) async fn look_up(&self, path: &str) -> Res<Value> {
        self.go(Method::GET, path, None, How { params: false, again: true, quiet: false, silent: false, draft: false, missing_ok: true, whole: false }, "").await
    }

    async fn get(&self, path: &str) -> Res<Value> {
        self.send(Method::GET, path, None, false).await
    }

    async fn post(&self, path: &str, body: Value) -> Res<Value> {
        self.send(Method::POST, path, Some(body), false).await
    }

    /// Permission tasks are read by calling them without values: the server answers 400
    /// "parameters missing" together with the current values in `params`.
    async fn task_params(&self, path: &str, body: Value) -> Res<Map<String, Value>> {
        let node = self.send(Method::POST, path, Some(body), true).await?;
        node["params"].as_object().cloned().ok_or_else(|| MsError::new(format!("{path}: no values returned")))
    }

    // ---------- site, roles, users

    pub async fn site(&self) -> Res<(String, String)> {
        let sites = self.get("sites").await?;
        let site = list(&sites).first().cloned().unwrap_or(Value::Null);
        Ok((s(&site, "name"), s(&site, "version")))
    }

    /// The recording servers as Milestone lists them, one request. What the fields mean is
    /// read in recorders.rs.
    pub async fn recording_servers(&self) -> Res<Vec<Value>> {
        Ok(list(&self.get("recordingServers").await?).to_vec())
    }

    /// Every camera as Milestone lists it, one request. Read in sysstatus.rs, as are the next two.
    /// Without "?disabled" Milestone leaves out what is switched off (measured on 2026 R2).
    pub async fn cameras_all(&self) -> Res<Vec<Value>> {
        Ok(list(&self.get("cameras?disabled").await?).to_vec())
    }

    /// Every input, or every output (`outputs`), as Milestone lists it, one request. Read in iostatus.rs.
    pub async fn io_all(&self, outputs: bool) -> Res<Vec<Value>> {
        Ok(list(&self.get(if outputs { "outputs?disabled" } else { "inputEvents?disabled" }).await?).to_vec())
    }

    /// Every hardware (the device a camera belongs to), one request.
    pub async fn hardware_all(&self) -> Res<Vec<Value>> {
        Ok(list(&self.get("hardware?disabled").await?).to_vec())
    }

    /// Every hardware, the disabled ones too, each with its devices that record under `cameras`, `microphones`,
    /// `speakers` and `metadata`, in one request (6.2, [M]). Each hardware names its
    /// recording server in `relations.parent`. Asked of the
    /// recording server (`recordingServers/<id>/hardware`) Milestone leaves the devices out without a word.
    pub async fn hardware_with_recording_devices(&self) -> Res<Vec<Value>> {
        const OF: &str = "(id,name,enabled,failoverSetting,recordingStorage)";
        Ok(list(&self.get(&format!("hardware?disabled&includeChildren=cameras{OF},microphones{OF},speakers{OF},metadata{OF}")).await?).to_vec())
    }

    /// What the driver of one hardware says of it (the values of `hardwareDriverSettings`: MAC address, firmware, serial
    /// number), one request, without anything named like a password. Null when the part is empty.
    pub async fn hardware_general(&self, id: &str) -> Res<Value> {
        let read = self.look_up(&format!("hardware/{id}/hardwareDriverSettings")).await?;
        let mut general = list(&read).first().map(|part| part["hardwareDriverSettings"].clone()).unwrap_or(Value::Null);
        without_secrets(&mut general);
        Ok(general)
    }

    /// The hardware drivers of one recording server, one request.
    pub async fn recorder_drivers(&self, recorder_id: &str) -> Res<Vec<Value>> {
        Ok(list(&self.get(&format!("recordingServers/{recorder_id}/hardwareDrivers")).await?).to_vec())
    }

    /// One item ("cameras", "hardware") as Milestone gives it, without anything named like a password.
    pub async fn item(&self, resource: &str, id: &str) -> Res<Value> {
        let got = self.get(&format!("{resource}/{id}")).await?;
        let mut item = got.get("data").cloned().unwrap_or(got);
        without_secrets(&mut item);
        Ok(item)
    }

    /// One part of an item as it is now, for writing down what a value was before it is changed:
    /// one small request. Nothing when it cannot be read, and never anything named like a secret.
    pub async fn part(&self, resource: &str, id: &str, part: &str) -> Option<Value> {
        let off = if matches!(part, "motionDetections" | "privacyProtections") { "?disabled" } else { "" };
        let read = self.get(&format!("{resource}/{id}/{part}{off}")).await.ok()?;
        let mut now = list(&read).first().cloned()?;
        without_secrets(&mut now);
        Some(now)
    }

    /// One camera as Milestone configures it, with its hardware, its storage and its parts: thirteen
    /// small requests. The camera first, then the rest four at a time (170 ms one after the other
    /// on 2026 R2, about half of that so). The parts that cannot be read are null; only the camera
    /// itself must be there. Its own definitions (which of its properties can be set) are under
    /// `definitions.camera`. `few`: six requests, without storage, events, privacy masks and the
    /// devices it can be related to, for a page that reads many cameras at once.
    pub async fn camera_details(&self, id: &str, few: bool) -> Res<Value> {
        let one = |v: Value| v.get("data").cloned().unwrap_or(v);
        let parent = |v: &Value, kind: &str| (v["relations"]["parent"]["type"] == kind).then(|| v["relations"]["parent"]["id"].as_str().unwrap_or("").to_string()).filter(|id| !id.is_empty());
        let read = self.get(&format!("cameras/{id}?definitions")).await?;
        let own = read.get("definitions").cloned().unwrap_or(Value::Null);
        let camera = one(read);
        // What Management Client shows on the other tabs of a camera. Each is one small request; a
        // part this Milestone does not have, or does not let the service read, is null.
        // With "?definitions" Milestone also says of every value whether it can be set, of which kind it
        // is and which values it may take (measured on 2026 R2): the page builds its fields from that.
        // Not asked for: "fisheyeLenses" (2026 R2 answers 404, unknown resource) and "ptzPresets" (400
        // on every camera without PTZ presets). The page shows neither, and both filled the log with errors.
        const PARTS: [&str; 6] = ["streams", "settings", "motionDetections", "privacyProtections", "clientSettings", "hardwareDeviceEvents"];
        // The devices a camera can be related to (its Client tab), with their names: three lists.
        const RELATED: [&str; 3] = ["microphones", "speakers", "metadata"];
        let mut paths: Vec<(&'static str, String)> = vec![];
        if let Some(h) = parent(&camera, "hardware") {
            paths.push(("hardware", format!("hardware/{h}")));
        }
        if let Some(s) = camera["recordingStorage"]["id"].as_str().filter(|s| !few && !s.is_empty()) {
            paths.push(("storage", format!("storages/{s}")));
        }
        for part in PARTS.into_iter().filter(|p| !few || !matches!(*p, "privacyProtections" | "hardwareDeviceEvents")) {
            // Motion detection and privacy masking that are switched off are left out of the list
            // unless "disabled" is asked for too (measured on 2026 R2).
            let off = if matches!(part, "motionDetections" | "privacyProtections") { "disabled&" } else { "" };
            paths.push((part, format!("cameras/{id}/{part}?{off}definitions")));
        }
        for kind in RELATED.into_iter().filter(|_| !few) {
            paths.push((kind, format!("{kind}?disabled")));
        }
        // The storages of the recording server need the hardware first: its request is the first
        // in the line, and theirs goes out when it is back, within the same four at a time.
        let four = Semaphore::new(4);
        let reads = futures::future::join_all(paths.iter().map(|(what, path)| async {
            let what = *what;
            let _turn = four.acquire().await;
            let read = self.get(path).await;
            let storages = match (what, &read) {
                ("hardware", Ok(v)) if !few => match parent(&one(v.clone()), "recordingServers") {
                    // The ones the camera could record to instead.
                    Some(r) => self.recorder_storages(&r).await.map(|all| all.iter().map(|x| json!({ "id": x["id"], "name": x["name"], "diskPath": x["diskPath"], "isDefault": x["isDefault"] })).collect::<Value>()).unwrap_or(Value::Null),
                    None => Value::Null,
                },
                _ => Value::Null,
            };
            (what, read, storages)
        }))
        .await;
        let mut out = json!({ "camera": camera, "hardware": null, "storage": null, "storages": null });
        let mut definitions = json!({ "camera": own });
        let mut related = json!({});
        for (what, read, storages) in reads {
            match what {
                "hardware" => {
                    out["hardware"] = read.map(one).unwrap_or(Value::Null);
                    out["storages"] = storages;
                }
                "storage" => out["storage"] = read.map(one).unwrap_or(Value::Null),
                kind if RELATED.contains(&kind) => {
                    related[kind] = match read {
                        Ok(v) => list(&v).iter().map(|d| json!({ "id": d["id"], "name": d["name"], "enabled": d["enabled"], "hardware": d["relations"]["parent"]["id"] })).collect(),
                        Err(_) => Value::Null,
                    }
                }
                part => match read {
                    Ok(v) => {
                        out[part] = Value::Array(list(&v).to_vec());
                        definitions[part] = v.get("definitions").cloned().unwrap_or(Value::Null);
                    }
                    Err(_) => out[part] = Value::Null,
                },
            }
        }
        out["definitions"] = definitions;
        out["related"] = related;
        without_secrets(&mut out); // nothing about a login leaves the service, wherever Milestone put it
        Ok(out)
    }

    /// The devices of one kind ("cameras", "microphones", "metadata") that a device is related to
    /// (its client settings, where the Management Client keeps them), in their order. `resource` is
    /// the kind of the device that is asked.
    pub async fn related_devices(&self, resource: &str, id: &str, kind: &str) -> Res<Vec<String>> {
        if !HARDWARE_DEVICES.contains(&resource) {
            return Ok(vec![]);
        }
        let read = self.look_up(&format!("{resource}/{id}/clientSettings")).await?;
        let related = list(&read).first().and_then(|c| c["related"].as_array()).cloned().unwrap_or_default();
        Ok(related.iter().filter(|d| d["type"] == kind).filter_map(|d| uuid::Uuid::parse_str(d["id"].as_str()?).ok()).map(|id| id.to_string()).take(10).collect())
    }

    /// The name of a microphone that is enabled and that this login may read; None for any other.
    pub async fn microphone(&self, id: &str) -> Res<Option<String>> {
        self.usable_name("microphones", id).await
    }

    /// The same of a speaker.
    pub async fn speaker(&self, id: &str) -> Res<Option<String>> {
        self.usable_name("speakers", id).await
    }

    async fn usable_name(&self, kind: &str, id: &str) -> Res<Option<String>> {
        match self.look_up(&format!("{kind}/{id}")).await {
            Ok(v) if v["data"]["enabled"] == false => Ok(None),
            Ok(v) => Ok(Some([s(&v["data"], "displayName"), s(&v["data"], "name")].into_iter().find(|n| !n.is_empty()).unwrap_or_else(|| id.to_string()))),
            Err(e) if matches!(e.status, Some(403 | 404)) => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// Whether a metadata device is enabled and whether its recording is switched on; None when this login may not read it, or it is gone.
    pub async fn metadata_device(&self, id: &str) -> Res<Option<(bool, bool)>> {
        match self.look_up(&format!("metadata/{id}")).await {
            Ok(v) => Ok(Some((v["data"]["enabled"] != false, v["data"]["recordingEnabled"] != false))),
            Err(e) if matches!(e.status, Some(403 | 404)) => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// The streams of a camera: the ones in use, in their order, and every stream the camera
    /// offers as (reference, name).
    pub async fn camera_streams(&self, id: &str) -> Res<CameraStreams> {
        let read = self.get(&format!("cameras/{id}/streams?definitions")).await?;
        let used = list(&read).first().and_then(|p| p["stream"].as_array()).cloned().unwrap_or_default();
        let offered = read["definitions"][0]["stream"][0]["streamReferenceId"]["options"].as_array().map(|o| o.iter().map(|x| (s(x, "value"), s(x, "displayName"))).collect()).unwrap_or_default();
        let tracks = read["definitions"][0]["stream"][0]["recordTo"]["options"].as_array().map(|o| o.iter().map(|x| s(x, "value")).filter(|v| !v.is_empty()).collect()).unwrap_or_default();
        Ok(CameraStreams { used, offered, tracks })
    }

    /// A task on the streams of a camera, sent once. Measured on 2026 R2: "AddStream" takes no
    /// values (what is sent is ignored), adds the first stream of the camera that is not in use and
    /// answers with its "streamReferenceId" and the new list; "RemoveStream" wants the reference
    /// as "itemSelection" and refuses the last stream ("You cannot remove the last stream"). It
    /// does not refuse the default live stream: it makes another one the default and sets that to
    /// "Always", so the service asks for another default first.
    async fn stream_task(&self, id: &str, task: &str, body: Value) -> Res<Value> {
        let done = self.call_once(Method::POST, &format!("cameras/{id}/streams/{id}?task={task}"), body).await?;
        ensure_success(&done, task)?;
        Ok(done["result"].clone())
    }

    /// Puts the stream `reference` of the camera in use, called `name`. Milestone picks the stream
    /// itself; when it picked another one, the new entry is pointed at the one that was asked for
    /// (the reference and the name of an entry can be changed, measured). If that fails the entry
    /// is taken out again.
    pub async fn add_stream(&self, id: &str, reference: &str, name: &str) -> Res<()> {
        let done = self.stream_task(id, "AddStream", json!({})).await?;
        let picked = s(&done, "streamReferenceId");
        if picked.eq_ignore_ascii_case(reference) {
            return Ok(());
        }
        let streams = done["stream"].as_array().cloned().unwrap_or_default();
        let place = streams.iter().position(|x| s(x, "streamReferenceId").eq_ignore_ascii_case(&picked)).ok_or_else(|| MsError::new("Milestone added a stream but did not say which"))?;
        let mut entries = vec![json!({}); place];
        entries.push(json!({ "streamReferenceId": reference, "name": name }));
        if let Err(e) = self.update_part("cameras", id, "streams", json!({ "stream": entries })).await {
            let _ = self.stream_task(id, "RemoveStream", json!({ "itemSelection": picked })).await;
            return Err(e);
        }
        Ok(())
    }

    /// Starts the task that lets a camera record to another storage of its recording server.
    /// Measured on 2026 R2: the task is "ChangeDeviceRecordingStorage" (the list of tasks calls it
    /// "ChangeRecordingStorage", which answers "Task not found"), it wants the storage as the path
    /// "storages/{id}" in "itemSelection" and "moveData", and answers with a task to follow. `moveData` does nothing: with true the
    /// recordings stayed in the old storage and went with it when that was removed (2026-12-19).
    pub async fn change_recording_storage(&self, id: &str, storage: &str) -> Res<Value> {
        self.call_once(Method::POST, &format!("cameras/{id}?task=ChangeDeviceRecordingStorage"), json!({ "itemSelection": format!("storages/{storage}"), "moveData": false })).await
    }

    pub async fn remove_stream(&self, id: &str, reference: &str) -> Res<()> {
        self.stream_task(id, "RemoveStream", json!({ "itemSelection": reference })).await.map(|_| ())
    }

    /// One microphone, speaker, metadata device, input or output as Milestone configures it: the
    /// device under `device`, its hardware with the recording server, its storage, the `parts` asked
    /// for with their definitions, and the cameras its client settings relate it to, by name. What
    /// cannot be read is null; only the device itself must be there.
    pub async fn device_details(&self, resource: &str, id: &str, parts: &[&str]) -> Res<Value> {
        let one = |v: Value| v.get("data").cloned().unwrap_or(v);
        let read = self.get(&format!("{resource}/{id}?definitions")).await?;
        let own = read.get("definitions").cloned().unwrap_or(Value::Null);
        let device = one(read);
        let up = &device["relations"]["parent"];
        let hardware_id = if up["type"] == "hardware" { s(up, "id") } else { String::new() };
        let storage_id = s(&device["recordingStorage"], "id");
        let by_id = |kind: &'static str, id: String| async move { if id.is_empty() { Value::Null } else { self.get(&format!("{kind}/{id}")).await.map(one).unwrap_or(Value::Null) } };
        let hardware = async {
            let hardware = by_id("hardware", hardware_id).await;
            let up = &hardware["relations"]["parent"];
            let recorder = by_id("recordingServers", if up["type"] == "recordingServers" { s(up, "id") } else { String::new() }).await;
            (hardware, recorder)
        };
        let read = futures::future::join_all(parts.iter().map(|part| async move { (*part, self.get(&format!("{resource}/{id}/{part}?definitions")).await) }));
        let ((hardware, recorder), storage, read) = tokio::join!(hardware, by_id("storages", storage_id), read);
        let recorder = if recorder.is_null() { Value::Null } else { json!({ "id": recorder["id"], "name": recorder["name"] }) };
        let mut definitions = json!({ "device": own });
        let mut out = json!({ "device": device, "hardware": hardware, "recorder": recorder, "storage": storage });
        for (part, read) in read {
            match read {
                Ok(v) => {
                    out[part] = Value::Array(list(&v).to_vec());
                    definitions[part] = v.get("definitions").cloned().unwrap_or(Value::Null);
                }
                Err(_) => out[part] = Value::Null,
            }
        }
        out["definitions"] = definitions;
        // A device is related to the cameras that name it: a few, each one small request.
        let related: Vec<String> = out["clientSettings"][0]["related"].as_array().map(|all| all.iter().filter(|r| r["type"] == "cameras").map(|r| s(r, "id")).filter(|id| !id.is_empty()).take(20).collect()).unwrap_or_default();
        out["cameras"] = futures::future::join_all(related.into_iter().map(|id| async move {
            let camera = self.get(&format!("cameras/{id}")).await.map(one).unwrap_or(Value::Null);
            json!({ "id": id, "name": camera["name"], "enabled": camera["enabled"] })
        })).await.into();
        without_secrets(&mut out);
        Ok(out)
    }

    /// One hardware as Milestone configures it, with its recording server, its driver, its parts
    /// (with "?definitions", as for a camera) and the devices on it: twelve small requests, six at a
    /// time. What cannot be read is null; only the hardware itself must be there. On 2026 R2 the
    /// parts are called hardwareDriverSettings (Management Client's "Settings"), hardwarePtzSettings
    /// and hardwareDeviceEvents; "hardware/{id}/settings" does not exist.
    pub async fn hardware_details(&self, id: &str) -> Res<Value> {
        let one = |v: Value| v.get("data").cloned().unwrap_or(v);
        let read = self.get(&format!("hardware/{id}?definitions")).await?;
        let own = read.get("definitions").cloned().unwrap_or(Value::Null);
        let hardware = one(read);
        let recorder_id = if hardware["relations"]["parent"]["type"] == "recordingServers" { s(&hardware["relations"]["parent"], "id") } else { String::new() };
        let driver_id = s(&hardware["hardwareDriverPath"], "id");
        let recorder = async {
            match recorder_id.is_empty() {
                true => Value::Null,
                false => self.get(&format!("recordingServers/{recorder_id}")).await.map(|v| json!({ "id": recorder_id, "name": s(&one(v), "name") })).unwrap_or_else(|_| json!({ "id": recorder_id })),
            }
        };
        let driver = async {
            match recorder_id.is_empty() || driver_id.is_empty() {
                true => Value::Null,
                false => self.get(&format!("recordingServers/{recorder_id}/hardwareDrivers/{driver_id}")).await.map(one).unwrap_or(Value::Null),
            }
        };
        let parts = futures::future::join_all(HARDWARE_PARTS.map(|part| async move { (part, self.get(&format!("hardware/{id}/{part}?definitions")).await) }));
        let devices = futures::future::join_all(HARDWARE_DEVICES.map(|kind| async move { (kind, self.get(&format!("hardware/{id}/{kind}?disabled")).await) }));
        let (recorder, driver, parts, devices) = tokio::join!(recorder, driver, parts, devices);
        let mut out = json!({ "hardware": hardware, "recorder": recorder, "driver": driver });
        let mut definitions = json!({ "hardware": own });
        for (part, read) in parts {
            match read {
                Ok(v) => {
                    out[part] = Value::Array(list(&v).to_vec());
                    definitions[part] = v.get("definitions").cloned().unwrap_or(Value::Null);
                }
                Err(_) => out[part] = Value::Null,
            }
        }
        out["definitions"] = definitions;
        // Of the devices only what a list needs: the page of a camera reads the rest itself.
        let mut all = json!({});
        for (kind, read) in devices {
            all[kind] = match read {
                Ok(v) => list(&v).iter().map(|d| json!({ "id": d["id"], "name": d["name"], "enabled": d["enabled"], "channel": d["channel"] })).collect(),
                Err(_) => Value::Null,
            };
        }
        out["devices"] = all;
        without_secrets(&mut out);
        Ok(out)
    }

    /// Changes the given properties of one item ("cameras", "hardware") and nothing else.
    pub async fn update_item(&self, resource: &str, id: &str, changes: Value) -> Res<()> {
        self.send(Method::PATCH, &format!("{resource}/{id}"), Some(changes), false).await.map(|_| ())
    }

    /// Changes values in one part of a camera or a hardware (its settings, streams, …). `changes`
    /// has the shape of the part itself with only the values to change; in a list the place counts,
    /// so the third stream is the third entry and the ones before it are empty objects (measured on
    /// 2026 R2: a stream cannot be named in the request; entries past the end are ignored without a
    /// word). Milestone checks every value and says which is wrong. The part of an item has the id
    /// of the item.
    pub async fn update_part(&self, resource: &str, id: &str, part: &str, changes: Value) -> Res<()> {
        self.send(Method::PATCH, &format!("{resource}/{id}/{part}/{id}"), Some(changes), false).await.map(|_| ())
    }

    /// The storages one recording server is configured with, one request.
    pub async fn recorder_storages(&self, recorder_id: &str) -> Res<Vec<Value>> {
        Ok(list(&self.get(&format!("recordingServers/{recorder_id}/storages")).await?).to_vec())
    }

    /// The archives of one storage, one request (the list of storages leaves them out, rules.rs).
    pub async fn storage_archives(&self, storage_id: &str) -> Res<Vec<Value>> {
        Ok(list(&self.get(&format!("storages/{storage_id}/archiveStorages")).await?).to_vec())
    }

    /// How much of a storage, or of an archive, is under evidence lock, in MB; None where Milestone does not say.
    pub async fn locked_space(&self, storage_id: &str, archive: bool) -> Res<Option<u64>> {
        let kind = if archive { "archiveStorageInformation" } else { "storageInformation" };
        let locked = self.get(&format!("{kind}/{storage_id}")).await?["data"]["lockedUsedSpace"].take();
        Ok(locked.as_u64().or_else(|| locked.as_str()?.parse().ok()))
    }

    pub async fn roles(&self) -> Res<Vec<MilestoneRole>> {
        Ok(list(&self.get("roles").await?).iter().map(|r| MilestoneRole { id: s(r, "id"), name: s(r, "name"), description: s(r, "description"), role_type: s(r, "roleType") }).collect())
    }

    /// Whether a role this user is in by their own account asks for a second person at every sign-in (dual
    /// authorization). A role through a Windows group is not told.
    pub async fn asks_second_person(&self, sid: &str) -> Res<bool> {
        for role in list(&self.get("roles").await?).iter().filter(|r| r["dualAuthorizationRequired"] == true) {
            if self.role_members(&s(role, "id")).await?.iter().any(|m| m.sid.eq_ignore_ascii_case(sid)) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    pub async fn basic_users(&self) -> Res<Vec<UserRef>> {
        let mut users: Vec<UserRef> = list(&self.get("basicUsers").await?)
            .iter()
            .map(|u| UserRef { sid: s(u, "sid").to_uppercase(), display_name: s(u, "displayName"), account: s(u, "name"), kind: MemberKind::Basic })
            .collect();
        users.sort_by_key(|u| u.display_name.to_lowercase());
        Ok(users)
    }

    /// Whether Milestone has a basic user of this very name who signs in with a password here (not
    /// one of an external identity provider, who are in the same list).
    pub async fn has_basic_user(&self, name: &str) -> Res<bool> {
        Ok(self.basic_user_named(name).await?.is_some())
    }

    pub async fn role_members(&self, role_id: &str) -> Res<Vec<RoleMember>> {
        Ok(list(&self.get(&format!("roles/{role_id}/users")).await?)
            .iter()
            .map(|u| RoleMember {
                id: u["relations"]["self"]["id"].as_str().unwrap_or("").to_string(),
                sid: s(u, "sid"),
                display_name: s(u, "displayName"),
                account: s(u, "name"),
                identity_type: s(u, "identityType"),
            })
            .collect())
    }

    /// Every role with its members in one request (measured on 2026 R2: 109 roles with 514
    /// members in 0.35 s, the same members with the same ids as role by role; a role without
    /// members comes without the list). What the page read with one request per role before.
    pub async fn roles_with_members(&self) -> Res<Vec<(MilestoneRole, Vec<RoleMember>)>> {
        let member = |u: &Value| RoleMember { id: u["relations"]["self"]["id"].as_str().unwrap_or("").to_string(), sid: s(u, "sid"), display_name: s(u, "displayName"), account: s(u, "name"), identity_type: s(u, "identityType") };
        Ok(list(&self.get("roles?includeChildren=users").await?)
            .iter()
            .map(|r| (MilestoneRole { id: s(r, "id"), name: s(r, "name"), description: s(r, "description"), role_type: s(r, "roleType") }, r["users"].as_array().map(|users| users.iter().map(member).collect()).unwrap_or_default()))
            .collect())
    }

    pub async fn add_role_member(&self, role_id: &str, sid: &str) -> Res<()> {
        ensure_success(&self.post(&format!("roles/{role_id}/users?task=AddRoleMember"), json!({ "sid": sid })).await?, "AddRoleMember")
    }

    pub async fn remove_role_member(&self, role_id: &str, member_id: &str) -> Res<()> {
        ensure_success(&self.post(&format!("roles/{role_id}/users?task=RemoveRoleMember"), json!({ "itemSelection": format!("users/{member_id}") })).await?, "RemoveRoleMember")
    }

    // ---------- basic users. The resource id of a basic user is its SID in small letters.

    /// The password goes out as that of a device does: once, never logged, never repeated in an error.
    pub async fn create_basic_user(&self, name: &str, description: &str, password: &str, must_change: bool) -> Res<UserRef> {
        let r = self.call_once(Method::POST, "basicUsers", json!({ "name": name, "description": description, "password": password, "forcePasswordChange": must_change })).await?;
        let r = &r["result"];
        let shown = s(r, "displayName");
        Ok(UserRef { sid: s(r, "sid").to_uppercase(), display_name: if shown.is_empty() { name.to_string() } else { shown }, account: s(r, "name"), kind: MemberKind::Basic })
    }

    /// Every basic user: SID in capitals, with its name and whether it can log in.
    pub async fn basic_user_states(&self) -> Res<HashMap<String, (String, bool)>> {
        Ok(list(&self.get("basicUsers").await?).iter().map(|u| (s(u, "sid").to_uppercase(), (s(u, "name"), s(u, "status") == "Enabled"))).collect())
    }

    /// Lets a basic user log in, or locks it out (the "locked out by administrator" of Milestone).
    pub async fn set_basic_user_enabled(&self, sid: &str, enabled: bool) -> Res<()> {
        let status = if enabled { "Enabled" } else { "LockedOutByAdmin" };
        self.send(Method::PATCH, &format!("basicUsers/{}", sid.to_lowercase()), Some(json!({ "status": status })), false).await.map(|_| ())
    }

    /// Name, description and whether a new password has to be set before the next sign-in. Not through
    /// `item`, which takes `forcePasswordChange` for a secret by its name.
    pub async fn basic_user(&self, sid: &str) -> Res<(String, String, bool)> {
        let user = &self.get(&format!("basicUsers/{}", sid.to_lowercase())).await?["data"];
        Ok((s(user, "name"), s(user, "description"), user["forcePasswordChange"] == true))
    }

    /// The basic user of this very name who signs in with a password here: SID and whether it can log in.
    pub async fn basic_user_named(&self, name: &str) -> Res<Option<(String, bool)>> {
        Ok(list(&self.get("basicUsers").await?).iter().find(|u| u["isExternal"] != true && s(u, "name").eq_ignore_ascii_case(name.trim())).map(|u| (s(u, "sid"), s(u, "status") == "Enabled")))
    }

    /// `changes`: properties as Milestone names them, of those it lets one set (not the name).
    pub async fn update_basic_user(&self, sid: &str, changes: &Value) -> Res<()> {
        self.send(Method::PATCH, &format!("basicUsers/{}", sid.to_lowercase()), Some(changes.clone()), false).await.map(|_| ())
    }

    pub async fn set_basic_user_password(&self, sid: &str, password: &str) -> Res<()> {
        let done = self.call_once(Method::POST, &format!("basicUsers/{}?task=ChangePasswordBasicUser", sid.to_lowercase()), json!({ "password": password })).await?;
        // What the task says about a failure may repeat the password too.
        ensure_success(&done, "ChangePasswordBasicUser").map_err(|mut e| {
            e.message = without(&e.message, password);
            e
        })
    }

    /// Gives what Milestone answered: should it name a task, the caller follows it.
    pub async fn delete_basic_user(&self, sid: &str) -> Res<Value> {
        self.send(Method::DELETE, &format!("basicUsers/{}", sid.to_lowercase()), None, false).await
    }

    // ---------- roles: create, copy, edit, delete

    /// Copies a role with its device and overall permissions and its client profile (not the login time profile).
    pub async fn copy_role(&self, source_role_id: &str, name: &str, description: &str) -> Res<String> {
        let r = self.post("roles?task=CopyRole", json!({ "itemSelection": format!("roles/{source_role_id}"), "name": name, "description": description })).await?;
        r["result"]["id"].as_str().or(r["result"]["path"]["id"].as_str()).map(String::from).ok_or_else(|| MsError::new("CopyRole returned no id"))
    }

    pub async fn create_role(&self, name: &str, description: &str) -> Res<String> {
        let r = self.post("roles", json!({ "name": name, "description": description })).await?;
        r["result"]["id"].as_str().map(String::from).ok_or_else(|| MsError::new("Create role returned no id"))
    }

    pub async fn delete_role(&self, role_id: &str) -> Res<()> {
        self.send(Method::DELETE, &format!("roles/{role_id}"), None, false).await.map(|_| ())
    }

    pub async fn role(&self, role_id: &str) -> Res<RoleDetails> {
        let got = self.get(&format!("roles/{role_id}")).await?;
        let d = &got["data"];
        let rel = |key: &str| d[key]["id"].as_str().unwrap_or("").to_string();
        let flag = |key: &str| d[key].as_bool().unwrap_or(false);
        let role_type = s(d, "roleType");
        Ok(RoleDetails {
            id: s(d, "id"),
            name: s(d, "name"),
            description: s(d, "description"),
            is_administrators: role_type != "UserDefined",
            role_type,
            allow_smart_client_log_on: flag("allowSmartClientLogOn"),
            allow_web_client_log_on: flag("allowWebClientLogOn"),
            allow_mobile_client_log_on: flag("allowMobileClientLogOn"),
            dual_authorization_required: flag("dualAuthorizationRequired"),
            make_users_anonymous_during_ptz_session: flag("makeUsersAnonymousDuringPTZSession"),
            client_profile_id: rel("clientProfile"),
            log_on_time_profile_id: rel("roleClientLogOnTimeProfile"),
            default_time_profile_id: rel("roleDefaultTimeProfile"),
        })
    }

    /// Writes of a role what `write` names (`RoleWrite::of`): the properties in one PATCH, then the
    /// client profile and the login time profile (those two are tasks). Nothing named, nothing sent.
    pub async fn update_role(&self, r: &RoleDetails, write: &RoleWrite) -> Res<()> {
        if !write.patch.is_empty() {
            self.send(Method::PATCH, &format!("roles/{}", r.id), Some(Value::Object(write.patch.clone())), false).await?;
        }
        if write.client_profile {
            ensure_success(&self.post(&format!("roles/{}?task=SetClientProfile", r.id), json!({ "itemSelection": format!("clientProfiles/{}", r.client_profile_id) })).await?, "SetClientProfile")?;
        }
        // For the login time Milestone keeps "always" as no profile; the task takes the word "Always"
        // and the plain id of a profile, not "timeProfiles/<id>".
        if write.log_on_time {
            let wanted = log_on_time(&r.log_on_time_profile_id);
            let selection = if wanted == NO_TIME_PROFILE { "Always".to_string() } else { wanted };
            ensure_success(&self.post(&format!("roles/{}?task=SetClientTimeProfile", r.id), json!({ "itemSelection": selection })).await?, "SetClientTimeProfile")?;
        }
        Ok(())
    }

    pub async fn named(&self, resource: &str) -> Res<Vec<NamedRef>> {
        let mut items: Vec<NamedRef> = list(&self.get(resource).await?).iter().map(|x| NamedRef { id: s(x, "id"), name: s(x, "name") }).collect();
        items.sort_by_key(|x| x.name.to_lowercase());
        Ok(items)
    }

    // ---------- permissions

    /// None when the role has no overall security (Administrators) or the area does not exist.
    pub async fn overall(&self, role_id: &str, namespace: &str) -> Option<BTreeMap<String, String>> {
        let params = self.task_params(&format!("roles/{role_id}?task=ChangeOverallSecurityPermissions"), json!({ "securityNamespace": namespace })).await.ok()?;
        Some(params.into_iter().filter(|(k, _)| k != "securityNamespace").map(|(k, v)| (k, v.as_str().unwrap_or("None").to_string())).collect())
    }

    /// The same, read in the background for the Areas of the Roles page (api/overall.rs): its lines
    /// are detail, and what went wrong comes back whole (a 403 is not the same as no answer).
    /// None: Milestone answered without values (no overall security for this role or area).
    pub async fn overall_quietly(&self, role_id: &str, namespace: &str) -> Res<Option<BTreeMap<String, String>>> {
        let how = How { params: true, again: true, quiet: false, silent: true, draft: false, missing_ok: false, whole: false };
        let node = self.go(Method::POST, &format!("roles/{role_id}?task=ChangeOverallSecurityPermissions"), Some(json!({ "securityNamespace": namespace })), how, "").await?;
        Ok(node["params"].as_object().map(|p| p.iter().filter(|(k, _)| *k != "securityNamespace").map(|(k, v)| (k.clone(), v.as_str().unwrap_or("None").to_string())).collect()))
    }

    /// Whose login this is at which management server: what one login has read is kept under it.
    pub(crate) fn login_key(&self) -> String {
        format!("{}|{}", self.base.to_lowercase(), self.known_as.to_lowercase())
    }

    /// The names an overall-security write may carry for one area: what the task itself named
    /// when it was read, and the actions Milestone lists for the namespace. Nothing when neither
    /// could be read: then nothing is written.
    /// With them, what the area has now (None: it could not be read), from the same reading.
    pub async fn overall_keys(&self, role_id: &str, namespace: &str) -> (Vec<String>, Option<BTreeMap<String, String>>) {
        let now = self.overall(role_id, namespace).await;
        let mut keys: Vec<String> = now.iter().flat_map(|now| now.keys().cloned()).collect();
        if let Ok(all) = self.security_namespaces().await {
            keys.extend(all.iter().filter(|n| n.id.eq_ignore_ascii_case(namespace)).flat_map(|n| n.actions.iter().map(|a| a.0.clone())));
        }
        (keys, now)
    }

    pub async fn set_overall(&self, role_id: &str, namespace: &str, values: &BTreeMap<String, String>) -> Res<()> {
        let mut body = Map::new();
        body.insert("securityNamespace".into(), namespace.into());
        for (k, v) in values {
            body.insert(k.clone(), v.clone().into());
        }
        self.post(&format!("roles/{role_id}?task=ChangeOverallSecurityPermissions"), Value::Object(body)).await.map(|_| ())
    }

    /// Every device group of one kind with the ids of its devices, the groups above before the
    /// groups in them, each level by name: one request, whatever their number (measured on
    /// 2026 R2; the walk group by group took fifteen). The devices that are switched off are
    /// members too, so that a group is whole here.
    pub async fn group_tree(&self, group_resource: &str, device_resource: &str) -> Res<Vec<GroupNode>> {
        Ok(group_nodes(&self.get(&format!("{group_resource}?includeChildren={group_resource},{device_resource}(id)&disabled")).await?, group_resource, device_resource))
    }

    /// Device id to the paths of its groups ("Building A / Floor 1"), through nested device groups.
    pub async fn device_groups(&self, group_resource: &str, device_resource: &str) -> HashMap<String, Vec<String>> {
        let mut map: HashMap<String, Vec<String>> = HashMap::new();
        for group in self.group_tree(group_resource, device_resource).await.unwrap_or_default() {
            for device in &group.devices {
                map.entry(device.clone()).or_default().push(group.path.clone());
            }
        }
        map
    }

    /// One of the two tasks that take away what a role was given directly on the devices of a
    /// group: on its own members ("ClearDeviceMemberPermissions") or, with `below`, on every
    /// device in it and under it and on the groups under it ("ClearHierarchyMembersPermissions").
    /// Measured on 2026 R2: without numbers Milestone answers 400 with how many devices (and
    /// groups) it would clear and changes nothing; with these numbers and "confirm" it clears and
    /// answers 200; with other numbers it refuses and gives the numbers as they are now. It
    /// answers at once and keeps no task record. Sent once, never again after a fault.
    pub async fn clear_group_permissions(&self, group_resource: &str, group_id: &str, below: bool, role_id: &str, counts: Option<(u64, u64)>) -> Res<Cleared> {
        let task = if below { "ClearHierarchyMembersPermissions" } else { "ClearDeviceMemberPermissions" };
        let mut body = json!({ "userPath": { "type": "roles", "id": role_id } });
        if let Some((devices, groups)) = counts {
            body["clearedDeviceCount"] = devices.into();
            if below {
                body["clearedGroupCount"] = groups.into();
            }
            body["confirm"] = true.into();
        }
        let path = format!("{group_resource}/{group_id}?task={task}");
        let answer = self.go(Method::POST, &path, Some(body), How { params: true, again: false, quiet: false, silent: false, draft: false, missing_ok: false, whole: false }, if counts.is_some() { " clear=confirmed" } else { " clear=preview" }).await;
        let answer = answer?;
        let number = |key: &str| answer["params"][key].as_u64().or_else(|| answer["params"][key].as_str().and_then(|n| n.parse().ok())).unwrap_or(0);
        Ok(Cleared { done: !answer["params"].is_object(), devices: number("clearedDeviceCount"), groups: number("clearedGroupCount") })
    }

    // ---------- view groups

    /// The view groups at the top level with what is in them, one request (measured on 2026 R2:
    /// `viewGroups?includeChildren=viewGroups,views` lists the top level, each group with its
    /// groups and those with their views; a group without any comes without the lists).
    pub async fn view_groups(&self) -> Res<Vec<ViewGroup>> {
        Ok(list(&self.get("viewGroups?includeChildren=viewGroups,views").await?).iter().map(view_group).collect())
    }

    /// One view group with what is in it, asked now.
    pub async fn view_group(&self, id: &str) -> Res<ViewGroup> {
        Ok(view_group(&self.get(&format!("viewGroups/{id}?includeChildren=viewGroups,views")).await?["data"]))
    }

    /// Deletes one view group. Sent once; what Milestone answers (it may start a task) is given back.
    pub async fn delete_view_group(&self, id: &str) -> Res<Value> {
        self.send(Method::DELETE, &format!("viewGroups/{id}"), None, false).await
    }

    // ---------- the records of tasks

    /// The records of tasks Milestone lists to this login: (id, type, state, cleaned up already).
    /// Measured on 2026 R2: `GET tasks` answers them all in one list, the id under `relations.self`.
    pub async fn task_records(&self) -> Res<Vec<(String, String, String, bool)>> {
        let all = self.go(Method::GET, "tasks", None, How { params: false, again: true, quiet: true, silent: true, draft: false, missing_ok: false, whole: true }, "").await?;
        Ok(list(&all).iter().map(|t| (t["relations"]["self"]["id"].as_str().unwrap_or("").to_string(), s(t, "taskType"), s(t, "state"), t["alreadyCleaned"].as_bool().unwrap_or(false))).filter(|t| !t.0.is_empty()).collect())
    }

    /// The tasks Milestone is still working on, as this login may see them: the name Milestone gives the task, its
    /// type, state and progress, nothing else (a record repeats what it was started with, passwords included).
    /// A record not cleaned up whose state says it ended (`Success`, `Completed`, `Error`, …) is not working any more.
    pub async fn running_tasks(&self) -> Res<Vec<Value>> {
        let all = self.go(Method::GET, "tasks", None, How { params: false, again: true, quiet: true, silent: true, draft: false, missing_ok: false, whole: true }, "").await?;
        const ENDED: &[&str] = &["success", "completed", "error", "failed", "stopped", "cancelled", "canceled"];
        Ok(list(&all).iter().filter(|t| !t["alreadyCleaned"].as_bool().unwrap_or(false) && !ENDED.contains(&s(t, "state").to_lowercase().as_str()))
            .map(|t| json!({ "id": crate::models::cut(t["relations"]["self"]["id"].as_str().unwrap_or(""), 64), "name": crate::models::cut(&s(t, "displayName"), 200), "kind": crate::models::cut(&s(t, "taskType"), 100), "state": crate::models::cut(&s(t, "state"), 40), "progress": t["progress"].as_f64().filter(|p| (0.0..=100.0).contains(p)) }))
            .collect())
    }

    /// Whether this login may edit anything of each kind: cameras, hardware, recording servers
    /// and the management server. Asked with its own effective permissions, one request per kind.
    /// `Some(true)`: at least one object has every bit of the Edit action (`GENERIC_WRITE`, by
    /// the bits the namespace itself names: they differ from kind to kind). `Some(false)`:
    /// Milestone listed objects and none has them. `None`: not known (an empty list, a reading
    /// that failed, a namespace without such an action), and then nothing is taken from the page.
    /// `addHardware` is what Milestone asks of who adds hardware to a recording server: Read and
    /// "Manage hardware" (`ADMIN_HARDWARE`, measured on 2026 R2: mask 8 of the namespace of the
    /// recording servers) of at least one of them. Edit of the recording server is not needed.
    /// Each namespace is asked once, whatever is asked of it (the recording servers, the user-defined
    /// events and the outputs answer two questions each): twelve requests.
    pub async fn may_edit(&self) -> [(&'static str, Option<bool>); MAY.len()] {
        use crate::catalog::{ALARM_DEFINITIONS_NS, MANAGEMENT_SERVER, RULES_NS, USER_EVENTS_NS};
        const EDIT: &[&str] = &["GENERIC_WRITE"];
        // In the order of `MAY`: the resource type of the namespace or its id, and the actions that make the right.
        const ASKED: [(&str, &str, &[&str]); MAY.len()] = [
            ("cameras", "", EDIT),
            ("hardware", "", EDIT),
            ("recordingServers", "", EDIT),
            ("", MANAGEMENT_SERVER, EDIT),
            ("recordingServers", "", &["GENERIC_READ", "ADMIN_HARDWARE"]),
            ("", RULES_NS, EDIT),
            ("", ALARM_DEFINITIONS_NS, EDIT),
            ("", USER_EVENTS_NS, EDIT),
            ("", USER_EVENTS_NS, &["TRIGGER"]),
            ("microphones", "", EDIT),
            ("speakers", "", EDIT),
            ("metadata", "", EDIT),
            ("inputEvents", "", EDIT),
            ("outputs", "", EDIT),
            ("outputs", "", SWITCH_OUTPUT),
        ];
        let all = self.security_namespaces().await.ok();
        // The namespace of what is asked and the bits of its actions; none when the namespace does not name them.
        let asked = |(resource, id, actions): (&str, &str, &[&str])| {
            let ns = all.as_ref()?.iter().find(|n| if id.is_empty() { n.resource_type == resource } else { n.id.eq_ignore_ascii_case(id) })?;
            let bits = actions.iter().map(|action| ns.actions.iter().find(|a| a.0.eq_ignore_ascii_case(action)).map(|a| a.1)).try_fold(0u64, |all, one| one.map(|bits| all | bits))?;
            Some((ns.id.as_str(), bits))
        };
        let mut ids: Vec<&str> = ASKED.iter().filter_map(|what| asked(*what)).map(|(id, _)| id).collect();
        ids.sort_unstable();
        ids.dedup();
        let read = futures::future::join_all(ids.into_iter().map(|id| async move {
            let masks = self.go(Method::GET, &format!("effectivePermissions/{id}"), None, How { params: false, again: true, quiet: false, silent: true, draft: false, missing_ok: false, whole: false }, "").await;
            (id, masks.map(|said| masks_of(&said)).map_err(|e| crate::debug!("what {} may edit in the namespace {id} is not known: {}", self.username, e.message)).ok())
        }))
        .await;
        std::array::from_fn(|at| {
            let known = || {
                let (ns, bits) = asked(ASKED[at])?;
                let masks = read.iter().find(|(id, _)| *id == ns)?.1.as_ref()?;
                (!masks.is_empty()).then(|| masks.values().any(|mask| mask & bits == bits))
            };
            (MAY[at], known())
        })
    }

    /// Whether this login may switch this output now, as Milestone says: the same two rights as `may_edit` asks
    /// for, but of this one output. An administrator gets an empty list and may. An error is "not known".
    pub(crate) async fn may_switch(&self, output: &str) -> Res<bool> {
        Ok(self.allowed("outputs", SWITCH_OUTPUT).await?.is_none_or(|ids| ids.contains(&output.to_lowercase())))
    }

    /// The microphones whose recordings this login may export now; none for an administrator, who may with all.
    pub(crate) async fn may_export_sound(&self) -> Res<Option<std::collections::HashSet<String>>> {
        self.allowed("microphones", &["GENERIC_READ", "EXPORT"]).await
    }

    /// Whether this login may hear a microphone now, live or what it recorded. An error is "not known".
    pub(crate) async fn may_hear(&self, microphone: &str, recorded: bool) -> Res<bool> {
        let allowed = self.allowed("microphones", &["GENERIC_READ", if recorded { "PLAYBACK" } else { "LISTEN" }]).await?;
        Ok(allowed.is_none_or(|ids| ids.contains(&microphone.to_lowercase())))
    }

    /// Whether this login may talk through a speaker now. An error is "not known".
    pub(crate) async fn may_speak(&self, speaker: &str) -> Res<bool> {
        Ok(self.speakable().await?.is_none_or(|ids| ids.contains(&speaker.to_lowercase())))
    }

    /// The speakers this login may talk through now (ids in small letters); none for an administrator,
    /// who may through all. [M] 2026 R2: the security namespace of speakers has the action `SPEAK`.
    pub(crate) async fn speakable(&self) -> Res<Option<std::collections::HashSet<String>>> {
        self.allowed("speakers", &["GENERIC_READ", "SPEAK"]).await
    }

    /// Whether this login may play what a metadata device recorded, and with `sequences` look up where it
    /// recorded. An error is "not known".
    pub(crate) async fn may_play_metadata(&self, device: &str, sequences: bool) -> Res<bool> {
        Ok(self.playable_metadata(sequences).await?.is_none_or(|ids| ids.contains(&device.to_lowercase())))
    }

    /// Whether this login may add hardware to this recording server: the two rights `may_edit` asks for under
    /// `addHardware`, of this one server. An error is "not known".
    pub(crate) async fn may_add_hardware(&self, recorder: &str) -> Res<bool> {
        Ok(self.allowed("recordingServers", &["GENERIC_READ", "ADMIN_HARDWARE"]).await?.is_none_or(|ids| ids.contains(&recorder.to_lowercase())))
    }

    /// The metadata devices of which that is so (ids in small letters); None: all.
    pub(crate) async fn playable_metadata(&self, sequences: bool) -> Res<Option<std::collections::HashSet<String>>> {
        let rights: &[&str] = if sequences { &["GENERIC_READ", "PLAYBACK", "READ_SEQUENCES"] } else { &["GENERIC_READ", "PLAYBACK"] };
        self.allowed("metadata", rights).await
    }

    /// The devices of one kind (ids in small letters) on which this login has all of these rights now;
    /// none for an administrator, who has them on all. An error is "not known".
    async fn allowed(&self, resource: &str, actions: &[&str]) -> Res<Option<std::collections::HashSet<String>>> {
        let unknown = || MsError::new(format!("Milestone does not say what you may do with {resource}"));
        let ns = self.security_namespaces().await?.iter().find(|n| n.resource_type == resource).ok_or_else(unknown)?;
        let bits = actions.iter().map(|action| ns.actions.iter().find(|a| a.0.eq_ignore_ascii_case(action)).map(|a| a.1)).try_fold(0u64, |all, one| one.map(|bits| all | bits)).ok_or_else(unknown)?;
        let said = self.get(&format!("effectivePermissions/{}", ns.id)).await?;
        let admin = said.get("data").unwrap_or(&said)["isAdministrator"] == true;
        Ok((!admin).then(|| masks_of(&said).into_iter().filter(|(_, mask)| mask & bits == bits).map(|(id, _)| id).collect()))
    }

    /// Removes a rule through the SOAP Configuration API, the one way that worked for a rule that
    /// Milestone stores but can no longer read (measured on 2026 R2: every REST reading of `rules`
    /// and a REST `DELETE` of it answered 400 "Value cannot be null. Parameter name: source").
    /// `GetItem /RuleFolder`, `InvokeMethod RemoveRule` gives a form whose `RemoveRulePath` is set to
    /// `Rule[<id>]`, and the form sent back with `InvokeMethod RemoveRule` answers `State` `Success`.
    /// Its requests take the slots and pass the breaker as every other; whoever calls it reads
    /// `rules?disabled` afterwards to see whether Milestone can read its rules again.
    pub(crate) async fn remove_rule(&self, id: &str) -> Res<()> {
        const NS: &str = "http://VideoOS.Net/ConfigurationService";
        const ITEM: &str = r#"xmlns:a="http://schemas.datacontract.org/2004/07/VideoOS.ConfigurationAPI" xmlns:i="http://www.w3.org/2001/XMLSchema-instance""#;
        let id = uuid::Uuid::parse_str(id).map_err(|_| MsError::new("This is not the id of a rule"))?.to_string();
        let url = format!("{}/ManagementServer/ConfigurationApiServiceOAuth.svc", self.base);
        let inner = |xml: &str, tag: &str| -> Option<String> {
            let from = xml.find(&format!("<{tag}"))?;
            let open = from + xml[from..].find('>')? + 1;
            let close = xml.rfind(&format!("</{tag}>"))?;
            (close >= open).then(|| xml[open..close].to_string())
        };
        // Each SOAP request goes the way every REST request goes: the breaker first, then a slot of
        // the login's share and one of all, the breaker told how it ended, one log line.
        let call = |op: &'static str, body: String| {
            let url = url.clone();
            async move {
                if let Some(seconds) = self.breaker.wait() {
                    STATS.held_back.fetch_add(1, Relaxed);
                    return Err(self.breaker.held(seconds));
                }
                let lined_up = Instant::now();
                let (_own, _slot) = {
                    let _line = InLine::new(&STATS.queued, &STATS.queued_most);
                    let own = self.share.slots.acquire().await.map_err(|_| MsError::new("The connection was closed"))?;
                    (own, SLOTS.acquire().await.map_err(|_| MsError::new("The connection was closed"))?)
                };
                let waited = lined_up.elapsed().as_millis() as u64;
                STATS.calls.fetch_add(1, Relaxed);
                STATS.wait_ms.fetch_add(waited, Relaxed);
                STATS.wait_ms_most.fetch_max(waited, Relaxed);
                let _flying = InLine::new(&STATS.in_flight, &STATS.in_flight_most);
                let entered = self.breaker.enter()?;
                let started = Instant::now();
                let result = async {
                    let token = match self.token_for(false, true).await {
                        Ok((token, _)) => token,
                        Err(e) => {
                            entered.leave(e.status.is_none_or(|status| no_answer(status, &e.message)).then_some(e.message.as_str()));
                            return Err(e);
                        }
                    };
                    let envelope = format!(r#"<s:Envelope xmlns:s="http://schemas.xmlsoap.org/soap/envelope/"><s:Body><{op} xmlns="{NS}">{body}</{op}></s:Body></s:Envelope>"#);
                    let resp = match self.http.post(&url).bearer_auth(token).header("Content-Type", "text/xml; charset=utf-8").header("SOAPAction", format!("{NS}/IConfigurationService/{op}")).body(envelope).send().await {
                        Ok(resp) => resp,
                        Err(e) => {
                            let e = self.unreachable(&e);
                            entered.leave(Some(&e.message));
                            return Err(e);
                        }
                    };
                    let status = resp.status().as_u16();
                    let text = resp.text().await.unwrap_or_default();
                    entered.leave(no_answer(status, &text).then(|| format!("{status} SOAP ConfigurationApi {op}")).as_deref());
                    if status != 200 {
                        // Milestone's sentence only: never markup (a fault may repeat the request) and never a secret.
                        let fault = inner(&text, "faultstring").map(|f| f.split('<').next().unwrap_or("").split("&lt;").next().unwrap_or("").trim().to_string()).filter(|f| !f.is_empty()).map(|f| cut(&crate::log::scrub(&f))).unwrap_or_else(|| format!("answered {status}"));
                        return Err(MsError { message: format!("{op} failed ({status}): {fault}"), status: Some(status), bad_login: false });
                    }
                    Ok(text)
                }
                .await;
                let line = format!("SOAP ConfigurationApi {op} status={} ms={} wait_ms={waited} {}", match &result { Ok(_) => "200".to_string(), Err(e) => e.status.map_or("-".to_string(), |s| s.to_string()) }, started.elapsed().as_millis(), self.tag());
                match &result {
                    Ok(_) => crate::info!("{line}"),
                    Err(e) => {
                        STATS.failed.fetch_add(1, Relaxed);
                        note_failure(&Method::POST, &format!("ConfigurationApi/{op}"), e);
                        crate::error!("{line} {}", crate::log::kv("said", &e.message));
                    }
                }
                result
            }
        };
        let folder = call("GetItem", "<path>/RuleFolder</path>".into()).await?;
        let folder = inner(&folder, "GetItemResult").ok_or_else(|| MsError::new("Milestone did not give the folder of the rules"))?;
        let form = call("InvokeMethod", format!("<item {ITEM}>{folder}</item><method>RemoveRule</method>")).await?;
        let form = inner(&form, "InvokeMethodResult").ok_or_else(|| MsError::new("Milestone did not give the form to remove a rule"))?;
        let key = form.find("<a:Key>RemoveRulePath</a:Key>").ok_or_else(|| MsError::new("Milestone's form to remove a rule has no place for the rule"))?;
        let empty = form[key..].find("<a:Value/>").map(|at| key + at).ok_or_else(|| MsError::new("Milestone's form to remove a rule is not as expected"))?;
        let filled = format!("{}<a:Value>Rule[{id}]</a:Value>{}", &form[..empty], &form[empty + "<a:Value/>".len()..]);
        let done = call("InvokeMethod", format!("<item {ITEM}>{filled}</item><method>RemoveRule</method>")).await?;
        let state = done.find("<a:Key>State</a:Key>").and_then(|at| {
            let from = at + done[at..].find("<a:Value>")? + "<a:Value>".len();
            Some(done[from..from + done[from..].find("</a:Value>")?].to_string())
        });
        match state.as_deref() {
            Some(s) if s.starts_with("Success") => Ok(()),
            other => Err(MsError::new(format!("Milestone did not remove the rule: {}", other.unwrap_or("it said nothing about it")))),
        }
    }

    /// Every security namespace of this Milestone, one quick request, kept for the life of the connection.
    pub async fn security_namespaces(&self) -> Res<&[SecurityNamespace]> {
        self.namespaces.get_or_try_init(|| async { Ok(namespaces_of(&self.get("securitynamespaces").await?)) }).await.map(|all| all.as_slice())
    }

    /// The kinds of items the plug-ins of this Milestone have, one quick request, kept like the namespaces.
    pub async fn mip_kinds(&self) -> Res<&[MipKind]> {
        self.mip_kinds.get_or_try_init(|| async {
            Ok(list(&self.get("mipKinds").await?).iter().map(|k| MipKind { id: s(k, "id").to_lowercase(), name: shown_name(k), plugin: s(k, "pluginName"), permissions: !s(k, "securityActionNames").is_empty() }).collect())
        }).await.map(|all| all.as_slice())
    }

    /// The items of one kind of a plug-in, or of all kinds: (kind in small letters, item). Only id
    /// and name leave this function: the payload of an item is the plug-in's own and may hold secrets.
    pub async fn mip_items(&self, kind: Option<&str>) -> Res<Vec<(String, NamedRef)>> {
        let path = kind.map_or("mipItems".to_string(), |k| format!("mipKinds/{k}/mipItems"));
        // Measured on 2026 R2: the id is "Id" here, and "id" under `relations`; the kind is the parent.
        Ok(list(&self.get(&path).await?).iter().map(|x| {
            let of = |which: &str| x["relations"][which]["id"].as_str().unwrap_or("").to_string();
            (of("parent").to_lowercase(), NamedRef { id: of("self"), name: shown_name(x) })
        }).filter(|(_, x)| !x.id.is_empty()).collect())
    }

    /// The access control groups, or the units in them ([D]: no system with units was there to measure).
    pub async fn access_control(&self, units: bool) -> Res<Vec<NamedRef>> {
        let all = self.get("accessControlGroups?includeChildren=accessControlGroups,accessControlUnits").await?;
        if units {
            return Ok(within(&all, "accessControlGroups", "accessControlUnits"));
        }
        let mut groups: Vec<NamedRef> = list(&all).iter().map(|g| NamedRef { id: s(g, "id"), name: shown_name(g) }).collect();
        for inner in within(&all, "accessControlGroups", "accessControlGroups") {
            if !groups.iter().any(|g| g.id.eq_ignore_ascii_case(&inner.id)) {
                groups.push(inner);
            }
        }
        Ok(groups)
    }

    /// What a role can do on everything of one namespace: id in small letters to mask. One request
    /// (about 10 ms on 2026 R2) and, unlike the task below, harmless in any number. These are the
    /// effective permissions: what is set on the device itself and what the role's overall
    /// security grants. A device that is not named has none; the built-in Administrators role
    /// gets an empty list though it may do everything.
    pub async fn effective_permissions(&self, namespace_id: &str, role_id: &str) -> Res<HashMap<String, u64>> {
        Ok(masks_of(&self.get(&format!("effectivePermissions/{namespace_id}?roleId={role_id}")).await?))
    }

    /// What the user of this client may read of recording servers, hardware and cameras, and which
    /// cameras it may watch live: its own effective permissions, one quick request each (9 ms
    /// on 2026 R2). Without "roleId" Milestone answers for whoever asks; with one it answers only
    /// administrators (measured: 400 "Only administrators can query effective permissions for
    /// other users or roles"). Not for an administrator: Milestone gives those an empty list.
    pub async fn visible(&self) -> Res<Visible> {
        let all = self.security_namespaces().await?;
        let masks = |resource: &'static str| async move {
            match all.iter().find(|n| n.resource_type == resource) {
                Some(ns) => Ok::<_, MsError>((Some(ns), masks_of(&self.get(&format!("effectivePermissions/{}", ns.id)).await?))),
                None => Ok((None, HashMap::new())),
            }
        };
        let (cameras, hardware, recorders, inputs, outputs) = tokio::join!(masks("cameras"), masks("hardware"), masks("recordingServers"), masks("inputEvents"), masks("outputs"));
        // Every id whose mask has all bits of the action; none when Milestone names no such action.
        let with = |(ns, masks): &(Option<&SecurityNamespace>, HashMap<String, u64>), action: &str| -> std::collections::HashSet<String> {
            let Some(bits) = ns.and_then(|ns| ns.actions.iter().find(|a| a.0.eq_ignore_ascii_case(action))).map(|a| a.1) else { return Default::default() };
            masks.iter().filter(|(_, mask)| *mask & bits == bits).map(|(id, _)| id.clone()).collect()
        };
        let (cameras, hardware, recorders, inputs, outputs) = (cameras?, hardware?, recorders?, inputs?, outputs?);
        let read = with(&cameras, "GENERIC_READ");
        // Watching needs reading too, as everything on a device does.
        let also = |action: &str| -> std::collections::HashSet<String> { with(&cameras, action).into_iter().filter(|id| read.contains(id)).collect() };
        Ok(Visible { live: also("VIEW_LIVE"), playback: also("PLAYBACK"), sequences: also("READ_SEQUENCES"), export: also("EXPORT"), ptz: also("PTZ_CONTROL"), preset: also("ACTIVATE_PTZ_PRESET"), preset_edit: also("MANAGE_PTZ_PRESET"), preset_lock: also("MANAGE_LOCK_PTZ_PRESET"), bookmarks: also("READ_BOOKMARKS"), bookmark_add: also("CREATE_BOOKMARKS"), bookmark_edit: also("EDIT_BOOKMARKS"), bookmark_delete: also("DELETE_BOOKMARKS"), locks: also("READ_EVIDENCE_LOCK"), lock_add: also("CREATE_EVIDENCE_LOCK"), lock_delete: also("DELETE_EVIDENCE_LOCK"), lift: also("LIFT_PRIVACY_MASKING"), retrieve: also("READ_REMOTE_RECORDINGS"), record_start: also("START_MANUAL_RECORDING"), record_stop: also("STOP_MANUAL_RECORDING"), cameras: read, hardware: with(&hardware, "GENERIC_READ"), recorders: with(&recorders, "GENERIC_READ"), inputs: with(&inputs, "GENERIC_READ"), outputs: with(&outputs, "GENERIC_READ") })
    }

    /// The effective permissions of a role on every device of one kind ("cameras"), with the
    /// namespace that names the bits. A Milestone that cannot say (before 2025 R3) answers 404,
    /// which is the error here: this service is made for XProtect 2026.
    pub async fn effective_device_permissions(&self, resource: &str, role_id: &str) -> Res<(SecurityNamespace, HashMap<String, u64>)> {
        let ns = self.security_namespaces().await?.iter().find(|n| n.resource_type == resource).ok_or_else(|| MsError::new(format!("Milestone names no permissions for {resource}.")))?;
        Ok((ns.clone(), self.effective_permissions(&ns.id, role_id).await?))
    }

    /// What is set for a role on one device itself (not what its groups or its overall security
    /// add), read with the paced task: for the one device that is about to be changed, never for
    /// a list. A device group is read the same way, with the resource of the groups: what is set
    /// on a group counts for every device in it and under it (measured on 2026 R2).
    pub async fn device_permissions(&self, resource: &str, device_id: &str, role_id: &str) -> Res<BTreeMap<String, bool>> {
        self.permissions_on(resource, resource, device_id, role_id).await
    }

    /// The same for anything that takes the task. `kind` is what the keys are kept under: the
    /// items of all plug-ins are one resource ("mipItems"), and each kind has permissions of its own.
    pub async fn permissions_on(&self, kind: &str, resource: &str, device_id: &str, role_id: &str) -> Res<BTreeMap<String, bool>> {
        let params = self.task_params(&format!("{resource}/{device_id}?task=ChangeSecurityPermissions"), json!({ "userPath": { "type": "roles", "id": role_id } })).await?;
        let read: BTreeMap<String, bool> = params.into_iter().filter(|(k, _)| k != "userPath").filter_map(|(k, v)| v.as_bool().map(|b| (k, b))).collect();
        // Devices of one kind may take different permissions: the columns are all that were seen.
        let mut all = self.settable.lock().unwrap_or_else(|e| e.into_inner());
        let known = all.entry(kind.to_string()).or_default();
        for key in read.keys().filter(|k| !known.iter().any(|x| x.eq_ignore_ascii_case(k))).cloned().collect::<Vec<_>>() {
            known.push(key);
        }
        drop(all);
        Ok(read)
    }

    /// What limits Playback that is set for a role on one device or group itself: the same paced
    /// task. Milestone names the two values only while Playback is on there (measured on 2026 R2):
    /// `None` without it.
    pub async fn playback_limit(&self, resource: &str, id: &str, role_id: &str) -> Res<Option<PlaybackLimit>> {
        let node = self.send(Method::POST, &format!("{resource}/{id}?task=ChangeSecurityPermissions&definitions"), Some(json!({ "userPath": { "type": "roles", "id": role_id } })), true).await?;
        Ok(PlaybackLimit::read(&node))
    }

    /// Sets it, with nothing else: Milestone merges.
    pub async fn set_playback_limit(&self, resource: &str, id: &str, role_id: &str, to: &PlaybackLimit) -> Res<()> {
        let mut body = Map::new();
        body.insert("userPath".into(), json!({ "type": "roles", "id": role_id }));
        body.insert(to.keys.0.clone(), json!(to.profile));
        body.insert(to.keys.1.clone(), json!(to.back));
        self.post(&format!("{resource}/{id}?task=ChangeSecurityPermissions"), Value::Object(body)).await.map(|_| ())
    }

    /// The permissions that can be set on a device of this kind, once the task was read for one.
    pub fn settable(&self, resource: &str) -> Option<Vec<String>> {
        self.settable.lock().unwrap_or_else(|e| e.into_inner()).get(resource).filter(|keys| !keys.is_empty()).cloned()
    }

    /// Writes the given permissions of one device or one device group (`resource` is then the
    /// resource of the groups) and leaves every other one as it is: Milestone merges (measured on
    /// 2026 R2). So only what was changed is sent, see `permission_changes` in api/roles.rs.
    pub async fn set_device_permissions(&self, resource: &str, device_id: &str, role_id: &str, values: &BTreeMap<String, bool>) -> Res<()> {
        let mut body = Map::new();
        body.insert("userPath".into(), json!({ "type": "roles", "id": role_id }));
        for (k, v) in values {
            body.insert(k.clone(), (*v).into());
        }
        crate::info!("permissions sent {resource}/{device_id} role={role_id} {} {}", crate::log::kv("values", &values.iter().map(|(k, v)| format!("{k}:{v}")).collect::<Vec<_>>().join(",")), self.tag());
        self.post(&format!("{resource}/{device_id}?task=ChangeSecurityPermissions"), Value::Object(body)).await.map(|_| ())
    }
}

/// When and how far back recordings may be played, beside the permission Playback of a device or group.
#[derive(Debug, Clone, PartialEq)]
pub struct PlaybackLimit {
    /// "Always", "Default" (the default time profile of the role) or "timeProfiles/<id>".
    pub profile: String,
    /// How many minutes back (measured on 2026 R2); 0 is no limit.
    pub back: i64,
    /// What `profile` may be, each with its name.
    pub profiles: Vec<(String, String)>,
    /// Both values as the task spells them ("DEVICEMICRECORDEDBROWSE", "dEVICEMICRECORDEDBROWSETimeBackward").
    pub keys: (String, String),
}

impl PlaybackLimit {
    pub fn read(node: &Value) -> Option<PlaybackLimit> {
        let params = node["params"].as_object()?;
        let key = |end: &str| params.keys().find(|k| k.to_uppercase().ends_with(end)).cloned();
        let keys = (key("RECORDEDBROWSE")?, key("RECORDEDBROWSETIMEBACKWARD")?);
        let profiles = node["definitions"][&keys.0]["options"].as_array()?.iter().map(|o| (s(o, "value"), s(o, "displayName"))).collect();
        Some(PlaybackLimit { profile: params[&keys.0].as_str()?.to_string(), back: params[&keys.1].as_i64()?, profiles, keys })
    }
}

#[cfg(test)]
mod pace_tests {
    use super::*;

    /// A stand-in whose lists come in pages: `page(path, host)` answers one request for a list.
    fn paged(page: impl Fn(&str, &str) -> (u16, Value) + Send + 'static) -> (Milestone, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
        let asked = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let seen = asked.clone();
        let base = crate::recorders::tests::stand_in(move |head, _| {
            let line = head.lines().next().unwrap_or("").to_string();
            if line.contains("/API/IDP/connect/token") {
                return (200, "{\"access_token\":\"t\",\"expires_in\":3600}".into());
            }
            let host = head.lines().find_map(|l| l.to_lowercase().strip_prefix("host:").map(|h| h.trim().to_string())).unwrap_or_default();
            let path = line.split(' ').nth(1).unwrap_or("").trim_start_matches("/api/rest/v1/").to_string();
            seen.lock().unwrap().push(path.clone());
            let (status, answer) = page(&path, &host);
            (status, answer.to_string())
        });
        (Milestone::new(&ConnectionSettings { server_url: base, username: "sub".into(), password: Some("x".into()), ..Default::default() }).unwrap(), asked)
    }

    fn number_of(path: &str) -> usize {
        path.split(['?', '&']).find_map(|pair| pair.strip_prefix("page=")).and_then(|n| n.parse().ok()).unwrap_or(0)
    }

    #[tokio::test]
    async fn a_list_that_comes_in_pages_is_read_whole_and_in_order() {
        // Three pages, the further ones named once as a whole address and once as a path.
        let (client, asked) = paged(|path, host| {
            let n = number_of(path);
            let next = match n {
                0 => json!(format!("http://{host}/api/rest/v1/cameras?disabled&page=1&size=2")),
                1 => json!("/api/rest/v1/cameras?page=2&size=2&disabled"),
                _ => Value::Null,
            };
            (200, json!({ "array": [{ "id": format!("c{}", n * 2) }, { "id": format!("c{}", n * 2 + 1) }], "_links": { "next": next } }))
        });
        let read = client.call(Method::GET, "cameras?disabled", None).await.unwrap();
        assert_eq!(list(&read).iter().map(|c| c["id"].as_str().unwrap()).collect::<Vec<_>>(), ["c0", "c1", "c2", "c3", "c4", "c5"]);
        assert!(read["_links"]["next"].is_null());
        assert_eq!(*asked.lock().unwrap(), ["cameras?disabled", "cameras?disabled&page=1&size=2", "cameras?page=2&size=2&disabled"]);
        assert!(crate::log::seen().iter().any(|l| l.contains("a list of Milestone came in pages list=cameras pages=3 items=6")), "one line says that a list needed pages");
        // A reader of the client itself gets the whole list too.
        asked.lock().unwrap().clear();
        assert_eq!(client.cameras_all().await.unwrap().len(), 6);
        assert_eq!(asked.lock().unwrap().len(), 3);
    }

    #[tokio::test]
    async fn a_list_in_one_page_is_one_request_and_a_caller_that_pages_gets_its_page() {
        let (client, asked) = paged(|path, _| {
            let more = path.starts_with("alarms");
            (200, json!({ "array": [{ "id": "a" }], "_links": { "next": if more { json!("/api/rest/v1/alarms?size=1&page=1") } else { Value::Null } } }))
        });
        assert_eq!(list(&client.call(Method::GET, "cameras?disabled", None).await.unwrap()).len(), 1);
        assert_eq!(asked.lock().unwrap().len(), 1);
        // Who pages by itself gets the one page it asked for, with what Milestone says of the next.
        let page = client.page_of("alarms?size=1").await.unwrap();
        assert_eq!((list(&page).len(), page["_links"]["next"].as_str()), (1, Some("/api/rest/v1/alarms?size=1&page=1")));
        // So does a poll, and a write is never followed.
        client.poll("alarms?size=1").await.unwrap();
        client.call(Method::POST, "alarms?size=1", Some(json!({}))).await.unwrap();
        assert_eq!(*asked.lock().unwrap(), ["cameras?disabled", "alarms?size=1", "alarms?size=1", "alarms?size=1"]);
    }

    #[tokio::test]
    async fn a_further_page_elsewhere_is_not_followed_and_the_list_is_not_used() {
        for elsewhere in ["http://vms.example/api/rest/v1/cameras?disabled&page=1", "//vms.example/api/rest/v1/cameras?disabled&page=1", "/api/rest/v1/hardware?disabled&page=1", "/api/rest/v1/cameras?page=1", "/api/rest/v1/cameras?disabled&page=1&task=x", "/api/rest/v1/cameras/../roles?disabled&page=1", "cameras?disabled&page=1", "/other/cameras?disabled&page=1"] {
            let named = elsewhere.to_string();
            let (client, asked) = paged(move |_, _| (200, json!({ "array": [{ "id": "c0" }], "_links": { "next": named } })));
            let refused = client.call(Method::GET, "cameras?disabled", None).await.unwrap_err();
            assert_eq!(refused.message, "Milestone gave only a part of the list (cameras), and the rest could not be read: the further page it names is not of this list at this server.", "{elsewhere}");
            assert_eq!(asked.lock().unwrap().len(), 1, "{elsewhere}");
        }
        assert!(crate::log::seen().iter().any(|l| l.contains(" ERROR ") && l.contains("a list of Milestone was not read to its end and is not used list=cameras")));
        // A form of the marker nobody has seen: the same.
        let (client, _) = paged(|_, _| (200, json!({ "array": [{ "id": "c0" }], "_links": { "next": { "href": "/api/rest/v1/cameras?page=1" } } })));
        assert!(client.call(Method::GET, "cameras", None).await.unwrap_err().message.contains("named the rest in a way OpenXClient does not know"));
        // The address of this server in another case, and a value written with percent signs, are the same list.
        assert_eq!(next_path("http://VMS.example", "cameras?name=contains:a%20b&disabled", "http://vms.EXAMPLE/API/REST/v1/Cameras?disabled&name=contains%3Aa%20b&page=3").as_deref(), Some("Cameras?disabled&name=contains%3Aa%20b&page=3"));
        assert_eq!(next_path("http://vms.example", "cameras", "http://vms.example.evil.example/api/rest/v1/cameras?page=1"), None);
    }

    #[tokio::test]
    async fn a_list_without_an_end_and_a_page_that_fails_are_errors_not_a_part_of_the_list() {
        // The same further page named again and again.
        let (client, asked) = paged(|_, _| (200, json!({ "array": [{ "id": "c" }], "_links": { "next": "/api/rest/v1/cameras?page=1" } })));
        assert!(client.call(Method::GET, "cameras", None).await.unwrap_err().message.ends_with("the same further page was named twice."));
        assert_eq!(asked.lock().unwrap().len(), 2);
        // Always a new one: it ends at the upper end.
        let (client, asked) = paged(|path, _| (200, json!({ "array": [{ "id": "c" }], "_links": { "next": format!("/api/rest/v1/cameras?page={}", number_of(path) + 1) } })));
        assert!(client.call(Method::GET, "cameras", None).await.unwrap_err().message.ends_with("it has more pages or items than OpenXClient reads of one list."));
        assert_eq!(asked.lock().unwrap().len(), PAGES_AT_MOST);
        // An empty page ends a list, whatever it names.
        let (client, asked) = paged(|path, _| (200, json!({ "array": if number_of(path) == 0 { json!([{ "id": "c" }]) } else { json!([]) }, "_links": { "next": format!("/api/rest/v1/cameras?page={}", number_of(path) + 1) } })));
        assert_eq!(list(&client.call(Method::GET, "cameras", None).await.unwrap()).len(), 1);
        assert_eq!(asked.lock().unwrap().len(), 2);
        // The second page fails: the caller gets the error, not the first page.
        let (client, asked) = paged(|path, _| if number_of(path) == 0 { (200, json!({ "array": [{ "id": "c" }], "_links": { "next": "/api/rest/v1/cameras?page=1" } })) } else { (403, json!({ "error": "no" })) });
        assert_eq!(client.call(Method::GET, "cameras", None).await.unwrap_err().status, Some(403));
        assert_eq!(asked.lock().unwrap().len(), 2);
        assert!(client.cameras_all().await.is_err());
    }

    #[test]
    fn the_user_name_of_my_milestone_is_a_secret_of_an_online_activation_only() {
        let body = json!({ "activationAutomatic": true, "userName": "licence.keeper", "password": "Pw7!x-long-enough" });
        let secrets = secrets_of("licenseInformations/1?task=ActivateLicense", Some(&body));
        assert!(secrets.contains(&"licence.keeper".to_string()), "{secrets:?}");
        assert!(secrets.contains(&"Pw7!x-long-enough".to_string()), "{secrets:?}");
        assert!(!secrets_of("basicUsers/1", Some(&json!({ "userName": "licence.keeper" }))).contains(&"licence.keeper".to_string()));
    }

    #[test]
    fn a_refused_value_is_a_sentence_and_secrets_stay_inside() {
        let refused = |message: &str, status| MsError { message: message.into(), status, bad_login: false };
        assert_eq!(refused("PATCH cameras/1/settings/1 failed (400): Property: Codec - invalid value", Some(400)).refusal().as_deref(), Some("codec - invalid value"));
        assert_eq!(refused("PATCH hardware/1 failed (400): The Name property is not set.; Property: FPS - invalid value", Some(400)).refusal().as_deref(), Some("the Name property is not set; FPS - invalid value"));
        // Its code and its full stop are not part of a sentence of ours; a word in capitals stays as it is.
        assert_eq!(refused("POST basicUsers failed (400): Password not complex enough (VMO61014).", Some(400)).refusal().as_deref(), Some("password not complex enough"));
        assert_eq!(refused("POST x failed (400): PTZ is not enabled. VMO60182", Some(400)).refusal().as_deref(), Some("PTZ is not enabled"));
        assert_eq!(refused("POST x failed (400): A value of H264 or MJPEG", Some(400)).refusal().as_deref(), Some("a value of H264 or MJPEG"));
        assert!(refused("POST x failed (400): no", Some(400)).refused_write() && !refused("GET x failed (400): no", Some(400)).refused_write() && !refused("POST x failed (500): no", Some(500)).refused_write());
        assert_eq!(refused("PATCH hardware/1 failed (403): Forbidden", Some(403)).refusal(), None);
        assert_eq!(refused("PATCH hardware/1 failed (400): ", Some(400)).refusal(), None);
        assert_eq!(refused("https://x did not answer", None).refusal(), None);

        let mut v = json!({ "hardware": { "name": "Door", "userName": "root", "password": "x", "passwordLastModified": "2026-01-01" },
            "hardwareDriverSettings": [{ "hardwareDriverSettings": { "serverPort": 8083, "tlsCertificatePassword": "x", "recorderCredentials": "y", "PasswordChangeSupported": "Yes" } }],
            "definitions": { "hardwareDriverSettings": [{ "hardwareDriverSettings": { "tlsCertificatePassword": { "canSet": true } } }] } });
        without_secrets(&mut v);
        assert_eq!(v, json!({ "hardware": { "name": "Door", "userName": "root", "passwordLastModified": "2026-01-01" },
            "hardwareDriverSettings": [{ "hardwareDriverSettings": { "serverPort": 8083 } }], "definitions": { "hardwareDriverSettings": [{ "hardwareDriverSettings": {} }] } }));
        assert!(names_a_secret(&json!({ "hardwareDriverSettings": { "tlsCertificatePassword": "new" } })));
        assert!(names_a_secret(&json!({ "a": [{}, { "Password": "" }] })));
        assert!(!names_a_secret(&json!({ "hardwareDriverSettings": { "serverPort": 1 }, "list": [{}, { "ptzEnabled": true }] })));
    }

    #[tokio::test]
    async fn a_server_that_repeats_the_sign_in_gives_the_password_to_nobody() {
        let base = crate::recorders::tests::stand_in(|_, body| (500, json!({ "error": { "details": [{ "errorText": format!("got {body} {}", "x".repeat(5000)) }] } }).to_string()));
        let client = Milestone::new(&ConnectionSettings { server_url: base, username: "anna".into(), password: Some("Echoed7714 Pw!".into()), ..Default::default() }).unwrap();
        let said = client.who_am_i().await.unwrap_err().message;
        assert!(said.contains("got grant_type=password") && !said.contains("Echoed7714"), "{said}");
        assert!(said.chars().count() < 1100, "{}", said.len());
        assert!(!crate::log::seen().iter().any(|l| l.contains("Echoed7714")));
    }

    #[test]
    fn what_is_named_like_a_secret_and_what_an_error_may_say() {
        for name in ["password", "tlsCertificatePassword", "recorderCredentials", "keyPassphrase", "clientSecret", "accessToken", "snmpCommunity", "apiKey", "API_KEY"] {
            assert!(secret_name(name), "{name}");
        }
        for name in ["passwordLastModified", "userName", "serverPort", "streamReferenceId", "keyFrameMode"] {
            assert!(!secret_name(name), "{name}");
        }
        assert!(names_a_secret(&json!({ "settings": [{ "snmpCommunity": "public" }] })));
        // Milestone's own sentences are taken as they are; anything else never with the values it was sent.
        assert_eq!(error_text(r#"{"error":{"details":[{"errorText":"A"},{"errorText":"B"}]}}"#, false), "A; B");
        assert_eq!(error_text(r#"{"error":{"details":[{"errorText":"A"}]}}"#, true), "A");
        let echo = r#"{"state":"Error","params":{"password":"hunter2","userName":"root"},"devicePassword":"hunter2","why":"no"}"#;
        assert_eq!(error_text(echo, false), r#"{"state":"Error","why":"no"}"#);
        assert_eq!(error_text(r#"{"errors":{"$.comment":["The comment field is required."]},"title":"One or more validation errors occurred."}"#, false), "comment: The comment field is required.");
        assert_eq!(error_text(r#"{"lastUpdatedTime":["The input was not valid."]}"#, false), "lastUpdatedTime: The input was not valid.");
        // A field named like a secret is never said, nor what Milestone says about it.
        assert_eq!(error_text(r#"{"errors":{"$.password":["'Val-Pw-5531' is too short."],"$.name":["The name is required."]}}"#, false), "name: The name is required.");
        let alone = error_text(r#"{"apiKey":["Val-Pw-5532 is not valid."]}"#, false);
        assert!(!alone.contains("Val-Pw-5532") && !alone.contains("apiKey"), "{alone}");
        assert_eq!(error_text(echo, true), format!("an answer of {} bytes without a reason", echo.len()));
        assert_eq!(error_text("<html>password=hunter2</html>", true), "an answer of 29 bytes without a reason");
        // An error page says what its title says, not its markup.
        assert_eq!(error_text("<html>Bad Gateway</html>", false), "the server answered with an error page");
        assert_eq!(error_text("<!DOCTYPE html>\n<html>\n    <head>\n        <title>Timeout expired.  The timeout period elapsed prior to obtaining a connection from the pool.</title>\n<style>body { }</style></head><body><h1>Server Error</h1></body></html>", false), "the server answered with an error page: Timeout expired.  The timeout period elapsed prior to obtaining a connection from the pool");
        assert_eq!(error_text("plain words", false), "plain words");
        assert_eq!(error_text(" ", true), "");
        assert_eq!(secret_values(&json!({ "password": "ab", "userName": "root", "deep": [{ "apiKey": "abcdef", "token": "" }] })), ["abcdef", "ab"]);
    }

    #[test]
    fn a_path_is_sent_only_as_this_service_builds_them() {
        for fine in ["roles", "cameras/c11c11cc-111c-cccc-1111-11c111111111?task=ChangeSecurityPermissions", "cameraGroups?includeChildren=cameraGroups,cameras&disabled", "hardware/1/cameras?disabled"] {
            assert!(path_ok(fine), "{fine}");
        }
        for wrong in ["roles/../basicUsers", "roles/1?task=A?task=B", "basicUsers/1?x#y", "roles/1#", "roles\\1", "roles/1 ", "roles/1\tx", "roles/1\n", "roles/1\u{0}"] {
            assert!(!path_ok(wrong), "{wrong:?}");
        }
        // Reading and setting values may go out again; creating, deleting and the other tasks may not.
        assert!(may_repeat(&Method::GET, "roles") && may_repeat(&Method::PATCH, "cameras/1"));
        assert!(may_repeat(&Method::POST, "cameras/1?task=ChangeSecurityPermissions") && may_repeat(&Method::POST, "roles/1?task=ChangeOverallSecurityPermissions") && may_repeat(&Method::POST, "tasks/1?task=TaskCleanup"));
        for once in [(Method::POST, "cameraGroups"), (Method::POST, "basicUsers"), (Method::POST, "roles?task=CopyRole"), (Method::POST, "roles/1/users?task=AddRoleMember"), (Method::DELETE, "hardware/1"), (Method::DELETE, "roles/1")] {
            assert!(!may_repeat(&once.0, once.1), "{once:?}");
        }
    }

    /// A stand-in for Milestone that gives a token and answers everything else with `answer`
    /// (which gets the number of the request, from 1). Gives the client and the count of requests.
    fn stand_in_milestone(answer: impl Fn(usize, &str) -> (u16, String) + Send + 'static) -> (Milestone, std::sync::Arc<std::sync::atomic::AtomicUsize>) {
        let asked = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let count = asked.clone();
        let base = crate::recorders::tests::stand_in(move |head, _| {
            let line = head.lines().next().unwrap_or("").to_string();
            if line.contains("/API/IDP/connect/token") {
                return (200, "{\"access_token\":\"t\",\"expires_in\":3600}".into());
            }
            answer(count.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1, &line)
        });
        (Milestone::new(&ConnectionSettings { server_url: base, username: "service".into(), password: Some("x".into()), ..Default::default() }).unwrap(), asked)
    }

    #[tokio::test(start_paused = true)]
    async fn a_refused_login_of_the_service_is_held_longer_each_time_up_to_ten_minutes() {
        let hold = LoginHold::default();
        let refusal = MsError { message: "Wrong user name or password".into(), status: Some(400), bad_login: true };
        assert!(hold.enter().is_ok());
        for wait in [60, 120, 300, 600, 600] {
            hold.refuse("https://vms.example", &refusal);
            tokio::time::advance(Duration::from_secs(wait - 1)).await;
            let said = hold.enter().unwrap_err();
            assert!(said.message == refusal.message && said.bad_login && said.status == Some(400), "after {wait} s less one: {said:?}");
            tokio::time::advance(Duration::from_secs(1)).await;
            assert!(hold.enter().is_ok(), "after {wait} s");
        }
        // A login that was taken starts from the first step.
        hold.clear("https://vms.example");
        hold.refuse("https://vms.example", &refusal);
        tokio::time::advance(Duration::from_secs(60)).await;
        assert!(hold.enter().is_ok());
    }

    #[tokio::test]
    async fn the_service_does_not_send_a_refused_login_again_until_its_hold_is_over() {
        use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
        // What the identity server says to the login: 0 refuses it, 1 has a fault, 2 takes it.
        let (says, logins) = (std::sync::Arc::new(AtomicUsize::new(0)), std::sync::Arc::new(AtomicUsize::new(0)));
        let (s, l) = (says.clone(), logins.clone());
        let base = crate::recorders::tests::stand_in(move |head, _| {
            if !head.lines().next().unwrap_or("").contains("/API/IDP/connect/token") {
                return (200, "{\"array\":[]}".into());
            }
            l.fetch_add(1, SeqCst);
            match s.load(SeqCst) {
                0 => (400, "{\"error\":\"invalid_grant\"}".into()),
                1 => (500, "{}".into()),
                _ => (200, "{\"access_token\":\"t\",\"expires_in\":3600}".into()),
            }
        });
        let settings = ConnectionSettings { server_url: base, username: "service".into(), password: Some("x".into()), ..Default::default() };
        let hold = std::sync::Arc::new(LoginHold::default());
        let client = Milestone::new(&settings).unwrap().held_by(hold.clone());
        // Refused once: every further call says the same, also of another client of the service, and asks nobody.
        let first = client.get("sites").await.unwrap_err();
        assert!(first.bad_login && first.message == "Wrong user name or password", "{first:?}");
        let other = Milestone::new(&settings).unwrap().held_by(hold.clone());
        for _ in 0..3 {
            assert_eq!(client.get("sites").await.unwrap_err().message, first.message);
            assert_eq!(other.token(true).await.unwrap_err().message, first.message);
        }
        assert_eq!(logins.load(SeqCst), 1);
        // After a minute one try goes out; refused again, the next comes after two.
        tokio::time::pause();
        tokio::time::advance(Duration::from_secs(61)).await;
        tokio::time::resume();
        assert!(client.get("sites").await.is_err() && client.get("sites").await.is_err());
        assert_eq!(logins.load(SeqCst), 2);
        tokio::time::pause();
        tokio::time::advance(Duration::from_secs(61)).await;
        tokio::time::resume();
        assert!(client.get("sites").await.is_err());
        assert_eq!(logins.load(SeqCst), 2);
        // The password was put right at Milestone: the first try after the hold is taken, and nothing is held any more.
        says.store(2, SeqCst);
        tokio::time::pause();
        tokio::time::advance(Duration::from_secs(60)).await;
        tokio::time::resume();
        assert!(client.get("sites").await.is_ok());
        assert_eq!(logins.load(SeqCst), 3);
        assert!(hold.enter().is_ok() && hold.refused.lock().unwrap().is_none());
        // A fault of the identity server is no refusal: the breaker counts it, the login is asked again.
        says.store(1, SeqCst);
        assert!(client.token(true).await.is_err() && client.token(true).await.is_err());
        assert_eq!(logins.load(SeqCst), 5);
        assert!(hold.refused.lock().unwrap().is_none());
        // Nor is a server that does not answer at all.
        let nowhere = Milestone::new(&ConnectionSettings { server_url: "http://127.0.0.1:1".into(), ..settings.clone() }).unwrap().held_by(hold.clone());
        assert!(nowhere.token(true).await.unwrap_err().status.is_none());
        assert!(hold.refused.lock().unwrap().is_none());
        // A client that is not the service's own (a check of typed settings) asks each time.
        says.store(0, SeqCst);
        let typed = Milestone::new(&settings).unwrap();
        assert!(typed.token(true).await.is_err() && typed.token(true).await.is_err());
        assert_eq!(logins.load(SeqCst), 7);
    }

    #[tokio::test]
    async fn a_path_that_is_not_one_of_ours_never_goes_out() {
        let (client, asked) = stand_in_milestone(|_, _| (200, "{}".into()));
        // Nothing is asked, so nothing is said about whether Milestone answers.
        client.breaker().enter().unwrap().leave(Some("no answer"));
        for wrong in ["roles/../basicUsers", "basicUsers/x#y", "roles/1?task=A?task=B"] {
            let e = client.call(Method::GET, wrong, None).await.unwrap_err();
            assert!(e.message.contains("was not sent"), "{}", e.message);
            assert!(client.call_once(Method::POST, wrong, json!({})).await.is_err() && client.poll(wrong).await.is_err());
        }
        assert_eq!(asked.load(std::sync::atomic::Ordering::SeqCst), 0);
        assert_eq!(client.breaker().state()["failuresInARow"], 1);
    }

    #[tokio::test]
    async fn what_must_not_go_out_twice_is_sent_once_and_again_only_for_a_new_token() {
        use std::sync::atomic::Ordering::SeqCst;
        // A fault of Milestone: once.
        let (client, asked) = stand_in_milestone(|_, _| (500, "boom".into()));
        let e = client.call_once(Method::POST, "recordingServers/1?task=AddHardware", json!({ "password": "pw" })).await.unwrap_err();
        assert_eq!((e.status, asked.load(SeqCst)), (Some(500), 1));
        // Also through `call`: a creation and a removal are not sent again.
        assert!(client.call(Method::POST, "cameraGroups", Some(json!({ "name": "A" }))).await.is_err());
        assert!(client.call(Method::DELETE, "hardware/1", None).await.is_err());
        assert_eq!(asked.load(SeqCst), 3);
        // No SQL connection at the management server: once as well.
        let (client, asked) = stand_in_milestone(|_, _| (400, "Timeout expired. The timeout period elapsed prior to obtaining a connection from the pool.".into()));
        assert!(client.call_once(Method::POST, "hardware/1?task=UpdateHardware", json!({})).await.is_err());
        assert_eq!(asked.load(SeqCst), 1);
        // A token that ran out: asked again with a new one.
        let (client, asked) = stand_in_milestone(|n, _| if n == 1 { (401, String::new()) } else { (200, "{\"result\":{\"state\":\"Success\"}}".into()) });
        assert_eq!(client.call_once(Method::POST, "hardware/1?task=UpdateHardware", json!({})).await.unwrap()["result"]["state"], "Success");
        assert_eq!(asked.load(SeqCst), 2);
        // Reading is tried again after a fault.
        let (client, asked) = stand_in_milestone(|n, _| if n == 1 { (500, "boom".into()) } else { (200, "{\"array\":[]}".into()) });
        assert!(client.call(Method::GET, "roles", None).await.is_ok());
        assert_eq!(asked.load(SeqCst), 2);
    }

    #[tokio::test]
    async fn the_error_of_a_request_with_a_login_never_repeats_it() {
        let (client, _) = stand_in_milestone(|n, _| match n {
            1 => (400, json!({ "error": { "details": [{ "errorText": "The password 'hunter2-secret' was refused for root" }] } }).to_string()),
            _ => (400, "{\"params\":{\"password\":\"hunter2-secret\"}}".into()),
        });
        let body = json!({ "userName": "root", "password": "hunter2-secret" });
        let said = client.call_once(Method::POST, "hardware/1?task=ChangePasswordHardware", body.clone()).await.unwrap_err();
        assert_eq!(said.message, "POST hardware/1?task=ChangePasswordHardware failed (400): The password '***' was refused for root");
        let raw = client.call_once(Method::POST, "hardware/1?task=ChangePasswordHardware", body).await.unwrap_err();
        assert!(!raw.message.contains("hunter2") && raw.message.contains("without a reason"), "{}", raw.message);
    }

    fn camera_namespace() -> SecurityNamespace {
        let answer = json!({ "array": [
            { "id": "623D03F8-c5d5-46bc-a2f4-4c03562d4f85", "name": "Camera", "resourceType": "cameras", "securityActions": [
                { "name": "GENERIC_READ", "displayName": "Read", "visible": true, "securityMask": 1 }, { "name": "VIEW_LIVE", "securityMask": 4 },
                { "name": "PLAYBACK", "securityMask": 16 }, { "name": "ADMIN_SECURITY", "visible": false, "securityMask": 2147483648u64 },
                { "name": "NOTHING", "securityMask": 0 }, { "securityMask": 8 }] },
            { "id": "e9914e39-a67a-496c-a3c1-5b4aaab28f15", "name": "Management Server", "securityActions": [{ "name": "CONNECT", "securityMask": 1 }] }] });
        let all = namespaces_of(&answer);
        assert_eq!((all.len(), all[1].resource_type.as_str(), all[1].actions.len()), (2, "", 1));
        all[0].clone()
    }

    #[test]
    fn access_control_units_are_found_in_every_group_and_unit_once() {
        let unit = |id: &str| json!({ "id": id, "displayName": format!("Door {id}") });
        let all = json!({ "array": [
            { "id": "g1", "accessControlUnits": [{ "id": "u1", "name": "Building", "accessControlUnits": [unit("u2")] }], "accessControlGroups": [{ "id": "g2", "name": "Yard", "accessControlUnits": [unit("u3"), unit("U2")] }] },
            { "id": "g3" }] });
        let of = |kind: &str| within(&all, "accessControlGroups", kind).into_iter().map(|x| (x.id, x.name)).collect::<Vec<_>>();
        assert_eq!(of("accessControlUnits"), [("u1".into(), "Building".into()), ("u2".into(), "Door u2".into()), ("u3".into(), "Door u3".into())]);
        assert_eq!(of("accessControlGroups"), [("g2".to_string(), "Yard".to_string())]);
    }

    #[test]
    fn a_mask_says_which_actions_are_granted() {
        let ns = camera_namespace();
        // The id in small letters; an action without a name or without bits is none.
        assert_eq!(ns.id, "623d03f8-c5d5-46bc-a2f4-4c03562d4f85");
        assert_eq!(ns.actions.iter().map(|a| a.0.as_str()).collect::<Vec<_>>(), ["GENERIC_READ", "VIEW_LIVE", "PLAYBACK", "ADMIN_SECURITY"]);
        let on = |mask: u64| ns.granted(mask).into_iter().filter(|(_, on)| *on).map(|(k, _)| k).collect::<Vec<_>>();
        assert_eq!(ns.granted(0).len(), 4);
        assert!(on(0).is_empty());
        assert_eq!(on(5), ["GENERIC_READ", "VIEW_LIVE"]);
        assert_eq!(on(2 | 8), Vec::<String>::new()); // bits of actions this namespace does not name
        // The highest bit of a camera does not fit a signed 32-bit number.
        assert_eq!(on(2147483648), ["ADMIN_SECURITY"]);
        assert_eq!(on(2147483648 + 17), ["ADMIN_SECURITY", "GENERIC_READ", "PLAYBACK"]);
        assert_eq!(on(4294967295), ["ADMIN_SECURITY", "GENERIC_READ", "PLAYBACK", "VIEW_LIVE"]);
        assert_eq!((mask_of(&json!(2147483648u64)), mask_of(&json!(-2147483648i64)), mask_of(&json!("5")), mask_of(&Value::Null)), (2147483648, 2147483648, 0, 0));
        // An action of several bits needs all of them.
        // What can be set per device: hidden actions are no columns, unless the task takes them, in its spelling.
        let ns = camera_namespace();
        assert_eq!(ns.hidden, vec!["ADMIN_SECURITY".to_string()]);
        assert_eq!(ns.granted_of(u64::MAX, None).keys().map(String::as_str).collect::<Vec<_>>(), ["GENERIC_READ", "PLAYBACK", "VIEW_LIVE"]);
        let task = ["generic_READ".to_string(), "ADMIN_SECURITY".to_string(), "DEVICEPTZPRIORITY".to_string()];
        assert_eq!(ns.granted_of(1, Some(&task)), BTreeMap::from([("generic_READ".to_string(), true), ("ADMIN_SECURITY".to_string(), false)]));
        let wide = SecurityNamespace { actions: vec![("BOTH".into(), 6)], ..Default::default() };
        assert_eq!((wide.granted(2)["BOTH"], wide.granted(4)["BOTH"], wide.granted(7)["BOTH"]), (false, false, true));
    }

    #[test]
    fn effective_masks_are_matched_to_devices_whatever_the_case_and_the_rest_is_left_out() {
        let answer = json!({ "data": { "id": "623D03F8-C5D5-46BC-A2F4-4C03562D4F85", "isAdministrator": false, "objectPermissions": [
            { "id": "623d03f8-c5d5-46bc-a2f4-4c03562d4f85", "mask": 1 }, // the namespace itself
            { "id": "00D7A895-b3cb-4da9-b178-A7EAC385C346", "mask": 5 },
            { "id": "11111111-aaaa-4bbb-8ccc-222222222222", "mask": 2965 }, // a device group
            { "id": "33f3f3ff-333f-ff33-33f3-33f3f333333f", "mask": 2147483649u64 }] } });
        let masks = masks_of(&answer);
        assert_eq!(masks.len(), 4);
        let devices = ["33F3F3Ff-333f-ff33-33f3-33f3f333333F", "00d7a895-b3cb-4da9-b178-a7eac385c346", "deadbeef-0000-4000-8000-000000000000"];
        assert_eq!(masks_for(devices, &masks), [2147483649, 5, 0]);
        // A role without anything, and an answer without the wrapper.
        assert!(masks_of(&json!({ "data": { "objectPermissions": [] } })).is_empty() && masks_of(&json!({})).is_empty());
        assert_eq!(masks_of(&json!({ "objectPermissions": [{ "id": "AB", "mask": 4 }] })).get("ab"), Some(&4));
        assert_eq!(masks_for(["x"], &HashMap::new()), [0]);
    }

    #[tokio::test]
    async fn effective_permissions_take_one_request_and_the_namespaces_are_read_once() {
        use std::sync::atomic::Ordering::SeqCst;
        let (client, asked) = stand_in_milestone(|_, line| match line {
            l if l.contains("/securitynamespaces ") => (200, json!({ "array": [{ "id": "NS-1", "resourceType": "cameras", "securityActions": [{ "name": "GENERIC_READ", "securityMask": 1 }, { "name": "VIEW_LIVE", "securityMask": 4 }] }] }).to_string()),
            l if l.contains("/effectivePermissions/ns-1?roleId=role-1 ") => (200, json!({ "data": { "objectPermissions": [{ "id": "CAM-1", "mask": 5 }, { "id": "ns-1", "mask": 1 }] } }).to_string()),
            l if l.contains("/effectivePermissions/ns-1?roleId=role-2 ") => (200, json!({ "data": { "objectPermissions": [] } }).to_string()),
            _ => (500, "not expected".into()),
        });
        let (ns, masks) = client.effective_device_permissions("cameras", "role-1").await.unwrap();
        assert_eq!(ns.granted(masks_for(["cam-1"], &masks)[0]), BTreeMap::from([("GENERIC_READ".to_string(), true), ("VIEW_LIVE".to_string(), true)]));
        assert_eq!(asked.load(SeqCst), 2);
        // The next role costs one request; a kind without a namespace costs none.
        assert!(client.effective_device_permissions("cameras", "role-2").await.unwrap().1.is_empty());
        assert_eq!(client.effective_device_permissions("outputs", "role-1").await.unwrap_err().message, "Milestone names no permissions for outputs.");
        assert_eq!(asked.load(SeqCst), 3);
    }

    #[tokio::test]
    async fn the_columns_of_a_kind_are_every_permission_a_reading_named() {
        let (client, _) = stand_in_milestone(|_, line| match line {
            l if l.contains("/cameras/cam-1?task=") => (400, json!({ "params": { "userPath": {}, "GENERIC_READ": true, "ptz_CONTROL": false } }).to_string()),
            l if l.contains("/cameras/cam-2?task=") => (400, json!({ "params": { "userPath": {}, "generic_read": false, "EDGE_RETRIEVAL": true } }).to_string()),
            _ => (500, "not expected".into()),
        });
        assert_eq!(client.settable("cameras"), None);
        assert_eq!(client.device_permissions("cameras", "cam-1", "role-1").await.unwrap().len(), 2);
        assert_eq!(client.settable("cameras").unwrap(), ["GENERIC_READ", "ptz_CONTROL"]);
        // A second device with another permission adds its column; one spelled in other letters does not.
        assert_eq!(client.device_permissions("cameras", "cam-2", "role-1").await.unwrap().get("EDGE_RETRIEVAL"), Some(&true));
        assert_eq!(client.settable("cameras").unwrap(), ["GENERIC_READ", "ptz_CONTROL", "EDGE_RETRIEVAL"]);
        assert_eq!(client.settable("outputs"), None);
    }

    #[tokio::test]
    async fn a_password_of_a_basic_user_goes_out_once_and_is_never_repeated() {
        use std::sync::atomic::Ordering::SeqCst;
        let (client, asked) = stand_in_milestone(|_, line| match line {
            l if l.starts_with("POST ") && l.contains("/basicUsers ") => (500, json!({ "error": { "details": [{ "errorText": "Password 'Hunter2-secret!' is not complex enough" }] } }).to_string()),
            l if l.contains("task=ChangePasswordBasicUser") => (200, json!({ "result": { "state": "Error", "errorText": "Hunter2-secret! was used before" } }).to_string()),
            _ => (500, "not expected".into()),
        });
        let made = client.create_basic_user("guard", "", "Hunter2-secret!", false).await.unwrap_err();
        assert_eq!((made.status, asked.load(SeqCst)), (Some(500), 1), "a fault is not tried again");
        assert!(made.message.ends_with("Password '***' is not complex enough"), "{}", made.message);
        let changed = client.set_basic_user_password("S-1-5-21-1", "Hunter2-secret!").await.unwrap_err();
        assert!(changed.message.contains("*** was used before") && !changed.message.contains("Hunter2"), "{}", changed.message);
    }

    #[test]
    fn a_short_secret_goes_as_a_word_and_leaves_the_reason_readable() {
        assert_eq!(without("failed (400): Password does not match a", "a"), "failed (400): Password does not match ***");
        assert_eq!(without("{\"password\":\"ab\"} is bad, abc", "ab"), "{\"password\":\"***\"} is bad, abc");
        assert_eq!(without("xSecret9y", "Secret9"), "x***y");
        assert_eq!(without("as it is", ""), "as it is");
    }

    #[tokio::test]
    async fn what_does_no_harm_twice_is_tried_again_after_a_fault() {
        use std::sync::atomic::Ordering::SeqCst;
        let pool = "Timeout expired. The timeout period elapsed prior to obtaining a connection from the pool.";
        let (client, asked) = stand_in_milestone(move |n, _| if n == 1 { (400, pool.into()) } else { (200, "{}".into()) });
        assert!(client.call_again(Method::POST, "cameraGroups/g/cameras", Some(json!({ "itemSelection": { "type": "cameras", "id": "c" } }))).await.is_ok());
        assert_eq!(asked.load(SeqCst), 2);
        // The same request through `call` is sent once.
        let (client, asked) = stand_in_milestone(move |_, _| (400, pool.into()));
        assert!(client.call(Method::POST, "cameraGroups/g/cameras", Some(json!({}))).await.is_err());
        assert_eq!(asked.load(SeqCst), 1);
    }

    #[tokio::test]
    async fn a_milestone_without_effective_permissions_is_an_error_and_nothing_is_read_device_by_device() {
        use std::sync::atomic::Ordering::SeqCst;
        let namespaces = || json!({ "array": [{ "id": "ns-1", "resourceType": "cameras", "securityActions": [{ "name": "GENERIC_READ", "securityMask": 1 }] }] }).to_string();
        // Before 2025 R3: 404, told as it is. Nothing is remembered: the next one asks again.
        let (client, asked) = stand_in_milestone(move |_, line| if line.contains("/securitynamespaces ") { (200, namespaces()) } else { (404, json!({ "error": { "httpCode": 404, "details": [{ "errorText": "Unknown resource: effectivePermissions" }] } }).to_string()) });
        assert_eq!(client.effective_device_permissions("cameras", "role-1").await.unwrap_err().status, Some(404));
        assert_eq!(asked.load(SeqCst), 2);
        assert_eq!(client.effective_device_permissions("cameras", "role-2").await.unwrap_err().status, Some(404));
        assert_eq!(asked.load(SeqCst), 3);
        // Not even the namespaces, and a refusal: errors as well.
        let (client, _) = stand_in_milestone(|_, _| (404, "{}".into()));
        assert_eq!(client.effective_device_permissions("cameras", "role-1").await.unwrap_err().status, Some(404));
        let (client, _) = stand_in_milestone(move |_, line| if line.contains("/securitynamespaces ") { (200, namespaces()) } else { (403, "{}".into()) });
        assert_eq!(client.effective_device_permissions("cameras", "role-1").await.unwrap_err().status, Some(403));
    }

    #[test]
    fn only_permission_tasks_wait_for_a_turn() {
        assert!(is_permission_task("cameras/1?task=ChangeSecurityPermissions", true));
        assert!(is_permission_task("cameras/1?task=ChangeSecurityPermissions", false));
        // Reading the overall security was measured to be harmless; writing it was not measured.
        assert!(!is_permission_task("roles/1?task=ChangeOverallSecurityPermissions", true));
        assert!(is_permission_task("roles/1?task=ChangeOverallSecurityPermissions", false));
        // Taking a role's permissions off a device or a group asks the same of Milestone, preview and all.
        assert!(is_permission_task("cameras/1?task=ClearDeviceMemberPermissions", false) && is_permission_task("cameraGroups/1?task=ClearHierarchyMembersPermissions", true));
        assert!(!is_permission_task("roles/1/users?task=AddRoleMember", false));
        assert!(!is_permission_task("basicUsers", false));
        assert!(!is_permission_task("effectivePermissions/623d03f8-c5d5-46bc-a2f4-4c03562d4f85?roleId=1", false) && !is_permission_task("securitynamespaces", false));
        assert_eq!(permission_seconds(66), 66);
    }

    /// With a line of its own and a clock that only moves when everyone waits (no other test and
    /// no busy computer can stretch it): three turns are two pauses to the millisecond.
    #[tokio::test(start_paused = true)]
    async fn permission_requests_go_out_a_second_apart_and_a_quitter_takes_no_turn() {
        let line = Mutex::new(None);
        let started = tokio::time::Instant::now();
        turn(&line, PERMISSION_EVERY).await;
        // Someone who gives up while waiting must not cost the others a second.
        assert!(tokio::time::timeout(Duration::from_millis(100), turn(&line, PERMISSION_EVERY)).await.is_err());
        assert!(tokio::time::timeout(Duration::from_millis(100), turn(&line, PERMISSION_EVERY)).await.is_err());
        turn(&line, PERMISSION_EVERY).await;
        turn(&line, PERMISSION_EVERY).await;
        let took = started.elapsed();
        assert!(took >= PERMISSION_EVERY * 2 && took < PERMISSION_EVERY * 2 + Duration::from_millis(10), "three turns took {took:?}");
    }

    #[test]
    fn the_groups_of_one_answer_are_listed_with_their_paths_and_members() {
        let answer = json!({ "array": [
            { "id": "G-2", "name": "Yard", "cameras": [{ "id": "CAM-3" }] },
            { "id": "G-1", "name": "building", "cameras": [{ "id": "CAM-1" }, { "id": "" }], "cameraGroups": [
                { "id": "G-12", "name": "Floor 2", "cameras": [{ "id": "CAM-2" }, { "id": "CAM-1" }], "cameraGroups": [{ "id": "G-121", "name": "Lab" }] },
                { "id": "G-11", "name": "Floor 1" }] }] });
        let nodes = group_nodes(&answer, "cameraGroups", "cameras");
        assert_eq!(nodes.iter().map(|g| (g.path.as_str(), g.parent.as_str(), g.depth, g.devices.len())).collect::<Vec<_>>(), [
            ("building", "", 0, 1), ("building / Floor 1", "g-1", 1, 0), ("building / Floor 2", "g-1", 1, 2), ("building / Floor 2 / Lab", "g-12", 2, 0), ("Yard", "", 0, 1)]);
        assert_eq!(nodes[2].devices, ["cam-2", "cam-1"]);
        assert!(group_nodes(&json!({}), "cameraGroups", "cameras").is_empty());
    }

    #[tokio::test]
    async fn the_groups_cost_one_request_and_a_clear_is_a_preview_until_it_has_the_numbers() {
        use std::sync::atomic::Ordering::SeqCst;
        let (client, asked) = stand_in_milestone(|_, line| match line {
            l if l.contains("/cameraGroups?includeChildren=cameraGroups,cameras(id)&disabled ") => (200, json!({ "array": [{ "id": "G1", "name": "A", "cameras": [{ "id": "C1" }], "cameraGroups": [{ "id": "G2", "name": "B", "cameras": [{ "id": "C1" }, { "id": "C2" }] }] }] }).to_string()),
            _ => (500, "not expected".into()),
        });
        let map = client.device_groups("cameraGroups", "cameras").await;
        assert_eq!((map["c1"].clone(), map["c2"].clone(), asked.load(SeqCst)), (vec!["A".to_string(), "A / B".to_string()], vec!["A / B".to_string()], 1));

        let bodies = std::sync::Arc::new(std::sync::Mutex::new(Vec::<Value>::new()));
        let seen = bodies.clone();
        let base = crate::recorders::tests::stand_in(move |head, body| {
            let line = head.lines().next().unwrap_or("").to_string();
            if line.contains("/API/IDP/connect/token") {
                return (200, "{\"access_token\":\"t\",\"expires_in\":3600}".into());
            }
            let said: Value = serde_json::from_str(body).unwrap_or(Value::Null);
            seen.lock().unwrap().push(said.clone());
            let below = line.contains("task=ClearHierarchyMembersPermissions");
            assert!(below || line.contains("task=ClearDeviceMemberPermissions"), "{line}");
            let preview = |why: Value| (400, json!({ "error": { "details": [why] }, "params": { "userPath": said["userPath"], "clearedDeviceCount": 3, "clearedGroupCount": if below { json!(2) } else { Value::Null }, "confirm": false } }).to_string());
            match (said["confirm"] == true, said["clearedDeviceCount"] == 3) {
                (false, _) => preview(json!({ "errorText": "Parameters missing" })),
                (true, true) => (200, json!({ "result": { "clearedDeviceCount": 3 } }).to_string()),
                (true, false) => preview(json!({ "errorText": "Property cannot be changed", "property": "clearedDeviceCount" })),
            }
        });
        let client = Milestone::new(&ConnectionSettings { server_url: base, username: "service".into(), password: Some("x".into()), ..Default::default() }).unwrap();
        assert_eq!(client.clear_group_permissions("cameraGroups", "g1", true, "r1", None).await.unwrap(), Cleared { done: false, devices: 3, groups: 2 });
        assert_eq!(client.clear_group_permissions("cameraGroups", "g1", false, "r1", None).await.unwrap(), Cleared { done: false, devices: 3, groups: 0 });
        // Numbers that are no longer right: nothing is cleared, the numbers of now come back.
        assert_eq!(client.clear_group_permissions("cameraGroups", "g1", true, "r1", Some((1, 2))).await.unwrap(), Cleared { done: false, devices: 3, groups: 2 });
        assert_eq!(client.clear_group_permissions("cameraGroups", "g1", true, "r1", Some((3, 2))).await.unwrap(), Cleared { done: true, devices: 0, groups: 0 });
        let bodies = bodies.lock().unwrap();
        assert_eq!(bodies[0], json!({ "userPath": { "type": "roles", "id": "r1" } }));
        assert_eq!(bodies[3], json!({ "userPath": { "type": "roles", "id": "r1" }, "clearedDeviceCount": 3, "clearedGroupCount": 2, "confirm": true }));
        assert_eq!(bodies.len(), 4, "never sent twice");
    }

    const POOL: &str = "{\"error\":{\"httpCode\":500,\"details\":[{\"errorText\":\"Timeout expired. The timeout period elapsed prior to obtaining a connection from the pool.\"}]}}";

    #[tokio::test]
    async fn a_milestone_that_does_not_answer_is_left_alone_by_everyone_until_one_request_gets_through() {
        let (client, asked) = stand_in_milestone(|n, _| if n <= 5 { (500, POOL.into()) } else { (200, "{\"array\":[]}".into()) });
        let sent = || asked.load(std::sync::atomic::Ordering::SeqCst);
        assert_eq!(client.breaker().wait(), None);
        for _ in 0..5 {
            let e = client.call_once(Method::POST, "basicUsers", json!({})).await.unwrap_err();
            assert!(e.status == Some(500) && e.retry_in().is_none(), "{e:?}");
        }
        // Five in a row: nothing is sent for five seconds, and who asks is told so at once.
        assert!(client.breaker().wait().is_some_and(|s| (1..=5).contains(&s)));
        let started = Instant::now();
        let held = client.call(Method::GET, "sites", None).await.unwrap_err();
        assert!(held.status == Some(503) && held.message.starts_with(NOT_ANSWERING) && held.retry_in().is_some_and(|s| (1..=5).contains(&s)), "{held:?}");
        assert!(started.elapsed() < Duration::from_millis(400), "it did not wait or try again: {:?}", started.elapsed());
        // The login of someone who is signed in goes to the same server: held back just the same.
        let other = Milestone::new(&ConnectionSettings { server_url: client.base.clone(), username: "boss".into(), password: Some("y".into()), ..Default::default() }).unwrap();
        assert_eq!(other.call(Method::GET, "roles", None).await.unwrap_err().status, Some(503));
        assert_eq!(sent(), 5, "nothing went out meanwhile");
        let state = client.breaker().state();
        assert_eq!((&state["open"], &state["failuresInARow"]), (&json!(true), &json!(5)), "{state}");
        // The time is over: one request goes out, and with its answer everything is as before.
        client.breaker.trip.lock().unwrap().open_until = Some(Instant::now());
        assert!(client.call(Method::GET, "sites", None).await.is_ok());
        assert_eq!((sent(), client.breaker().wait(), other.breaker().state()["open"].clone()), (6, None, json!(false)));
        assert!(other.call(Method::GET, "roles", None).await.is_ok());
    }

    #[tokio::test]
    async fn alarms_that_do_not_answer_stop_only_the_requests_for_alarms_and_events() {
        let (client, asked) = stand_in_milestone(|_, line| if line.contains("/alarms") || line.contains("/events") { (500, POOL.into()) } else { (200, "{\"array\":[]}".into()) });
        let sent = || asked.load(std::sync::atomic::Ordering::SeqCst);
        assert!(alarms_or_events("alarms?state.level=lt:11") && alarms_or_events("alarms/1/history") && alarms_or_events("events?time=x") && alarms_or_events("alarms"));
        assert!(!alarms_or_events("alarmDefinitions?size=2000") && !alarms_or_events("alarmStates") && !alarms_or_events("eventTypes") && !alarms_or_events("userDefinedEvents/1") && !alarms_or_events("cameras/alarms"));
        // What is polled is sent once: the next poll comes anyway.
        let e = client.poll("alarms?lastUpdatedTime=gt:x").await.unwrap_err();
        assert_eq!((e.status, sent()), (Some(500), 1));
        for _ in 0..4 {
            assert_eq!(client.poll("alarms?lastUpdatedTime=gt:x").await.unwrap_err().status, Some(500));
        }
        // Five in a row: alarms and events are left alone, with a sentence of their own that holds nothing else back.
        let held = client.poll("events?time=x").await.unwrap_err();
        assert!(held.status == Some(503) && held.message.starts_with(ALARMS_NOT_ANSWERING) && held.retry_in().is_none(), "{held:?}");
        assert_eq!((sent(), client.breaker().wait()), (5, None));
        // Everything else goes out as before, also with another login, and says nothing about the alarms.
        assert!(client.call(Method::GET, "sites", None).await.is_ok() && client.token(true).await.is_ok());
        let other = Milestone::new(&ConnectionSettings { server_url: client.base.clone(), username: "boss".into(), password: Some("y".into()), ..Default::default() }).unwrap();
        assert!(other.call(Method::GET, "alarmDefinitions?size=2000", None).await.is_ok());
        assert_eq!(other.poll("alarms").await.unwrap_err().status, Some(503));
        assert_eq!(sent(), 7);
        let named: Vec<String> = stats()["breakers"].as_array().unwrap().iter().filter(|b| b["server"].as_str().is_some_and(|s| s.starts_with(&client.base))).map(|b| format!("{} {}", &b["server"].as_str().unwrap()[client.base.len()..], b["open"])).collect();
        assert!(named.len() == 2 && named.contains(&" false".to_string()) && named.contains(&" (alarms and events) true".to_string()), "{named:?}");
        // A server that is left alone itself is not asked for its alarms either, and says so as for everything.
        client.alarms.trip.lock().unwrap().open_until = Some(Instant::now());
        (0..5).for_each(|_| client.breaker().enter().unwrap().leave(Some("no answer")));
        let held = client.poll("alarms").await.unwrap_err();
        assert!(held.message.starts_with(NOT_ANSWERING) && held.retry_in().is_some(), "{held:?}");
        assert_eq!(sent(), 7);
    }

    #[tokio::test]
    async fn a_save_of_a_role_sends_only_what_was_changed_where_it_was_edited() {
        const DAY: &str = "aaaaaaaa-0000-4000-8000-0000000000d1";
        const PROFILE: &str = "aaaaaaaa-0000-4000-8000-0000000000c1";
        let sent = std::sync::Arc::new(std::sync::Mutex::new(Vec::<(String, Value)>::new()));
        let seen = sent.clone();
        let base = crate::recorders::tests::stand_in(move |head, body| {
            let line = head.lines().next().unwrap_or("").to_string();
            if line.contains("/API/IDP/connect/token") {
                return (200, "{\"access_token\":\"t\",\"expires_in\":3600}".into());
            }
            seen.lock().unwrap().push((line.split(' ').take(2).collect::<Vec<_>>().join(" ").replace("/api/rest/v1/", ""), serde_json::from_str(body).unwrap_or(Value::Null)));
            (200, "{\"result\":{\"state\":\"Success\"}}".into())
        });
        let client = Milestone::new(&ConnectionSettings { server_url: base, username: "service".into(), password: Some("x".into()), ..Default::default() }).unwrap();
        // What the page read; meanwhile somebody else switched dual authorization on and chose a client profile.
        let read = RoleDetails { id: "r1".into(), name: "Guards".into(), description: "night".into(), allow_smart_client_log_on: true, ..Default::default() };
        let now = RoleDetails { dual_authorization_required: true, client_profile_id: PROFILE.into(), ..read.clone() };
        // One switch changed in the page: that key and no other, and no task.
        let wanted = RoleDetails { allow_web_client_log_on: true, ..read.clone() };
        let write = RoleWrite::of(&wanted, Some(&read), &now);
        assert_eq!(write, RoleWrite { patch: json!({ "allowWebClientLogOn": true }).as_object().unwrap().clone(), client_profile: false, log_on_time: false });
        client.update_role(&wanted, &write).await.unwrap();
        assert_eq!(*sent.lock().unwrap(), [("PATCH roles/r1".to_string(), json!({ "allowWebClientLogOn": true }))]);
        // Nothing changed: nothing is sent, whatever Milestone has by now.
        sent.lock().unwrap().clear();
        let write = RoleWrite::of(&read, Some(&read), &now);
        assert!(write.is_empty());
        client.update_role(&read, &write).await.unwrap();
        assert!(sent.lock().unwrap().is_empty());
        // The client profile changed here: only its task. The login time profile: only that one. "Always" in its three spellings is no change.
        let wanted = RoleDetails { client_profile_id: "aaaaaaaa-0000-4000-8000-0000000000c2".into(), log_on_time_profile_id: ALWAYS_TIME_PROFILE.into(), default_time_profile_id: ALWAYS_TIME_PROFILE.to_uppercase(), ..read.clone() };
        let write = RoleWrite::of(&wanted, Some(&read), &now);
        client.update_role(&wanted, &write).await.unwrap();
        assert_eq!(*sent.lock().unwrap(), [("POST roles/r1?task=SetClientProfile".to_string(), json!({ "itemSelection": "clientProfiles/aaaaaaaa-0000-4000-8000-0000000000c2" }))]);
        sent.lock().unwrap().clear();
        let wanted = RoleDetails { log_on_time_profile_id: DAY.into(), ..read.clone() };
        client.update_role(&wanted, &RoleWrite::of(&wanted, Some(&read), &now)).await.unwrap();
        assert_eq!(*sent.lock().unwrap(), [("POST roles/r1?task=SetClientTimeProfile".to_string(), json!({ "itemSelection": DAY }))]);
        // A role that was just made is written whole, its profiles only where they differ from what it has.
        let all = RoleWrite::of(&read, None, &read);
        assert!(all.patch.len() == 8 && !all.client_profile && !all.log_on_time, "{all:?}");
    }

    #[tokio::test]
    async fn what_a_login_may_edit_asks_each_namespace_once() {
        use crate::catalog::{ALARM_DEFINITIONS_NS, MANAGEMENT_SERVER, RULES_NS, USER_EVENTS_NS};
        let asked = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let seen = asked.clone();
        let base = crate::recorders::tests::stand_in(move |head, _| {
            let line = head.lines().next().unwrap_or("").to_string();
            if line.contains("/API/IDP/connect/token") {
                return (200, "{\"access_token\":\"t\",\"expires_in\":3600}".into());
            }
            let path = line.split(' ').nth(1).unwrap_or("").trim_start_matches("/api/rest/v1/").to_string();
            if path.eq_ignore_ascii_case("securityNamespaces") {
                let ns = |id: &str, resource: &str| json!({ "id": id, "resourceType": resource, "securityActions": [{ "name": "GENERIC_READ", "securityMask": 1 }, { "name": "GENERIC_WRITE", "securityMask": 2 }, { "name": "ADMIN_HARDWARE", "securityMask": 8 }, { "name": "TRIGGER", "securityMask": 16 }, { "name": "ACTIVATE", "securityMask": 32 }] });
                let mut all: Vec<Value> = ["cameras", "hardware", "recordingServers", "microphones", "speakers", "metadata", "inputEvents", "outputs"].iter().map(|r| ns(&format!("ns-{r}"), r)).collect();
                all.extend([MANAGEMENT_SERVER, RULES_NS, ALARM_DEFINITIONS_NS, USER_EVENTS_NS].iter().map(|id| ns(id, "")));
                return (200, json!({ "array": all }).to_string());
            }
            seen.lock().unwrap().push(path.clone());
            // Edit everywhere; on the recording servers and outputs nothing more, on the user-defined events Trigger too.
            let mask = if path.ends_with(USER_EVENTS_NS) { 2 + 16 } else { 1 + 2 };
            (200, json!({ "data": { "objectPermissions": [{ "id": "x", "mask": mask }] } }).to_string())
        });
        let client = Milestone::new(&ConnectionSettings { server_url: base, username: "sub".into(), password: Some("x".into()), ..Default::default() }).unwrap();
        let may = client.may_edit().await;
        let mut asked = asked.lock().unwrap().clone();
        asked.sort();
        let twelve = asked.len();
        asked.dedup();
        assert_eq!((twelve, asked.len()), (12, 12), "{asked:?}");
        // Two questions of one namespace are answered from its one reading, each by its own bits.
        let no = ["addHardware", "switchOutputs"];
        assert_eq!(may.map(|(what, may)| (what, may)).to_vec(), MAY.iter().map(|what| (*what, Some(!no.contains(what)))).collect::<Vec<_>>());
    }

    #[tokio::test]
    async fn a_trial_request_that_is_given_up_lets_the_next_one_try() {
        // A server that takes the connection and never says a word.
        let silent = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let server_url = format!("http://{}", silent.local_addr().unwrap());
        let client = Milestone::new(&ConnectionSettings { server_url, username: "service".into(), password: Some("x".into()), ..Default::default() }).unwrap();
        (0..5).for_each(|_| client.breaker().leave(Some("no answer")));
        client.breaker.trip.lock().unwrap().open_until = Some(Instant::now());
        let soon = Duration::from_millis(200);
        // Its tab was closed, or a time limit around it ran out: of a request, and of a token alone.
        assert!(tokio::time::timeout(soon, client.call(Method::GET, "sites", None)).await.is_err());
        assert!(client.breaker().enter().is_ok(), "the next one may try");
        assert!(tokio::time::timeout(soon, client.token(false)).await.is_err(), "it went out and was given up too");
        let trial = client.breaker().enter().expect("the next one may try");
        // Only one at a time still, and one that was given up says nothing about Milestone.
        assert!(client.breaker().enter().is_err());
        assert_eq!(client.breaker().state()["failuresInARow"], 5);
        trial.leave(None);
        assert_eq!(client.breaker().state()["open"], false);
    }

    #[test]
    fn the_door_opens_for_one_request_and_stays_shut_longer_each_time_it_fails() {
        let door = breaker("http://breaker.test.invalid:1");
        let wait = |d: &Breaker| d.wait().unwrap_or(0);
        for n in 1..=4 {
            door.leave(Some("500"));
            assert_eq!((door.wait(), door.enter().is_ok()), (None, true), "after {n}");
        }
        door.leave(Some("500"));
        assert!((1..=5).contains(&wait(&door)) && door.enter().err().unwrap().status == Some(503));
        // Its time is over: one may try, the others wait for how that ends.
        let over = |d: &Breaker| d.trip.lock().unwrap().open_until = Some(Instant::now());
        over(&door);
        let one = door.enter().unwrap();
        assert!(door.enter().err().unwrap().message.starts_with(NOT_ANSWERING));
        // It failed: shut again, for twice as long; and again, up to a minute.
        one.leave(Some("no answer"));
        assert!((6..=10).contains(&wait(&door)), "{}", wait(&door));
        for at_most in [20, 40, 60, 60] {
            over(&door);
            door.enter().unwrap().leave(Some("no answer"));
            assert!((at_most / 2 + 1..=at_most).contains(&wait(&door)), "{} of {at_most}", wait(&door));
        }
        // An answer: open, and the next trouble starts with five seconds again.
        over(&door);
        door.enter().unwrap().leave(None);
        assert_eq!((door.wait(), door.enter().is_ok(), door.state()["timesOpened"].as_u64().is_some_and(|n| n >= 6)), (None, true, true), "{}", door.state());
        (0..5).for_each(|_| door.leave(Some("500")));
        assert!((1..=5).contains(&wait(&door)));
        // A single answer between failures starts the count again.
        let calm = breaker("http://breaker-calm.test.invalid:1");
        for _ in 0..10 {
            (0..4).for_each(|_| calm.leave(Some("500")));
            calm.leave(None);
        }
        assert_eq!(calm.wait(), None);
    }

    #[tokio::test]
    async fn what_milestone_refuses_or_does_not_have_is_an_answer_and_only_no_answer_counts() {
        let (client, _) = stand_in_milestone(|_, line| if line.contains("basicUsers") { (404, String::new()) } else { (403, "{\"error\":{\"httpCode\":403,\"details\":[{\"errorText\":\"You do not have sufficient permissions\"}]}}".into()) });
        for _ in 0..8 {
            assert_eq!(client.call_once(Method::POST, "basicUsers", json!({})).await.unwrap_err().status, Some(404));
            assert_eq!(client.call_once(Method::POST, "roles", json!({})).await.unwrap_err().status, Some(403));
        }
        assert_eq!(client.breaker().wait(), None);
        // The database of Milestone being away comes as a 400: that is no answer either.
        assert!(no_answer(400, "A network-related or instance-specific error occurred while establishing a connection to SQL Server") && no_answer(502, "") && !no_answer(400, "The name is taken") && !no_answer(404, ""));
        let (down, _) = stand_in_milestone(|_, _| (400, "{\"error\":{\"httpCode\":400,\"details\":[{\"errorText\":\"A network-related or instance-specific error occurred while establishing a connection to SQL Server.\"}]}}".into()));
        for _ in 0..5 {
            assert_eq!(down.call_once(Method::POST, "basicUsers", json!({})).await.unwrap_err().status, Some(400));
        }
        assert!(down.breaker().wait().is_some());
        assert_eq!(down.call_once(Method::POST, "basicUsers", json!({})).await.unwrap_err().status, Some(503));
    }

    #[tokio::test]
    async fn every_role_comes_with_its_members_in_one_request() {
        let (client, asked) = stand_in_milestone(|_, line| {
            assert!(line.starts_with("GET /api/rest/v1/roles?includeChildren=users "), "{line}");
            (200, json!({ "array": [
                { "id": "r1", "name": "Administrators", "roleType": "Adminstrative", "users": [{ "sid": "S-1", "name": "anna", "displayName": "Anna", "identityType": "BasicUser", "relations": { "self": { "type": "users", "id": "m1" } } }, { "sid": "S-2", "name": "DOMAIN\\ben", "displayName": "Ben", "identityType": "WindowsUser", "relations": { "self": { "id": "m2" } } }] },
                // A role nobody is in comes without the list.
                { "id": "r2", "name": "Guards", "description": "night", "roleType": "UserDefined" }] }).to_string())
        });
        let roles = client.roles_with_members().await.unwrap();
        assert_eq!(asked.load(std::sync::atomic::Ordering::SeqCst), 1);
        assert_eq!(roles.iter().map(|(r, m)| (r.id.as_str(), r.name.as_str(), m.len())).collect::<Vec<_>>(), [("r1", "Administrators", 2), ("r2", "Guards", 0)]);
        let ben = &roles[0].1[1];
        assert_eq!((ben.id.as_str(), ben.sid.as_str(), ben.account.as_str(), ben.display_name.as_str(), ben.identity_type.as_str()), ("m2", "S-2", "DOMAIN\\ben", "Ben", "WindowsUser"));
    }

    #[tokio::test]
    async fn a_request_is_one_line_with_whose_login_it_went_how_long_it_took_and_never_what_it_carried() {
        let (client, _) = stand_in_milestone(|_, line| if line.starts_with("POST ") { (400, "{\"error\":{\"httpCode\":400,\"details\":[{\"errorText\":\"Could not create the user with password Line-Secret-4411\"}]}}".into()) } else { (200, "{\"array\":[]}".into()) });
        let rid = "ms1line00aa11".to_string();
        crate::log::with(rid.clone(), async {
            client.call(Method::GET, "cameras?disabled", None).await.unwrap();
            let e = client.call_once(Method::POST, "basicUsers", json!({ "name": "x", "password": "Line-Secret-4411" })).await.unwrap_err();
            assert!(!e.message.contains("Line-Secret-4411"), "{}", e.message);
        })
        .await;
        let lines: Vec<String> = crate::log::seen().into_iter().filter(|l| l.contains(&format!("rid={rid} "))).collect();
        assert_eq!(lines.len(), 2, "{lines:?}");
        let (time, level, part, id, text) = crate::log::fields(&lines[0]).unwrap();
        assert!(time.len() == 29 && level == "INFO" && part == "milestone" && id == rid, "{}", lines[0]);
        assert!(text.starts_with("GET cameras?disabled status=200 ms=") && text.contains(" wait_ms=") && text.contains(" retries=0 ") && text.trim_end().ends_with("as=service"), "{text}");
        let (_, level, _, _, text) = crate::log::fields(&lines[1]).unwrap();
        assert!(level == "WARN" && text.starts_with("POST basicUsers status=400 ms=") && text.contains("as=service said=\"Could not create the user with password ***\""), "{text}");
        assert!(!crate::log::seen().iter().any(|l| l.contains("Line-Secret-4411")));
        // What the service reads by itself in the background is detail: no line at the usual level.
        client.call(Method::GET, "cameras?marker-of-the-background-read", None).await.unwrap();
        assert!(!crate::log::seen().iter().any(|l| l.contains("marker-of-the-background-read")));
        let figures = stats();
        assert!(figures["requests"]["sent"].as_u64() >= Some(3) && figures["slots"]["atMost"] == json!(6) && figures["lastErrors"].as_array().is_some_and(|all| all.iter().any(|e| e["request"] == json!("POST basicUsers"))), "{figures}");
    }

    #[tokio::test]
    async fn an_identity_server_that_answers_with_a_fault_opens_the_breaker_like_a_server_that_does() {
        // The token has run out and the server is out of breath: every request ends at the token.
        let asked = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let count = asked.clone();
        let base = crate::recorders::tests::stand_in(move |_, _| {
            count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            (500, format!("<html><head><title>{POOL}</title></head></html>"))
        });
        let client = Milestone::new(&ConnectionSettings { server_url: base, username: "service".into(), password: Some("x".into()), ..Default::default() }).unwrap();
        for _ in 0..5 {
            let e = client.call(Method::GET, "sites", None).await.unwrap_err();
            assert!(e.status == Some(500) && e.retry_in().is_none() && !e.bad_login, "{e:?}");
        }
        assert!(client.breaker().wait().is_some(), "{}", client.breaker().state());
        assert_eq!(client.call(Method::GET, "sites", None).await.unwrap_err().status, Some(503));
        assert_eq!(asked.load(std::sync::atomic::Ordering::SeqCst), 5, "nothing went out once it was open");
        // A login that is refused is an answer: it never opens the breaker.
        let refusing = crate::recorders::tests::stand_in(|_, _| (400, "{\"error\":\"invalid_grant\"}".into()));
        let client = Milestone::new(&ConnectionSettings { server_url: refusing, username: "service".into(), password: Some("x".into()), ..Default::default() }).unwrap();
        for _ in 0..7 {
            assert!(client.call(Method::GET, "sites", None).await.unwrap_err().bad_login);
        }
        assert_eq!(client.breaker().wait(), None);
    }

    #[tokio::test]
    async fn no_login_holds_every_slot_or_fills_the_line_of_the_permission_tasks() {
        use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
        // How many requests of each login are at Milestone at the same moment, at the most.
        let now: std::sync::Arc<std::sync::Mutex<HashMap<String, (usize, usize)>>> = Default::default();
        let (seen, sent) = (now.clone(), std::sync::Arc::new(AtomicUsize::new(0)));
        let count = sent.clone();
        let base = crate::recorders::tests::stand_in(move |head, body| {
            if head.contains("/API/IDP/connect/token") {
                let user = body.split('&').find_map(|pair| pair.strip_prefix("username=")).unwrap_or("").to_string();
                return (200, json!({ "access_token": user, "expires_in": 3600 }).to_string());
            }
            count.fetch_add(1, SeqCst);
            let user = head.lines().find_map(|l| l.to_lowercase().strip_prefix("authorization: bearer ").map(|t| t.trim().to_string())).unwrap_or_default();
            {
                let mut all = seen.lock().unwrap();
                let entry = all.entry(user.clone()).or_insert((0, 0));
                entry.0 += 1;
                entry.1 = entry.1.max(entry.0);
            }
            std::thread::sleep(Duration::from_millis(150));
            seen.lock().unwrap().get_mut(&user).unwrap().0 -= 1;
            (200, "{\"array\":[]}".into())
        });
        let login = |name: &str| Milestone::for_user(&ConnectionSettings { server_url: base.clone(), username: name.into(), password: Some("x".into()), ..Default::default() }).unwrap();
        // Two sessions of one user are one login; another user is another.
        let (greedy, greedy_too, other) = (login("caps-greedy"), login("Caps-Greedy"), login("caps-other"));
        let many = futures::future::join_all((0..12).map(|n| if n % 2 == 0 { greedy.call(Method::GET, "roles", None) } else { greedy_too.call(Method::GET, "roles", None) }));
        let (all, one) = tokio::join!(many, other.call(Method::GET, "roles", None));
        assert!(all.iter().all(Result::is_ok) && one.is_ok());
        let most = now.lock().unwrap().clone();
        assert!((1..=PER_LOGIN).contains(&most["caps-greedy"].1) && PER_LOGIN < MAX_PARALLEL, "{most:?}");
        // The line of the permission tasks: a login whose tasks fill it is told so, and nothing is sent.
        let before = sent.load(SeqCst);
        greedy.share.paced_waiting.store(PACED_WAITING_AT_MOST, Relaxed);
        let e = greedy_too.device_permissions("cameras", "c1", "r1").await.unwrap_err();
        assert_eq!((e.status, e.message.as_str(), sent.load(SeqCst)), (Some(429), TOO_MANY_PACED, before));
        assert!(other.call(Method::POST, "cameras/c1?task=ChangeSecurityPermissions", Some(json!({}))).await.is_ok(), "the others go on");
        greedy.share.paced_waiting.store(0, Relaxed);
    }

    #[tokio::test]
    async fn a_request_that_waits_to_be_tried_again_holds_none_of_its_login() {
        // Reading the roles fails every time (and is tried again after a wait); the sites answer.
        let base = crate::recorders::tests::stand_in(|head, _| {
            if head.contains("/API/IDP/connect/token") {
                (200, "{\"access_token\":\"t\",\"expires_in\":3600}".into())
            } else if head.contains("/roles ") {
                (500, "boom".into())
            } else {
                (200, "{\"array\":[]}".into())
            }
        });
        let client = Milestone::for_user(&ConnectionSettings { server_url: base, username: "waits-for-its-turn".into(), password: Some("x".into()), ..Default::default() }).unwrap();
        // As many as one login may have under way at once, all waiting for their next try: one more gets through meanwhile.
        let stuck = futures::future::join_all((0..PER_LOGIN).map(|_| client.call(Method::GET, "roles", None)));
        let one_more = async {
            tokio::time::sleep(Duration::from_millis(250)).await;
            client.call(Method::GET, "sites", None).await
        };
        tokio::select! {
            _ = stuck => panic!("the fifth request waited until the four had given up"),
            answered = one_more => assert!(answered.is_ok(), "{:?}", answered.err().map(|e| e.message)),
        }
    }

    #[tokio::test]
    async fn only_no_answer_leaves_open_whether_a_login_is_an_administrator() {
        let mode = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let now = mode.clone();
        let (client, _) = stand_in_milestone(move |_, line| match (now.load(std::sync::atomic::Ordering::SeqCst), line) {
            (0, l) if l.contains("/effectivePermissions/") => (200, json!({ "data": { "isAdministrator": true } }).to_string()),
            (1, l) if l.contains("/effectivePermissions/") => (200, json!({ "data": { "isAdministrator": false } }).to_string()),
            // Milestone refuses the question: an answer.
            (2, l) if l.contains("/effectivePermissions/") => (403, "{\"error\":{\"httpCode\":403,\"details\":[{\"errorText\":\"no\"}]}}".into()),
            // It does not say itself, and the members of the administrative role cannot be read: not known.
            (3, l) if l.contains("/effectivePermissions/") => (200, "{\"data\":{}}".into()),
            (3 | 4, l) if l.contains("/roles ") => (200, json!({ "array": [{ "id": "r-admins", "name": "Administrators", "roleType": "Adminstrative" }] }).to_string()),
            (3, l) if l.contains("/roles/r-admins/users") => (500, "boom".into()),
            // No such address (an older Milestone): the long way, which says no here.
            (4, l) if l.contains("/effectivePermissions/") => (404, "{\"error\":{\"httpCode\":404,\"details\":[{\"errorText\":\"Path not found\"}]}}".into()),
            (4, l) if l.contains("/roles/r-admins/users") => (200, "{\"array\":[]}".into()),
            _ => (404, String::new()),
        });
        let mut said = vec![];
        for n in 0..5 {
            mode.store(n, std::sync::atomic::Ordering::SeqCst);
            said.push(client.administrator_now("S-1").await.map_err(|e| e.status));
        }
        assert_eq!(said, [Ok(true), Ok(false), Ok(false), Err(Some(500)), Ok(false)]);
    }

    #[tokio::test]
    async fn adding_hardware_asks_for_read_and_manage_hardware_of_one_recording_server_not_for_edit() {
        let namespaces = |actions: Value| json!({ "array": [{ "id": "ns-rec", "resourceType": "recordingServers", "securityActions": actions }] }).to_string();
        let all = json!([{ "name": "GENERIC_READ", "securityMask": 1 }, { "name": "GENERIC_WRITE", "securityMask": 2 }, { "name": "ADMIN_HARDWARE", "securityMask": 8 }]);
        for (actions, masks, expected) in [
            (all.clone(), json!([{ "id": "r1", "mask": 9 }]), Some(true)),
            (all.clone(), json!([{ "id": "r1", "mask": 1 }, { "id": "r2", "mask": 8 }]), Some(false)),
            (all.clone(), json!([{ "id": "r1", "mask": 3 }]), Some(false)),
            // Not known: Milestone lists nothing, or names no such action. The page then hides nothing.
            (all.clone(), json!([]), None),
            (json!([{ "name": "GENERIC_READ", "securityMask": 1 }]), json!([{ "id": "r1", "mask": 1 }]), None),
        ] {
            let (ns, list) = (namespaces(actions), json!({ "data": { "objectPermissions": masks } }).to_string());
            let (client, _) = stand_in_milestone(move |_, line| if line.contains("/securitynamespaces ") { (200, ns.clone()) } else if line.contains("/effectivePermissions/ns-rec ") { (200, list.clone()) } else { (404, String::new()) });
            let may = client.may_edit().await;
            assert_eq!(may.iter().find(|(kind, _)| *kind == "addHardware").map(|(_, may)| *may), Some(expected), "{may:?}");
        }
    }

    #[test]
    fn why_a_server_was_not_reached_is_told_by_what_the_error_says() {
        assert_eq!(cause_of(false, "error sending request | client error (Connect) | dns error | No such host is known. (os error 11001)"), Some(NO_SUCH_NAME));
        assert_eq!(cause_of(false, "client error (Connect) | dns error: Der angegebene Host ist unbekannt. (os error 11001)"), Some(NO_SUCH_NAME));
        assert_eq!(cause_of(false, "client error (Connect) | tcp connect error | Es konnte keine Verbindung hergestellt werden, da der Zielcomputer die Verbindung verweigerte. (os error 10061)"), Some(CONNECTION_REFUSED));
        assert_eq!(cause_of(false, "tcp connect error: Connection refused (os error 111)"), Some(CONNECTION_REFUSED));
        assert_eq!((cause_of(true, "operation timed out"), cause_of(false, "tcp connect error | (os error 10060)")), (Some(NOT_IN_TIME), Some(NOT_IN_TIME)));
        assert_eq!(cause_of(false, "client error (Connect) | The certificate chain was issued by an authority that is not trusted"), Some(UNTRUSTED));
        // In the language of the system only the number of Windows says it: untrusted root, another name, run out.
        assert_eq!(cause_of(false, "client error (Connect) | Eine Zertifikatkette wurde zwar verarbeitet, endete jedoch mit einem Stammzertifikat, das beim Vertrauensanbieter nicht als vertrauensw\u{fc}rdig gilt. (os error -2146762487)"), Some(UNTRUSTED));
        assert_eq!(cause_of(false, "client error (Connect) | Der CN-Name des Zertifikats stimmt nicht mit dem \u{fc}bergebenen Wert \u{fc}berein. (os error -2146762481)"), Some(UNTRUSTED));
        assert_eq!((cause_of(false, "connect | (os error -2146762495)"), cause_of(false, "connect | SEC_E_UNTRUSTED_ROOT 0x80090325"), cause_of(true, "connect | HRESULT 0x800B0109")), (Some(UNTRUSTED), Some(UNTRUSTED), Some(UNTRUSTED)));
        assert_eq!(cause_of(false, "connect | (os error -2146762400)"), None, "another number of that family is no certificate");
        assert_eq!(cause_of(false, "connection closed before message completed"), None);
        // A server that sends the request elsewhere: where to, without anything behind a "?", and
        // without the part of the address that is this service's own request.
        let from = reqwest::Url::parse("http://vms.example/API/IDP/connect/token").unwrap();
        let on = |location: &str| sends_on(&from, location, "/API/IDP/connect/token");
        assert_eq!(on("https://vms.example/API/IDP/connect/token?x=secret").as_deref(), Some("This address sends on to https://vms.example. Type that address."));
        assert_eq!(on("https://Other.example:8443/sub/api/idp/connect/token").as_deref(), Some("This address sends on to https://other.example:8443/sub. Type that address."));
        assert_eq!(on("/elsewhere/login?next=secret#part").as_deref(), Some("This address sends on to http://vms.example/elsewhere/login. Type that address."));
        assert_eq!((on("javascript:alert(1)"), on("ftp://vms.example/x")), (None, None));
    }

    #[test]
    fn a_view_group_is_at_the_top_when_it_names_no_group_it_is_in() {
        // As Milestone answers them (2026 R2), in the list and by id: only a group inside another has a parent.
        let top = json!({ "id": "AAAAAAAA-0000-4000-8000-000000000001", "name": "Guards", "relations": { "self": { "type": "viewGroups", "id": "aaaaaaaa-0000-4000-8000-000000000001" } }, "viewGroups": [] });
        let inner = json!({ "id": "aaaaaaaa-0000-4000-8000-000000000002", "name": "Guards", "views": [{ "id": "v" }], "relations": { "self": { "type": "viewGroups", "id": "aaaaaaaa-0000-4000-8000-000000000002" }, "parent": { "type": "viewGroups", "id": "aaaaaaaa-0000-4000-8000-000000000001" } } });
        let (top, inner) = (view_group(&top), view_group(&inner));
        assert_eq!((top.top, top.id.as_str(), top.empty(), top.private), (true, "aaaaaaaa-0000-4000-8000-000000000001", true, false));
        assert_eq!((inner.top, inner.views, inner.empty()), (false, 1, false));
        assert!(view_group(&json!({ "id": "x", "name": "[BASIC]\\anna" })).private);
        assert!(view_group(&json!({ "id": "x", "name": "CORP\\anna", "displayName": "Private" })).private);
        assert!(!view_group(&json!({ "id": "x", "name": "North\\Gates", "displayName": "North\\Gates" })).private);
        // A folder inside another named like a private group is a folder: only a group at the top is somebody's own.
        let parent = json!({ "type": "viewGroups", "id": "aaaaaaaa-0000-4000-8000-000000000001" });
        assert!(!view_group(&json!({ "id": "x", "name": "[BASIC]\\bob", "relations": { "parent": parent } })).private);
        assert!(!view_group(&json!({ "id": "x", "name": "CORP\\bob", "displayName": "Private", "relations": { "parent": parent } })).private);
    }
}

//! The HTTP API of the service. Everything under /api needs a session, which a user gets by
//! signing in with their own Milestone account: anyone who may read the configuration. What a
//! user opens and changes goes to Milestone with that user's login, so Milestone decides what
//! they see and may do; the login of the service does the work in the background and reads what
//! all share (tree, status, live video), filtered to what the user may read. What belongs to
//! OpenXClient itself is changed by built-in administrators only (`admin_only`).
//! Failures are `{ "error": "<sentence>" }`.

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::extract::{Path, Query, Request, State};
use axum::http::{header, HeaderMap, Method, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post, put};
use axum::{Extension, Json, Router};
use chrono::{DateTime, Local, Utc};
use futures::future::join_all;
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

use crate::catalog;
use crate::milestone::{Milestone, MsError, SecurityNamespace, Visible, NEW_PASSWORD_FIRST};
use crate::models::*;
use crate::store::Store;
use crate::sync::{Conn, Directory, Worker};
use crate::win;
use crate::windows_login;

mod alarms;
mod alarmviews;
mod alarmstats;
mod assignees;
mod archives;
pub mod assistant;
pub mod assistants;
mod certificate;
mod devadmin;
mod alarmdefs;
pub(crate) mod external;
mod events;
pub mod find;
mod eventlog;
mod edge;
mod bookmarks;
mod locks;
mod dashboards;
mod maps;
mod metasearch;
mod smartmap;
pub(crate) mod terms;
mod tileservers;
pub(crate) use tileservers::encoded;
mod tiles;
pub(crate) mod updates;
mod timeprofiles;
mod roleitems;
mod roles;
mod rules;
pub(crate) mod licenses;
mod loginproviders;
mod logcsv;
mod overall;
mod patrols;
mod port;
mod presets;
pub(crate) mod reasons;
pub(crate) mod servers;
mod statistics;
mod storagetasks;
mod streams;
pub(crate) mod support;
mod viewing;
mod walls;
mod warnings;
use roles::forget_group_values;
pub(crate) use streams::meaning as stream_setting;

/// Forgets what is kept of the configuration of the management server at `base` (`changes.rs`).
pub(crate) fn forget_kept(base: &str) {
    rules::forget_kept_of(base);
    alarms::forget_book(base);
}

/// Whether something of the configuration of the management server at `base` is kept (`changes.rs`).
pub(crate) fn keeps_anything(base: &str) -> bool {
    rules::keeps_anything(base) || alarms::keeps_book(base)
}

const COOKIE: &str = "oxc_session";
/// Served over HTTPS the cookie has the prefix `__Host-`: a browser then takes it only from this
/// very host, over HTTPS, for the whole path and without a Domain, so no neighbour of the host
/// (another port over http, a sibling name) can plant one. Over `--http` it has the plain name.
static SECURE_COOKIE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn cookie_name(secure: bool) -> String {
    format!("{}{COOKIE}", if secure { "__Host-" } else { "" })
}
/// A session lasts this long after its last request, and a day at the most.
const SESSION_FOR: Duration = Duration::from_secs(12 * 3600);
const SESSION_AT_MOST: Duration = Duration::from_secs(24 * 3600);
/// With "Remember me": this long after its last request, also over a restart of the browser.
const REMEMBERED_FOR: Duration = Duration::from_secs(30 * 24 * 3600);
/// And however much it is used, a remembered session ends this long after its sign-in.
const REMEMBERED_AT_MOST: Duration = Duration::from_secs(90 * 24 * 3600);
/// One user has at most this many sessions; the one used longest ago goes for a new one.
const SESSIONS_PER_USER: usize = 10;
/// How long what a user may see is kept before it is asked again, and after a failed reading.
const SIGHT_FOR: Duration = Duration::from_secs(300);
const SIGHT_RETRY: Duration = Duration::from_secs(15);

/// Starts every session token of this run of the service. A cookie that starts otherwise is of
/// an earlier run: its session went with the restart, because the passwords are only in memory.
static RUN: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| Uuid::new_v4().simple().to_string()[..8].to_string());

/// The server the logins go to: the one of the service's own login.
fn known_server(app: &AppState) -> Option<ConnectionSettings> {
    app.conn.settings().or_else(|| app.store.connection())
}

pub struct Session {
    until: Instant,
    /// When the login happened: a session that is not remembered ends a day after it at the latest.
    born: Instant,
    /// "Remember me": the cookie stays over a restart of the browser and the session lasts longer.
    remember: bool,
    me: Me,
}

impl Session {
    fn new(me: Me, remember: bool) -> Session {
        Session { until: Instant::now() + if remember { REMEMBERED_FOR } else { SESSION_FOR }, born: Instant::now(), remember, me }
    }

    /// Over: not used for too long, too old, or Milestone refused the login it holds.
    fn over(&self, now: Instant) -> bool {
        self.until <= now || now.saturating_duration_since(self.born) >= if self.remember { REMEMBERED_AT_MOST } else { SESSION_AT_MOST } || self.me.client.gave_up()
    }
}

/// What a user may see, as it was last read, and whether that reading worked.
struct Sight {
    seen: Arc<Visible>,
    at: Instant,
    /// The count of `Conn::changes` it was read at.
    of: u64,
    ok: bool,
}

/// When Milestone was last asked whether the user of a session is an administrator.
struct AdminAsked {
    at: Instant,
    ok: bool,
    asking: bool,
    /// Since when Milestone has given no answer to it, while it gives none.
    silent_since: Option<Instant>,
}

/// How long a session keeps what Milestone last said about its user while Milestone gives no
/// answer. After that it is no administrator's until Milestone answers again.
const ADMIN_KEPT_FOR: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 15 * 60 });

/// What a session keeps of what its user read.
struct Own {
    /// The SID of the user, as the token of the sign-in named it.
    sid: String,
    /// Whether the user is a built-in administrator, as Milestone last said.
    admin: std::sync::atomic::AtomicBool,
    admin_asked: Mutex<AdminAsked>,
    directory: Directory,
    sight: tokio::sync::Mutex<Option<Sight>>,
    /// The user's own token for recording servers (PTZ), and when a new one is asked for.
    /// With when it was got: many connections that were refused at once ask for one new token, not one each.
    vms: tokio::sync::Mutex<Option<(String, Instant, Instant)>>,
    may: Mutex<MayKept>,
}

/// What the user may edit of each kind of thing.
#[derive(Default)]
struct MayKept {
    /// As Milestone last said, and until when it is kept.
    known: Option<(Value, Instant)>,
    /// The reading under way, one at a time: it tells when it is over, with what it read in `known`.
    reading: Option<tokio::sync::watch::Receiver<()>>,
}

/// How long what a user may edit is kept before Milestone is asked again, and how long the
/// page waits for it at most: it comes with the session, which the page asks for once a minute.
const MAY_FOR: Duration = Duration::from_secs(60);
const MAY_WITHIN: Duration = Duration::from_secs(5);
/// The reading itself runs to its end behind that; this is where it is given up as "not known"
/// (every request of it has the time limit of the client; a queue of them has this one).
const MAY_READ_WITHIN: Duration = Duration::from_secs(120);

/// Who is signed in, with the Milestone client of their own login: put on every request by the
/// session check. The client (and with it the password) lives in memory as long as the session
/// and whatever request still works with it; it is never written anywhere.
#[derive(Clone)]
pub struct Me {
    pub user: String,
    /// A built-in administrator of Milestone, as it was when this request came in. Milestone is
    /// asked again every five minutes (`ask_admin_again`): a session lives on, its rights follow.
    pub admin: bool,
    pub client: Arc<Milestone>,
    own: Arc<Own>,
}

impl Me {
    fn new(user: String, sid: String, admin: bool, client: Arc<Milestone>) -> Me {
        let own = Own { sid, admin: admin.into(), admin_asked: Mutex::new(AdminAsked { at: Instant::now(), ok: true, asking: false, silent_since: None }), directory: Directory::default(), sight: Default::default(), vms: Default::default(), may: Default::default() };
        Me { user, admin, client, own: Arc::new(own) }
    }

    /// The SID of the user, as the token of the sign-in named it.
    pub(crate) fn sid(&self) -> &str {
        &self.own.sid
    }

    /// Whether the user is an administrator as Milestone last said: for what outlives a request
    /// (a socket that asks again and again), where `admin` would be the answer of its first moment.
    pub fn is_admin(&self) -> bool {
        self.own.admin.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Asks Milestone again whether this user is a built-in administrator, when the last answer
    /// is five minutes old (a failed asking: fifteen seconds). The request that brings this about
    /// is not held up: it runs with the rights as they were, the ones after it with the answer.
    /// Someone who was taken out of the Administrators role loses what only administrators may
    /// do, and sees what Milestone lets them see, without signing in again; the other way too.
    /// A refusal (401, 403) is "no". Only no answer at all (nothing, a 5xx) keeps what was said
    /// last, and that for `ADMIN_KEPT_FOR`: then the session is no administrator's until Milestone
    /// answers. Asked by every request and by every rights check of an open socket.
    pub(crate) fn ask_admin_again(&self, app: &App) {
        {
            let mut asked = self.own.admin_asked.lock().unwrap_or_else(|e| e.into_inner());
            if asked.asking || asked.at.elapsed() <= if asked.ok { SIGHT_FOR } else { SIGHT_RETRY } {
                return;
            }
            asked.asking = true;
        }
        let (me, app) = (self.clone(), app.clone());
        crate::log::spawn(async move {
            let said = me.client.administrator_now(&me.own.sid).await;
            let silent_too_long = {
                let mut asked = me.own.admin_asked.lock().unwrap_or_else(|e| e.into_inner());
                let since = if said.is_ok() { None } else { Some(asked.silent_since.unwrap_or_else(Instant::now)) };
                *asked = AdminAsked { at: Instant::now(), ok: said.is_ok(), asking: false, silent_since: since };
                since.is_some_and(|since| since.elapsed() >= ADMIN_KEPT_FOR)
            };
            let trouble = format!("admin {}", me.user);
            let now = match &said {
                Ok(now) => {
                    crate::log::recovered("api", &trouble, &format!("whether {} is an administrator was answered again", crate::log::kv("user", &me.user)));
                    *now
                }
                Err(e) => {
                    crate::log::trouble("api", &trouble, &format!("whether {} is still an administrator could not be asked {}", crate::log::kv("user", &me.user), crate::log::kv("said", &e.message)));
                    if !silent_too_long {
                        return;
                    }
                    false
                }
            };
            if now != me.own.admin.swap(now, std::sync::atomic::Ordering::Relaxed) {
                // What was read as the one is not what the other may see.
                *me.own.sight.lock().await = None;
                me.own.may.lock().unwrap_or_else(|e| e.into_inner()).known = None;
                let what = match (now, said.is_ok()) {
                    (true, _) => "Milestone says this user is an administrator now",
                    (false, true) => "Milestone says this user is no longer an administrator",
                    (false, false) => "Milestone has not said for 15 minutes whether this user is still an administrator: no administrator until it answers",
                };
                app.store.audit(&me.user, "Rights changed", what, said.is_ok());
            }
        });
    }

    /// For a socket that stays open: whether the session `token` it came with still is one, at
    /// each of its rights checks. Milestone is asked again about the administrator on the way
    /// (`ask_admin_again`), as a request would: a socket alone must not keep rights that are gone.
    pub(crate) fn still_signed_in(&self, app: &App, token: Option<&str>) -> bool {
        self.ask_admin_again(app);
        token.is_some_and(|t| app.sessions.lock().unwrap_or_else(|e| e.into_inner()).get(t).is_some_and(|s| !s.over(Instant::now())))
    }

    /// The token recording servers take from this user: asked for with the user's own login
    /// and kept for the session until it is due for a new one. `fresh` asks now (it was refused).
    pub(crate) async fn vms_token(&self, fresh: bool) -> Result<String, String> {
        let mut kept = self.own.vms.lock().await;
        if let Some((token, until, got)) = kept.as_ref() {
            if Instant::now() < *until && (!fresh || got.elapsed() < Duration::from_secs(10)) {
                return Ok(token.clone());
            }
        }
        // Every sign-in at the recording servers is one of its own: it never replaces the service's.
        let (token, good_for) = crate::recorders::user_login(&self.client, &Uuid::new_v4().to_string()).await.map_err(|e| e.message)?;
        *kept = Some((token.clone(), Instant::now() + good_for, Instant::now()));
        Ok(token)
    }

    /// What this user may read of what the service reads for all (tree, status, live video):
    /// nothing to filter by for an administrator. Asked with the user's own token, kept for five
    /// minutes or until something was changed through the service; `fresh` asks now. When it
    /// cannot be read, what was read before stays, and without that nothing is shown.
    pub async fn sees(&self, app: &AppState, fresh: bool) -> Option<Arc<Visible>> {
        if self.is_admin() {
            return None;
        }
        let mut kept = self.own.sight.lock().await;
        let changes = app.conn.changes();
        if let Some(s) = kept.as_ref() {
            if !fresh && s.of == changes && s.at.elapsed() <= if s.ok { SIGHT_FOR } else { SIGHT_RETRY } {
                return Some(s.seen.clone());
            }
        }
        let read = self.client.visible().await;
        if let Err(e) = &read {
            crate::warn!("what {} may see could not be read: {}", self.user, e.message);
        }
        let ok = read.is_ok();
        let seen = match read {
            Ok(seen) => Arc::new(seen),
            Err(_) => kept.as_ref().map(|s| s.seen.clone()).unwrap_or_default(),
        };
        *kept = Some(Sight { seen: seen.clone(), at: Instant::now(), of: changes, ok });
        Some(seen)
    }

    /// Whether the last reading of what this user may read failed: `sees` then gives what was read before, or nothing
    /// at all, and whoever would say "there is none" has to know.
    pub(crate) async fn sight_failed(&self) -> bool {
        !self.is_admin() && self.own.sight.lock().await.as_ref().is_some_and(|s| !s.ok)
    }

    /// The name of a camera or a hardware out of what the service read, for Activity: only of
    /// what this user may read, so that an id that was guessed gives no name away.
    async fn camera_name(&self, app: &AppState, id: &str) -> Option<String> {
        let seen = self.sees(app, false).await;
        seen.is_none_or(|s| s.cameras.contains(&id.to_lowercase())).then(|| app.sysstatus.device(id).map(|d| d.name)).flatten()
    }

    async fn hardware_name(&self, app: &AppState, id: &str) -> Option<String> {
        let seen = self.sees(app, false).await;
        seen.is_none_or(|s| s.hardware.contains(&id.to_lowercase())).then(|| app.sysstatus.hardware_one(id).map(|h| h.name)).flatten()
    }

    /// Whether the user may edit anything of the cameras and the other devices, the hardware, the
    /// recording servers and the management server, for the page to hide what would only be refused: `true`,
    /// `false`, or `null` when Milestone did not say (then the page hides nothing). An
    /// administrator may all of it and is not asked about. Asked with the user's own login, kept
    /// for a minute; never a failure of whatever asked for it. `addHardware`: whether Milestone
    /// lets the user add hardware to a recording server (Read and "Manage hardware" of one).
    /// Whoever asks waits `MAY_WITHIN` and gets "not known" when Milestone is slower; the reading
    /// goes on to its end and the next asking has what it read.
    async fn may(&self) -> Value {
        if self.admin {
            return crate::milestone::MAY.iter().map(|what| (what.to_string(), json!(true))).collect::<serde_json::Map<_, _>>().into();
        }
        let client = self.client.clone();
        self.may_read(async move { Value::Object(client.may_edit().await.into_iter().map(|(kind, may)| (kind.to_string(), json!(may))).collect()) }).await
    }

    /// What is kept of `read`, or `read` itself: one at a time per session, started by whoever asks
    /// first and never ended by an asking that stops waiting. What it read is kept for a minute; a
    /// reading given up after `MAY_READ_WITHIN` is "not known" for a quarter of a minute. A session
    /// that is over by then gets nothing: what was kept of it is gone with it.
    async fn may_read(&self, read: impl std::future::Future<Output = Value> + Send + 'static) -> Value {
        let unknown = || -> Value { crate::milestone::MAY.iter().map(|what| (what.to_string(), Value::Null)).collect::<serde_json::Map<_, _>>().into() };
        let mut over = {
            let mut kept = self.own.may.lock().unwrap_or_else(|e| e.into_inner());
            if let Some((may, _)) = kept.known.as_ref().filter(|(_, until)| Instant::now() < *until) {
                return may.clone();
            }
            // A reading that died tells nothing any more: it counts as none.
            match kept.reading.as_ref().filter(|under_way| under_way.has_changed().is_ok()) {
                Some(under_way) => under_way.clone(),
                None => {
                    let (tell, over) = tokio::sync::watch::channel(());
                    kept.reading = Some(over.clone());
                    let own = Arc::downgrade(&self.own);
                    crate::log::spawn(async move {
                        let said = tokio::time::timeout(MAY_READ_WITHIN, read).await;
                        if let Some(own) = own.upgrade() {
                            let mut kept = own.may.lock().unwrap_or_else(|e| e.into_inner());
                            kept.reading = None;
                            kept.known = Some(match said {
                                Ok(may) => (may, Instant::now() + MAY_FOR),
                                Err(_) => (unknown(), Instant::now() + SIGHT_RETRY),
                            });
                        }
                        drop(tell);
                    });
                    over
                }
            }
        };
        // The end of the reading closes the channel: that is the news waited for.
        if tokio::time::timeout(MAY_WITHIN, over.changed()).await.is_err() {
            return unknown();
        }
        self.own.may.lock().unwrap_or_else(|e| e.into_inner()).known.as_ref().map(|(may, _)| may.clone()).unwrap_or_else(unknown)
    }

    async fn roles(&self, app: &AppState) -> Result<Vec<MilestoneRole>, MsError> {
        self.own.directory.roles(&self.client, app.conn.changes()).await
    }

    /// The users Milestone shows this user; for an administrator also who is only in a user group:
    /// the groups are OpenXClient's own and no one else's to see.
    async fn users(&self, app: &AppState) -> Result<Vec<UserRef>, MsError> {
        self.own.directory.users(&self.client, app.conn.changes(), self.admin.then_some(&*app.store)).await
    }

    async fn memberships(&self, app: &AppState) -> Result<Vec<RoleMembership>, MsError> {
        self.own.directory.memberships(&self.client, app.conn.changes()).await
    }
}

pub struct AppState {
    pub store: Arc<Store>,
    pub conn: Arc<Conn>,
    pub worker: Arc<Worker>,
    pub reports: Arc<crate::report::Reports>,
    /// The token for the recording servers and what is known about reaching them.
    pub recorders: Arc<crate::recorders::Recorders>,
    /// The live video streams and who watches them.
    pub live: Arc<crate::live::Live>,
    /// How the recording servers and cameras are, kept while someone looks at it.
    pub sysstatus: crate::sysstatus::SysStatus,
    /// How inputs and outputs are, for the dashboards: what was read lately, for everybody.
    pub io: crate::iostatus::IoStatus,
    /// How the mobile servers are and who uses the mobile app, read while an administrator looks.
    pub mobile: crate::mobilestatus::MobileStatus,
    pub mip: crate::mip::Mip,
    /// The views of recordings that are open.
    pub archive: Arc<crate::archive::Archive>,
    /// The microphones that are listened to.
    pub sounds: Arc<crate::sound::Sounds>,
    pub searches: Arc<crate::metasearch::Searches>,
    /// Recordings that are written to files, and the files that wait for their download.
    pub exports: Arc<crate::export::Exports>,
    /// Moving PTZ cameras.
    pub ptz: Arc<crate::ptz::Ptz>,
    /// XVideo-Wall: the pages that follow it and the events socket it listens to.
    pub wall: Arc<crate::wall::Wall>,
    pub sessions: Mutex<HashMap<String, Session>>,
    /// The sign-ins that were tried lately, and how many may ask Milestone at once.
    pub signins: SignIns,
    /// The sign-ins through an external identity provider that are on their way.
    pub external: external::Flows,
    /// Served over HTTPS: the session cookie is then only sent encrypted.
    pub secure: bool,
    /// The certificate of the page, when it is served over HTTPS.
    pub tls: Option<Tls>,
    /// Where the service runs and since when, for the server report.
    pub place: Place,
    /// Statistics over time, in a database of their own.
    pub statistics: Arc<crate::statistics::Statistics>,
}

impl AppState {
    /// How many people are signed in now: each counted once, however many sessions they have.
    pub fn people(&self) -> usize {
        let now = Instant::now();
        self.sessions.lock().unwrap_or_else(|e| e.into_inner()).values().filter(|s| !s.over(now)).map(|s| s.me.user.to_lowercase()).collect::<std::collections::HashSet<_>>().len()
    }
}

/// The data folder, the port the page is served at, and when the service started.
pub struct Place {
    pub data: PathBuf,
    pub port: crate::port::Port,
    pub started: (Instant, chrono::DateTime<Local>),
}

impl Place {
    pub fn new(data: PathBuf, port: crate::port::Port) -> Place {
        Place { data, port, started: (Instant::now(), Local::now()) }
    }
}

/// Where the certificate of the page is, and the listener that takes a new one while it runs.
pub struct Tls {
    pub data: PathBuf,
    pub config: axum_server::tls_rustls::RustlsConfig,
}

type App = Arc<AppState>;

/// The name of who is signed in, for Activity: put on every request by the session check.
#[derive(Clone)]
pub struct Who(pub String);

// ---------- errors

#[derive(Debug)]
pub struct ApiError(StatusCode, Value);

fn fail(status: StatusCode, sentence: impl Into<String>) -> ApiError {
    ApiError(status, json!({ "error": sentence.into() }))
}
/// What the own database did not take: 500 with its sentence, and nothing is said to be done.
fn kept(written: Result<(), String>) -> Result<(), ApiError> {
    written.map_err(|said| fail(StatusCode::INTERNAL_SERVER_ERROR, said))
}

fn bad(sentence: impl Into<String>) -> ApiError {
    fail(StatusCode::BAD_REQUEST, sentence)
}
fn conflict(sentence: impl Into<String>) -> ApiError {
    fail(StatusCode::CONFLICT, sentence)
}
fn not_found(what: &str) -> ApiError {
    fail(StatusCode::NOT_FOUND, format!("{what} no longer exists"))
}

/// The sentence of a failure, kept beside the answer so that the line of the request in the log has it.
#[derive(Clone)]
pub struct Said(pub String);

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let said = self.1["error"].as_str().map(String::from);
        let mut response = (self.0, Json(self.1)).into_response();
        if let Some(said) = said {
            response.extensions_mut().insert(Said(said));
        }
        response
    }
}

/// A failure of Milestone is a 502 with what it said. Its 404 is not made "no longer exists"
/// here: only a request about one thing knows what is gone (`gone`), and at a login or on the
/// Configuration page a 404 means that no Milestone answers at the address (`no_milestone`).
/// Its 403 is the answer to a user whose own login may not do this: a 403 with a plain sentence.
impl From<MsError> for ApiError {
    fn from(e: MsError) -> Self {
        // Milestone is being left alone for a moment (the breaker): a 503 with the seconds, which
        // the page shows counting down instead of asking again and again.
        if let Some(seconds) = e.retry_in() {
            return ApiError(StatusCode::SERVICE_UNAVAILABLE, json!({ "error": e.message, "retryIn": seconds }));
        }
        match e.status {
            Some(403) => fail(StatusCode::FORBIDDEN, said(&e)),
            // Milestone understood what was to be made or changed and did not take it: the fault is
            // in what was asked for, not in Milestone. Its reason is the sentence.
            Some(400) if e.refused_write() => match e.refusal() {
                Some(said) => bad(format!("Milestone did not accept this: {said}")),
                None => bad("Milestone did not accept this and gave no reason"),
            },
            _ => fail(StatusCode::BAD_GATEWAY, e.message),
        }
    }
}

/// What Milestone said about a failure, for a list of them. A refusal for lack of permission is
/// "Milestone does not allow you to do this: …" without the request it was.
pub(crate) fn said(e: &MsError) -> String {
    if e.status != Some(403) {
        return e.message.clone();
    }
    let why = e.message.split_once("failed (403): ").map(|(_, why)| why.trim()).filter(|why| !why.is_empty() && !why.starts_with('{')).unwrap_or("it gave no reason");
    format!("Milestone does not allow you to do this: {}", why.trim_end_matches('.'))
}

/// What a refused write gives as its reason to Activity: the sentence the page gets.
pub(crate) trait Why {
    fn why(&self) -> String;
}
impl Why for ApiError {
    fn why(&self) -> String {
        self.1["error"].as_str().unwrap_or("it failed").to_string()
    }
}
impl Why for MsError {
    fn why(&self) -> String {
        refused(self.clone()).why()
    }
}
impl Why for String {
    fn why(&self) -> String {
        self.clone()
    }
}

/// The longest reason in an entry of Activity.
const WHY_AT_MOST: usize = 600;

/// The one entry in Activity about a write, with how it ended: `detail`, and for one that failed
/// why, in brackets at its end.
pub(crate) fn note<T, E: Why>(app: &App, who: &str, action: &str, detail: &str, result: &Result<T, E>) {
    match result {
        Ok(_) => app.store.audit(who, action, detail, true),
        Err(e) => note_refused(app, who, action, detail, e),
    }
}

/// The entry about a write that failed. The reason is scrubbed like a line of the log (Activity
/// itself is kept as it is given), and its brackets are in pairs: `without_why` finds it again.
pub(crate) fn note_refused(app: &App, who: &str, action: &str, detail: &str, e: &impl Why) {
    app.store.audit(who, action, &with_why(detail, &e.why()), false);
}

fn with_why(detail: &str, why: &str) -> String {
    let mut why = crate::models::cut(crate::log::scrub(why).trim().trim_end_matches('.'), WHY_AT_MOST);
    let mut open = 0i32;
    if why.chars().any(|c| { open += i32::from(c == '(') - i32::from(c == ')'); open < 0 }) || open != 0 {
        why.retain(|c| !matches!(c, '(' | ')'));
    }
    format!("{detail} ({why})")
}

/// The detail of an entry about a write that failed, without the reason at its end (`note_refused`).
pub(crate) fn without_why(detail: &str) -> &str {
    let mut open = 0;
    for (at, c) in detail.char_indices().rev() {
        match c {
            ')' => open += 1,
            '(' => open -= 1,
            _ => {}
        }
        if open == 0 {
            // Nothing in brackets at the end, or the bracket that opens it.
            return if c == '(' { detail[..at].trim_end() } else { detail };
        }
    }
    detail
}

/// For a login and for trying a connection: a 404 of the identity server or of the API says
/// that the address is not that of a management server.
/// Every other failure is one fixed sentence per cause: what answered at the address may be
/// anything, and its words go to the log, not to whoever asks (who may not even be signed in).
fn no_milestone(server: &str) -> impl Fn(MsError) -> ApiError + '_ {
    move |e| {
        if e.retry_in().is_some() {
            return e.into();
        }
        // A Windows account that was not taken, in the sentence for its user.
        if e.status == Some(403) && [windows_login::NO_ROLE, windows_login::NOT_OFFERED, windows_login::NOT_CARRIED].iter().any(|said| e.message.starts_with(said)) {
            return fail(StatusCode::FORBIDDEN, e.message);
        }
        crate::warn!("the login could not be checked {} status={} {}", crate::log::kv("milestone", server), e.status.map_or("-".to_string(), |s| s.to_string()), crate::log::kv("said", &e.message));
        let untrusted = if e.message.contains("ertificate is not trusted") { " Its certificate is not trusted by this computer: accept untrusted certificates to connect anyway." } else { "" };
        fail(StatusCode::BAD_GATEWAY, match e.status {
            Some(404) => format!("No Milestone management server answers at {server} (404 Not Found). Check the address."),
            Some(403) => "Milestone does not allow this login to read what is needed to sign in.".to_string(),
            Some(status) => format!("The Milestone management server answered with an error ({status}). The log of the service says more."),
            None => format!("The Milestone management server did not answer.{untrusted} The log of the service says more."),
        })
    }
}

/// As `no_milestone`, for who sets the address: an administrator on the Configuration page, and the
/// first setup, which only the computer of the service gets. They are told the cause as far as it
/// can be told (the name, a refused connection, no answer in time, the certificate, an address
/// that sends on elsewhere); never the words of whatever answered.
fn why_not(server: &str) -> impl Fn(MsError) -> ApiError + '_ {
    use crate::milestone::{CONNECTION_REFUSED, NOT_IN_TIME, NO_SUCH_NAME, UNTRUSTED};
    move |e| {
        let cause = |c: &str| e.status.is_none() && e.message.contains(&format!("did not answer ({c})"));
        let sends_on = e.status.filter(|s| (300..400).contains(s)).and_then(|_| e.message.find("This address sends on to ").map(|at| e.message[at..].to_string()));
        let said = if let Some(elsewhere) = sends_on {
            elsewhere
        } else if cause(NO_SUCH_NAME) {
            format!("The name in {server} does not resolve to an address. Check the spelling, and whether this computer finds the server by that name.")
        } else if cause(CONNECTION_REFUSED) {
            format!("The computer at {server} refused the connection: nothing listens at this address and port.")
        } else if cause(NOT_IN_TIME) {
            format!("{server} did not answer in time. Check the address, and whether a firewall stands between this computer and the server.")
        } else if cause(UNTRUSTED) {
            format!("The certificate of {server} is not trusted by this computer. Install the certificate of its authority here, or accept untrusted certificates to connect anyway.")
        } else {
            return no_milestone(server)(e);
        };
        crate::warn!("the login could not be checked {} status={} {}", crate::log::kv("milestone", server), e.status.map_or("-".to_string(), |s| s.to_string()), crate::log::kv("said", &e.message));
        fail(StatusCode::BAD_GATEWAY, said)
    }
}

/// For a request about one thing: Milestone's 404 says that `what` ("This camera") is gone.
fn gone(what: &'static str) -> impl Fn(MsError) -> ApiError {
    move |e| if e.status == Some(404) { not_found(what) } else { e.into() }
}

type R = Result<Json<Value>, ApiError>;

fn done() -> R {
    Ok(Json(json!({ "ok": true })))
}

fn now() -> chrono::NaiveDateTime {
    Local::now().naive_local()
}

// ---------- sessions

fn cookie(headers: &HeaderMap) -> Option<String> {
    cookie_named(headers, &cookie_name(SECURE_COOKIE.load(std::sync::atomic::Ordering::Relaxed)))
}

fn cookie_named(headers: &HeaderMap, wanted: &str) -> Option<String> {
    // Over HTTP/2 a browser may send every cookie as a header of its own (Chrome does): all of
    // them are read, or ours is missed whenever the browser has another cookie for this host.
    headers.get_all(header::COOKIE).iter().filter_map(|all| all.to_str().ok()).flat_map(|all| all.split(';')).filter_map(|part| part.trim().split_once('=')).find(|(name, _)| *name == wanted).map(|(_, value)| value.to_string())
}

#[cfg(test)]
mod cookie_tests {
    use super::*;

    #[test]
    fn the_session_cookie_is_found_when_the_browser_sends_each_cookie_as_a_header_of_its_own() {
        let wanted = cookie_name(SECURE_COOKIE.load(std::sync::atomic::Ordering::Relaxed));
        let mut headers = HeaderMap::new();
        headers.append(header::COOKIE, "other=1".parse().unwrap());
        headers.append(header::COOKIE, "more=2; third=3".parse().unwrap());
        headers.append(header::COOKIE, format!("{wanted}=abc").parse().unwrap());
        assert_eq!(cookie(&headers).as_deref(), Some("abc"));
        let mut one = HeaderMap::new();
        one.insert(header::COOKIE, format!("other=1; {wanted}=xyz; more=2").parse().unwrap());
        assert_eq!(cookie(&one).as_deref(), Some("xyz"));
        assert_eq!(cookie(&HeaderMap::new()), None);
    }
}

/// Drops the sessions that are over, and with each of them the client of its user: the password
/// it held is overwritten when the last request that still works with it has ended. Done with
/// every request that brings a cookie and by the timer (`keep_tidy`), so a session nobody comes
/// back to does not keep its password in memory until the service stops.
fn drop_expired(app: &AppState) {
    let mut ended = vec![];
    {
        let mut sessions = app.sessions.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        sessions.retain(|_, s| {
            let over = s.over(now);
            if over {
                ended.push((s.me.user.clone(), if s.me.client.gave_up() { "Milestone refused its login" } else if s.until <= now { "not used for too long" } else if s.remember { "older than 90 days" } else { "older than a day" }, s.born.elapsed().as_secs()));
            }
            !over
        });
    }
    for (user, why, age) in ended {
        crate::info!("session ended {} {} age_s={age}", crate::log::kv("user", &user), crate::log::kv("reason", why));
    }
}

/// The session of a request, which counts as used by this. Sessions that are over go first.
fn session_me(app: &AppState, headers: &HeaderMap) -> Option<Me> {
    let token = cookie(headers)?;
    drop_expired(app);
    app.sessions.lock().unwrap_or_else(|e| e.into_inner()).get_mut(&token).map(|session| {
        session.until = Instant::now() + if session.remember { REMEMBERED_FOR } else { SESSION_FOR };
        // The rights as Milestone last said, not as they were at the sign-in.
        Me { admin: session.me.is_admin(), ..session.me.clone() }
    })
}

/// Ends the session of a request whose user Milestone no longer lets in.
fn end_session(app: &AppState, headers: &HeaderMap, me: &Me) {
    let gone = cookie(headers).and_then(|token| app.sessions.lock().unwrap_or_else(|e| e.into_inner()).remove(&token)).is_some();
    if gone {
        app.store.audit(&me.user, "Signed out", "Milestone no longer accepts this login", false);
        crate::assistant::proposals::forget(me.sid());
    }
}

/// What only a built-in administrator of Milestone may do, whatever the page shows: everything
/// that is OpenXClient's own and not Milestone's, reading included, because Milestone cannot
/// guard it. Connection and the other settings, the log of the service, the folders and the
/// accounts of its computer, Activity, the reports (they are written with the login of the
/// service and name every role and camera), user groups, work schedules and dashboards. Open to everyone
/// who is signed in stays what the Viewing mode and their own work need: their session, what
/// the page reports about itself, their exports, live, archive and PTZ, and the
/// pages of Milestone's own things, where Milestone decides.
pub(crate) fn admin_only(_method: &Method, path: &str) -> bool {
    let path = path.strip_prefix("/api/").unwrap_or(path);
    let under = |top: &str| path == top || path.strip_prefix(top).is_some_and(|rest| rest.starts_with('/'));
    // Removing a rule Milestone cannot read goes past Milestone's own checks (its configuration interface): administrators only.
    let unreadable_rule = path.starts_with("rules/") && path.ends_with("/remove-unreadable");
    unreadable_rule || ["settings", "statistics", "log", "folders", "milestone/recorders", "windows", "audit", "reports", "groups", "workschedules", "walls", "warnings", "viewing/viewgroups", "loginproviders", "milestone/events", "viewitems", "status/mobile", "status/online"].into_iter().any(under)
}

const ADMIN_ONLY: &str = "Only members of the Administrators role in Milestone may do this";

/// Whether `name` is the account of someone the service knows: a user Milestone lists, or who is
/// signed in. Only such a name is written into the log when a sign-in is refused.
async fn known_name(app: &AppState, name: &str) -> bool {
    let signed_in = app.sessions.lock().unwrap_or_else(|e| e.into_inner()).values().any(|s| s.me.user.eq_ignore_ascii_case(name.trim()));
    signed_in || app.conn.knows_account(name).await
}

/// Host and port of "host", "host:5290" or "[::1]:5290", the host in small letters.
fn host_port(text: &str) -> Option<(String, Option<u16>)> {
    let a: axum::http::uri::Authority = text.parse().ok()?;
    (!a.host().is_empty() && !a.as_str().contains('@')).then(|| (a.host().to_ascii_lowercase(), a.port_u16()))
}

/// The host and port the browser opened the page with: the address of the request over HTTP/2, else the Host header.
fn opened_at<'a>(headers: &'a HeaderMap, uri: &'a axum::http::Uri) -> Option<&'a str> {
    uri.authority().map(|a| a.as_str()).or_else(|| headers.get(header::HOST).and_then(|v| v.to_str().ok()))
}

/// Whether a request comes from a page of this service, or from no page at all. Checked for every
/// request that changes something and for the WebSocket of the live pictures.
///
/// A browser names the page a request comes from in `Origin`: always on POST, PUT, PATCH and
/// DELETE and on a WebSocket, from the same site too. That origin must be this service's own:
/// the scheme it serves (https, unless started with --http), the host the request was sent to
/// (the address of the request over HTTP/2, else the Host header) and the port, the usual port
/// of the scheme when none is written. So `http://localhost:5290` is not `https://localhost:5290`.
/// Started with --http the service takes https as well: only something in front of it that ends
/// TLS could have brought such a request, and nothing in between is encrypted then anyway.
///
/// Without `Origin` the request is taken only when nothing says a browser sent it: no
/// `Sec-Fetch-Site` (every browser that leaves `Origin` out still sends that), or one that says
/// "same-origin". That is what tools\shifttest.ps1, curl and other scripts send: they hold no
/// session of anyone else that a foreign page could misuse, and need their own login to get in.
/// The session cookie is SameSite=Strict besides, so a foreign page's request comes without it.
pub(crate) fn same_origin(headers: &HeaderMap, authority: Option<&str>, secure: bool) -> bool {
    let text = |name: &str| headers.get(name).and_then(|v| v.to_str().ok());
    let Some(origin) = text("origin") else { return matches!(text("sec-fetch-site"), None | Some("same-origin")) };
    let Some((scheme, rest)) = origin.split_once("://") else { return false }; // "null" too
    let scheme = scheme.to_ascii_lowercase();
    if !(scheme == "https" || (scheme == "http" && !secure)) {
        return false;
    }
    let usual = |port: Option<u16>, scheme: &str| port.unwrap_or(if scheme == "https" { 443 } else { 80 });
    let (Some((from, from_port)), Some((to, to_port))) = (host_port(rest), authority.or_else(|| text("host")).and_then(host_port)) else { return false };
    // Behind something that ends TLS the service itself speaks http: the usual port is that of the page then.
    from == to && usual(from_port, &scheme) == usual(to_port, if secure { "https" } else { &scheme })
}

/// What serde says of a value that does not fit, without the value: "password: invalid type:
/// integer `123`, expected a string" would put a password into the answer and the log.
fn without_sent(said: &str) -> String {
    let Some((at, word)) = ["invalid type: ", "invalid value: "].iter().filter_map(|w| said.find(w).map(|at| (at, w))).min() else { return said.to_string() };
    let expected = said.rfind(", expected ").filter(|e| *e > at).map_or("", |e| &said[e..]);
    format!("{}{}{expected}", &said[..at], word.trim_end_matches(": "))
}

/// The answers axum gives by itself (a body that is no JSON or lacks a field, an address that
/// does not fit, a body that is too large) as a sentence, like every other failure here.
fn rejection(status: StatusCode, method: &Method, said: &str) -> String {
    // "Failed to deserialize the JSON body into the target type: missing field `address` at line 1 column 2"
    let detail = said.split_once(": ").map(|(_, d)| without_sent(d.split(" at line ").next().unwrap_or(d).trim())).filter(|d| !d.is_empty() && d.len() <= 200);
    match status {
        StatusCode::UNSUPPORTED_MEDIA_TYPE => "The request must be JSON, with Content-Type: application/json.".into(),
        StatusCode::PAYLOAD_TOO_LARGE => "The request is too large.".into(),
        StatusCode::UNPROCESSABLE_ENTITY => format!("The request does not fit this address{}.", detail.map(|d| format!(": {d}")).unwrap_or_default()),
        StatusCode::METHOD_NOT_ALLOWED => format!("This address does not take {method}."),
        StatusCode::NOT_FOUND => "There is no such address.".into(),
        _ if said.contains("request body as JSON") => "The request is not valid JSON.".into(),
        _ if said.contains("length limit") => "The request is too large.".into(),
        _ => "This request is not valid.".into(),
    }
}

/// Makes `{ "error": sentence }` of a failure that came as plain text.
async fn as_sentence(response: Response, method: &Method) -> Response {
    let json = response.headers().get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).is_some_and(|t| t.starts_with("application/json"));
    if !response.status().is_client_error() || json {
        return response;
    }
    let status = response.status();
    let said = axum::body::to_bytes(response.into_body(), 4096).await.map(|b| String::from_utf8_lossy(&b).to_string()).unwrap_or_default();
    // A body past the limit is refused while it is read, which axum calls a bad request.
    let status = if said.contains("length limit") { StatusCode::PAYLOAD_TOO_LARGE } else { status };
    fail(status, rejection(status, method, &said)).into_response()
}

/// The query of a request for the log: the value of anything named like a secret is left out,
/// and so is a reason given before recordings were opened (free text: Activity keeps it, and
/// the server report gives it a stand-in there).
fn shown_query(path: &str, query: Option<&str>) -> String {
    let Some(query) = query.filter(|q| !q.is_empty()) else { return String::new() };
    // What somebody looks for on a map is theirs: the line says that a text was given, with their name beside it.
    if path == "/api/find" {
        // The words may come from a model that was given names by other tools; what was looked for is in nobody's log.
        // Only the keys the route knows are written, and each key is read as the route reads it ("%71" is "q").
        let Ok(mut url) = reqwest::Url::parse("http://find.invalid/") else { return String::new() };
        let shown: Vec<String> = query.split('&').filter_map(|pair| {
            url.set_query(Some(pair));
            let (key, value) = url.query_pairs().next()?;
            match key.as_ref() {
                "kinds" | "limit" | "disabled" | "after" => Some(pair.to_string()),
                "q" => Some(if value.is_empty() { "q=".to_string() } else { "q=(given)".to_string() }),
                _ => None,
            }
        }).collect();
        return if shown.is_empty() { String::new() } else { format!("?{}", crate::models::cut(&shown.join("&"), 300)) };
    }
    if path == "/api/viewing/mapsearch" {
        return "?q=(given)".to_string();
    }
    let pairs: Vec<String> = query.split('&').map(|pair| match pair.split_once('=') {
        Some((key, _)) if crate::milestone::secret_name(key) || key.eq_ignore_ascii_case("key") || key.eq_ignore_ascii_case("slc") => format!("{key}=***"),
        Some((key, value)) if key.eq_ignore_ascii_case("reason") && !value.is_empty() => format!("{key}=(given)"),
        _ => pair.to_string(),
    }).collect();
    let all = pairs.join("&");
    format!("?{}", crate::models::cut(&all, 300))
}

/// What the page asks for every few seconds: a line only as detail, unless something is off.
fn polled(method: &Method, path: &str) -> bool {
    *method == Method::GET && (matches!(path, "/api/status" | "/api/session" | "/api/log" | "/api/log/settings" | "/api/reports" | "/api/exports" | "/api/licenses/devices" | "/api/servers" | "/api/alarms/changes" | "/api/roleeditor/overall" | "/api/tasks") || path.starts_with("/api/status/"))
}

/// A tile or a part of a style: a map asks for tens of them at every move, and a place without a tile is a 404.
fn of_a_map(method: &Method, path: &str) -> bool {
    *method == Method::GET && (path.starts_with("/api/viewing/maptiles/") || path.starts_with("/api/viewing/mapassets/"))
}

/// Stands before every route. Gives the request its id (the one the page sent, or a new one),
/// which every line it causes carries and which goes back in `X-Request-Id`; checks it (`admit`);
/// and writes one line when it has ended: method, address, status, time, who, from where, and
/// for a refusal the sentence that was answered.
pub async fn guard(State(app): State<App>, request: Request, next: Next) -> Response {
    let path = request.uri().path().to_string();
    if !path.starts_with("/api/") {
        let mut response = next.run(request).await;
        secure_headers(response.headers_mut());
        return response;
    }
    let rid = crate::log::given_id(request.headers().get("x-request-id").and_then(|v| v.to_str().ok())).unwrap_or_else(crate::log::new_id);
    let method = request.method().clone();
    let query = shown_query(&path, request.uri().query());
    let peer = request.extensions().get::<axum::extract::ConnectInfo<std::net::SocketAddr>>().map(|c| c.0.ip().to_canonical().to_string()).unwrap_or_default();
    let agent: String = request.headers().get(header::USER_AGENT).and_then(|v| v.to_str().ok()).unwrap_or("").chars().take(160).collect();
    let socket = request.headers().get(header::UPGRADE).is_some();
    let started = Instant::now();
    // A request of the service's own for the assistant: what Activity writes for it says so.
    let through = request.extensions().get::<crate::assistant::Through>().is_some();
    let (response, me) = crate::log::with_mark(rid.clone(), through, admit(&app, request, next, &path, &method)).await;
    let ms = started.elapsed().as_millis();
    let status = response.status().as_u16();
    if !socket {
        crate::statistics::route(ms as u64, status < 500);
    }
    let said = response.extensions().get::<Said>().map(|s| s.0.clone());
    // An address is written as far as an address of this service can be long: the rest is somebody's filling.
    let shown = crate::models::cut(&path, PATH_SHOWN);
    let mut line = format!("{method} {shown}{query} status={status} ms={ms} {} admin={} {}", crate::log::kv("user", me.as_ref().map_or("-", |m| m.user.as_str())), me.as_ref().is_some_and(|m| m.admin), crate::log::kv("peer", &peer));
    if socket {
        line.push_str(" socket=true");
    }
    if ms >= 5000 {
        line.push_str(" slow=true");
    }
    if let Some(said) = said.filter(|_| status >= 400) {
        line.push_str(&format!(" {}", crate::log::kv("said", &said)));
    }
    if status >= 500 {
        line.push_str(&format!(" {}", crate::log::kv("agent", &agent)));
    }
    let level = if status >= 500 {
        crate::log::Level::Error
    } else if (status == 429 && path == "/api/clientlog") || ((status < 400 || status == 404) && of_a_map(&method, &path)) {
        crate::log::Level::Debug
    } else if status >= 400 || ms >= 5000 {
        crate::log::Level::Warn
    } else if polled(&method, &path) && ms < 2000 {
        crate::log::Level::Debug
    } else {
        crate::log::Level::Info
    };
    // The Log page reads the log every few seconds: at Detailed these lines would be most of what it shows.
    let itself = level == crate::log::Level::Debug && matches!(path.as_str(), "/api/log" | "/api/log/settings");
    let wanted = !itself && crate::log::on(level, "api");
    // The lines of requests that came without somebody signed in (whatever their status: a refusal, a
    // fault that can be provoked, and what is answered to anybody, the sign-in itself included) are
    // written a few per address and minute, then counted: whoever sends them in thousands must not
    // push the history out of the log. The next line that is written says how many got none.
    let written = if wanted && me.is_none() { app.signins.unsigned_written(&peer, Instant::now()) } else { Some(0) };
    if let Some(skipped) = written.filter(|skipped| *skipped > 0) {
        line.push_str(&format!(" unsigned_before_and_not_written={skipped}"));
    }
    if wanted && written.is_some() {
        crate::log::with(rid.clone(), async { crate::log::emit(level, "api", &line) }).await;
    }
    let mut response = if socket { response } else { without_os_errors(response).await };
    secure_headers(response.headers_mut());
    // A tile is passed on with the provider's own wishes for its cache (`tiles.rs`: the answer says `no-store` itself where it has none).
    if response.extensions().get::<tiles::KeepCache>().is_none() {
        response.headers_mut().insert(header::CACHE_CONTROL, header::HeaderValue::from_static("no-store"));
    }
    if let Ok(value) = header::HeaderValue::from_str(&rid) {
        response.headers_mut().insert("x-request-id", value);
    }
    if let Ok(value) = header::HeaderValue::from_str(&crate::PAGE_BUILD) {
        response.headers_mut().insert("x-page-build", value);
    }
    response
}

/// No sentence leaves the service with a number of the operating system in it ("(os error
/// 10061)"): whatever route answers JSON, whatever field carries it. The log has the number.
async fn without_os_errors(response: Response) -> Response {
    if !response.headers().get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).is_some_and(|t| t.starts_with("application/json")) {
        return response;
    }
    let (mut parts, body) = response.into_parts();
    // An answer in JSON is in memory already: nothing is read from anywhere here.
    let Ok(bytes) = axum::body::to_bytes(body, usize::MAX).await else { return (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": "The answer could not be written" }))).into_response() };
    let clean = match std::str::from_utf8(&bytes).map(crate::log::without_os_error) {
        Ok(std::borrow::Cow::Owned(clean)) => clean,
        _ => return Response::from_parts(parts, axum::body::Body::from(bytes)),
    };
    parts.headers.remove(header::CONTENT_LENGTH);
    Response::from_parts(parts, axum::body::Body::from(clean))
}

/// How much of an address the log shows, and how many lines of requests without a sign-in it
/// writes of one address in a minute, and of how many addresses at once it keeps count (the
/// ones beyond share one count: an IPv6 host has addresses without end).
const PATH_SHOWN: usize = 200;
const UNSIGNED_PER_MINUTE: u32 = 10;
const UNSIGNED_ADDRESSES: usize = 10_000;

/// On every answer: the type that is said is the type that is meant. No
/// `Strict-Transport-Security`: a browser holds that for the whole host name on every port, and
/// the host is usually the management server, whose pages over plain HTTP it would break.
pub(crate) fn secure_headers(headers: &mut HeaderMap) {
    headers.insert(header::X_CONTENT_TYPE_OPTIONS, header::HeaderValue::from_static("nosniff"));
}

/// On an answer of the guard that stood in for the route's own: the route never ran, so it wrote nothing into
/// Activity (the assistant's apply does that then).
#[derive(Clone, Copy)]
pub(crate) struct NotRun;

fn turned_away(status: StatusCode, why: &str) -> Response {
    let mut response = fail(status, why.to_string()).into_response();
    response.extensions_mut().insert(NotRun);
    response
}

/// The checks before a route and the route itself: the answer, and who asked when that is known.
async fn admit(app: &App, mut request: Request, next: Next, path: &str, method: &Method) -> (Response, Option<Me>) {
    // Ids go into addresses at Milestone as they are: nothing that could climb out of its place.
    // No "%" at all: no address of this service needs one, and what is decided by the address
    // (`admin_only`) is decided by the letters as they come, not by what they could be decoded to.
    if path.contains('%') || path.contains("..") || path.contains('\\') {
        return (turned_away(StatusCode::BAD_REQUEST, "This address is not valid"), None);
    }
    let reading = matches!(*method, Method::GET | Method::HEAD);
    // Reading is not harmless everywhere (a look into Milestone's logs is written into Activity,
    // a check asks every recording server): a browser that says the request comes from the page
    // of another site is refused. The page itself, a download link in it, an address typed by
    // hand ("none") and a script (no such header) pass.
    let foreign = reading && matches!(request.headers().get("sec-fetch-site").and_then(|v| v.to_str().ok()), Some("cross-site" | "same-site"));
    if foreign || (!reading && !same_origin(request.headers(), request.uri().authority().map(|a| a.as_str()), app.secure)) {
        return (turned_away(StatusCode::FORBIDDEN, "This request did not come from the page of this service"), None);
    }
    let mut me = None;
    // What the page reports about itself is taken from the sign-in page too: with the name of who is signed in, when someone is.
    if path == "/api/clientlog" {
        me = session_me(app, request.headers());
        if let Some(user) = &me {
            request.extensions_mut().insert(Who(user.user.clone()));
        }
    } else if !matches!(path, "/api/session" | "/api/login" | "/api/logout" | "/api/setup" | "/api/signin/providers" | "/api/signin/start" | "/api/signin/finish") {
        match session_me(app, request.headers()) {
            Some(user) => {
                // Asked before the refusal below: who was made an administrator and asks only for
                // what administrators may would never be asked about again otherwise.
                user.ask_admin_again(app);
                if admin_only(method, path) && !user.admin {
                    return (turned_away(StatusCode::FORBIDDEN, ADMIN_ONLY), Some(user));
                }
                request.extensions_mut().insert(Who(user.user.clone()));
                request.extensions_mut().insert(user.clone());
                me = Some(user);
            }
            None => return (turned_away(StatusCode::UNAUTHORIZED, "Sign in first"), None),
        }
    }
    let headers = request.headers().clone();
    let mut response = as_sentence(next.run(request).await, method).await;
    // Milestone refused the login of this session while the request ran (the password was changed,
    // the account deactivated): the session ends here, with the sentence. Nothing is tried again.
    if let Some(gone) = me.as_ref().filter(|m| m.client.gave_up()) {
        end_session(app, &headers, gone);
        response = fail(StatusCode::UNAUTHORIZED, gone.client.over_because()).into_response();
    }
    (response, me)
}

/// The requests that are changing something right now, by a number: "PUT /api/… by who".
static JOBS: std::sync::LazyLock<Mutex<HashMap<u64, String>>> = std::sync::LazyLock::new(|| Mutex::new(HashMap::new()));
static JOB_NUMBER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// One of `JOBS`, from its start to its end, however it ends.
struct Job(u64);

impl Job {
    fn new(what: String) -> Job {
        let number = JOB_NUMBER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        JOBS.lock().unwrap_or_else(|e| e.into_inner()).insert(number, what);
        Job(number)
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        JOBS.lock().unwrap_or_else(|e| e.into_inner()).remove(&self.0);
    }
}

/// Says, by being dropped, that nobody waits for the answer any more.
struct Leaves(Arc<std::sync::atomic::AtomicBool>);

impl Drop for Leaves {
    fn drop(&mut self) {
        self.0.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

/// The largest body of a request, as axum has it for JSON.
const BODY_AT_MOST: usize = 2 * 1024 * 1024;
/// How long a body may take to arrive.
const BODY_WITHIN: Duration = Duration::from_secs(60);
/// The same for who is not signed in (the sign-in, the first setup, a report of the page): nobody
/// without a login fills the memory with bodies that never end.
const UNKNOWN_BODY_AT_MOST: usize = 64 * 1024;
const UNKNOWN_BODY_WITHIN: Duration = Duration::from_secs(15);

/// The whole body of a request, or the refusal of one that is too large or too slow.
async fn whole_body(body: axum::body::Body, at_most: usize, within: Duration) -> Result<axum::body::Bytes, Response> {
    match tokio::time::timeout(within, axum::body::to_bytes(body, at_most)).await {
        Ok(Ok(bytes)) => Ok(bytes),
        Ok(Err(e)) => Err((StatusCode::BAD_REQUEST, format!("Failed to buffer the request body: {e}")).into_response()), // `guard` makes the sentence of it
        Err(_) => Err(fail(StatusCode::REQUEST_TIMEOUT, "The request did not arrive in time.").into_response()),
    }
}

/// Lets every request that changes something run to its end, also when the browser has gone.
/// A handler is dropped where it waits once its connection closes: half of a change would be made
/// at Milestone, nothing written into Activity, the record of a task (with the password of a
/// device) left behind. So the body is read first and the rest runs as a job of its own, which
/// the stopping of the service waits for (`finish_jobs`). Reading (GET) is not concerned; the
/// session and the origin were checked by `guard` before. A job that panics is a line in the log,
/// a failed entry in Activity and a 500 with a sentence.
pub async fn to_the_end(State(app): State<App>, request: Request, next: Next) -> Response {
    if matches!(*request.method(), Method::GET | Method::HEAD | Method::OPTIONS) || !request.uri().path().starts_with("/api/") {
        return next.run(request).await;
    }
    let who = request.extensions().get::<Who>().map(|w| w.0.clone()).unwrap_or_default();
    let line = format!("{} {}{}", request.method(), request.uri().path(), if who.is_empty() { String::new() } else { format!(" by {who}") });
    let (parts, body) = request.into_parts();
    let picture = parts.method == Method::PUT && parts.uri.path().starts_with("/api/viewitems/maps/") && parts.uri.path().ends_with("/picture") || parts.method == Method::POST && parts.uri.path() == "/api/viewitems/maps/drawing";
    let (at_most, within) = if who.is_empty() { (UNKNOWN_BODY_AT_MOST, UNKNOWN_BODY_WITHIN) } else if picture { (maps::DRAWING_AT_MOST, BODY_WITHIN) } else { (BODY_AT_MOST, BODY_WITHIN) };
    let body = match whole_body(body, at_most, within).await {
        Ok(bytes) => bytes,
        Err(refused) => return refused,
    };
    let request = Request::from_parts(parts, axum::body::Body::from(body));
    let job = Job::new(line.clone());
    let left = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let _leaves = Leaves(left.clone());
    let work = crate::log::spawn(async move {
        let _job = job;
        match futures::FutureExt::catch_unwind(std::panic::AssertUnwindSafe(next.run(request))).await {
            Ok(response) => {
                if left.load(std::sync::atomic::Ordering::Relaxed) {
                    crate::info!("{line} ran to its end after the browser had gone status={}", response.status().as_u16());
                }
                response
            }
            Err(panic) => {
                let why = panic.downcast_ref::<&str>().map(|s| s.to_string()).or_else(|| panic.downcast_ref::<String>().cloned()).unwrap_or_default();
                crate::error!("{line} stopped unexpectedly {}", crate::log::kv("said", &why));
                app.store.audit(&who, "Request stopped unexpectedly", &format!("{line}: the service ran into a fault. Look in Management Client for what came of it."), false);
                fail(StatusCode::INTERNAL_SERVER_ERROR, "The request stopped unexpectedly. Look in Activity and in Management Client for what came of it.").into_response()
            }
        }
    });
    // Only when the service itself is ending is there no answer.
    work.await.unwrap_or_else(|_| fail(StatusCode::INTERNAL_SERVER_ERROR, "The service is stopping. Look in Activity for what came of this request.").into_response())
}

/// The requests that are changing something right now.
pub fn jobs_running() -> Vec<String> {
    JOBS.lock().unwrap_or_else(|e| e.into_inner()).values().cloned().collect()
}

/// Before the service ends: waits, `limit` at most, for the requests that are still changing
/// something, and says in the log which ones those are.
pub async fn finish_jobs(limit: Duration) {
    STOPPING.store(true, std::sync::atomic::Ordering::Relaxed);
    finish(limit, jobs_running).await
}

/// Set when the service begins to end: a request that writes many things one after the other (an
/// import of rules) starts no further one, and answers with what it did.
static STOPPING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub(crate) fn stopping() -> bool {
    STOPPING.load(std::sync::atomic::Ordering::Relaxed)
}

async fn finish(limit: Duration, running: impl Fn() -> Vec<String>) {
    let began = Instant::now();
    let mut said = false;
    loop {
        let left = running();
        if left.is_empty() {
            return;
        }
        if began.elapsed() >= limit {
            crate::warn!("Stopping although {} did not end in {} seconds: {}. Look in Management Client for what came of them; the records of their tasks are cleaned up after the next start.", crate::models::counted(left.len(), "request"), limit.as_secs(), left.join(", "));
            return;
        }
        if !said {
            crate::info!("Waiting up to {} seconds for {} that are still changing something: {}", limit.as_secs(), crate::models::counted(left.len(), "request"), left.join(", "));
            said = true;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

/// The routes with what stands before every one of them: `guard`, then `to_the_end`.
pub fn guarded(router: Router<App>, state: &App) -> Router<App> {
    SECURE_COOKIE.store(state.secure, std::sync::atomic::Ordering::Relaxed);
    router.layer(axum::middleware::from_fn_with_state(state.clone(), to_the_end)).layer(axum::middleware::from_fn_with_state(state.clone(), guard))
}

/// The id of a role as it goes into an address at Milestone: an id and nothing else.
fn role_id(id: &str) -> Result<String, ApiError> {
    devadmin::guid(id.trim(), "The role")
}

/// The id of a basic user as it goes into an address at Milestone: its SID. Milestone gives its
/// basic users an id like those of everything else (seen on 2026 R2); a SID as Windows writes it
/// (S-1-…) is taken too. Nothing else: no "/", "?" or "#" that would make another request of it.
fn user_id(sid: &str) -> Result<String, ApiError> {
    let sid = sid.trim();
    let windows = sid.len() <= 184 && sid.get(..4).is_some_and(|start| start.eq_ignore_ascii_case("S-1-")) && sid[4..].chars().all(|c| c.is_ascii_digit() || c == '-') && sid.ends_with(|c: char| c.is_ascii_digit());
    if windows { Ok(sid.to_string()) } else { devadmin::guid(sid, "This user").map(|_| sid.to_string()) }
}

/// The timer for what must not be left lying. Every half minute the factory logins that were
/// kept long enough go, and the sessions that are over (with the passwords they held); when the
/// service has its connection and then every five minutes the records of the tasks that were left
/// at Milestone are cleaned up.
pub async fn keep_tidy(app: Arc<AppState>) {
    let (mut round, mut half_minutes) = (0u32, 0u32);
    loop {
        tokio::time::sleep(Duration::from_secs(30)).await;
        devadmin::purge_factory(Instant::now());
        drop_expired(&app);
        app.signins.forget_old(Instant::now());
        app.external.tidy(Instant::now());
        app.exports.tidy(chrono::Utc::now()).await;
        support::tidy(&app);
        // Once an hour: a self-signed certificate that ends within a month is made anew, without a restart.
        if hourly(&mut half_minutes) {
            certificate::renew_self_signed(&app).await;
            app.reports.check_folder();
        }
        round = tidy_tasks(&app, round).await;
    }
}

/// The part of `keep_tidy` that needs the connection: every tenth round, and while the service
/// has no connection the round stays what it is, so that it is tried again in half a minute.
/// Gives the next round. The hourly work on the certificate counts its own rounds (`hourly`):
/// a service without a connection renews its certificate all the same.
async fn tidy_tasks(app: &App, round: u32) -> u32 {
    if round.is_multiple_of(10) {
        let Some(client) = app.conn.client() else { return round };
        devadmin::clean_left_tasks(&app.store, &client, chrono::Utc::now()).await;
        devadmin::clean_left_user_records(&app.store, &client, devadmin::USER_RECORD_PAUSE).await;
    }
    round.wrapping_add(1)
}

/// Counts the half minutes of `keep_tidy` on their own, whatever else a round waits for: true in
/// the second one and then once an hour.
fn hourly(half_minutes: &mut u32) -> bool {
    *half_minutes = half_minutes.wrapping_add(1);
    *half_minutes % 120 == 2
}

fn stored(app: &AppState) -> bool {
    app.store.has_connection()
}

/// The cookie of a session. Remembered, it stays for 30 days; otherwise it goes with the browser.
fn session_cookie(app: &AppState, token: &str, remember: bool) -> String {
    format!("{}={token}; Path=/; HttpOnly; SameSite=Strict{}{}", cookie_name(app.secure), if remember { format!("; Max-Age={}", REMEMBERED_FOR.as_secs()) } else { String::new() }, if app.secure { "; Secure" } else { "" })
}

/// What the sign-in page needs before anyone is signed in, and who is signed in. `setup`: the
/// service has no login of its own yet. `why`: the browser still has the cookie of a session
/// that is over: "restarted" when the service was started since, else "ended".
async fn session(State(app): State<App>, headers: HeaderMap) -> Response {
    let token = cookie(&headers);
    let me = session_me(&app, &headers);
    if let Some(me) = &me {
        me.ask_admin_again(&app);
    }
    let why = match (&me, &token) {
        (None, Some(t)) if !t.starts_with(RUN.as_str()) => Some("restarted"),
        (None, Some(_)) => Some("ended"),
        _ => None,
    };
    let may = match &me {
        Some(me) => me.may().await,
        None => Value::Null,
    };
    let body = Json(json!({
        "user": me.as_ref().map(|m| m.user.clone()),
        "admin": me.as_ref().is_some_and(|m| m.admin),
        // What the user may edit of each kind of thing: true, false, or null when it is not known.
        "may": may,
        // Whether a reason is asked before recordings are opened: the user is in a user group that asks for one.
        "reason": me.as_ref().is_some_and(|m| reasons::asked(&app, m)),
        // Whether the person may ask the assistant.
        "assistant": me.as_ref().is_some_and(|m| assistants::may_use(&app, m)),
        // Whether the first-start tour is still to be shown: once per installation (`tour_shown`).
        "tour": me.is_some() && tour_owed(&app),
        // Who is not signed in learns whether the service is set up, not where its Milestone is.
        "serverUrl": me.as_ref().and_then(|_| known_server(&app)).map(|c| c.server_url),
        "setup": !stored(&app),
        // The terms of use, which the first setup accepts; an administrator signed in gets them from `settings/terms`.
        "terms": (!stored(&app) && terms::owed(&app)).then(terms::text),
        // Whether this build carries the documentation: the page shows its link only then.
        "docs": crate::has_docs(),
        "why": why,
    }));
    // A remembered session is used: its cookie lasts 30 days from now again.
    let remembered = token.filter(|t| me.is_some() && app.sessions.lock().unwrap_or_else(|e| e.into_inner()).get(t).is_some_and(|s| s.remember));
    match remembered {
        Some(token) => ([(header::SET_COOKIE, session_cookie(&app, &token, true))], body).into_response(),
        None => body.into_response(),
    }
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct Login {
    server_url: String,
    username: String,
    password: String,
    accept_invalid_certificates: bool,
    /// The version of the terms of use that was accepted; the first setup only.
    terms: u32,
    /// "Remember me", of a sign-in only.
    remember: bool,
    /// Of a sign-in only: the password to set when Milestone asks for a new one first.
    new_password: String,
}

/// How many sign-ins may be tried in a minute: with one name from one address, from one address
/// with whatever names, and by everyone together. And how many ask Milestone at the same time.
const TRIES_PER_NAME: u32 = 5;
const TRIES_PER_ADDRESS: u32 = 20;
const TRIES_OF_ALL: u32 = 100;
const SIGN_INS_AT_ONCE: usize = 4;
/// The longest name that is sent to Milestone, of a user as of any item: it cuts a longer one off
/// without a word (measured on 2026 R2; a device group takes less, see `devadmin`).
pub(crate) const NAME_AT_MOST: usize = 256;
/// The longest password that is sent on to Milestone.
const PASSWORD_AT_MOST: usize = 1024;

/// Holds back who guesses passwords. An attempt is counted BEFORE Milestone is asked, so a burst
/// sent all at once is counted like one after the other, and taken off again unless Milestone
/// said that the name or the password is wrong (`Attempt`): a right password is never counted,
/// whatever happens after it, and neither is a Milestone that does not answer.
/// Counted by name and address (a stranger who guesses for a name does not lock out its owner
/// at another address), by address (many names from one place) and for all together (many
/// places); each count starts anew a minute after its first attempt. The narrowest count that is
/// full refuses, and what it refuses is not counted into the wider ones: one address that sends
/// hundreds does not fill the count of all and lock everybody out. The computer of the service
/// itself is held back by name only: whoever sits at it must get in while others are refused.
/// Only so many sign-ins ask Milestone at once: a token request stands outside the six slots of
/// everything else.
pub struct SignIns {
    tried: Mutex<HashMap<String, (u32, Instant)>>,
    at_once: tokio::sync::Semaphore,
    /// Per address, of its requests without a sign-in: the minute, the lines written in it, the ones not written.
    unsigned: Mutex<HashMap<String, (Instant, u32, u64)>>,
}

impl Default for SignIns {
    fn default() -> SignIns {
        SignIns { tried: Default::default(), at_once: tokio::sync::Semaphore::new(SIGN_INS_AT_ONCE), unsigned: Default::default() }
    }
}

impl SignIns {
    /// One more attempt: the keys it was counted under, to take it off again, or the refusal.
    /// `passed_on`: the request carries a header of something that passes requests on. Then the
    /// address of this computer is that of a proxy on it and everybody comes from it: it is
    /// counted like any other address.
    fn begin(&self, name: &str, peer: &str, passed_on: bool, now: Instant) -> Result<Vec<(String, Instant)>, ApiError> {
        let local = !passed_on && peer.parse::<std::net::IpAddr>().is_ok_and(|ip| ip.to_canonical().is_loopback());
        let counts = [(format!("name {} {peer}", bare_name(name).to_lowercase()), TRIES_PER_NAME), (format!("address {peer}"), TRIES_PER_ADDRESS), ("all".to_string(), TRIES_OF_ALL)];
        let mut tried = self.tried.lock().unwrap_or_else(|e| e.into_inner());
        tried.retain(|_, (_, since)| now.saturating_duration_since(*since) < Duration::from_secs(60));
        let mut keys = vec![];
        for (key, limit) in counts.into_iter().take(if local { 1 } else { 3 }) {
            let entry = tried.entry(key.clone()).or_insert((0, now));
            if entry.0 >= limit {
                // Refused by this count: taken off the narrower ones again, never put into the wider.
                keys.iter().for_each(|(counted, _): &(String, Instant)| {
                    tried.entry(counted.clone()).and_modify(|e| e.0 = e.0.saturating_sub(1));
                });
                // Nothing stays of a refused name: a flood of made-up ones must not fill the memory.
                tried.retain(|_, (count, _)| *count > 0);
                return Err(fail(StatusCode::TOO_MANY_REQUESTS, "Too many wrong attempts. Wait a minute"));
            }
            entry.0 += 1;
            keys.push((key, entry.1));
        }
        Ok(keys)
    }

    /// `begin`, as something that takes the attempt off again when it is dropped, unless it was
    /// marked `wrong`: also when the sign-in is given up half way (the 20 seconds of `login`).
    fn attempt(&self, name: &str, peer: &str, passed_on: bool) -> Result<Attempt<'_>, ApiError> {
        Ok(Attempt { signins: self, keys: self.begin(name, peer, passed_on, Instant::now())?, wrong: false })
    }

    /// The attempt was not a wrong guess: it does not count. Taken off only the count it was
    /// put into: one that answers late must not take an attempt off the minute that began since.
    fn succeeded(&self, keys: &[(String, Instant)]) {
        let mut tried = self.tried.lock().unwrap_or_else(|e| e.into_inner());
        for (key, since) in keys {
            if let Some(entry) = tried.get_mut(key).filter(|e| e.1 == *since) {
                entry.0 = entry.0.saturating_sub(1);
            }
        }
    }

    /// Whether a request from `peer` that came without a sign-in gets its line: with how many
    /// before it got none. Ten a minute per address are written.
    fn unsigned_written(&self, peer: &str, now: Instant) -> Option<u64> {
        let mut unsigned = self.unsigned.lock().unwrap_or_else(|e| e.into_inner());
        if unsigned.len() >= UNSIGNED_ADDRESSES {
            let unsaid: u64 = Self::forget_unsigned(&mut unsigned, now).iter().map(|(_, skipped)| skipped).sum();
            if unsaid > 0 {
                crate::warn!("requests of who is not signed in that got no line of their own peer=(many) count={unsaid}");
            }
        }
        // Still full of addresses of this minute: the ones not among them are counted as one.
        let peer = if unsigned.len() >= UNSIGNED_ADDRESSES && !unsigned.contains_key(peer) { "(others)" } else { peer };
        let entry = unsigned.entry(peer.to_string()).or_insert((now, 0, 0));
        if now.saturating_duration_since(entry.0) >= Duration::from_secs(60) {
            *entry = (now, 0, entry.2);
        }
        entry.1 += 1;
        if entry.1 > UNSIGNED_PER_MINUTE {
            entry.2 += 1;
            return None;
        }
        Some(std::mem::take(&mut entry.2))
    }

    fn forget_old(&self, now: Instant) {
        self.tried.lock().unwrap_or_else(|e| e.into_inner()).retain(|_, (_, since)| now.saturating_duration_since(*since) < Duration::from_secs(60));
        let mut unsigned = self.unsigned.lock().unwrap_or_else(|e| e.into_inner());
        Self::forget_unsigned(&mut unsigned, now).into_iter().for_each(|(peer, skipped)| crate::warn!("requests of who is not signed in that got no line of their own {} count={skipped}", crate::log::kv("peer", &peer)));
    }

    /// Drops the addresses whose minute is over and gives those that still had lines nobody
    /// was told of, with how many: said here, because the address may never ask again.
    fn forget_unsigned(unsigned: &mut HashMap<String, (Instant, u32, u64)>, now: Instant) -> Vec<(String, u64)> {
        let mut unsaid = vec![];
        unsigned.retain(|peer, (since, _, skipped)| {
            let keep = now.saturating_duration_since(*since) < Duration::from_secs(60);
            if !keep && *skipped > 0 {
                unsaid.push((peer.clone(), *skipped));
            }
            keep
        });
        unsaid
    }
}

/// The name in "DOMAIN\name", ".\name" and "name@domain": one account has one count of wrong
/// passwords, however it is written.
fn bare_name(typed: &str) -> &str {
    let name = typed.rsplit_once('\\').map_or(typed, |(_, name)| name);
    name.split_once('@').map_or(name, |(name, _)| name)
}

/// Whose login a typed name is: (the name to sign in with, whether it is a Windows account).
/// A backslash says Windows ("DOMAIN\name", ".\name"), but for `[basic]\name`, as Milestone itself
/// writes a basic user. "name@domain" is a Windows account too, unless Milestone has a basic user
/// of just that name (it takes an "@" in one, measured on 2026 R2): looked up with the service
/// account. Decided before anything is tried: one login tried the one way and then the other would
/// be two guesses, and could lock a Windows account.
async fn whose_login(app: &AppState, typed: &str) -> (String, bool) {
    const BASIC: &str = "[basic]\\";
    let typed = typed.trim();
    if let Some(name) = typed.get(..BASIC.len()).filter(|start| start.eq_ignore_ascii_case(BASIC)).and_then(|_| typed.get(BASIC.len()..)) {
        return (name.to_string(), false);
    }
    let windows = typed.contains('\\') || (typed.contains('@') && match app.conn.client() {
        Some(service) => !service.has_basic_user(typed).await.unwrap_or(false),
        None => true,
    });
    (typed.to_string(), windows)
}

/// One counted sign-in attempt, see `SignIns`.
struct Attempt<'a> {
    signins: &'a SignIns,
    keys: Vec<(String, Instant)>,
    /// Milestone said that the name or the password is wrong: this one stays counted.
    wrong: bool,
}

impl Drop for Attempt<'_> {
    fn drop(&mut self) {
        if !self.wrong {
            self.signins.succeeded(&self.keys);
        }
    }
}

/// The address a request came from, as the log and the counting of sign-ins name it.
fn peer_of(peer: &std::net::SocketAddr) -> String {
    peer.ip().to_canonical().to_string()
}

/// Whether a request carries what something that passes requests on adds to it. Behind such a
/// thing every visitor comes "from this computer"; one that adds none of these cannot be told apart.
fn passed_on(headers: &HeaderMap) -> bool {
    ["x-forwarded-for", "forwarded", "x-real-ip", "via", "x-forwarded-host"].iter().any(|name| headers.contains_key(*name))
}

/// A refusal of a login or of the first setup, after a pause that slows down guessing.
async fn refused_login<T>(status: StatusCode, sentence: impl Into<String>) -> Result<T, ApiError> {
    tokio::time::sleep(Duration::from_millis(700)).await;
    Err(fail(status, sentence))
}

/// `POST /api/setup`, once, while the service has no login of its own: takes the Milestone server
/// and the service account, checks it (a built-in administrator), stores it and connects. Nobody
/// is signed in by this: everyone signs in with their own account afterwards.
/// Anyone could point the service at a server of their own, so this is only taken from the
/// computer of the service, and only at an address of that computer itself: a page elsewhere whose
/// name is made to point here (DNS rebinding) comes from this computer too, but under its own name.
async fn setup(State(app): State<App>, axum::extract::ConnectInfo(peer): axum::extract::ConnectInfo<std::net::SocketAddr>, headers: HeaderMap, uri: axum::http::Uri, Json(mut req): Json<Login>) -> R {
    if stored(&app) {
        return Err(conflict("The service account is set up already. An administrator changes it under Configuration."));
    }
    let host = uri.authority().map(|a| a.as_str()).or_else(|| headers.get(header::HOST).and_then(|v| v.to_str().ok())).and_then(host_port);
    let here = host.is_some_and(|(name, _)| name == "localhost" || name.trim_matches(['[', ']']).parse::<std::net::IpAddr>().is_ok_and(|ip| ip.to_canonical().is_loopback()));
    // Something in front of the service that passes requests on makes every visitor come "from
    // this computer": what it adds to a request gives it away, and then nobody is taken.
    let forwarded = passed_on(&headers);
    if !peer.ip().to_canonical().is_loopback() || !here || forwarded {
        return Err(fail(StatusCode::FORBIDDEN, "The first setup chooses the Milestone server and the service account. Do it on the computer of the service, at https://localhost".to_string()));
    }
    if terms::owed(&app) {
        terms::fits(req.terms)?;
    }
    let username = req.username.trim().to_string();
    if req.server_url.trim().is_empty() {
        return Err(bad("Type the address of the management server"));
    }
    if username.is_empty() || req.password.is_empty() {
        return Err(bad("Type the user name and the password of the service account"));
    }
    login_fits(&username, &req.password)?;
    let (username, windows) = whose_login(&app, &username).await;
    let mut settings = ConnectionSettings { server_url: req.server_url.trim().trim_end_matches('/').to_string(), username, windows, password: Some(std::mem::take(&mut req.password)), accept_invalid_certificates: req.accept_invalid_certificates, ..Default::default() };
    let mut tried = app.signins.attempt(&settings.username, &peer_of(&peer), forwarded)?;
    let client = Milestone::new(&settings).map_err(|e| bad(e.message))?;
    let (name, sid) = match client.who_am_i().await {
        Ok(who) => who,
        Err(e) if e.bad_login => {
            tried.wrong = true;
            return refused_login(StatusCode::UNAUTHORIZED, e.message).await;
        }
        Err(e) => return Err(why_not(&settings.server_url)(e)),
    };
    drop(tried);
    kept_as(&mut settings, &name);
    if !client.is_administrator(&sid).await.map_err(why_not(&settings.server_url))? {
        app.store.audit(&name, "Setup refused", "The service account must be a member of the Administrators role", false);
        return refused_login(StatusCode::FORBIDDEN, NOT_AN_ADMINISTRATOR).await;
    }
    app.conn.connect(settings.clone()).await.map_err(why_not(&settings.server_url))?;
    app.store.save_connection(&settings).map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    if terms::owed(&app) {
        terms::accept(&app, &name)?;
    }
    app.store.audit(&name, "Settings", &format!("First setup: service account {} at {}", settings.username, settings.server_url), true);
    app.worker.trigger();
    Ok(Json(json!({ "ok": true, "warning": unencrypted(&settings.server_url) })))
}

/// A Windows service account is kept under the name Milestone gives it, `DOMAIN\name`: that says
/// by itself that it is one, where the "name@domain" that was typed does not.
fn kept_as(settings: &mut ConnectionSettings, name: &str) {
    if settings.is_windows() && name.contains('\\') {
        settings.username = name.to_string();
    }
}

/// What a login must fit into before it is sent on: nobody's name or password is longer.
fn login_fits(username: &str, password: &str) -> Result<(), ApiError> {
    if username.chars().count() > NAME_AT_MOST || username.chars().any(char::is_control) {
        return Err(bad(format!("A user name has at most {NAME_AT_MOST} characters and no line breaks")));
    }
    if password.len() > PASSWORD_AT_MOST {
        return Err(bad(format!("A password has at most {PASSWORD_AT_MOST} characters")));
    }
    Ok(())
}

/// The warning for a management server that is reached without encryption: the password of
/// the service account and of everyone who signs in goes to it as it is.
pub(crate) fn unencrypted(server_url: &str) -> Option<&'static str> {
    server_url.trim().to_ascii_lowercase().starts_with("http://").then(|| {
        crate::warn!("the management server is reached over http: passwords and tokens go to it unencrypted {}", crate::log::kv("milestone", server_url));
        "This address starts with http://: the passwords of the service account and of everyone who signs in go to the management server unencrypted. Use https:// where the server offers it."
    })
}

const NOT_AN_ADMINISTRATOR: &str = "This account is not a member of the Administrators role in Milestone. The service account must be one: work schedules, reports and the status are read and applied with it.";
const NO_CONFIGURATION: &str = "You cannot sign in here: your Milestone account may not read the configuration. It needs a role that allows Read under Management Server.";

/// Signs in with the user's own Milestone account, at the server of the service. Whoever may
/// read the configuration gets in: asked with the user's own token, a read of the roles, which
/// Milestone refuses to a user without "Management Server: Read" (measured on 2026 R2: an
/// operator gets 403, also for basic users and client profiles, while sites, recording servers
/// and hardware are listed to everyone). Whether it is a built-in administrator is asked once,
/// here. The login stays in the client of the session, in memory.
async fn login(State(app): State<App>, axum::extract::ConnectInfo(peer): axum::extract::ConnectInfo<std::net::SocketAddr>, headers: HeaderMap, Json(req): Json<Login>) -> Result<Response, ApiError> {
    // A management server that is out of breath answers nothing for a minute per request (seen
    // on 2026 R2 while its database connections were used up). Who signs in is told sooner.
    let set = std::sync::atomic::AtomicBool::new(false);
    let answer = match tokio::time::timeout(SIGN_IN_WITHIN, sign_in(app, req, peer_of(&peer), passed_on(&headers), &set)).await {
        Ok(answer) => answer,
        Err(_) => Err(fail(StatusCode::BAD_GATEWAY, format!("Milestone's management server did not answer within {} seconds. It may be busy: try again in a moment.", SIGN_IN_WITHIN.as_secs()))),
    };
    // The new password stands although the sign-in was refused: the page goes on with that one.
    answer.map_err(|mut e| {
        if set.load(std::sync::atomic::Ordering::Relaxed) {
            e.1["passwordSet"] = json!(true);
        }
        e
    })
}

const SIGN_IN_WITHIN: Duration = Duration::from_secs(20);

/// The answer of a sign-in that the page shows the fields of a new password for.
fn new_password_first(mut e: ApiError) -> ApiError {
    e.1["newPassword"] = json!(true);
    e
}

/// Sets the password of a basic user whom Milestone asked for a new one, with the service account:
/// Milestone gives the user no token to do it with (measured on 2026 R2). Only for who has just typed
/// the right old password.
async fn set_own_password(app: App, name: String, password: zeroize::Zeroizing<String>) -> Result<(), ApiError> {
    let service = app.conn.client().ok_or_else(|| fail(StatusCode::BAD_GATEWAY, "The service is not connected to Milestone, so the new password cannot be set here now"))?;
    // The service would go on with the old one and stand still.
    if service_login(&app).await.is(&name, "") {
        return Err(bad("This is the login of the service itself. Set its new password in a client of Milestone, then under Configuration."));
    }
    let (sid, enabled) = service.basic_user_named(&name).await?.ok_or_else(|| fail(StatusCode::NOT_FOUND, "This user is gone"))?;
    if !enabled {
        return Err(fail(StatusCode::FORBIDDEN, "This user is deactivated in Milestone"));
    }
    if let Err(e) = service.set_basic_user_password(&sid, &password).await {
        let e = e.into();
        note_refused(&app, &name, "Basic user updated", &name, &e);
        return Err(e);
    }
    // Milestone leaves the flag on when a password is set this way.
    let cleared = service.update_basic_user(&sid, &json!({ "forcePasswordChange": false })).await.map_err(ApiError::from);
    let said = if cleared.is_ok() { format!("{name}; new password at the next sign-in: on -> off (password changed)") } else { format!("{name} (password changed, but Milestone still asks for a new one)") };
    note(&app, &name, "Basic user updated", &said, &cleared);
    // No `invalidate`: a password and the wish for a new one are in nothing that is kept (2.9).
    cleared.map_err(|mut e| {
        e.1["error"] = json!(format!("The new password is set, but Milestone still asks for another one. {}", e.1["error"].as_str().unwrap_or_default()));
        e
    })
}

async fn sign_in(app: App, mut req: Login, peer: String, passed_on: bool, set: &std::sync::atomic::AtomicBool) -> Result<Response, ApiError> {
    let Some(server) = known_server(&app).filter(|_| stored(&app)) else {
        return Err(conflict("The service account is not set up yet. Open this page on the computer of the service itself, under localhost, and set it up there."));
    };
    let username = req.username.trim().to_string();
    if username.is_empty() || req.password.is_empty() {
        return Err(bad("Type the user name and the password"));
    }
    login_fits(&username, &req.password)?;
    login_fits(&username, &req.new_password)?;
    if req.new_password == req.password {
        return Err(new_password_first(bad("The new password must differ from the old one")));
    }
    let new_password = zeroize::Zeroizing::new(std::mem::take(&mut req.new_password));
    let mut settings = ConnectionSettings { username, password: Some(std::mem::take(&mut req.password)), ..server };
    // Counted first, then asked: see `SignIns`. A few at a time ask Milestone; the others wait their turn.
    let mut tried = app.signins.attempt(&settings.username, &peer, passed_on)?;
    let _one = app.signins.at_once.acquire().await.map_err(|_| fail(StatusCode::SERVICE_UNAVAILABLE, "The service is stopping"))?;
    (settings.username, settings.windows) = whose_login(&app, &settings.username).await;
    let mut client = Milestone::for_user(&settings).map_err(|e| bad(e.message))?;
    let mut who = client.who_am_i().await;
    // Milestone says this only to the right password, so whoever typed it may set the new one.
    if !new_password.is_empty() && matches!(&who, Err(e) if e.message == NEW_PASSWORD_FIRST) {
        // A task of its own: the time limit of a sign-in must not end it between its two requests.
        crate::log::spawn(set_own_password(app.clone(), settings.username.clone(), new_password.clone()))
            .await
            .unwrap_or_else(|_| Err(fail(StatusCode::INTERNAL_SERVER_ERROR, "The new password was not set. The log of the service says more.")))
            .map_err(new_password_first)?;
        set.store(true, std::sync::atomic::Ordering::Relaxed);
        zeroize::Zeroize::zeroize(&mut settings.password);
        settings.password = Some(new_password.to_string());
        client = Milestone::for_user(&settings).map_err(|e| bad(e.message))?;
        who = client.who_am_i().await;
    }
    let (name, sid) = match who {
        Ok(who) => who,
        // The password was right: no guess, and the page asks for the new one.
        Err(e) if e.message == NEW_PASSWORD_FIRST => {
            app.store.audit(&settings.username, "Sign-in refused", "Has to set a new password first", false);
            return refused_login(StatusCode::FORBIDDEN, e.message).await.map_err(new_password_first);
        }
        Err(e) if e.bad_login => {
            // The name as it was typed is not written: a password typed into the wrong field would be.
            tried.wrong = true;
            crate::warn!("sign-in refused {} {}", crate::log::kv("reason", &e.message.to_lowercase()), crate::log::kv("user", if known_name(&app, &settings.username).await { &settings.username } else { "(not a name the service knows)" }));
            return refused_login(StatusCode::UNAUTHORIZED, e.message).await;
        }
        // Windows took the password, or was never asked: no guess, and no faster to answer than one.
        Err(e) if e.status == Some(403) && settings.is_windows() => {
            if e.message == windows_login::NO_ROLE {
                app.store.audit(&settings.username, "Sign-in refused", "The Windows account has no role in Milestone", false);
            }
            return refused_login(StatusCode::FORBIDDEN, e.message).await;
        }
        // Milestone not answering is no guess at a password: `tried` takes itself off.
        Err(e) => return Err(no_milestone(&settings.server_url)(e)),
    };
    // The password was right: whatever comes now, this was no wrong attempt.
    drop(tried);
    client.signed_in_as(&name);
    let server = settings.server_url.clone();
    zeroize::Zeroize::zeroize(&mut { settings }.password);
    begin_session(&app, client, name, sid, &server, req.remember).await
}

/// What every sign-in ends with, once Milestone said who it is, whichever way: the user may read
/// the configuration, is a built-in administrator or not, and gets a session. The answer carries
/// its cookie. `server`: the management server that was asked.
async fn begin_session(app: &App, client: Milestone, name: String, sid: String, server: &str, remember: bool) -> Result<Response, ApiError> {
    match client.roles().await {
        Ok(_) => {}
        Err(e) if matches!(e.status, Some(401 | 403)) => {
            app.store.audit(&name, "Sign-in refused", "May not read the configuration of Milestone", false);
            return refused_login(StatusCode::FORBIDDEN, NO_CONFIGURATION).await;
        }
        Err(e) => return Err(no_milestone(server)(e)),
    }
    let admin = client.is_administrator(&sid).await.map_err(no_milestone(server))?;
    let external = client.is_external();

    let token = format!("{}{}{}", RUN.as_str(), Uuid::new_v4().simple(), Uuid::new_v4().simple());
    let me = Me::new(name.clone(), sid, admin, Arc::new(client));
    {
        let mut sessions = app.sessions.lock().unwrap_or_else(|e| e.into_inner());
        // Another server was set meanwhile (`put_connection`, which ends every session after it):
        // what the server before said about this user counts for nothing there.
        if !known_server(app).is_some_and(|k| k.server_url.eq_ignore_ascii_case(server)) {
            return Err(conflict("The service was connected to another management server meanwhile. Sign in again."));
        }
        // Remembered sessions live long: one user has only so many, the one used longest ago goes.
        let mut own: Vec<(String, Instant)> = sessions.iter().filter(|(_, s)| s.me.user.eq_ignore_ascii_case(&name)).map(|(t, s)| (t.clone(), s.until - if s.remember { REMEMBERED_FOR } else { SESSION_FOR })).collect();
        own.sort_by_key(|(_, used)| *used);
        let over = (own.len() + 1).saturating_sub(SESSIONS_PER_USER);
        own.iter().take(over).for_each(|(t, _)| {
            sessions.remove(t);
            crate::info!("session ended {} reason=\"the user has too many sessions: the one used longest ago went\"", crate::log::kv("user", &name));
        });
        sessions.insert(token.clone(), Session::new(me.clone(), remember));
    }
    let may = me.may().await;
    let detail = [if external { "Through an external identity provider" } else { "" }, if admin { "" } else { "Not an administrator: Milestone decides what this login may see and change" }];
    app.store.audit(&name, "Signed in", &detail.into_iter().filter(|d| !d.is_empty()).collect::<Vec<_>>().join(". "), true);
    Ok(([(header::SET_COOKIE, session_cookie(app, &token, remember))], Json(json!({ "user": name, "admin": admin, "may": may, "reason": reasons::asked(app, &me), "assistant": assistants::may_use(app, &me), "tour": tour_owed(app) }))).into_response())
}

/// The setting that says the first-start tour was shown: when and to whom.
const TOUR_SHOWN: &str = "tourShown";

/// Whether this installation has never shown its first-start tour.
fn tour_owed(app: &AppState) -> bool {
    app.store.setting(TOUR_SHOWN).is_none()
}

/// `POST /api/tour/shown`: the page is about to show the first-start tour. Owner's decision: it is
/// shown once per installation, to the first who signs in, whoever that is (an operator too), and
/// counts as seen when it is shown. The one caller that writes the setting gets `show: true`;
/// everybody after (another tab, another user at the same moment) gets false and shows nothing.
/// It marks a flag and hands out nothing, so every signed-in user may call it. No Activity entry:
/// it changes nothing of Milestone or of the service's data that anybody works with; the log line
/// says who saw it.
async fn tour_shown(State(app): State<App>, Extension(Who(who)): Extension<Who>) -> R {
    let value = json!({ "time": Local::now().to_rfc3339(), "user": who }).to_string();
    let first = app.store.try_claim_setting(TOUR_SHOWN, &value).map_err(|said| fail(StatusCode::INTERNAL_SERVER_ERROR, said))?;
    if first {
        crate::info!("first-start tour shown {}", crate::log::kv("user", &who));
    }
    Ok(Json(json!({ "show": first })))
}

async fn logout(State(app): State<App>, headers: HeaderMap) -> Response {
    if let Some(token) = cookie(&headers) {
        let gone = app.sessions.lock().unwrap_or_else(|e| e.into_inner()).remove(&token);
        if let Some(session) = gone {
            app.store.audit(&session.me.user, "Signed out", "", true);
            crate::assistant::proposals::forget(session.me.sid());
        }
    }
    ([(header::SET_COOKIE, format!("{}=; Path=/; HttpOnly; SameSite=Strict; Max-Age=0{}", cookie_name(app.secure), if app.secure { "; Secure" } else { "" }))], Json(json!({ "ok": true }))).into_response()
}

// ---------- status and connection

/// How the service and its connection are. What is about the service's own work (its last
/// error, when the work schedules were applied and change next) is for administrators.
async fn status(State(app): State<App>, Extension(me): Extension<Me>) -> Json<Value> {
    let mut all = status_of(&app);
    if !me.admin {
        for own in ["lastError", "lastReconcile", "nextScheduledChange", "stored", "portMissed"] {
            all[own] = Value::Null;
        }
    }
    Json(all)
}

fn status_of(app: &AppState) -> Value {
    let state = app.conn.state();
    json!({
        "connected": app.conn.connected(),
        "server": state.server,
        "version": state.version,
        "lastError": state.last_error,
        // Milestone does not answer and is left alone for this many seconds (the breaker).
        "milestoneWait": app.conn.client().and_then(|c| c.breaker().wait()),
        "stored": stored(app),
        // Why the page is not on the port that was set, as a sentence.
        "portMissed": app.place.port.missed(),
        // Another number: a page reads its data again (the shifts, a write through the service, what Milestone announced, our own things).
        "changes": crate::sync::CHANGES.load(std::sync::atomic::Ordering::Relaxed) + app.conn.changes() + app.store.changes(),
        "lastReconcile": app.worker.last_run.read().unwrap_or_else(|e| e.into_inner()).map(|t| t.naive_local().format("%Y-%m-%dT%H:%M:%S").to_string()),
        "nextScheduledChange": app.worker.next_change.read().unwrap_or_else(|e| e.into_inner()).map(|t| t.format("%Y-%m-%dT%H:%M:%S").to_string()),
        "now": now().format("%Y-%m-%dT%H:%M:%S").to_string(),
    })
}

/// The login of the service, for the Configuration page (administrators only, as all of it).
async fn get_connection(State(app): State<App>) -> Json<Value> {
    let mut cs = app.conn.settings().or_else(|| app.store.connection()).unwrap_or_default();
    cs.password = None; // never leaves the service
    Json(json!({ "settings": cs, "stored": stored(&app) }))
}

/// Changes the login of the service. Tries the settings and keeps them only when the server
/// answers and the account is a built-in administrator, so a typing mistake cannot cut the
/// service off. An empty password means the one that is kept. Another server ends every session:
/// their logins belong to the server before.
async fn put_connection(State(app): State<App>, Extension(Who(who)): Extension<Who>, Json(mut cs): Json<ConnectionSettings>) -> R {
    cs.server_url = cs.server_url.trim().trim_end_matches('/').to_string();
    cs.username = cs.username.trim().to_string();
    cs.reconcile_interval_seconds = cs.reconcile_interval_seconds.clamp(10, 3600);
    if cs.server_url.is_empty() || cs.username.is_empty() {
        return Err(bad("The server address and the user name are needed"));
    }
    let known = known_server(&app);
    // The name that is kept is one the service signs in with: it stays what it is.
    if !known.as_ref().is_some_and(|k| k.username.eq_ignore_ascii_case(&cs.username)) {
        (cs.username, cs.windows) = whose_login(&app, &cs.username).await;
    }
    if cs.password.as_deref().unwrap_or("").is_empty() {
        // The kept password only ever goes to the server and the user it was kept for.
        let same = known.as_ref().is_some_and(|k| k.server_url.eq_ignore_ascii_case(&cs.server_url) && k.username.eq_ignore_ascii_case(&cs.username));
        if !same {
            return Err(bad("Type the password: the server or the user is another one"));
        }
        cs.password = app.conn.settings().filter(|c| c.username.eq_ignore_ascii_case(&cs.username)).and_then(|c| c.password).or_else(|| app.store.connection().and_then(|c| c.password));
    }
    if cs.password.is_none() {
        return Err(bad("Type the password"));
    }
    let client = Milestone::new(&cs).map_err(|e| bad(e.message))?;
    let checked = async {
        let (name, sid) = client.who_am_i().await?;
        Ok::<_, MsError>((name, client.is_administrator(&sid).await?))
    };
    match checked.await {
        Ok((name, true)) => kept_as(&mut cs, &name),
        Ok((_, false)) => {
            app.store.audit(&who, "Settings", &format!("Connection to {} as {} refused: not a member of the Administrators role", cs.server_url, cs.username), false);
            return Err(bad(NOT_AN_ADMINISTRATOR));
        }
        Err(e) => {
            note_refused(&app, &who, "Settings", &format!("Connection to {} as {} failed", cs.server_url, cs.username), &e.message);
            if e.bad_login {
                return Err(bad(e.message));
            }
            return Err(why_not(&cs.server_url)(e));
        }
    }
    let moved = known_server(&app).is_some_and(|k| !k.server_url.eq_ignore_ascii_case(&cs.server_url));
    app.conn.connect(cs.clone()).await.map_err(why_not(&cs.server_url))?;
    app.mip.connection_changed();
    // The service is at the new server from here on, also when the settings cannot be kept.
    if moved {
        app.external.forget();
        app.sessions.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }
    app.store.save_connection(&cs).map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    app.store.audit(&who, "Settings", &format!("Connection set to {} as {}{}", cs.server_url, cs.username, if moved { ". Another server: everyone has to sign in again" } else { "" }), true);
    app.worker.trigger();
    Ok(Json(json!({ "ok": true, "signedOut": moved, "warning": unencrypted(&cs.server_url) })))
}


// ---------- everything the page shows, in one answer

/// What this service keeps itself: answers also while Milestone is away. User groups and work
/// schedules are OpenXClient's own and for administrators; everyone else gets them empty, in
/// the same shape, so that the pages of Milestone's own things work as they are.
fn local_data(app: &AppState, admin: bool) -> Value {
    let time = now().format("%Y-%m-%dT%H:%M:%S").to_string();
    if !admin {
        return json!({ "groups": [], "now": time, "work": { "schedules": [], "onDuty": {}, "controlled": [], "locked": [], "nextChange": null } });
    }
    json!({ "groups": app.store.groups(), "now": time, "work": work_view(app) })
}

/// What Milestone does not let somebody read who is no administrator is an empty list for them,
/// not a failure of the page: every other failure, and every failure of an administrator, is told.
fn as_far_as_shown<T: Default>(admin: bool, read: Result<T, MsError>) -> Result<T, MsError> {
    match read {
        Err(e) if !admin && e.status == Some(403) => Ok(T::default()),
        other => other,
    }
}

/// Users, roles and who is in which role, read with the login of who asks (and kept for that
/// session), with what the service keeps itself. So nobody gets more than Milestone shows them:
/// who may not read users or roles there gets the same shape with nothing in it.
async fn data(State(app): State<App>, Extension(me): Extension<Me>, Query(q): Query<HashMap<String, String>>) -> R {
    if q.contains_key("refresh") {
        // It throws away what was read for everyone: not something one page does all the time.
        // Asked for more often than that it is no failure: the answer is what there is, and the
        // page saves and deletes on (every saved user or role asks for this).
        if asked_once_more(&me.user, "refresh", REFRESHES_A_MINUTE, Instant::now()) {
            app.conn.invalidate();
            me.sees(&app, true).await;
        }
    }
    let (users, roles, memberships) = (as_far_as_shown(me.admin, me.users(&app).await)?, as_far_as_shown(me.admin, me.roles(&app).await)?, as_far_as_shown(me.admin, me.memberships(&app).await)?);
    // Read last: Milestone may take its time, and a change of our own things made meanwhile is in.
    let mut all = local_data(&app, me.admin);
    all["access"] = json!(warnings::access(&memberships, &warnings::dismissed(&app)));
    all["users"] = json!(users);
    all["roles"] = json!(roles);
    all["memberships"] = json!(memberships);
    // The basic users that cannot sign in now (capitals), asked fresh: shifts change it all the time.
    all["disabled"] = json!(as_far_as_shown(me.admin, me.client.basic_user_states().await)?.into_iter().filter(|(_, (_, on))| !on).map(|(sid, _)| sid).collect::<Vec<_>>());
    Ok(Json(all))
}

/// How often in a minute one user's `data?refresh` throws away what was read.
const REFRESHES_A_MINUTE: u32 = 30;

// ---------- basic users

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct BasicUser {
    name: String,
    description: String,
    password: Option<String>,
    /// Whether Milestone asks for a new password before the next sign-in; left as it is when nothing is said.
    must_change: Option<bool>,
}

/// The name somebody gave to `what`, trimmed: something, on one line, and no longer than `most`.
pub(crate) fn name_of(asked: Option<&str>, what: &str, most: usize) -> Result<String, ApiError> {
    let name = asked.unwrap_or("").trim();
    if name.is_empty() || name.chars().count() > most || name.chars().any(char::is_control) {
        return Err(bad(format!("{what} needs a name of up to {most} characters.")));
    }
    Ok(name.to_string())
}

/// The login of the service, as it is found again among the users of Milestone: by the name the
/// connection keeps and by the SID the service's own token names (empty while it has none).
pub(crate) struct ServiceLogin {
    name: String,
    sid: String,
}

impl ServiceLogin {
    /// `name`: of a basic user, or as a role lists its member (`[BASIC]\name`, `DOMAIN\name`). Either
    /// one that fits says yes: a Windows account is kept under a name Milestone may write differently.
    pub(crate) fn is(&self, name: &str, sid: &str) -> bool {
        const BASIC: &str = "[basic]\\";
        let name = name.trim();
        let name = name.get(..BASIC.len()).filter(|start| start.eq_ignore_ascii_case(BASIC)).and_then(|_| name.get(BASIC.len()..)).unwrap_or(name);
        (!name.is_empty() && self.name.eq_ignore_ascii_case(name)) || (!sid.trim().is_empty() && self.sid.eq_ignore_ascii_case(sid.trim()))
    }
}

/// Who the service itself is at Milestone. The one way to recognise its login before a write that
/// would lock it out.
pub(crate) async fn service_login(app: &AppState) -> ServiceLogin {
    let name = app.conn.settings().map(|s| s.username.trim().to_string()).unwrap_or_default();
    let sid = match app.conn.client() {
        Some(service) => service.token(false).await.ok().and_then(|token| crate::milestone::claims_of(&token)["sub"].as_str().map(str::to_string)).unwrap_or_default(),
        None => String::new(),
    };
    ServiceLogin { name, sid }
}

/// The name of a basic user for Activity, where the id says nothing to who reads it later.
async fn basic_user_name(me: &Me, sid: &str) -> String {
    me.client.item("basicUsers", &sid.to_lowercase()).await.ok().and_then(|u| u["name"].as_str().map(str::to_string)).unwrap_or_else(|| sid.to_string())
}

async fn create_basic_user(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Json(req): Json<BasicUser>) -> R {
    let name = name_of(Some(&req.name), "A basic user", NAME_AT_MOST)?;
    let password = req.password.filter(|p| !p.is_empty()).ok_or_else(|| bad("Password is required"))?;
    let user = match me.client.create_basic_user(&name, &req.description, &password, req.must_change == Some(true)).await {
        Ok(user) => user,
        Err(e) => {
            // Milestone's own words for it are a line of a protocol; the dialog gets a sentence like for groups and roles.
            let taken = e.status == Some(400) && e.message.to_lowercase().contains("already exists");
            let e = if taken { conflict(format!("A basic user named '{name}' already exists")) } else { e.into() };
            note_refused(&app, &who, "Basic user created", &name, &e);
            return Err(e);
        }
    };
    let must = if req.must_change == Some(true) { "; new password at the next sign-in: on" } else { "" };
    app.store.audit(&who, "Basic user created", &format!("{}{must}", user.display_name), true);
    app.conn.invalidate();
    Ok(Json(json!(user)))
}

async fn get_basic_user(Extension(me): Extension<Me>, Path(sid): Path<String>) -> R {
    let sid = user_id(&sid)?;
    let (_, description, must_change) = me.client.basic_user(&sid).await.map_err(gone("This user"))?;
    Ok(Json(json!({ "description": description, "mustChange": must_change })))
}

async fn update_basic_user(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Path(sid): Path<String>, Json(req): Json<BasicUser>) -> R {
    let sid = user_id(&sid)?;
    let client = me.client.clone();
    let password = req.password.filter(|p| !p.is_empty());
    let (name, must_before) = match client.basic_user(&sid).await {
        Ok((name, _, must)) if !name.is_empty() => (name, must),
        // Without the name nobody can say whether it is the login of the service: neither the flag nor a password is set then.
        Err(e) if req.must_change == Some(true) || password.is_some() => return Err(gone("This user")(e)),
        _ if req.must_change == Some(true) || password.is_some() => return Err(bad("Milestone did not say who this user is, so nothing was changed.")),
        _ => (sid.clone(), false),
    };
    let service = service_login(&app).await;
    // The service would go on with the old password and stand still.
    if password.is_some() && service.is(&name, &sid) {
        let e = bad("This is the login of the service itself. Change its password in Management Client, then enter it under Configuration.");
        note_refused(&app, &who, "Basic user updated", &name, &e);
        return Err(e);
    }
    let mut changes = json!({ "description": req.description });
    let mut flag = String::new();
    if let Some(must) = req.must_change {
        // With the flag on Milestone gives no token: the service would stand still, and whoever asks would be out.
        if must && service.is(&name, &sid) {
            return Err(bad("This is the login of the service itself. If it had to set a new password, OpenXClient could no longer work."));
        }
        if must && name.eq_ignore_ascii_case(&who) {
            return Err(bad("You cannot ask this of the user you are signed in with. Type a new password instead."));
        }
        changes["forcePasswordChange"] = json!(must);
        if must != must_before {
            let word = |on| if on { "on" } else { "off" };
            flag = format!("; new password at the next sign-in: {} -> {}", word(must_before), word(must));
        }
    }
    // Two requests: Activity says how far it got, also when the second one failed.
    let described = client.update_basic_user(&sid, &changes).await;
    let changed = match (&described, &password) {
        (Ok(()), Some(p)) => Some(client.set_basic_user_password(&sid, p).await),
        _ => None,
    };
    let said = match (&described, &changed) {
        (Err(_), _) => if password.is_some() { " (nothing changed, the password neither)" } else { "" },
        (Ok(()), Some(Err(_))) => " (description saved, the password was not changed)",
        (Ok(()), Some(Ok(()))) => " (password changed)",
        (Ok(()), None) => "",
    };
    let result = described.and_then(|()| changed.unwrap_or(Ok(()))).map_err(gone("This user"));
    note(&app, &who, "Basic user updated", &format!("{name}{flag}{said}"), &result);
    app.conn.invalidate();
    result?;
    done()
}

#[derive(Deserialize)]
struct Enabled {
    enabled: bool,
}

/// Lets a basic user log in to Milestone, or locks it out, by hand. Not for users on a work
/// schedule (their shifts decide), and never for the login of the service or of whoever asks.
async fn set_basic_user_enabled(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Path(sid): Path<String>, Json(req): Json<Enabled>) -> R {
    let client = me.client.clone();
    let sid = user_id(&sid)?.to_uppercase();
    let states = client.basic_user_states().await?;
    let Some((name, _)) = states.get(&sid) else { return Err(not_found("This user")) };
    let duty = crate::shifts::duty(&app.store.work_schedules(), &app.store.groups(), now());
    if duty.controlled.contains_key(&sid) && !administrators(&app).await.contains(&sid) {
        return Err(conflict(format!("{name} is on a work schedule: its shifts decide when it can log in. Take it off the work schedule first.")));
    }
    if !req.enabled {
        if service_login(&app).await.is(name, &sid) {
            return Err(bad("This is the login of the service itself. Deactivated, OpenXClient could no longer work."));
        }
        if name.eq_ignore_ascii_case(&who) {
            return Err(bad("You cannot deactivate the user you are signed in with."));
        }
    }
    let result = client.set_basic_user_enabled(&sid, req.enabled).await.map_err(gone("This user"));
    note(&app, &who, if req.enabled { "User activated" } else { "User deactivated" }, &format!("{name}: by hand"), &result);
    result?;
    done()
}

/// A kind of item of Milestone that is changed here in the same way: its own properties with
/// `PUT /api/<kind>/{id}` and the parts Management Client has on its tabs with `PUT /api/<kind>/{id}/{part}`.
struct Kind {
    /// The resource of the configuration API, and the word for it in a sentence.
    resource: &'static str,
    word: &'static str,
    /// "This camera", for the sentence that it no longer exists.
    this: &'static str,
    audit: &'static str,
    text: &'static [&'static str],
    switch: &'static [&'static str],
    /// Numbers with the least and the largest value, and whether only whole numbers are taken.
    number: &'static [(&'static str, f64, f64, bool)],
    parts: &'static [&'static str],
}

/// A camera: the name, whether it is on, where it is and how it records.
const CAMERA: Kind = Kind {
    resource: "cameras",
    word: "camera",
    this: "This camera",
    audit: "Camera changed",
    text: &["name", "shortName", "description", "gisPoint"],
    switch: &["enabled", "recordingEnabled", "recordOnRelatedDevices", "prebufferEnabled", "manualRecordingTimeoutEnabled", "edgeStorageEnabled"],
    // Not taken: the recording frame rate, key frames only and where the pre-buffer is kept, which no page offers (9).
    number: &[("prebufferSeconds", 0.0, 3600.0, true), ("manualRecordingTimeoutMinutes", 1.0, 1440.0, true),
        // Fractions of a whole turn, not degrees (6.19).
        ("coverageDirection", -1.0, 1.0, false), ("coverageFieldOfView", 0.0, 1.0, false), ("coverageDepth", 0.0, 100_000.0, false)],
    parts: &["settings", "clientSettings", "hardwareDeviceEvents", "motionDetections", "privacyProtections"],
};

/// What Activity calls a change of a device of any kind made where all kinds are treated alike.
const DEVICE_CHANGED: &str = "Device changed";
/// A camera among the devices of a hardware (its wizard, several switched at once): only its name
/// and whether it is on. The rest goes through `CAMERA`.
const CAMERA_AS_DEVICE: Kind = Kind { resource: "cameras", word: "camera", this: "This camera", audit: DEVICE_CHANGED, text: &["name"], switch: &["enabled"], number: &[], parts: &[] };
// The other kinds of devices (measured on 2026 R2 with "?definitions": the three that record have the
// same properties, inputs and outputs the rest of them). Not here: coverage and icon, which no page
// shows, the edge storage, and the failover setting (`servers::device_failover`).
const DEVICE_TEXT: &[&str] = &["name", "shortName", "description"];
/// Those that stand on a geographic map (`maps::PLACED`) have their position too.
const PLACED_TEXT: &[&str] = &["name", "shortName", "description", "gisPoint"];
const RECORDING_SWITCH: &[&str] = &["enabled", "recordingEnabled", "prebufferEnabled", "manualRecordingTimeoutEnabled"];
const RECORDING_NUMBER: &[(&str, f64, f64, bool)] = &[("prebufferSeconds", 0.0, 3600.0, true), ("manualRecordingTimeoutMinutes", 1.0, 1440.0, true)];
const RECORDING_PARTS: &[&str] = &["settings", "clientSettings", "hardwareDeviceEvents"];
const MICROPHONE: Kind = Kind { resource: "microphones", word: "microphone", this: "This microphone", audit: DEVICE_CHANGED, text: PLACED_TEXT, switch: RECORDING_SWITCH, number: RECORDING_NUMBER, parts: RECORDING_PARTS };
const SPEAKER: Kind = Kind { resource: "speakers", word: "speaker", this: "This speaker", audit: DEVICE_CHANGED, text: PLACED_TEXT, switch: RECORDING_SWITCH, number: RECORDING_NUMBER, parts: RECORDING_PARTS };
const METADATA: Kind = Kind { resource: "metadata", word: "metadata device", this: "This metadata device", audit: DEVICE_CHANGED, text: DEVICE_TEXT, switch: RECORDING_SWITCH, number: RECORDING_NUMBER, parts: RECORDING_PARTS };
const INPUT: Kind = Kind { resource: "inputEvents", word: "input", this: "This input", audit: DEVICE_CHANGED, text: PLACED_TEXT, switch: &["enabled"], number: &[], parts: &["settings", "hardwareDeviceEvents"] };
const OUTPUT: Kind = Kind { resource: "outputs", word: "output", this: "This output", audit: DEVICE_CHANGED, text: PLACED_TEXT, switch: &["enabled"], number: &[], parts: &["settings", "hardwareDeviceEvents"] };

/// A hardware: the name, whether it is on, and where and as whom the recording server reaches it.
/// Never the password. The parts are called as Milestone calls them (measured on 2026 R2).
const HARDWARE: Kind = Kind {
    resource: "hardware",
    word: "hardware",
    this: "This hardware",
    audit: "Hardware changed",
    text: &["name", "description", "address", "userName"],
    switch: &["enabled"],
    number: &[],
    parts: &["hardwareDriverSettings", "hardwarePtzSettings", "hardwareDeviceEvents"],
};

/// A recording server: its name, whether it stops when a storage is missing, its public address
/// and the address multicast goes out from. Its failover and multicast settings are parts whose
/// id is its own (measured on 2026 R2). Never whether it is enabled: that is left to Management Client.
const RECORDER: Kind = Kind {
    resource: "recordingServers",
    word: "recording server",
    this: "This recording server",
    audit: "Recording server changed",
    text: &["name", "description", "publicWebserverHostName", "multicastServerAddress"],
    switch: &["publicAccessEnabled", "shutdownOnStorageFailure"],
    number: &[("publicWebserverPort", 0.0, 65535.0, true)],
    parts: &["recordingServerFailovers", "recordingServerMulticasts"],
};

/// The site of the management server: its name only. Milestone lets its description be changed too (2026 R2), but the
/// Management Client shows no such field, so it is left alone (owner's decision, 2026-12-18).
const SITE: Kind = Kind {
    resource: "sites",
    word: "site",
    this: "This site",
    audit: "Site changed",
    text: &["name"],
    switch: &[],
    number: &[],
    parts: &[],
};

/// A failover server: as a recording server, with the port failover servers talk on and where its database is.
const FAILOVER: Kind = Kind {
    resource: "failoverRecorders",
    word: "failover server",
    this: "This failover server",
    audit: "Failover server changed",
    text: &["name", "description", "databasePath", "publicWebserverHostName", "multicastServerAddress"],
    switch: &["enabled", "publicAccessEnabled"],
    number: &[("udpPort", 1.0, 65535.0, true), ("publicWebserverPort", 0.0, 65535.0, true)],
    parts: &[],
};

const FAILOVER_GROUP: Kind = Kind { resource: "failoverGroups", word: "failover group", this: "This failover group", audit: "Failover group changed", text: &["name", "description"], switch: &[], number: &[], parts: &[] };

/// A storage of a recording server: the size in megabytes and the retention in minutes, as
/// Milestone keeps them. Less of either deletes recordings: `servers::update_storage` asks first.
const STORAGE: Kind = Kind {
    resource: "storages",
    word: "storage",
    this: "This storage",
    audit: "Storage changed",
    text: &["name", "description"],
    switch: &["signing"],
    number: &[("maxSize", 1.0, 1_099_511_627_776.0, true), ("retainMinutes", 1.0, 525_600_000.0, true)],
    parts: &[],
};

/// An archive of a storage. Its size, retention and the rest go through `archives::update`, which asks first.
const ARCHIVE: Kind = Kind {
    resource: "archiveStorages",
    word: "archive",
    this: "This archive",
    audit: "Archive changed",
    text: &["name", "description"],
    switch: &["framerateReductionEnabled"],
    number: &[("maxSize", 1.0, 1_099_511_627_776.0, true), ("retainMinutes", 1.0, 525_600_000.0, true), ("targetFramerate", 0.00028, 100.0, false)],
    parts: &[],
};

impl Kind {
    /// The item in Activity: "Device changed" says of which kind the device is.
    fn named(&self, name: &str) -> String {
        if self.audit == DEVICE_CHANGED { format!("{name} ({})", self.word) } else { name.to_string() }
    }
}

/// "POINT EMPTY" or "POINT (longitude latitude)", as Milestone keeps where a camera is.
fn gis_point(text: &str) -> Option<String> {
    if text.is_empty() || text.eq_ignore_ascii_case("POINT EMPTY") {
        return Some("POINT EMPTY".into());
    }
    let inner = text.strip_prefix("POINT")?.trim().strip_prefix('(')?.strip_suffix(')')?;
    let numbers: Vec<f64> = inner.split_whitespace().map(|n| n.parse::<f64>().ok().filter(|n| n.is_finite())).collect::<Option<_>>()?;
    match numbers[..] {
        [lon, lat] | [lon, lat, _] if (-180.0..=180.0).contains(&lon) && (-90.0..=90.0).contains(&lat) => Some(format!("POINT ({})", inner.split_whitespace().collect::<Vec<_>>().join(" "))),
        _ => None,
    }
}

/// The address of a hardware: http or https, a host, perhaps a port, nothing else. With the "/"
/// at the end Milestone writes itself.
fn device_address(text: &str) -> Option<String> {
    let url = reqwest::Url::parse(text).ok()?;
    let plain = matches!(url.scheme(), "http" | "https") && url.host_str().is_some() && url.username().is_empty() && url.password().is_none() && url.path() == "/" && url.query().is_none() && url.fragment().is_none();
    plain.then(|| url.to_string())
}

/// The properties of `asked` that may be changed, checked. Anything else in it is an error, not ignored.
fn item_changes(kind: &Kind, asked: &Value) -> Result<serde_json::Map<String, Value>, String> {
    let asked = asked.as_object().ok_or("The changes must be an object")?;
    let mut out = serde_json::Map::new();
    for (key, value) in asked {
        let key = key.as_str();
        if kind.text.contains(&key) {
            let text = value.as_str().ok_or(format!("{} must be a text", label(key)))?.trim();
            // Milestone cuts a longer name off without a word (measured on 2026 R2).
            if key == "name" && text.chars().count() > NAME_AT_MOST {
                return Err(format!("A name can have at most {NAME_AT_MOST} characters"));
            }
            if text.chars().count() > 400 {
                return Err(format!("{} is too long", label(key)));
            }
            if key != "description" && text.chars().any(char::is_control) {
                return Err(format!("{} cannot have line breaks or other control characters", label(key)));
            }
            let text = match key {
                "name" if text.is_empty() => return Err(format!("A {} needs a name", kind.word)),
                "userName" if text.is_empty() => return Err("The user name cannot be empty".into()),
                "gisPoint" => gis_point(text).ok_or("The position must be written as POINT (longitude latitude), or POINT EMPTY for none")?,
                "address" => device_address(text).ok_or("The address must look like http://192.0.2.5/ or https://camera:8443/")?,
                _ => text.to_string(),
            };
            out.insert(key.into(), json!(text));
        } else if kind.switch.contains(&key) {
            out.insert(key.into(), json!(value.as_bool().ok_or(format!("{} must be true or false", label(key)))?));
        } else if let Some((_, low, high, whole)) = kind.number.iter().find(|(k, ..)| *k == key) {
            let n = value.as_f64().ok_or(format!("{} must be a number", label(key)))?;
            if n < *low || n > *high {
                return Err(format!("{} must be between {low} and {high}", label(key)));
            }
            // Not rounded: 3.7 seconds saved as 4 would be another value than the one that was typed.
            if *whole && n.fract() != 0.0 {
                return Err(format!("{} must be a whole number", label(key)));
            }
            out.insert(key.into(), if *whole { json!(n as i64) } else { json!(n) });
        } else {
            return Err(format!("{key} cannot be changed here"));
        }
    }
    Ok(out)
}

/// A property as a sentence names it: "prebufferSeconds" is "Pre-buffer seconds".
fn label(key: &str) -> String {
    let mut out = String::new();
    for c in key.replace("prebuffer", "pre-buffer").replace("Framerate", "FrameRate").replace("gisPoint", "position").chars() {
        if c.is_ascii_uppercase() {
            out.push(' ');
        }
        out.push(if out.is_empty() { c.to_ascii_uppercase() } else { c.to_ascii_lowercase() });
    }
    out
}

/// The values the route of a device would take of `asked`, or why it would refuse them: for what the assistant
/// proposes, so that its card says so before anything is sent. `kind` as `/api/devices/{kind}` names it.
pub(crate) fn values_taken(kind: &str, asked: &Value) -> Result<serde_json::Map<String, Value>, String> {
    let kind = if kind == "cameras" { &CAMERA } else { devadmin::edited(kind).map_err(|e| e.why())? };
    item_changes(kind, asked)
}

fn item_id(kind: &Kind, id: &str) -> Result<String, ApiError> {
    devadmin::guid(id, kind.this)
}

/// A value Milestone refused is said as a sentence; the request it was is in the service log.
fn refused(e: MsError) -> ApiError {
    match e.refusal() {
        Some(said) => bad(format!("Milestone did not accept this: {said}")),
        None => e.into(),
    }
}

/// Changes properties of one item: checked, written to Activity with what they were, and the
/// tree and the status follow.
async fn change_item(app: &App, me: &Me, kind: &Kind, id: &str, asked: &Value) -> R {
    let who = me.user.as_str();
    let id = item_id(kind, id)?;
    let changes = item_changes(kind, asked).map_err(bad)?;
    if changes.is_empty() {
        return done();
    }
    let client = me.client.clone();
    let before = client.item(kind.resource, &id).await.map_err(gone(kind.this)).inspect_err(|e| {
        let wished: Vec<String> = changes.iter().map(|(k, v)| format!("{k}: -> {}", shown(v))).collect();
        note_refused(app, who, kind.audit, &format!("{}: {}", kind.named(&id), wished.join(", ")), e);
    })?;
    let name = before["name"].as_str().unwrap_or(&id).to_string();
    let what: Vec<String> = changes.iter().map(|(k, v)| format!("{k}: {} -> {}", shown(&before[k]), shown(v))).collect();
    let saved_name = changes.get("name").and_then(|n| n.as_str()).map(String::from);
    let result = client.update_item(kind.resource, &id, Value::Object(changes)).await.map_err(devadmin::lost(kind.this));
    note(app, who, kind.audit, &format!("{}: {}", kind.named(&name), what.join(", ")), &result);
    result?;
    app.conn.invalidate();
    // With the name it has now: what the page says it did is said with that, not with an older reading.
    let name = saved_name.unwrap_or(name);
    Ok(Json(json!({ "ok": true, "name": name })))
}

/// The longest text a value of a part may be. The longest one that is meant is the privacy mask of
/// a 64x64 grid with every cell marked: 4096 cells of up to 36 bytes (`<cell x="63" y="63"
/// methodId="0" />`) are about 150 KB, and its methods a few hundred bytes more.
const VALUE_AT_MOST: usize = 256 * 1024;
/// How much of a value Activity shows.
const VALUE_SHOWN: usize = 200;
/// Up to this many values of a part are written into Activity with what they were before.
const OLD_READ_FOR: usize = 4;

/// A value as Activity shows it: the first 200 characters, and how many more there were.
fn shown(value: &Value) -> String {
    let text = value.to_string();
    let length = text.chars().count();
    if length <= VALUE_SHOWN { text } else { format!("{}… ({} more characters)", text.chars().take(VALUE_SHOWN).collect::<String>(), length - VALUE_SHOWN) }
}

/// Every value in `changes` as "path: value", for the activity entry. Also the check that it is
/// values in objects and lists, not something huge. A value whose name says it is a secret is
/// never written down, only that it changed. An empty list is a value too (the last related
/// device was taken away); an empty object is a place in a list that is not changed.
/// With `old` (the part as it was, in the same shape) a plain value is said as "path: old -> new".
fn changed_values(v: &Value, path: &str, old: Option<&Value>, out: &mut Vec<String>) -> Result<(), String> {
    let named_secret = path.rsplit('.').next().is_some_and(crate::milestone::secret_name);
    let plain = |x: &Value| !x.is_object() && !x.is_array() && x.as_str().is_none_or(|t| t.len() <= 160);
    match v {
        _ if named_secret => out.push(format!("{path}: (changed)")),
        Value::Object(o) => o.iter().try_for_each(|(k, v)| changed_values(v, &if path.is_empty() { k.clone() } else { format!("{path}.{k}") }, old.and_then(|x| x.get(k)), out))?,
        Value::Array(a) if a.is_empty() => out.push(format!("{path}: none")),
        Value::Array(a) => a.iter().enumerate().try_for_each(|(i, v)| changed_values(v, &format!("{path} {}", i + 1), old.and_then(|x| x.get(i)), out))?,
        Value::String(text) if text.len() > VALUE_AT_MOST => return Err(format!("{path} is too long: {} bytes, and at most {VALUE_AT_MOST} are taken.", text.len())),
        // The cells of a picture area (one character each) and a privacy mask are said by their size.
        Value::String(text) if text.len() > 160 && text.bytes().all(|c| c == b'0' || c == b'1') => out.push(format!("{path}: {} of {} cells", text.bytes().filter(|c| *c == b'1').count(), text.len())),
        Value::String(text) if text.len() > 160 && text.starts_with("<mask>") => out.push(format!("{path}: a mask of {} cells", text.matches("<cell ").count())),
        other => match old.filter(|was| plain(was) && plain(other)) {
            Some(was) => out.push(format!("{path}: {} -> {}", shown(was), shown(other))),
            None => out.push(format!("{path}: {}", shown(other))),
        },
    }
    Ok(())
}

/// The devices a camera is related to are microphones, speakers and metadata, each named by its
/// id. Milestone itself takes anything here (measured: also a camera), so it is checked.
fn related_devices(changes: &Value) -> Result<(), String> {
    let Some(related) = changes.get("related") else { return Ok(()) };
    let list = related.as_array().ok_or("The related devices must be a list.")?;
    let fine = |d: &Value| d.as_object().is_some_and(|o| o.len() == 2) && matches!(d["type"].as_str(), Some("microphones" | "speakers" | "metadata")) && d["id"].as_str().is_some_and(|id| item_id(&CAMERA, id).is_ok());
    if list.len() > 50 || !list.iter().all(fine) {
        return Err("Only microphones, speakers and metadata can be related to a camera.".into());
    }
    Ok(())
}

/// What is to be changed in a part, as the lines for Activity; nothing when there is nothing to do.
fn part_changes(kind: &Kind, part: &str, changes: &Value, old: Option<&Value>) -> Result<Vec<String>, String> {
    if !kind.parts.contains(&part) {
        return Err(format!("This part of a {} cannot be changed here.", kind.word));
    }
    if crate::milestone::names_a_secret(changes) {
        return Err("Passwords and other secrets cannot be changed here.".into());
    }
    let mut what = vec![];
    changed_values(changes, "", old, &mut what)?;
    if !changes.is_object() || what.len() > 200 {
        return Err("The changes must be the values to change, in the shape of the part.".into());
    }
    Ok(what)
}

/// Why a part could not be changed. Milestone answers 404 for an item that is gone and for a
/// part it does not have for this item ("Unknown resource: …"): only the first is "no longer
/// exists". For the settings of a hardware that is gone it answers 400, "The hardware does not
/// exist" (measured on 2026 R2).
fn part_refused(kind: &Kind, e: MsError) -> ApiError {
    match e.status {
        Some(404) if e.message.to_lowercase().contains("unknown resource") => fail(StatusCode::NOT_FOUND, format!("Milestone does not have this part for this {}", kind.word)),
        Some(404) => not_found(kind.this),
        Some(400) if e.message.to_lowercase().contains(&format!("the {} does not exist", kind.word)) => not_found(kind.this),
        _ => refused(e),
    }
}

/// Changes values in one part of an item. Milestone checks every value itself. `name`: the item
/// as the status knows it, for Activity.
async fn change_part(app: &App, me: &Me, kind: &Kind, id: &str, part: &str, changes: Value, name: Option<String>) -> R {
    let who = me.user.as_str();
    let id = item_id(kind, id)?;
    let mut what = part_changes(kind, part, &changes, None).map_err(bad)?;
    if what.is_empty() {
        return done();
    }
    let client = me.client.clone();
    let name = name.unwrap_or_else(|| id.clone());
    // A few values are written down with what they were: one small request more. Many at once are not.
    if what.len() <= OLD_READ_FOR {
        if let Some(old) = client.part(kind.resource, &id, part).await {
            what = part_changes(kind, part, &changes, Some(&old)).map_err(bad)?;
        }
    }
    let result = client.update_part(kind.resource, &id, part, changes).await.map_err(|e| part_refused(kind, e));
    // Also after a refusal: a part of it may have been taken.
    if kind.resource == CAMERA.resource {
        streams::forget_kept(&id);
    }
    note(app, who, kind.audit, &format!("{}, {part}: {}", kind.named(&name), what.join(", ")), &result);
    result?;
    done()
}

/// `?many`: the camera as one of several that are set together, without what that page does not show.
async fn camera(Extension(me): Extension<Me>, Path(id): Path<String>, Query(how): Query<HashMap<String, String>>) -> R {
    Ok(Json(me.client.camera_details(&item_id(&CAMERA, &id)?, how.contains_key("many")).await.map_err(gone(CAMERA.this))?))
}

async fn update_camera(State(app): State<App>, Extension(me): Extension<Me>, Path(id): Path<String>, Json(asked): Json<Value>) -> R {
    change_item(&app, &me, &CAMERA, &id, &asked).await
}

async fn update_camera_part(State(app): State<App>, Extension(me): Extension<Me>, Path((id, part)): Path<(String, String)>, Json(changes): Json<Value>) -> R {
    if part == "clientSettings" {
        related_devices(&changes).map_err(bad)?;
    }
    let name = me.camera_name(&app, &id).await;
    change_part(&app, &me, &CAMERA, &id, &part, changes, name).await
}

#[derive(Deserialize)]
struct StorageTo {
    storage: String,
}
#[derive(Deserialize)]
struct StorageAsk {
    to: StorageTo,
}

/// `PUT /api/cameras/{id}/storage` with `{ "to": { "storage" } }`: lets the camera record to another storage
/// of its own recording server. What was recorded so far stays where it is: Milestone takes a wish to move it and
/// does nothing with it (measured, 6.8). It is a task, waited for half a minute; when it takes longer the answer
/// says so in `note` and the task goes on in Milestone. The storage in use is no change at all.
async fn camera_storage(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Path(id): Path<String>, Json(ask): Json<StorageAsk>) -> R {
    let id = item_id(&CAMERA, &id)?;
    let to = devadmin::guid(&ask.to.storage, "").map_err(|_| bad("This is not a storage."))?;
    let client = me.client.clone();
    let camera = client.item("cameras", &id).await.map_err(gone(CAMERA.this))?;
    let from = camera["recordingStorage"]["id"].as_str().unwrap_or("").to_lowercase();
    if from == to {
        return done();
    }
    let hardware = client.item("hardware", camera["relations"]["parent"]["id"].as_str().unwrap_or("")).await?;
    let storages = client.recorder_storages(hardware["relations"]["parent"]["id"].as_str().unwrap_or("")).await?;
    let named = |id: &str| storages.iter().find(|s| s["id"].as_str().is_some_and(|x| x.eq_ignore_ascii_case(id))).map(|s| s["name"].as_str().unwrap_or(id).to_string());
    let to_name = named(&to).ok_or_else(|| bad("This storage does not belong to the recording server of the camera."))?;
    let name = camera["name"].as_str().unwrap_or(&id).to_string();
    let said = format!("{name}: storage: {} -> {to_name}", named(&from).unwrap_or_else(|| from.clone()));
    let _changing = (storagetasks::changing(&app, &client, &from)?, storagetasks::changing(&app, &client, &to)?);
    // Followed for half a minute. A task that still runs then is left alone: when it has ended,
    // Activity gets a second entry with how, and its record is cleaned up (`clean_left_tasks`).
    let result = match client.change_recording_storage(&id, &to).await {
        Ok(started) => devadmin::follow(&app.store, &client, app.conn.client().as_deref(), &started, Duration::from_secs(30), "Changing the storage", (&who, &said)).await.map(|_| ()),
        Err(e) => Err(devadmin::lost(CAMERA.this)(e)),
    };
    if devadmin::still_at_it(&result) {
        // Not known yet is not done: Activity has only yes or no, so it is no, with the sentence.
        app.store.audit(&who, CAMERA.audit, &format!("{said} - not yet known: Milestone is still at it. Activity says how it ended."), false);
        return Ok(Json(json!({ "ok": true, "note": "Milestone is still changing the storage. Activity says how it ended, and the camera can be read again later." })));
    }
    note(&app, &who, CAMERA.audit, &said, &result);
    result?;
    done()
}

/// `GET /api/hardware/{id}`: the hardware with its recording server, its driver, its parts with
/// their definitions and its devices. Nothing named like a password is in it.
async fn hardware(Extension(me): Extension<Me>, Path(id): Path<String>) -> R {
    Ok(Json(me.client.hardware_details(&item_id(&HARDWARE, &id)?).await.map_err(gone(HARDWARE.this))?))
}

async fn update_hardware(State(app): State<App>, Extension(me): Extension<Me>, Path(id): Path<String>, Json(asked): Json<Value>) -> R {
    change_item(&app, &me, &HARDWARE, &id, &asked).await
}

async fn update_hardware_part(State(app): State<App>, Extension(me): Extension<Me>, Path((id, part)): Path<(String, String)>, Json(changes): Json<Value>) -> R {
    let name = me.hardware_name(&app, &id).await;
    change_part(&app, &me, &HARDWARE, &id, &part, changes, name).await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PasswordAsk {
    password: String,
    #[serde(default)]
    on_device: bool,
}

/// What a password for a device may be: something, at most 64 characters, nothing that cannot be typed.
fn device_password(text: &str) -> Result<(), &'static str> {
    match text {
        "" => Err("The password cannot be empty."),
        t if t.chars().count() > 64 => Err("The password can have at most 64 characters."),
        t if t.chars().any(char::is_control) => Err("The password cannot contain line breaks or other control characters."),
        _ => Ok(()),
    }
}

/// `PUT /api/hardware/{id}/password` with `{ "password", "onDevice" }`: changes the password
/// Milestone logs in to the hardware with and, when asked, the password on the device itself (the
/// task ChangePasswordHardware). Milestone repeats the password in its answer and in the record of
/// the task, so the request is sent without being logged, the record is always cleaned up, and
/// nothing said to the page, the log or Activity can hold it.
async fn hardware_password(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Path(id): Path<String>, Json(ask): Json<PasswordAsk>) -> R {
    let id = item_id(&HARDWARE, &id)?;
    device_password(&ask.password).map_err(bad)?;
    let client = me.client.clone();
    let name = client.item("hardware", &id).await.map_err(gone(HARDWARE.this))?["name"].as_str().unwrap_or(&id).to_string();
    let body = json!({ "password": ask.password, "updatePasswordOnDevice": ask.on_device });
    let result = match client.call_once(Method::POST, &format!("hardware/{id}?task=ChangePasswordHardware"), body).await {
        Ok(started) => devadmin::follow(&app.store, &client, app.conn.client().as_deref(), &started, Duration::from_secs(120), "Changing the password", (&who, &name)).await.map(|_| ()).map_err(|e| devadmin::hushed(e, &ask.password)),
        Err(e) if e.status == Some(404) => Err(not_found(HARDWARE.this)),
        Err(e) => Err(devadmin::hush(e, &ask.password)),
    };
    note(&app, &who, "Hardware password changed", &format!("{name}: {}", if ask.on_device { "in Milestone and on the device" } else { "in Milestone only" }), &result);
    result?;
    app.conn.invalidate();
    done()
}

async fn delete_basic_user(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Path(sid): Path<String>) -> R {
    let sid = user_id(&sid)?;
    let name = basic_user_name(&me, &sid).await;
    let refused = if service_login(&app).await.is(&name, &sid) {
        Some("This is the login of the service itself. Deleted, OpenXClient could no longer work. Give the service another login under Configuration first.")
    } else if name.eq_ignore_ascii_case(&who) || sid.eq_ignore_ascii_case(me.sid()) {
        Some("You cannot delete the user you are signed in with.")
    } else {
        None
    };
    if let Some(why) = refused {
        let e = bad(why);
        note_refused(&app, &who, "Basic user deleted", &name, &e);
        return Err(e);
    }
    let started = match me.client.delete_basic_user(&sid).await {
        Ok(started) => started,
        Err(e) => {
            let e = gone("This user")(e);
            note_refused(&app, &who, "Basic user deleted", &name, &e);
            return Err(e);
        }
    };
    // Should Milestone name a task for it, the task is followed and its record cleaned up, as
    // with every other one. (The record "DeleteIdpUser" it leaves besides is the timer's.)
    let ended = devadmin::follow(&app.store, &me.client, app.conn.client().as_deref(), &started, Duration::from_secs(60), "Deleting the user", (&who, &name)).await;
    if let Err(e) = ended {
        note_refused(&app, &who, "Basic user deleted", &name, &e);
        app.conn.invalidate();
        return Err(e);
    }
    let editing = app.store.editing();
    for mut g in app.store.groups() {
        let before = g.members.len();
        g.members.retain(|m| !m.sid.eq_ignore_ascii_case(&sid));
        if g.members.len() != before {
            app.store.save_group(&mut g);
        }
    }
    // And off the days of the work schedules, as a deleted user group is.
    for mut w in app.store.work_schedules() {
        let mut changed = false;
        for day in w.days.values_mut() {
            let before = day.users.len();
            day.users.retain(|u| !u.sid.eq_ignore_ascii_case(&sid));
            changed |= day.users.len() != before;
        }
        if changed {
            w.tidy();
            let _ = app.store.try_save_work_schedule(&mut w); // a write that fails is an ERROR line of the store; the user is gone all the same
        }
    }
    drop(editing);
    app.store.audit(&who, "Basic user deleted", &name, true);
    app.conn.invalidate();
    app.worker.trigger();
    done()
}

/// The longest list one request may bring: what a page sends in one go is far below it, and a
/// request that runs to its end after the browser has gone must have an end.
pub(crate) const LIST_AT_MOST: usize = 500;

pub(crate) fn short_enough<T>(list: &[T], what: &str) -> Result<(), ApiError> {
    if list.len() > LIST_AT_MOST { Err(bad(format!("At most {LIST_AT_MOST} {what} are taken at once."))) } else { Ok(()) }
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Sids {
    sids: Vec<String>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Members {
    members: Vec<UserRef>,
}

/// Finds Windows accounts on the computer of the service, so they can join groups.
/// Windows asks a domain controller for a name it does not know, which may take seconds: away
/// from the threads that answer everybody.
async fn resolve_windows(Json(names): Json<Vec<String>>) -> R {
    short_enough(&names, "names")?;
    let looked_up = tokio::task::spawn_blocking(move || {
        let (mut found, mut errors) = (vec![], vec![]);
        for name in names.iter().filter(|n| !n.trim().is_empty()) {
            match win::resolve_account(name) {
                Ok((sid, account, display_name)) => found.push(UserRef { sid, display_name, account, kind: MemberKind::Windows }),
                Err(e) => errors.push(e),
            }
        }
        (found, errors)
    });
    let (found, errors) = looked_up.await.map_err(|_| fail(StatusCode::INTERNAL_SERVER_ERROR, "The accounts could not be looked up"))?;
    Ok(Json(json!({ "found": found, "errors": errors })))
}

// ---------- groups

/// The SIDs (capitals) of the members of administrator roles. They cannot be put into user groups
/// or onto work schedules. Empty while Milestone is away: the worker never deactivates them anyway.
/// A rule of OpenXClient itself, so it is read with the login of the service, whoever asks.
async fn administrators(app: &AppState) -> std::collections::HashSet<String> {
    let (Ok(roles), Ok(memberships)) = (app.conn.roles().await, app.conn.memberships().await) else { return Default::default() };
    let admin_roles: Vec<&str> = roles.iter().filter(|r| r.role_type != "UserDefined").map(|r| r.id.as_str()).collect();
    memberships.into_iter().filter(|m| admin_roles.iter().any(|id| id.eq_ignore_ascii_case(&m.role_id))).map(|m| m.sid.to_uppercase()).collect()
}

/// Refuses when any of the users that are being added is an administrator.
fn no_administrators<'a>(admins: &std::collections::HashSet<String>, added: impl Iterator<Item = &'a UserRef>, place: &str) -> Result<(), ApiError> {
    let mut names: Vec<&str> = added.filter(|u| admins.contains(&u.sid.to_uppercase())).map(|u| u.display_name.as_str()).collect();
    names.sort_unstable();
    names.dedup();
    if names.is_empty() {
        return Ok(());
    }
    Err(bad(format!("{} {} in an administrator role and cannot be {place}. Administrators are never deactivated.", names.join(", "), if names.len() == 1 { "is" } else { "are" })))
}

/// What a page saves: with an id the thing it has open, without one something new. One that was
/// deleted meanwhile is not made again by a page that still shows it.
#[derive(Deserialize)]
struct Saved<T> {
    id: Option<Uuid>,
    /// When what the page changed was last written (its `modified`), so a change of somebody else
    /// that the page has not seen is not written over.
    modified: Option<DateTime<Utc>>,
    #[serde(flatten)]
    it: T,
}

pub(crate) const OPEN_AGAIN: &str = "Open it again to see it as it is now, and make the change there.";

/// The `modified` a change must name: what the page read. Without it the check of `unchanged_since` would not run.
pub(crate) fn must_name_modified(seen: Option<DateTime<Utc>>) -> Result<DateTime<Utc>, ApiError> {
    seen.ok_or_else(|| bad("A change names what it was made from (modified). Open it again and make the change there."))
}

/// Refuses to write over what somebody else wrote since the page read it. A page that does not say
/// what it saw is taken as it is. `then` says what to do about it.
pub(crate) fn unchanged_since(seen: Option<DateTime<Utc>>, now: DateTime<Utc>, what: &str, then: &str) -> Result<(), ApiError> {
    match seen {
        Some(seen) if seen != now => Err(conflict(format!("{what} was changed by somebody else meanwhile. {then}"))),
        _ => Ok(()),
    }
}

async fn save_group(State(app): State<App>, Extension(Who(who)): Extension<Who>, Json(asked): Json<Saved<UserGroup>>) -> R {
    let mut g = UserGroup { id: asked.id.unwrap_or(asked.it.id), ..asked.it };
    g.name = name_of(Some(&g.name), "A user group", NAME_AT_MOST)?;
    if g.members.len() > 5000 {
        return Err(bad("A user group has at most 5000 members"));
    }
    // Milestone is asked first: nothing is awaited from the reading of the groups to the write.
    let admins = administrators(&app).await;
    let _editing = app.store.editing();
    let all = app.store.groups();
    if all.iter().any(|x| x.id != g.id && x.name.eq_ignore_ascii_case(&g.name)) {
        return Err(conflict(format!("A group named '{}' already exists", g.name)));
    }
    let before = all.iter().find(|x| x.id == g.id);
    let existed = before.is_some();
    if asked.id.is_some() && !existed {
        return Err(not_found("The group"));
    }
    if let Some(b) = before {
        unchanged_since(asked.modified, b.modified, "This user group", OPEN_AGAIN)?;
    }
    // Who is in already stays; only new members are checked, so an older group can still be edited.
    let is_new = |m: &&UserRef| !before.is_some_and(|b| b.members.iter().any(|x| x.sid.eq_ignore_ascii_case(&m.sid)));
    no_administrators(&admins, g.members.iter().filter(is_new), "in a user group")?;
    kept(app.store.try_save_group(&mut g))?;
    let asks = |on: bool| if on { "on" } else { "off" };
    let reason = match before.map(|b| b.ask_reason) {
        Some(was) if was != g.ask_reason => format!("; ask for a reason: {} -> {}", asks(was), asks(g.ask_reason)),
        None if g.ask_reason => "; ask for a reason: on".to_string(),
        _ => String::new(),
    };
    app.store.audit(&who, if existed { "Group updated" } else { "Group created" }, &format!("{} ({} members){reason}", g.name, g.members.len()), true);
    app.worker.trigger();
    Ok(Json(json!(g)))
}

async fn delete_group(State(app): State<App>, Extension(Who(who)): Extension<Who>, Path(id): Path<Uuid>) -> R {
    let _editing = app.store.editing();
    let g = app.store.group(id).ok_or_else(|| not_found("The group"))?;
    // The group comes off the days of the work schedules it was on.
    for mut w in app.store.work_schedules() {
        let mut changed = false;
        for day in w.days.values_mut() {
            let before = day.group_ids.len();
            day.group_ids.retain(|x| *x != id);
            changed |= day.group_ids.len() != before;
        }
        if changed {
            w.tidy();
            kept(app.store.try_save_work_schedule(&mut w))?;
        }
    }
    kept(app.store.try_delete_group(id))?;
    app.store.audit(&who, "Group deleted", &g.name, true);
    app.worker.trigger();
    done()
}

async fn add_group_members(State(app): State<App>, Extension(Who(who)): Extension<Who>, Path(id): Path<Uuid>, Json(req): Json<Members>) -> R {
    short_enough(&req.members, "members")?;
    let admins = administrators(&app).await; // asked before the group is read, see `save_group`
    let _editing = app.store.editing();
    let mut g = app.store.group(id).ok_or_else(|| not_found("The group"))?;
    no_administrators(&admins, req.members.iter().filter(|m| !g.members.iter().any(|x| x.sid.eq_ignore_ascii_case(&m.sid))), "in a user group")?;
    let mut added = vec![];
    for m in req.members {
        if !g.members.iter().any(|x| x.sid.eq_ignore_ascii_case(&m.sid)) {
            added.push(m.display_name.clone());
            g.members.push(m);
        }
    }
    kept(app.store.try_save_group(&mut g))?;
    if !added.is_empty() {
        app.store.audit(&who, "Group members added", &format!("{}: {}", g.name, added.join(", ")), true);
    }
    app.worker.trigger();
    Ok(Json(json!({ "added": added.len() })))
}

async fn remove_group_members(State(app): State<App>, Extension(Who(who)): Extension<Who>, Path(id): Path<Uuid>, Json(req): Json<Sids>) -> R {
    short_enough(&req.sids, "members")?;
    let _editing = app.store.editing();
    let mut g = app.store.group(id).ok_or_else(|| not_found("The group"))?;
    let gone = |m: &UserRef| req.sids.iter().any(|s| s.eq_ignore_ascii_case(&m.sid));
    let removed: Vec<String> = g.members.iter().filter(|m| gone(m)).map(|m| m.display_name.clone()).collect();
    g.members.retain(|m| !gone(m));
    kept(app.store.try_save_group(&mut g))?;
    if !removed.is_empty() {
        app.store.audit(&who, "Group members removed", &format!("{}: {}", g.name, removed.join(", ")), true);
    }
    app.worker.trigger();
    Ok(Json(json!({ "removed": removed.len() })))
}

// ---------- reports

async fn reports(State(app): State<App>) -> R {
    Ok(Json(app.reports.overview()))
}

async fn put_report_settings(State(app): State<App>, Extension(Who(who)): Extension<Who>, Json(settings): Json<crate::report::ReportSettings>) -> R {
    app.reports.save_settings(&settings).map_err(bad)?;
    app.store.audit(&who, "Settings", &format!("Daily report {} at {}, kept {} days, in {}", if settings.enabled { "on" } else { "off" }, settings.time, settings.keep_days, app.reports.dir().display()), true);
    Ok(Json(app.reports.overview()))
}

/// Starts a report and answers at once; the page asks how far it is. For administrators only, and
/// written with the login of the service, as the daily report is. "?kind=cameras" writes the
/// camera permissions instead of the roles and users, with "&disabled=1" also for the cameras
/// that are switched off; "?kind=inventory" the device inventory, "?kind=recordings" the recordings.
async fn run_report(State(app): State<App>, Extension(Who(who)): Extension<Who>, Query(q): Query<HashMap<String, String>>) -> R {
    let what = match q.get("kind").map(String::as_str) {
        None | Some("users") => crate::report::What::Users,
        Some("cameras") => crate::report::What::Cameras { disabled: q.get("disabled").is_some_and(|v| v == "1") },
        Some("inventory") => crate::report::What::Inventory,
        Some("recordings") => crate::report::What::Recordings,
        Some(_) => return Err(bad("This kind of report is not known.")),
    };
    app.conn.need()?;
    app.reports.begin(true).map_err(conflict)?;
    let reports = app.reports.clone();
    crate::log::spawn(async move {
        let _ = reports.generate(&who, what).await;
    });
    Ok(Json(app.reports.overview()))
}

/// Stops the report that was started with "Run now". The daily report cannot be cancelled.
async fn cancel_report(State(app): State<App>) -> R {
    if !app.reports.cancel() {
        return Err(conflict("No report that was started here is being written"));
    }
    Ok(Json(app.reports.overview()))
}

async fn report_file(State(app): State<App>, Path((id, kind)): Path<(String, String)>) -> Result<Response, ApiError> {
    let path = app.reports.file(&id, &kind).ok_or_else(|| not_found("This report"))?;
    let bytes = tokio::fs::read(&path).await.map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, format!("Cannot read the report: {e}")))?;
    let mime = match kind.as_str() {
        "pdf" => "application/pdf",
        "csv" => "text/csv; charset=utf-8",
        _ => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
    };
    let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    Ok(([(header::CONTENT_TYPE, mime.to_string()), (header::CONTENT_DISPOSITION, format!("attachment; filename=\"{name}\""))], bytes).into_response())
}

async fn delete_report(State(app): State<App>, Extension(Who(who)): Extension<Who>, Path(id): Path<String>) -> R {
    if !app.reports.delete(&id) {
        return Err(not_found("This report"));
    }
    app.store.audit(&who, "Report deleted", &id, true);
    done()
}

#[derive(Deserialize, Default)]
struct FolderQuery {
    path: Option<String>,
}

/// The folders inside a folder of this computer, for choosing where reports go. Without a path: the drives.
async fn folders(Query(q): Query<FolderQuery>) -> R {
    let path = q.path.unwrap_or_default();
    let path = path.trim();
    if path.is_empty() {
        let drives: Vec<String> = (b'A'..=b'Z').map(|c| format!("{}:\\", c as char)).filter(|d| std::path::Path::new(d).is_dir()).collect();
        return Ok(Json(json!({ "path": "", "parent": null, "folders": drives })));
    }
    // Only folders on the disks of this computer: a share elsewhere would be asked with the
    // account of the service, which is none of the administrator's own.
    let dir = crate::report::local_folder(path).map_err(bad)?;
    let entries = std::fs::read_dir(&dir).map_err(|e| bad(format!("Cannot open {}: {e}", dir.display())))?;
    let mut names: Vec<String> = entries
        .flatten()
        .filter(|e| e.file_type().map(|t| t.is_dir()).unwrap_or(false))
        .map(|e| e.file_name().to_string_lossy().to_string())
        .filter(|n| !n.starts_with('$') && !n.starts_with('.') && n != "System Volume Information")
        .collect();
    names.sort_by_key(|n| n.to_lowercase());
    let parent = dir.parent().map(|p| p.to_string_lossy().to_string()).unwrap_or_default();
    Ok(Json(json!({ "path": dir.to_string_lossy(), "parent": parent, "folders": names })))
}

/// Whether a line of the log is among those asked for: by level, part, user, request id and words.
fn log_filter(q: &HashMap<String, String>) -> impl Fn(&String) -> bool + Send + use<> {
    let least = q.get("level").and_then(|l| crate::log::Level::parse(l));
    let text = |key: &str| q.get(key).map(|t| t.trim().to_lowercase()).filter(|t| !t.is_empty());
    let (part, user, rid) = (text("part"), text("user"), text("rid"));
    let words: Vec<String> = q.get("q").map(|t| t.to_lowercase().split_whitespace().map(String::from).collect()).unwrap_or_default();
    move |line: &String| {
        let low = line.to_lowercase();
        let fields = crate::log::fields(line);
        let level_ok = least.is_none_or(|least| match fields {
            Some(f) => crate::log::Level::parse(f.1).is_some_and(|l| l <= least),
            // What is no line of the log (the rest of something an earlier version wrote over
            // several lines) has no level: it is not among the warnings and errors.
            None => least >= crate::log::Level::Info,
        });
        let part_ok = part.as_ref().is_none_or(|p| fields.is_some_and(|f| f.2.eq_ignore_ascii_case(p)));
        let rid_ok = rid.as_ref().is_none_or(|r| fields.is_some_and(|f| f.3.to_lowercase().starts_with(r.as_str())) || low.contains(&format!("ref={r}")));
        let user_ok = user.as_ref().is_none_or(|u| names_user(&low, u));
        level_ok && part_ok && rid_ok && user_ok && words.iter().all(|w| low.contains(w))
    }
}

/// The last lines of the service's log, newest first, filtered (`log_filter`). Each line comes as its fields.
async fn log_view(Query(q): Query<HashMap<String, String>>) -> R {
    let take: usize = q.get("take").and_then(|t| t.parse().ok()).unwrap_or(100).clamp(1, 500);
    let page: usize = q.get("page").and_then(|t| t.parse().ok()).unwrap_or(0);
    let keep = log_filter(&q);
    // Newest first, one page of it. The newest 16 MB of the log are looked at.
    let (total, lines) = tokio::task::spawn_blocking(move || {
        let mut lines: Vec<String> = crate::log::tail(usize::MAX).into_iter().filter(keep).collect();
        lines.reverse();
        (lines.len(), lines.into_iter().skip(page.saturating_mul(take)).take(take).collect::<Vec<String>>())
    })
    .await
    .map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, format!("Cannot read the log: {e}")))?;
    let rows: Vec<Value> = lines.iter().map(|line| match crate::log::fields(line) {
        Some((time, level, part, rid, text)) => json!({ "time": time, "level": level, "part": part, "rid": rid, "text": text }),
        None => json!({ "time": "", "level": "", "part": "", "rid": "", "text": line }),
    }).collect();
    let (file, size, files) = crate::log::files();
    Ok(Json(json!({ "rows": rows, "lines": lines, "total": total, "page": page, "take": take, "file": file, "size": size, "files": files, "atMost": crate::log::limits().total_bytes })))
}

/// Whether a line (in small letters) has the field `user=` or `as=` with exactly this name. A
/// field starts after a space: "?user=anna" inside an address somebody asked for is none.
fn names_user(low: &str, user: &str) -> bool {
    ["user=", "as="].iter().any(|key| {
        low.match_indices(key).any(|(at, _)| {
            let field = at == 0 || low.as_bytes()[at - 1] == b' ';
            let value = &low[at + key.len()..];
            let value = match value.strip_prefix('"') {
                Some(quoted) => quoted.split('"').next().unwrap_or(""),
                None => value.split(' ').next().unwrap_or(""),
            };
            field && value.trim_end() == user
        })
    })
}

fn log_settings_now() -> Value {
    let (level, parts, revert) = crate::log::level();
    let limits = crate::log::limits();
    json!({ "level": level.word().to_lowercase(), "parts": parts, "revertInSeconds": revert, "fileMb": limits.file_bytes / 1048576, "keepDays": limits.keep_days, "totalMb": limits.total_bytes / 1048576 })
}

async fn get_log_settings() -> Json<Value> {
    Json(log_settings_now())
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct LogSettings {
    level: Option<String>,
    /// The parts of the service that write their detail whatever the level is ("milestone", "live").
    parts: Vec<String>,
    /// Back to what it was by itself after an hour. Detail (the level debug, or parts) always is.
    revert: bool,
    file_mb: Option<u64>,
    keep_days: Option<u32>,
    total_mb: Option<u64>,
}

/// How long the level stays when it is to go back by itself.
const LEVEL_REVERTS_AFTER: Duration = Duration::from_secs(3600);

/// Sets the level of the log (at once, for an hour or for good) and how large its files may get.
/// What is for good is kept in the settings and holds after a restart; detail never is.
async fn put_log_settings(State(app): State<App>, Extension(Who(who)): Extension<Who>, Json(ask): Json<LogSettings>) -> R {
    let mut said = vec![];
    if let Some(level) = &ask.level {
        let level = crate::log::Level::parse(level).ok_or_else(|| bad("The level is one of error, warn, info and debug."))?;
        // Detail is switched on to catch one thing and then forgotten: it goes back after an hour
        // whatever the request says, and is never kept for the next start. INFO without detail is
        // where a level goes back to: nothing is pending there, whatever the request says.
        let detail = level == crate::log::Level::Debug || ask.parts.iter().any(|p| !p.trim().is_empty());
        let brief = detail || (ask.revert && level != crate::log::Level::Info);
        let was = crate::log::level();
        crate::log::set_level(level, ask.parts.clone(), brief.then_some(LEVEL_REVERTS_AFTER));
        let (_, parts, revert) = crate::log::level();
        let brief = revert.is_some();
        kept(app.store.try_set_setting("logLevel", &if brief { "{}".to_string() } else { json!({ "level": level.word(), "parts": parts }).to_string() }))?;
        // Saved as it was (the hour of detail starts anew): nothing was changed, nothing is said.
        if (was.0, &was.1, was.2.is_some()) != (level, &parts, brief) {
            said.push(format!("level {}{}{}", level.word().to_lowercase(), if parts.is_empty() { String::new() } else { format!(", detail of {}", parts.join(", ")) }, if brief { ", for an hour" } else { "" }));
        }
    }
    if ask.file_mb.is_some() || ask.keep_days.is_some() || ask.total_mb.is_some() {
        let now = crate::log::limits();
        let limits = crate::log::Limits::of(ask.file_mb.unwrap_or(now.file_bytes / 1048576), ask.keep_days.unwrap_or(now.keep_days), ask.total_mb.unwrap_or(now.total_bytes / 1048576));
        let kept_as = json!({ "fileMb": limits.file_bytes / 1048576, "keepDays": limits.keep_days, "totalMb": limits.total_bytes / 1048576 }).to_string();
        if app.store.setting("logLimits").map_or(limits != now, |before| before != kept_as) {
            crate::log::set_limits(limits);
            kept(app.store.try_set_setting("logLimits", &kept_as))?;
            said.push(format!("files of {} MB, kept {} days, {} MB in all", limits.file_bytes / 1048576, limits.keep_days, limits.total_bytes / 1048576));
        }
    }
    // A save that changes nothing is no change: answered as it is, and no entry in Activity.
    if !said.is_empty() {
        app.store.audit(&who, "Log settings changed", &said.join("; "), true);
    }
    Ok(Json(log_settings_now()))
}

/// What the settings say about the log, applied at the start of the service.
pub fn apply_log_settings(store: &Store) -> crate::log::Limits {
    let read = |key: &str| store.setting(key).and_then(|text| serde_json::from_str::<Value>(&text).ok()).unwrap_or(Value::Null);
    let level = read("logLevel");
    // Detail that an earlier version kept is not taken up again: it never outlives a start.
    if let Some(l) = level["level"].as_str().and_then(crate::log::Level::parse).filter(|l| *l != crate::log::Level::Debug) {
        crate::log::set_level(l, vec![], None);
    }
    let limits = read("logLimits");
    let default = crate::log::Limits::default();
    crate::log::Limits::of(limits["fileMb"].as_u64().unwrap_or(default.file_bytes / 1048576), limits["keepDays"].as_u64().map_or(default.keep_days, |d| d as u32), limits["totalMb"].as_u64().unwrap_or(default.total_bytes / 1048576))
}

// ---------- holding back what is asked too often

type Asked = HashMap<(String, &'static str), (Instant, u32)>;

/// How often each user asked for each kind of thing in the running minute.
static ASKED: std::sync::LazyLock<Mutex<Asked>> = std::sync::LazyLock::new(|| Mutex::new(HashMap::new()));

/// Whether `user` may ask for `what` once more now: at most `per_minute` times in a minute. For
/// what costs Milestone or a recording server a request every time (a fresh reading, a timeline,
/// a search for a recording), so that one user's page cannot keep them busy for everyone.
pub(crate) fn not_too_often(user: &str, what: &'static str, per_minute: u32) -> Result<(), ApiError> {
    if asked_once_more(user, what, per_minute, Instant::now()) {
        return Ok(());
    }
    Err(fail(StatusCode::TOO_MANY_REQUESTS, "Too many requests of this kind. Wait a moment"))
}

/// As `not_too_often`, for a request that does `n` things of this kind at once: each counts. One that would pass the
/// limit is refused whole, and counts for nothing (it did none of them).
pub(crate) fn not_too_often_by(user: &str, what: &'static str, per_minute: u32, n: u32) -> Result<(), ApiError> {
    if asked_more(user, what, per_minute, n, Instant::now()) {
        return Ok(());
    }
    Err(fail(StatusCode::TOO_MANY_REQUESTS, "Too many requests of this kind. Wait a moment"))
}

fn asked_more(user: &str, what: &'static str, per_minute: u32, n: u32, now: Instant) -> bool {
    let mut all = ASKED.lock().unwrap_or_else(|e| e.into_inner());
    all.retain(|_, (since, _)| now.saturating_duration_since(*since) < Duration::from_secs(60));
    let entry = all.entry((user.to_lowercase(), what)).or_insert((now, 0));
    if entry.1.saturating_add(n) > per_minute {
        return false;
    }
    entry.1 += n;
    true
}

fn asked_once_more(user: &str, what: &'static str, per_minute: u32, now: Instant) -> bool {
    let mut all = ASKED.lock().unwrap_or_else(|e| e.into_inner());
    all.retain(|_, (since, _)| now.saturating_duration_since(*since) < Duration::from_secs(60));
    let entry = all.entry((user.to_lowercase(), what)).or_insert((now, 0));
    entry.1 += 1;
    entry.1 <= per_minute
}

// ---------- what the page reports about itself

/// The largest report of the page that is taken, and how many per minute from one user (or one
/// address, before anyone is signed in) and from all together.
const CLIENT_LOG_AT_MOST: usize = 8 * 1024;
const CLIENT_LOG_PER_MINUTE: u32 = 20;
const CLIENT_LOG_ALL_PER_MINUTE: u32 = 120;
/// From who is not signed in (the sign-in page reports too): fewer and shorter, per address and
/// for all such together, so that nobody fills the log without a login.
const CLIENT_LOG_UNKNOWN_PER_MINUTE: u32 = 5;
const CLIENT_LOG_UNKNOWN_ALL_PER_MINUTE: u32 = 20;
static CLIENT_LOG: std::sync::LazyLock<Mutex<HashMap<String, (Instant, u32)>>> = std::sync::LazyLock::new(|| Mutex::new(HashMap::new()));

/// Whether one more report from `key` is taken now.
fn client_log_takes(key: &str, now: Instant) -> bool {
    client_log_takes_of(key, CLIENT_LOG_PER_MINUTE, "", CLIENT_LOG_ALL_PER_MINUTE, now)
}

/// The same with the numbers given: `key` at most `limit`, and all that count under `together` at most `all_limit`.
fn client_log_takes_of(key: &str, limit: u32, together: &str, all_limit: u32, now: Instant) -> bool {
    let mut all = CLIENT_LOG.lock().unwrap_or_else(|e| e.into_inner());
    all.retain(|_, (since, _)| now.saturating_duration_since(*since) < Duration::from_secs(60));
    let mut one_more = |key: &str, limit: u32| {
        let entry = all.entry(key.to_string()).or_insert((now, 0));
        entry.1 += 1;
        entry.1 <= limit
    };
    // Both are counted, so that many addresses together are held back as well.
    let all_ok = one_more(together, all_limit);
    one_more(key, limit) && all_ok
}

/// `POST /api/clientlog`: a fault the page ran into (an error nobody caught, a module that did
/// not load, a decoder or a socket that failed) as one line of the part `client` in the log, so
/// that the server report shows what went wrong in a browser. Held back by number and by size,
/// cut, on one line, and never with anything that looks like a secret (`log::scrub`).
async fn client_log(request: Request) -> R {
    let (parts, body) = request.into_parts();
    let headers = parts.headers;
    let user = parts.extensions.get::<Who>().map(|w| w.0.clone()).unwrap_or_default();
    let from = parts.extensions.get::<axum::extract::ConnectInfo<std::net::SocketAddr>>().map(|p| p.0.ip().to_canonical().to_string()).unwrap_or_default();
    let body = axum::body::to_bytes(body, CLIENT_LOG_AT_MOST).await.map_err(|_| fail(StatusCode::PAYLOAD_TOO_LARGE, "The request is too large."))?;
    let taken = if user.is_empty() { client_log_takes_of(&format!("address {from}"), CLIENT_LOG_UNKNOWN_PER_MINUTE, " unknown", CLIENT_LOG_UNKNOWN_ALL_PER_MINUTE, Instant::now()) } else { client_log_takes(&user, Instant::now()) };
    if !taken {
        return Err(fail(StatusCode::TOO_MANY_REQUESTS, "Too many reports. Wait a minute"));
    }
    let said: Value = serde_json::from_slice(&body).map_err(|_| bad("The request is not valid JSON."))?;
    let short = if user.is_empty() { 4 } else { 1 };
    let field = |key: &str, at_most: usize| -> String { said[key].as_str().unwrap_or("").chars().take(at_most / short).collect() };
    let kind = field("kind", 24);
    let kind = if !kind.is_empty() && kind.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-') { kind } else { "error".to_string() };
    let agent: String = headers.get(header::USER_AGENT).and_then(|v| v.to_str().ok()).unwrap_or("").chars().take(160).collect();
    let mut line = format!("kind={kind} {} {} {}", crate::log::kv("user", if user.is_empty() { "-" } else { &user }), crate::log::kv("page", &field("page", 200)), crate::log::kv("message", &field("message", 1000)));
    for (key, at_most) in [("ref", 36), ("source", 200), ("stack", 2000)] {
        let value = field(key, at_most);
        if !value.is_empty() {
            line.push_str(&format!(" {}", crate::log::kv(key, &value)));
        }
    }
    line.push_str(&format!(" {} {}", crate::log::kv("peer", &from), crate::log::kv("agent", &agent)));
    crate::log::emit(crate::log::Level::Warn, "client", &line);
    done()
}

// ---------- audit

/// One page of the activity: `q` filters, `page` counts from 0.
async fn audit(State(app): State<App>, Query(q): Query<HashMap<String, String>>) -> Json<Value> {
    let take = q.get("take").and_then(|t| t.parse().ok()).unwrap_or(100u32).clamp(1, 500);
    let page = q.get("page").and_then(|t| t.parse().ok()).unwrap_or(0u32);
    let (store, search) = (app.store.clone(), q.get("q").cloned().unwrap_or_default());
    // A search looks through the whole table: not in the thread of the requests.
    let (rows, total) = tokio::task::spawn_blocking(move || store.audit_page(&search, page.saturating_mul(take), take)).await.unwrap_or_else(|e| {
        crate::error!("the activity could not be read {}", crate::log::kv("said", &e.to_string()));
        (vec![], 0)
    });
    Json(json!({ "rows": rows, "total": total, "page": page, "take": take }))
}

// ---------- the logs of Milestone itself

/// A failed log call: the sentence, and `reason` so the page can tell "this version has no such
/// log" from a fault. Never 401 or 404 to the page: those mean its own session and its own routes.
fn log_failed(e: MsError) -> ApiError {
    let reason = match e.status {
        Some(404) => "unavailable",
        Some(401 | 403) => "forbidden",
        Some(502..=504) => "down",
        _ => "failed",
    };
    ApiError(StatusCode::BAD_GATEWAY, json!({ "error": e.message, "reason": reason }))
}

fn log_kind(kind: &str) -> Result<crate::mslogs::Kind, ApiError> {
    crate::mslogs::Kind::parse(kind).ok_or_else(|| fail(StatusCode::NOT_FOUND, "There is no such log"))
}

/// What was looked for in a log of Milestone, for Activity: which log, the range, the search and the filters.
fn log_look(kind: crate::mslogs::Kind, ask: &crate::mslogs::Ask) -> String {
    let local = |t: chrono::DateTime<chrono::Utc>| crate::models::moment(t.timestamp_millis());
    let mut detail = format!("{}, {} to {}", kind.title(), local(ask.from), local(ask.to));
    if !ask.search.is_empty() {
        detail.push_str(&format!(", search '{}'", ask.search));
    }
    if !ask.filters.is_empty() {
        detail.push_str(&format!(", {}", ask.filters.iter().map(|(field, values)| format!("{field}: {}", values.join(" or "))).collect::<Vec<_>>().join(", ")));
    }
    detail
}

/// One page of the audit log or the system log of Milestone, read now. With `count=true` the
/// total is asked for too, and the look is written into the activity. Read with the login of who
/// looks: Milestone decides whether they may, and records the look under their name. The page
/// sends `count` when the range, the search or the filters change, not for the next page.
async fn milestone_log(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Path(kind): Path<String>, Query(q): Query<HashMap<String, String>>) -> R {
    let kind = log_kind(&kind)?;
    let ask = crate::mslogs::Ask::parse(&q, chrono::Utc::now()).map_err(bad)?;
    let count = q.get("count").is_some_and(|c| c == "true" || c == "1");
    let client = me.client.clone();
    let result = crate::mslogs::read(&client, kind, &ask, count).await;
    if count {
        let mut detail = log_look(kind, &ask);
        if let Err(e) = &result {
            detail.push_str(&format!(". {}", e.message));
        }
        app.store.audit(&who, "Milestone log read", &detail, result.is_ok());
    }
    let page = result.map_err(log_failed)?;
    Ok(Json(json!({ "rows": page.rows, "total": page.total, "page": ask.page, "take": ask.take, "columns": page.columns })))
}

/// The values the page offers as filters, with how many records have each.
async fn milestone_log_facets(Extension(me): Extension<Me>, Path(kind): Path<String>, Query(q): Query<HashMap<String, String>>) -> R {
    let kind = log_kind(&kind)?;
    let ask = crate::mslogs::Ask::parse(&q, chrono::Utc::now()).map_err(bad)?;
    let client = me.client.clone();
    Ok(Json(json!({ "facets": crate::mslogs::facets(&client, kind, &ask).await.map_err(log_failed)? })))
}

// ---------- the recording servers

/// The recording servers with whether each one answers, asked now: one request for the token
/// when there is none, and one per recording server that is switched on. Never asked on a
/// timer: only when someone presses "Check", which is written into the activity. `token` says
/// whether Milestone gave the service a token for them; the token itself never leaves the service.
/// Asked with the login of the service, from the Configuration page: for administrators only.
async fn milestone_recorders(State(app): State<App>, Extension(Who(who)): Extension<Who>) -> R {
    let list = match app.conn.recorders().await {
        Ok(list) => list,
        Err(e) => {
            note_refused(&app, &who, "Recording servers checked", "The recording servers could not be read", &e.message);
            return Err(e.into());
        }
    };
    let token = app.recorders.token.get().await.map(|_| ());
    let checks = join_all(list.iter().map(|r| async {
        if r.enabled && token.is_ok() { Some(app.recorders.check(r).await) } else { None }
    }))
    .await;
    let mut failed = vec![];
    let rows: Vec<Value> = list
        .iter()
        .zip(&checks)
        .map(|(r, checked)| {
            let mut row = json!(r);
            row["lastOk"] = json!(app.recorders.reach(&r.id).last_ok.map(|t| t.to_rfc3339()));
            if let Some(checked) = checked {
                if !checked.ok() {
                    failed.push(format!("{}: {}", r.name, checked.error.clone().unwrap_or_else(|| checked.state.as_ref().map(|s| format!("{} / {}", s.attach, s.connection)).unwrap_or_default())));
                }
                for (key, value) in checked.json().as_object().into_iter().flatten() {
                    row[key.as_str()] = value.clone();
                }
            }
            row
        })
        .collect();
    let asked = checks.iter().flatten().count();
    let detail = match &token {
        Err(e) => format!("{}, none asked. {}", crate::models::counted(list.len(), "recording server"), e.message),
        Ok(()) if failed.is_empty() => format!("{asked} of {} asked, all connected", crate::models::counted(list.len(), "recording server")),
        Ok(()) => format!("{asked} of {} asked, {} not connected. {}", crate::models::counted(list.len(), "recording server"), failed.len(), failed.join(" | ")),
    };
    app.store.audit(&who, "Recording servers checked", &detail, token.is_ok() && failed.is_empty());
    Ok(Json(json!({
        "recorders": rows,
        "token": { "ok": token.is_ok(), "error": token.as_ref().err().map(|e| e.message.clone()) },
        "acceptUntrusted": app.recorders.trust().accept_untrusted,
        "checked": chrono::Utc::now().to_rfc3339(),
    })))
}

// ---------- work schedules

fn work_view(app: &AppState) -> Value {
    let at = now();
    let schedules = app.store.work_schedules();
    let groups = app.store.groups();
    let all = crate::shifts::duty(&schedules, &groups, at);
    let stamp = |t: chrono::NaiveDateTime| t.format("%Y-%m-%dT%H:%M:%S").to_string();
    let list: Vec<Value> = schedules
        .iter()
        .map(|w| {
            let own = crate::shifts::duty(std::slice::from_ref(w), &groups, at);
            let mut view = json!(w);
            view["onDuty"] = json!(own.on_duty.keys().collect::<Vec<_>>());
            view["controlled"] = json!(own.controlled.len());
            view["nextChange"] = json!(own.next_change.map(stamp));
            view
        })
        .collect();
    json!({ "schedules": list, "onDuty": all.on_duty, "controlled": all.controlled.keys().collect::<Vec<_>>(), "locked": crate::shifts::locked_by_us(&app.store), "nextChange": all.next_change.map(stamp) })
}

async fn save_work_schedule(State(app): State<App>, Extension(Who(who)): Extension<Who>, Json(asked): Json<Saved<crate::shifts::WorkSchedule>>) -> R {
    let mut w = crate::shifts::WorkSchedule { id: asked.id.unwrap_or(asked.it.id), ..asked.it };
    w.name = w.name.trim().to_string();
    if let Some(e) = w.error() {
        return Err(bad(e));
    }
    let admins = administrators(&app).await; // asked before the schedules are read, see `save_group`
    let _editing = app.store.editing();
    let all = app.store.work_schedules();
    if all.iter().any(|x| x.id != w.id && x.name.eq_ignore_ascii_case(&w.name)) {
        return Err(conflict(format!("A work schedule named '{}' already exists", w.name)));
    }
    w.tidy();
    let before = all.iter().find(|x| x.id == w.id);
    if asked.id.is_some() && before.is_none() {
        return Err(not_found("This work schedule"));
    }
    if let Some(b) = before {
        unchanged_since(asked.modified, b.modified, "This work schedule", "It is shown as it is now; make the change again.")?;
    }
    // Only users that were not on this work schedule before are checked, so an older one can still be edited.
    let known: Vec<&UserRef> = before.iter().flat_map(|b| b.days.values()).flat_map(|d| d.users.iter()).collect();
    let added = w.days.values().flat_map(|d| d.users.iter()).filter(|u| !known.iter().any(|k| k.sid.eq_ignore_ascii_case(&u.sid)));
    no_administrators(&admins, added, "on a work schedule")?;
    kept(app.store.try_save_work_schedule(&mut w))?;
    // Dragging people around saves often: only what matters for an audit is written down.
    match before {
        None => app.store.audit(&who, "Work schedule created", &w.name, true),
        Some(b) if b.name != w.name || b.enabled != w.enabled || b.start != w.start || b.end != w.end => app.store.audit(&who, "Work schedule changed", &format!("{}: {}-{}, {}", w.name, w.start, w.end, if w.enabled { "on" } else { "off" }), true),
        Some(b) => {
            let changed: Vec<&String> = w.days.keys().chain(b.days.keys()).filter(|d| serde_json::to_string(&w.days.get(*d)).ok() != serde_json::to_string(&b.days.get(*d)).ok()).collect::<std::collections::BTreeSet<_>>().into_iter().collect();
            if !changed.is_empty() {
                app.store.audit(&who, "Work schedule days changed", &format!("{}: {}", w.name, changed.iter().take(8).map(|d| d.as_str()).collect::<Vec<_>>().join(", ") + if changed.len() > 8 { " …" } else { "" }), true);
            }
        }
    }
    app.worker.trigger();
    Ok(Json(json!({ "id": w.id, "modified": w.modified })))
}

async fn delete_work_schedule(State(app): State<App>, Extension(Who(who)): Extension<Who>, Path(id): Path<Uuid>) -> R {
    let Some(w) = app.store.work_schedules().into_iter().find(|w| w.id == id) else { return Err(not_found("This work schedule")) };
    kept(app.store.try_delete_work_schedule(id))?;
    app.store.audit(&who, "Work schedule deleted", &w.name, true);
    app.worker.trigger();
    done()
}

async fn local(State(app): State<App>, Extension(me): Extension<Me>) -> Json<Value> {
    Json(local_data(&app, me.admin))
}

/// The WebSocket with the live video of one camera; what goes over it is in live.rs. The video is
/// fetched with the login of the service and shared by all who watch, so who may watch is decided
/// here: a camera the user's own login may view live (see `Me::sees`). An administrator may all.
/// While it is open the socket asks again now and then (`live::Allowed`): a session that ended, or
/// a permission that was taken away, ends the watching.
async fn live_view(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Path(camera): Path<String>, Query(q): Query<HashMap<String, String>>, headers: HeaderMap, ws: axum::extract::ws::WebSocketUpgrade) -> Response {
    let id = camera.trim().to_lowercase();
    let seen = me.sees(&app, false).await;
    if seen.as_ref().is_some_and(|seen| !seen.live.contains(&id)) {
        return fail(StatusCode::FORBIDDEN, NO_LIVE).into_response();
    }
    let token = cookie(&headers);
    let lift = (seen.is_none_or(|seen| seen.lift.contains(&id)), may_lift(&app, &me, token.clone()));
    let app_of = app.clone();
    let allowed: crate::live::Allowed = Arc::new(move || {
        let (app, me, id, token) = (app_of.clone(), me.clone(), id.clone(), token.clone());
        Box::pin(async move {
            me.still_signed_in(&app, token.as_deref()) && me.sees(&app, false).await.is_none_or(|seen| seen.live.contains(&id))
        })
    });
    crate::live::upgrade(app.live.clone(), who, &camera, q.get("size").map(String::as_str), &headers, app.secure, allowed, lift, ws)
}

/// Whether the signed-in user may lift the liftable privacy masks of a camera: Milestone's right
/// `LIFT_PRIVACY_MASKING` of their own login (`Me::sees`, kept as the other rights of the viewer),
/// or a lift another user approved for this session (`approve_lift`), and still signed in. Asked
/// before a lift is granted and again while it lasts.
pub(crate) fn may_lift(app: &App, me: &Me, token: Option<String>) -> crate::privacy::MayLift {
    let (app, me) = (app.clone(), me.clone());
    Arc::new(move |camera: String| {
        let (app, me, token) = (app.clone(), me.clone(), token.clone());
        Box::pin(async move {
            me.still_signed_in(&app, token.as_deref())
                && (token.as_deref().is_some_and(|t| app.live.approvals.holds(t, &camera)) || me.sees(&app, false).await.is_none_or(|seen| seen.lift.contains(&camera.to_lowercase())))
        })
    })
}

/// What `POST /api/privacy/approve` takes: the camera and the login of who approves.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Approval {
    camera: String,
    username: String,
    password: String,
}

const NOT_YOURSELF: &str = "Another user must approve the lift: you may not lift privacy masks on this camera yourself.";
const APPROVER_MAY_NOT: &str = "This user may not lift privacy masks on this camera either, so they cannot approve it.";

/// `POST /api/privacy/approve`: another user approves that the signed-in user, who may not lift
/// privacy masks on a camera, lifts its liftable areas for 30 minutes (owner's decision,
/// 2026-12-18). The approver's login is tried as a sign-in is (`whose_login`, one way only,
/// counted by `SignIns`, 700 ms for a wrong password); then Milestone is asked with the approver's
/// own token whether they may lift masks on this camera (`effectivePermissions` without a role, or
/// an administrator). The token and the password are dropped at once (overwritten); nothing of the
/// approver is kept but the name, in `privacy::Approvals` for this session. The lift itself is
/// asked for on the socket, which writes the Activity entry of the lift with both names; the approval
/// is an entry of its own, "Privacy mask lift approved", one per outcome (a refusal with why).
async fn approve_lift(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, axum::extract::ConnectInfo(peer): axum::extract::ConnectInfo<std::net::SocketAddr>, headers: HeaderMap, Json(mut req): Json<Approval>) -> R {
    let password = zeroize::Zeroizing::new(std::mem::take(&mut req.password));
    let camera = req.camera.trim().to_lowercase();
    if Uuid::parse_str(&camera).is_err() {
        return Err(bad("This is not a camera"));
    }
    let Some(session) = cookie(&headers) else { return Err(fail(StatusCode::UNAUTHORIZED, "Sign in first")) };
    // Who asks must see the camera; who may lift needs no approval.
    if let Some(seen) = me.sees(&app, false).await {
        if !seen.cameras.contains(&camera) {
            return Err(fail(StatusCode::FORBIDDEN, "Milestone does not allow you to see this camera"));
        }
        if seen.lift.contains(&camera) {
            return Err(conflict("You may lift privacy masks on this camera yourself."));
        }
    } else {
        return Err(conflict("You may lift privacy masks on this camera yourself."));
    }
    let username = req.username.trim().to_string();
    if username.is_empty() || password.is_empty() {
        return Err(bad("Type the user name and the password of who approves"));
    }
    login_fits(&username, &password)?;
    let approved = tokio::time::timeout(SIGN_IN_WITHIN, approver_may_lift(&app, username, password, &camera, peer_of(&peer), passed_on(&headers), (&who, me.sid())))
        .await
        .unwrap_or_else(|_| Err(fail(StatusCode::BAD_GATEWAY, format!("Milestone's management server did not answer within {} seconds. It may be busy: try again in a moment.", SIGN_IN_WITHIN.as_secs()))));
    // One Activity entry per outcome, with the camera's name; who was typed as the approver is not
    // written when it was refused (a password typed into the wrong field would be).
    let name = app.live.name(&camera).await;
    let approver = match approved {
        Ok(approver) => approver,
        Err(e) => {
            crate::warn!("privacy mask lift not approved camera={camera} {} {}", crate::log::kv("user", &who), crate::log::kv("said", e.1["error"].as_str().unwrap_or_default()));
            note_refused(&app, &who, LIFT_APPROVED, &name, &e);
            return Err(e);
        }
    };
    app.live.approvals.approve(&session, &who, &camera, &approver);
    app.store.audit(&who, LIFT_APPROVED, &format!("{name}; approved by {approver}"), true);
    crate::info!("privacy mask lift approved camera={camera} minutes={} {} {}", crate::privacy::LIFT_FOR.as_secs() / 60, crate::log::kv("user", &who), crate::log::kv("approved_by", &approver));
    Ok(Json(json!({ "approver": approver })))
}

const LIFT_APPROVED: &str = "Privacy mask lift approved";

/// The approver's login, tried as a sign-in is, and whether it may lift masks on the camera: its
/// name as its token gives it, or the refusal. The password goes when the client is dropped.
/// Nobody approves their own lift: the name and SID the approver's token gives are compared with those of
/// who asks (`asker`), not what was typed (a Windows account "CORP\anna" is another user than the basic user "anna").
async fn approver_may_lift(app: &App, username: String, password: zeroize::Zeroizing<String>, camera: &str, peer: String, passed_on: bool, asker: (&str, &str)) -> Result<String, ApiError> {
    let Some(server) = known_server(app).filter(|_| stored(app)) else {
        return Err(conflict("The service account is not set up yet."));
    };
    let mut tried = app.signins.attempt(&username, &peer, passed_on)?;
    let _one = app.signins.at_once.acquire().await.map_err(|_| fail(StatusCode::SERVICE_UNAVAILABLE, "The service is stopping"))?;
    let mut settings = ConnectionSettings { password: Some(password.to_string()), ..server };
    drop(password);
    (settings.username, settings.windows) = whose_login(app, &username).await;
    let client = Milestone::for_user(&settings);
    zeroize::Zeroize::zeroize(&mut settings.password);
    let client = client.map_err(|e| bad(e.message))?;
    let (name, sid) = match client.who_am_i().await {
        Ok(who) => who,
        // Not a guess, but no lift either: whoever has to set a new password first approves nothing.
        Err(e) if e.message == NEW_PASSWORD_FIRST => return refused_login(StatusCode::FORBIDDEN, "This user has to set a new password first, so they cannot approve now.").await,
        // A 403, not a 401: the page of who asks is signed in, and stays so.
        Err(e) if e.bad_login => {
            tried.wrong = true;
            return refused_login(StatusCode::FORBIDDEN, e.message).await;
        }
        Err(e) if e.status == Some(403) && settings.is_windows() => return refused_login(StatusCode::FORBIDDEN, e.message).await,
        Err(e) => return Err(no_milestone(&settings.server_url)(e)),
    };
    drop(tried);
    if name.eq_ignore_ascii_case(asker.0) || (!sid.is_empty() && sid.eq_ignore_ascii_case(asker.1)) {
        return refused_login(StatusCode::FORBIDDEN, NOT_YOURSELF).await;
    }
    let may = match client.is_administrator(&sid).await {
        Ok(true) => true,
        Ok(false) => client.visible().await.map(|seen| seen.lift.contains(camera)).map_err(ApiError::from)?,
        Err(e) => return Err(no_milestone(&settings.server_url)(e)),
    };
    drop(client);
    if !may {
        return refused_login(StatusCode::FORBIDDEN, APPROVER_MAY_NOT).await;
    }
    Ok(name)
}

pub(crate) const NO_LIVE: &str = "Milestone does not allow you to watch this camera live";
pub(crate) const NO_PLAYBACK: &str = "Milestone does not allow you to play back the recordings of this camera";

pub fn routes() -> Router<App> {
    Router::new()
        .route("/api/session", get(session))
        .route("/api/login", post(login))
        .route("/api/logout", post(logout))
        .route("/api/signin/providers", get(external::providers))
        .route("/api/signin/start", post(external::start))
        .route("/api/signin/finish", post(external::finish))
        .route("/api/setup", post(setup))
        .route("/api/privacy/approve", post(approve_lift))
        .route("/api/status", get(status))
        .route("/api/assistant/chat", post(assistant::chat))
        .route("/api/assistant/entries", get(assistant::entries))
        .route("/api/assistant/proposals/{id}/apply", post(assistant::apply))
        .route("/api/assistant/proposals/{id}", delete(assistant::dismiss))
        .route("/api/settings/assistant", get(assistants::get).put(assistants::put_use))
        .route("/api/settings/assistant/entries", post(assistants::create))
        .route("/api/settings/assistant/entries/{id}", put(assistants::change).delete(assistants::remove))
        .route("/api/settings/assistant/test", post(assistants::test))
        .route("/api/settings/assistant/models", post(assistants::models))
        .route("/api/find", get(find::find))
        .route("/api/streams", get(streams::of_all))
        .route("/api/loginproviders", get(loginproviders::list).post(loginproviders::create))
        .route("/api/loginproviders/address", post(loginproviders::address))
        .route("/api/loginproviders/{id}", put(loginproviders::change).delete(loginproviders::remove))
        .route("/api/loginproviders/{id}/claims", post(loginproviders::add_claim))
        .route("/api/loginproviders/{id}/claims/{claim}", delete(loginproviders::remove_claim))
        .route("/api/settings/connection", get(get_connection).put(put_connection))
        .route("/api/settings/certificate", get(certificate::get).post(certificate::post))
        .route("/api/settings/certificate/self-signed", post(certificate::self_signed))
        .route("/api/data", get(data))
        .route("/api/data/local", get(local))
        .route("/api/basicusers", post(create_basic_user))
        .route("/api/basicusers/{sid}", get(get_basic_user).put(update_basic_user).delete(delete_basic_user))
        .route("/api/basicusers/{sid}/enabled", put(set_basic_user_enabled))
        .route("/api/roles/{id}/members", post(roles::add_role_members))
        .route("/api/roles/{id}/members/{sid}", delete(roles::remove_role_member))
        .route("/api/windows/resolve", post(resolve_windows))
        .route("/api/groups", post(save_group))
        .route("/api/groups/{id}", delete(delete_group))
        .route("/api/groups/{id}/members", post(add_group_members))
        .route("/api/groups/{id}/members/remove", post(remove_group_members))
        .route("/api/roleeditor/lookups", get(roles::lookups))
        .route("/api/roleeditor/roles", post(roles::create_role))
        .route("/api/roleeditor/roles/{id}/claims", get(loginproviders::role_claims).post(loginproviders::add_role_claim))
        .route("/api/roleeditor/roles/{id}/claims/remove", post(loginproviders::remove_role_claim))
        .route("/api/roleeditor/roles/{id}", get(roles::get_role).put(roles::update_role).delete(roles::delete_role))
        .route("/api/roleeditor/roles/{id}/overall", put(roles::put_overall))
        .route("/api/roleeditor/roles/{id}/overall/{ns}", get(roles::get_overall))
        .route("/api/roleeditor/overall", get(roles::get_overall_of_all))
        .route("/api/roleeditor/devices/{resource}", get(roles::devices))
        .route("/api/roleeditor/roles/{id}/devices/{resource}", get(roles::get_effective_device_permissions).put(roles::put_device_permissions))
        .route("/api/roleeditor/roles/{id}/devices/{resource}/{device}", get(roles::get_device_permissions))
        .route("/api/roleeditor/items", get(roleitems::kinds))
        .route("/api/roleeditor/roles/{id}/items/{kind}", get(roleitems::get_effective).put(roleitems::put_items))
        .route("/api/roleeditor/roles/{id}/items/{kind}/{item}", get(roleitems::get_own))
        .route("/api/roleeditor/roles/{id}/playback/{resource}/{thing}", get(roles::get_playback_limit).put(roles::put_playback_limit))
        .route("/api/roleeditor/roles/{id}/groups/{resource}", get(roles::get_groups).put(roles::put_group_permissions))
        .route("/api/roleeditor/roles/{id}/groups/{resource}/{group}", get(roles::get_group_permissions))
        .route("/api/audit", get(audit))
        .route("/api/audit/csv", get(logcsv::activity))
        .route("/api/milestone/logs/{kind}", get(milestone_log))
        .route("/api/milestone/logs/{kind}/facets", get(milestone_log_facets))
        .route("/api/milestone/logs/{kind}/csv", get(logcsv::milestone))
        .route("/api/milestone/events", get(eventlog::page))
        .route("/api/milestone/events/values", get(eventlog::values))
        .route("/api/milestone/events/csv", get(eventlog::csv))
        .route("/api/milestone/recorders", get(milestone_recorders))
        .route("/api/cameras/{id}", get(camera).put(update_camera))
        .route("/api/cameras/{id}/{part}", put(update_camera_part))
        .route("/api/cameras/{id}/streams", put(streams::change))
        .route("/api/cameras/{id}/storage", put(camera_storage))
        .route("/api/cameras/{id}/retrieve", get(edge::may_retrieve).post(edge::retrieve))
        .route("/api/hardware/{id}/password", put(hardware_password))
        .route("/api/hardware/{id}", get(hardware).put(update_hardware).delete(devadmin::remove_hardware))
        .route("/api/hardware/{id}/devices", get(devadmin::hardware_devices))
        .route("/api/hardware/{id}/actions", get(devadmin::hardware_actions))
        .route("/api/hardware/{id}/update", post(devadmin::update_hardware_data))
        .route("/api/hardware/{id}/move", post(devadmin::move_hardware))
        .route("/api/hardware/{id}/replace", post(devadmin::replace_hardware))
        .route("/api/devices/{kind}", get(devadmin::devices))
        .route("/api/devices/{kind}/{id}", get(devadmin::device).put(devadmin::update_device))
        .route("/api/devices/{kind}/{id}/{part}", put(devadmin::update_device_part))
        .route("/api/devices/metadata/{id}/packets", get(devadmin::metadata_packets))
        .route("/api/devices/metadata/{id}/recorded", get(devadmin::metadata_recorded))
        .route("/api/devices/outputs/{id}/switch", post(devadmin::switch_output))
        .route("/api/devicegroups/{kind}", get(devadmin::groups).post(devadmin::create_group))
        .route("/api/devicegroups/{kind}/{id}", put(devadmin::update_group).delete(devadmin::delete_group))
        .route("/api/devicegroups/{kind}/{id}/members", post(devadmin::add_members))
        .route("/api/devicegroups/{kind}/{id}/clear", post(devadmin::clear_permissions))
        .route("/api/devicegroups/{kind}/{id}/members/{device}", delete(devadmin::remove_member))
        .route("/api/servers", get(servers::list))
        .route("/api/recorders/{id}", get(servers::recorder).put(servers::update_recorder).delete(servers::remove_recorder))
        .route("/api/recorders/{id}/storages", post(servers::add_storage))
        .route("/api/recorders/{id}/busy", get(storagetasks::busy))
        .route("/api/recorders/{id}/{part}", put(servers::update_recorder_part))
        .route("/api/storages/{id}", put(servers::update_storage).delete(servers::remove_storage))
        .route("/api/storages/{id}/move", post(storagetasks::move_storage))
        .route("/api/storages/{id}/encryption", post(storagetasks::encryption))
        .route("/api/archives/{id}/move", post(storagetasks::move_archive))
        .route("/api/storages/{id}/default", post(servers::default_storage))
        .route("/api/storages/{id}/archives", post(archives::add))
        .route("/api/archives/{id}", put(archives::update).delete(archives::remove))
        .route("/api/devices/{kind}/{id}/failover", put(servers::device_failover))
        .route("/api/failover/groups", post(servers::create_group))
        .route("/api/failover/groups/{id}", get(servers::group).put(servers::update_group).delete(servers::delete_group))
        .route("/api/failover/servers/{id}", get(servers::failover_server).put(servers::update_failover_server))
        .route("/api/failover/servers/{id}/move", post(servers::move_failover_server))
        .route("/api/mobile/{id}", get(servers::mobile).put(servers::update_mobile))
        .route("/api/recorders/{id}/drivers", get(devadmin::drivers))
        .route("/api/tasks", get(devadmin::running))
        .route("/api/tasks/{id}/stop", post(devadmin::stop_task))
        .route("/api/site", get(servers::site).put(servers::update_site))
        .route("/api/recorders/{id}/scan", post(devadmin::scan))
        .route("/api/recorders/{id}/scan/express", post(devadmin::scan_express))
        .route("/api/recorders/{id}/hardware", post(devadmin::add_hardware))
        .route("/api/recorders/{id}/check/rtsp", post(devadmin::check_rtsp))
        .route("/api/recorders/{id}/check/onvif", post(devadmin::check_onvif))
        .route("/api/hardware/{id}/{part}", put(update_hardware_part))
        .route("/api/licenses", get(licenses::get_page))
        .route("/api/licenses/devices", get(licenses::get_devices))
        .route("/api/licenses/{what}", post(licenses::act))
        .route("/api/viewing/cameras", get(viewing::cameras))
        .route("/api/viewing/xprotect", get(viewing::xprotect))
        .route("/api/viewing/xprotect/groups/{id}", put(viewing::rename_folder).delete(viewing::delete_folder))
        .route("/api/viewing/xprotect/groups/{id}/groups", post(viewing::create_folder))
        .route("/api/viewing/xprotect/groups/{id}/views", post(viewing::create_xview))
        .route("/api/viewing/xprotect/views/{id}", put(viewing::update_xview).delete(viewing::delete_xview))
        .route("/api/viewing/xprotect/views/{id}/move", post(viewing::move_xview))
        .route("/api/viewing/viewgroups", get(viewing::view_groups))
        .route("/api/viewing/viewgroups/{id}", delete(viewing::delete_view_group))
        .route("/api/viewing/alarmviews", get(alarmviews::seen))
        .route("/api/viewitems/alarmviews", get(alarmviews::list).post(alarmviews::create))
        .route("/api/viewitems/alarmviews/{id}", get(alarmviews::one).put(alarmviews::change).delete(alarmviews::remove))
        .route("/api/viewing/dashboards", get(dashboards::seen))
        .route("/api/viewing/dashboards/{id}", get(dashboards::seen_one))
        .route("/api/viewitems/dashboards", get(dashboards::list).post(dashboards::create))
        .route("/api/viewitems/dashboards/{id}", get(dashboards::one).put(dashboards::change).delete(dashboards::remove))
        .route("/api/viewitems/dashboards/{id}/copy", post(dashboards::copy))
        .route("/api/viewing/maps", get(maps::seen))
        .route("/api/viewing/maps/{id}", get(maps::seen_one))
        .route("/api/viewing/maps/{id}/picture", get(maps::picture_seen))
        .route("/api/viewing/maptiles/{server}/{z}/{x}/{y}", get(tiles::tile))
        .route("/api/viewing/mapassets/{server}/{*asset}", get(tiles::asset))
        .route("/api/viewing/mapbase", get(tiles::base))
        .route("/api/viewing/mapsearch", get(tiles::search))
        .route("/api/viewing/smartmap", get(smartmap::view_cell))
        .route("/api/viewitems/maps", get(maps::list).post(maps::create))
        .route("/api/viewitems/maps/drawing", post(maps::drawing_read).layer(axum::extract::DefaultBodyLimit::max(maps::DRAWING_AT_MOST)))
        .route("/api/viewitems/maps/{id}", get(maps::one).put(maps::change).delete(maps::remove))
        .route("/api/viewitems/maps/{id}/copy", post(maps::copy))
        .route("/api/viewitems/maps/{id}/picture", put(maps::picture_put).layer(axum::extract::DefaultBodyLimit::max(maps::DRAWING_AT_MOST)).delete(maps::picture_remove))
        .route("/api/viewitems/smartmap/cameras", get(smartmap::cameras))
        .route("/api/viewitems/smartmap/devices", get(smartmap::devices))
        .route("/api/viewitems/smartmap/locations", post(smartmap::create_location))
        .route("/api/viewitems/smartmap/locations/{id}", put(smartmap::change_location).delete(smartmap::delete_location))
        .route("/api/viewitems/smartmap/servers", get(smartmap::servers))
        .route("/api/viewitems/tileservers", get(tileservers::list).post(tileservers::create))
        .route("/api/viewitems/tileservers/test", post(tileservers::test))
        .route("/api/viewitems/tileservers/{id}", put(tileservers::change).delete(tileservers::remove))
        .route("/api/viewing/snapshot", post(viewing::snapshot))
        .route("/api/archive", get(viewing::archive))
        .route("/api/viewing/sound", get(viewing::microphones))
        .route("/api/sound/{camera}", get(viewing::sound))
        .route("/api/archive/sequence", get(viewing::sequence))
        .route("/api/bookmarks", get(bookmarks::list).post(bookmarks::create))
        .route("/api/bookmarks/{id}", put(bookmarks::change).delete(bookmarks::remove))
        .route("/api/locks", get(locks::list).post(locks::create))
        .route("/api/locks/{id}", delete(locks::remove))
        .route("/api/archive/timelines", get(viewing::timelines))
        .route("/api/archive/lapse", get(viewing::lapse))
        .route("/api/archive/search", get(metasearch::search))
        .route("/api/archive/boxes", get(metasearch::boxes))
        .route("/api/archive/search/check", get(metasearch::check))
        .route("/api/archive/search/picture", get(metasearch::picture))
        .route("/api/exports", get(viewing::exports).post(viewing::start_export))
        .route("/api/exports/{id}", delete(viewing::remove_export))
        .route("/api/exports/{id}/file", get(viewing::export_file))
        .route("/api/exports/{id}/video", get(viewing::export_video))
        .route("/api/alarmdefs", get(alarmdefs::list).post(alarmdefs::create))
        .route("/api/alarmdefs/template", get(alarmdefs::template))
        .route("/api/alarmdefs/choices", get(alarmdefs::choices_route))
        .route("/api/alarmdefs/{id}", get(alarmdefs::one).put(alarmdefs::change).delete(alarmdefs::remove))
        .route("/api/alarmdefs/{id}/copy", post(alarmdefs::copy))
        .route("/api/rules", get(rules::list).post(rules::create))
        .route("/api/rules/draft", post(rules::draft))
        .route("/api/rules/draft/stop", post(rules::draft_stop))
        .route("/api/rules/stops", get(rules::stop_table))
        .route("/api/rules/export", get(rules::export))
        .route("/api/rules/import", post(rules::import))
        .route("/api/rules/{id}", get(rules::one).put(rules::change).delete(rules::remove))
        .route("/api/rules/{id}/replace", post(rules::replace))
        .route("/api/rules/{id}/copy", post(rules::copy))
        .route("/api/rules/{id}/remove-unreadable", post(rules::remove_unreadable))
        .route("/api/rules/things/{kind}", get(rules::things))
        .route("/api/events/{kind}", get(events::list).post(events::create))
        .route("/api/events/{kind}/template", get(events::template))
        .route("/api/events/{kind}/{id}", get(events::one).put(events::change).delete(events::remove))
        .route("/api/events/userevents/{id}/trigger", post(events::trigger))
        .route("/api/events/timeprofiles/{id}/calendar", post(timeprofiles::calendar))
        .route("/api/alarms", get(alarms::list))
        .route("/api/alarms/changes", get(alarms::changes))
        .route("/api/alarms/act", post(alarms::act))
        .route("/api/alarms/people", get(assignees::people))
        .route("/api/alarms/stats", get(alarmstats::stats))
        .route("/api/alarms/stats/csv", get(alarmstats::csv))
        .route("/api/alarms/stats/pdf", get(alarmstats::pdf))
        .route("/api/alarms/{id}", get(alarms::one))
        .route("/api/ptz/{camera}", get(viewing::ptz))
        .route("/api/ptz/{camera}/capabilities", get(viewing::ptz_capabilities))
        .route("/api/patrols/{camera}", get(patrols::list).post(patrols::create))
        .route("/api/patrols/{camera}/running", get(patrols::running))
        .route("/api/patrols/{camera}/{id}", put(patrols::change).delete(patrols::remove))
        .route("/api/patrols/{camera}/{id}/start", post(patrols::start))
        .route("/api/patrols/{camera}/{id}/stop", post(patrols::stop))
        .route("/api/patrols/{camera}/{id}/usedby", get(patrols::used))
        .route("/api/presets/{camera}", get(presets::list).post(presets::create))
        .route("/api/presets/{camera}/go", post(presets::go))
        .route("/api/presets/{camera}/position", get(presets::position))
        .route("/api/presets/{camera}/usedby", get(presets::all_used))
        .route("/api/presets/{camera}/import", post(presets::import))
        .route("/api/presets/{camera}/{id}", put(presets::change).delete(presets::remove))
        .route("/api/presets/{camera}/{id}/default", post(presets::make_default))
        .route("/api/presets/{camera}/{id}/usedby", get(presets::used))
        .route("/api/status/system", get(crate::sysstatus::get_system))
        .route("/api/status/hardware", get(crate::sysstatus::get_hardware))
        .route("/api/status/devices", get(crate::sysstatus::get_devices))
        .route("/api/status/devices/{id}", get(crate::sysstatus::get_device))
        .route("/api/status/io", get(crate::iostatus::get_io))
        .route("/api/status/mobile", get(crate::mobilestatus::get_mobile))
        .route("/api/status/online", get(crate::mip::get_online))
        .route("/api/status/refresh", post(crate::sysstatus::post_refresh))
        .route("/api/live/{camera}", get(live_view))
        .route("/api/walls", get(walls::list).post(walls::create))
        .route("/api/walls/{id}", put(walls::change).delete(walls::remove))
        .route("/api/walls/{id}/show", post(walls::show_now))
        .route("/api/wall", get(walls::socket))
        .route("/api/warnings/dismiss", post(warnings::dismiss))
        .route("/api/workschedules", post(save_work_schedule))
        .route("/api/workschedules/{id}", delete(delete_work_schedule))
        .route("/api/log", get(log_view))
        .route("/api/log/csv", get(logcsv::log))
        .route("/api/statistics", delete(statistics::delete_all))
        .route("/api/statistics/settings", get(statistics::settings).put(statistics::put_settings))
        .route("/api/statistics/{part}", get(statistics::read))
        .route("/api/statistics/{part}/csv", get(statistics::csv))
        .route("/api/log/settings", get(get_log_settings).put(put_log_settings))
        .route("/api/clientlog", post(client_log))
        .route("/api/tour/shown", post(tour_shown))
        .route("/api/settings/port", get(port::get).put(port::put))
        .route("/api/settings/terms", get(terms::get).post(terms::put))
        .route("/api/settings/updates", get(updates::get).put(updates::put))
        .route("/api/settings/updates/check", post(updates::check_now))
        .route("/api/settings/report", post(support::build))
        .route("/api/settings/report/{id}", get(support::download))
        .route("/api/reports", get(reports))
        .route("/api/folders", get(folders))
        .route("/api/reports/settings", put(put_report_settings))
        .route("/api/reports/run", post(run_report))
        .route("/api/reports/cancel", post(cancel_report))
        .route("/api/reports/{id}", delete(delete_report))
        .route("/api/reports/{id}/{kind}", get(report_file))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_end_line_of_a_route_shows_no_secret_and_no_reason_of_its_address() {
        assert_eq!(shown_query("/api/x", Some("cameras=a,b&time=5&reason=Theft%20at%20the%20gate%20%7C%20ask%20Anna")), "?cameras=a,b&time=5&reason=(given)");
        assert_eq!(shown_query("/api/x", Some("Reason=x&password=pw&slc=M01")), "?Reason=(given)&password=***&slc=***");
        // An empty reason is no reason: what the line says matches what the service decided.
        assert_eq!(shown_query("/api/x", Some("cameras=a&reason=")), "?cameras=a&reason=");
        assert_eq!(shown_query("/api/x", None), "");
        assert_eq!(shown_query("/api/viewing/mapsearch", Some("q=Vienna%20Hauptbahnhof")), "?q=(given)");
        assert_eq!(shown_query("/api/find", Some("q=gate&kinds=camera&limit=5")), "?q=(given)&kinds=camera&limit=5");
        assert_eq!(shown_query("/api/find", Some("%71=anna&Q=anna&other=anna&disabled=no")), "?q=(given)&disabled=no");
        assert!(shown_query("/api/find", Some(&format!("kinds={}", "a".repeat(1000)))).chars().count() <= 320);
    }

    #[test]
    fn camera_changes_take_only_what_may_be_changed() {
        let ok = item_changes(&CAMERA, &json!({ "name": " Gate ", "enabled": false, "coverageDepth": 7.5, "prebufferSeconds": 5.0, "gisPoint": "POINT  ( 12.5   55.7 )", "coverageDirection": -0.25, "coverageFieldOfView": 1 })).unwrap();
        assert_eq!(Value::Object(ok), json!({ "name": "Gate", "enabled": false, "coverageDepth": 7.5, "prebufferSeconds": 5, "gisPoint": "POINT (12.5 55.7)", "coverageDirection": -0.25, "coverageFieldOfView": 1.0 }));
        assert_eq!(item_changes(&CAMERA, &json!({ "gisPoint": "" })).unwrap()["gisPoint"], "POINT EMPTY");
        // Whole numbers are not rounded, and what is refused is said with the name people know.
        let said = |asked: Value| item_changes(&CAMERA, &asked).unwrap_err();
        assert_eq!(said(json!({ "prebufferSeconds": 3.7 })), "Pre-buffer seconds must be a whole number");
        assert_eq!(said(json!({ "prebufferSeconds": 99999 })), "Pre-buffer seconds must be between 0 and 3600");
        assert_eq!(said(json!({ "prebufferSeconds": -1 })), "Pre-buffer seconds must be between 0 and 3600");
        assert_eq!(said(json!({ "coverageDepth": "x" })), "Coverage depth must be a number");
        assert_eq!(item_changes(&CAMERA, &json!({ "edgeStorageEnabled": true })).unwrap()["edgeStorageEnabled"], true);
        assert!(item_changes(&CAMERA, &json!({ "edgeStoragePlaybackEnabled": true })).is_err());
        // What no page offers is not taken (9).
        for key in ["recordingFramerate", "recordKeyframesOnly", "prebufferInMemory"] { assert!(item_changes(&CAMERA, &json!({ key: 1 })).is_err() && item_changes(&MICROPHONE, &json!({ key: true })).is_err(), "{key}"); }
        assert_eq!(said(json!({ "manualRecordingTimeoutMinutes": 0 })), "Manual recording timeout minutes must be between 1 and 1440");
        assert_eq!((label("coverageFieldOfView"), label("recordKeyframesOnly"), label("name")), ("Coverage field of view".into(), "Record keyframes only".into(), "Name".into()));
        // A name of 256 characters is taken, a longer one refused: Milestone would cut it off.
        assert!(item_changes(&CAMERA, &json!({ "name": "n".repeat(256) })).is_ok() && item_changes(&HARDWARE, &json!({ "name": "ä".repeat(256) })).is_ok());
        assert_eq!(said(json!({ "name": "n".repeat(257) })), "A name can have at most 256 characters");
        assert!(item_changes(&HARDWARE, &json!({ "name": "n".repeat(257) })).is_err() && item_changes(&CAMERA, &json!({ "name": "a\u{0}b" })).is_err());
        for wrong in [json!({ "name": "" }), json!({ "enabled": "yes" }), json!({ "prebufferSeconds": -1 }), json!({ "recordingStorage": "x" }), json!({ "id": "x" }), json!([1]),
            json!({ "gisPoint": "POINT (200 10)" }), json!({ "gisPoint": "here" }), json!({ "gisPoint": "POINT (1)" }), json!({ "coverageFieldOfView": 90 }), json!({ "coverageFieldOfView": -0.1 }), json!({ "coverageDirection": 90 }), json!({ "coverageDirection": -1.1 }), json!({ "address": "http://192.0.2.1/" })] {
            assert!(item_changes(&CAMERA, &wrong).is_err(), "{wrong}");
        }
        for kind in [&MICROPHONE, &SPEAKER, &INPUT, &OUTPUT] {
            assert!(item_changes(kind, &json!({ "gisPoint": "POINT (12.5 55.7)" })).is_ok() && item_changes(kind, &json!({ "gisPoint": "POINT (200 10)" })).is_err(), "{}", kind.word);
        }
        assert!(item_changes(&METADATA, &json!({ "gisPoint": "POINT (12.5 55.7)" })).is_err());
        assert!(item_id(&CAMERA, "c11c11cc-111c-cccc-1111-11c111111111").is_ok());
        assert!(item_id(&CAMERA, "../roles/d72e17eb-865f-ffec-2353-44b9608").is_err());
        let unknown = item_id(&CAMERA, &"a".repeat(36)).err().unwrap();
        assert_eq!((unknown.0, &unknown.1["error"]), (StatusCode::NOT_FOUND, &json!("This camera no longer exists")));
        assert_eq!(item_id(&HARDWARE, &"-".repeat(36)).err().unwrap().1["error"], "This hardware no longer exists");
    }

    #[test]
    fn hardware_changes_take_only_what_may_be_changed() {
        let ok = item_changes(&HARDWARE, &json!({ "name": " Door north ", "description": "", "enabled": true, "address": "https://192.0.2.48", "userName": " root " })).unwrap();
        assert_eq!(Value::Object(ok), json!({ "name": "Door north", "description": "", "enabled": true, "address": "https://192.0.2.48/", "userName": "root" }));
        assert_eq!(item_changes(&HARDWARE, &json!({ "address": "http://camera.example:8080/" })).unwrap()["address"], "http://camera.example:8080/");
        for wrong in [json!({ "name": " " }), json!({ "password": "x" }), json!({ "model": "x" }), json!({ "hardwareDriverPath": {} }), json!({ "enabled": 1 }), json!({ "userName": "" }), json!({ "shortName": "x" }),
            json!({ "address": "192.0.2.5" }), json!({ "address": "ftp://192.0.2.5/" }), json!({ "address": "http://root:secret@192.0.2.5/" }), json!({ "address": "http://192.0.2.5/axis-cgi?x=1" }), json!({ "address": "" })] {
            assert!(item_changes(&HARDWARE, &wrong).is_err(), "{wrong}");
        }
    }

    #[test]
    fn only_ids_go_into_addresses_at_milestone() {
        assert_eq!(role_id("3bbbb33b-3B3b-b3b3-b333-3b333bB3BbB3").ok().as_deref(), Some("3bbbb33b-3b3b-b3b3-b333-3b333bb3bbb3"));
        assert_eq!(user_id("22aa22aa-2a22-a2aa-222a-aa22222222aa").ok().as_deref(), Some("22aa22aa-2a22-a2aa-222a-aa22222222aa"));
        assert_eq!(user_id("S-1-5-21-1004336348-1177238915-682003330-1001").ok().as_deref(), Some("S-1-5-21-1004336348-1177238915-682003330-1001"));
        // What "%3F", "%23" and "../" in an address become before the id is looked at.
        for wrong in ["", "x", "3bbbb33b-3b3b-b3b3-b333-3b333bb3bbb3?task=ChangePasswordBasicUser", "3aaab65d-0e6d-f5a0-b588-1a932de1ed?9", "3aaab65d-0e6d-f5a0-b588-1a932de1ed#a", "../roles/3aaab65d-0e6d-f5a0-b588-1a932d",
            "S-1-5-21?task=x", "S-1-5/../roles", "S-1-5-21-", "S-1-", "S-1-5 21", "S-1-5-21#"] {
            assert!(user_id(wrong).is_err(), "{wrong:?}");
            assert!(role_id(wrong).is_err(), "{wrong:?}");
        }
        assert!(role_id("S-1-5-21-1004336348").is_err());
        assert_eq!(roles::device_resource("cameras").ok(), Some("cameras"));
        for wrong in ["roles", "cameras/1", "cameras?x", "../cameras", "Cameras", ""] {
            assert!(roles::device_resource(wrong).is_err(), "{wrong:?}");
        }
    }

    #[test]
    fn activity_gets_short_values_and_never_a_secret() {
        let lines = |v: Value| {
            let mut out = vec![];
            changed_values(&v, "", None, &mut out).map(|_| out)
        };
        // The first 200 characters, and how many more there were (the quotes count).
        assert_eq!(lines(json!({ "a": "x".repeat(500) })).unwrap(), [format!("a: \"{}… (302 more characters)", "x".repeat(199))]);
        assert_eq!(lines(json!({ "a": "x".repeat(198), "n": 12 })).unwrap(), [format!("a: \"{}\"", "x".repeat(198)), "n: 12".to_string()]);
        // The largest value that is meant, the mask of a 64x64 grid with every cell marked, is taken; much more is not.
        let cells: String = (0..64).flat_map(|y| (0..64).map(move |x| format!("<cell x=\"{x}\" y=\"{y}\" methodId=\"1\" />"))).collect();
        let mask = format!("<mask><methods><solid id=\"0\" motionDetection=\"false\" removable=\"false\" /><blur id=\"1\" level=\"3\" motionDetection=\"true\" removable=\"true\" /></methods><grid size=\"64x64\"><cells>{cells}</cells></grid></mask>");
        assert!(mask.len() > 64 * 1024 && mask.len() * 3 / 2 < VALUE_AT_MOST, "{}", mask.len());
        assert_eq!(lines(json!({ "privacyMaskXml": mask })).unwrap(), ["privacyMaskXml: a mask of 4096 cells"]);
        assert_eq!(lines(json!({ "excludeRegions": "1".repeat(4096) })).unwrap(), ["excludeRegions: 4096 of 4096 cells"]);
        let huge = lines(json!({ "list": [{}, { "text": "x".repeat(VALUE_AT_MOST + 1) }] })).unwrap_err();
        assert!(huge.starts_with("list 2.text is too long"), "{huge}");
        assert!(part_changes(&CAMERA, "settings", &json!({ "settings": { "text": "<mask>".repeat(VALUE_AT_MOST / 6 + 1) } }), None).is_err());
        // A value named like a secret is said to have changed, whatever it is, and such a change is refused anyway.
        assert_eq!(lines(json!({ "s": { "snmpCommunity": "private", "apiKey": { "deep": "k" }, "accessToken": ["t"], "port": 1 } })).unwrap(), ["s.snmpCommunity: (changed)", "s.apiKey: (changed)", "s.accessToken: (changed)", "s.port: 1"]);
        for secret in ["snmpCommunity", "keyPassphrase", "clientSecret", "accessToken", "apiKey", "api_key", "password"] {
            assert!(part_changes(&HARDWARE, "hardwareDriverSettings", &json!({ "hardwareDriverSettings": { secret: "x" } }), None).is_err(), "{secret}");
        }
        // An empty list is a change (the last related device taken away); an empty object is a place that stays.
        assert_eq!(part_changes(&CAMERA, "clientSettings", &json!({ "related": [] }), None).unwrap(), ["related: none"]);
        assert!(part_changes(&CAMERA, "hardwareDeviceEvents", &json!({ "hardwareDeviceEvent": [{}, {}] }), None).unwrap().is_empty());
        assert!(part_changes(&CAMERA, "clientSettings", &json!({}), None).unwrap().is_empty());
    }

    #[test]
    fn a_few_changed_values_are_written_down_with_what_they_were() {
        let old = json!({ "displayName": "Settings", "stream": [{ "fps": "30" }, { "fps": "15", "codec": "H.264" }], "ptzEnabled": false, "privacyMaskXml": "<mask>".repeat(40), "snmpCommunity": "public", "shortcut": null });
        let said = |changes: Value| {
            let mut lines = part_changes(&CAMERA, "settings", &changes, Some(&old)).unwrap();
            lines.sort();
            lines
        };
        assert_eq!(said(json!({ "stream": [{}, { "fps": "8" }], "ptzEnabled": true })), ["ptzEnabled: false -> true", "stream 2.fps: \"15\" -> \"8\""]);
        // What was not there before, what is long and what is a list is said as it is now.
        assert_eq!(said(json!({ "stream": [{}, {}, { "fps": "8" }], "new": 1, "shortcut": 4 })), ["new: 1", "shortcut: null -> 4", "stream 3.fps: \"8\""]);
        assert_eq!(said(json!({ "privacyMaskXml": format!("<mask>{}", "<cell x=\"1\" y=\"1\" methodId=\"0\" />".repeat(9)) })), ["privacyMaskXml: a mask of 9 cells"]);
        assert_eq!(said(json!({ "related": [] })), ["related: none"]);
        let mut out = vec![];
        changed_values(&json!({ "snmpCommunity": "private" }), "", Some(&old), &mut out).unwrap();
        assert_eq!(out, ["snmpCommunity: (changed)"], "never a secret, old or new");
    }

    #[test]
    fn a_write_must_come_from_a_page_of_this_service_or_from_no_page() {
        let with = |pairs: &[(&str, &str)]| pairs.iter().map(|(k, v)| (header::HeaderName::from_bytes(k.as_bytes()).unwrap(), v.parse().unwrap())).collect::<HeaderMap>();
        let https = |pairs: &[(&str, &str)]| same_origin(&with(pairs), None, true);
        assert!(https(&[("host", "openxclient.example:5290"), ("origin", "https://openxclient.example:5290")]));
        assert!(https(&[("host", "OpenXClient.Example:5290"), ("origin", "https://openxclient.example:5290")]));
        assert!(https(&[("host", "localhost:5290"), ("origin", "https://localhost:5290"), ("sec-fetch-site", "same-origin")]));
        // The usual port, written or not, and an IPv6 address.
        assert!(https(&[("host", "openxclient.example"), ("origin", "https://openxclient.example")]) && https(&[("host", "openxclient.example:443"), ("origin", "https://openxclient.example")]));
        assert!(https(&[("host", "[::1]:5290"), ("origin", "https://[::1]:5290")]));
        // Another scheme, host or port is another origin; so is "null" and what is no origin at all.
        for origin in ["http://localhost:5290", "https://localhost", "https://localhost:5291", "https://evil.example", "https://localhost:5290.evil.example", "https://evil.example@localhost:5290", "null", "localhost:5290", "", "ftp://localhost:5290"] {
            assert!(!https(&[("host", "localhost:5290"), ("origin", origin)]), "{origin}");
        }
        assert!(!https(&[("origin", "https://localhost:5290")]), "no host to compare with");
        // Over HTTP/2 the host is in the address of the request.
        assert!(same_origin(&with(&[("origin", "https://localhost:5290")]), Some("localhost:5290"), true));
        assert!(!same_origin(&with(&[("origin", "https://localhost:5290"), ("host", "localhost:5290")]), Some("other:5290"), true));
        // No Origin: a script (tools\\shifttest.ps1, curl) is taken, a browser that says it comes from elsewhere is not.
        assert!(https(&[("host", "localhost:5290")]) && https(&[("host", "localhost:5290"), ("sec-fetch-site", "same-origin")]));
        for site in ["cross-site", "same-site", "none", ""] {
            assert!(!https(&[("host", "localhost:5290"), ("sec-fetch-site", site)]), "{site}");
        }
        // Started with --http: http, and https for what ends TLS in front of it.
        let http = |pairs: &[(&str, &str)]| same_origin(&with(pairs), None, false);
        assert!(http(&[("host", "localhost:5290"), ("origin", "http://localhost:5290")]) && http(&[("host", "openxclient.example"), ("origin", "https://openxclient.example")]));
        assert!(http(&[("host", "openxclient.example"), ("origin", "http://openxclient.example:80")]) && !http(&[("host", "localhost:5290"), ("origin", "http://localhost")]));
        assert!(!http(&[("host", "localhost:5290"), ("origin", "http://evil.example:5290")]));
    }

    #[test]
    fn what_axum_refuses_by_itself_is_said_as_a_sentence() {
        let post = Method::POST;
        assert_eq!(rejection(StatusCode::UNPROCESSABLE_ENTITY, &post, "Failed to deserialize the JSON body into the target type: missing field `address` at line 1 column 2"), "The request does not fit this address: missing field `address`.");
        assert_eq!(rejection(StatusCode::UNPROCESSABLE_ENTITY, &post, "Failed to deserialize the JSON body into the target type: grid.cols: invalid type: string \"a, expected b\", expected u32 at line 1 column 2"), "The request does not fit this address: grid.cols: invalid type, expected u32.");
        assert_eq!(rejection(StatusCode::BAD_REQUEST, &post, "Failed to parse the request body as JSON: expected value at line 1 column 1"), "The request is not valid JSON.");
        assert_eq!(rejection(StatusCode::UNSUPPORTED_MEDIA_TYPE, &post, "Expected request with `Content-Type: application/json`"), "The request must be JSON, with Content-Type: application/json.");
        assert_eq!(rejection(StatusCode::PAYLOAD_TOO_LARGE, &post, "Failed to buffer the request body: length limit exceeded"), "The request is too large.");
        assert_eq!(rejection(StatusCode::METHOD_NOT_ALLOWED, &Method::PATCH, ""), "This address does not take PATCH.");
        assert_eq!(rejection(StatusCode::BAD_REQUEST, &post, "Invalid URL: UUID parsing failed"), "This request is not valid.");
        assert_eq!(rejection(StatusCode::NOT_FOUND, &Method::GET, "Not found"), "There is no such address.");
    }

    #[tokio::test]
    async fn a_plain_refusal_becomes_json_and_everything_else_stays() {
        let read = |r: Response| async move { (r.status(), String::from_utf8_lossy(&axum::body::to_bytes(r.into_body(), 4096).await.unwrap()).to_string()) };
        let plain = (StatusCode::UNPROCESSABLE_ENTITY, "Failed to deserialize the JSON body into the target type: missing field `name` at line 1 column 2").into_response();
        assert_eq!(read(as_sentence(plain, &Method::POST).await).await, (StatusCode::UNPROCESSABLE_ENTITY, "{\"error\":\"The request does not fit this address: missing field `name`.\"}".into()));
        let limit = (StatusCode::BAD_REQUEST, "Failed to buffer the request body: length limit exceeded").into_response();
        assert_eq!(read(as_sentence(limit, &Method::PUT).await).await.0, StatusCode::PAYLOAD_TOO_LARGE);
        assert_eq!(read(as_sentence(bad("Name is required").into_response(), &Method::POST).await).await.1, "{\"error\":\"Name is required\"}");
        assert_eq!(read(as_sentence((StatusCode::OK, "file").into_response(), &Method::GET).await).await, (StatusCode::OK, "file".into()));
    }

    #[test]
    fn what_milestone_no_longer_has_is_a_404_only_where_one_thing_was_asked_for() {
        let ms = |status| MsError { message: format!("GET cameras/x failed ({status}): raw text of the request"), status: Some(status), bad_login: false };
        let said = |e: ApiError| (e.0, e.1["error"].as_str().unwrap_or("").to_string());
        // By itself a 404 of Milestone is a failure like any other, with what it said: nobody knows what was asked for.
        assert_eq!(said(ms(404).into()), (StatusCode::BAD_GATEWAY, "GET cameras/x failed (404): raw text of the request".into()));
        assert_eq!(refused(ms(404)).0, StatusCode::BAD_GATEWAY);
        // A request about one thing says that this thing is gone.
        assert_eq!(said(gone("This camera")(ms(404))), (StatusCode::NOT_FOUND, "This camera no longer exists".into()));
        assert_eq!(said(devadmin::lost("This group")(ms(404))), (StatusCode::NOT_FOUND, "This group no longer exists".into()));
        assert_eq!(said(part_refused(&HARDWARE, ms(404))), (StatusCode::NOT_FOUND, "This hardware no longer exists".into()));
        // A part Milestone does not have for the item is not an item that is gone.
        let unknown = MsError { message: "PATCH cameras/1/fisheyeLenses/1 failed (404): Unknown resource: fisheyeLenses".into(), status: Some(404), bad_login: false };
        assert_eq!(said(part_refused(&CAMERA, unknown)), (StatusCode::NOT_FOUND, "Milestone does not have this part for this camera".into()));
        let gone_400 = MsError { message: "PATCH hardware/1/hardwareDriverSettings/1 failed (400): The hardware does not exist. The system could not retrieve its settings.".into(), status: Some(400), bad_login: false };
        assert_eq!(said(part_refused(&HARDWARE, gone_400.clone())).1, "This hardware no longer exists");
        assert_eq!(part_refused(&CAMERA, gone_400).0, StatusCode::BAD_REQUEST);
        // At a login and on the Configuration page a 404 means a wrong address.
        assert_eq!(said(no_milestone("https://vms.example")(ms(404))), (StatusCode::BAD_GATEWAY, "No Milestone management server answers at https://vms.example (404 Not Found). Check the address.".into()));
        // Anything else is a fixed sentence: what answered at the address is not repeated to whoever asks.
        assert_eq!(said(no_milestone("https://vms.example")(ms(500))).1, "The Milestone management server answered with an error (500). The log of the service says more.");
        assert_eq!(said(no_milestone("https://vms.example")(MsError::new("https://vms.example did not answer: <html>secret words</html>"))).1, "The Milestone management server did not answer. The log of the service says more.");
        // Who sets the address (the Configuration page, the first setup) is told the cause; who signs in is not.
        let unreached = |cause: &str| MsError::new(format!("https://vms.example did not answer ({cause}): words of the system (os error 1)."));
        let told = |e: MsError| (said(why_not("https://vms.example")(e.clone())).1, said(no_milestone("https://vms.example")(e)).1);
        let plain = "The Milestone management server did not answer. The log of the service says more.";
        assert_eq!(told(unreached(crate::milestone::NO_SUCH_NAME)), ("The name in https://vms.example does not resolve to an address. Check the spelling, and whether this computer finds the server by that name.".into(), plain.into()));
        assert_eq!(told(unreached(crate::milestone::CONNECTION_REFUSED)), ("The computer at https://vms.example refused the connection: nothing listens at this address and port.".into(), plain.into()));
        assert_eq!(told(unreached(crate::milestone::NOT_IN_TIME)), ("https://vms.example did not answer in time. Check the address, and whether a firewall stands between this computer and the server.".into(), plain.into()));
        assert!(told(unreached(crate::milestone::UNTRUSTED)).0.starts_with("The certificate of https://vms.example is not trusted by this computer."));
        assert_eq!(told(MsError::new("https://vms.example did not answer: something else")), (plain.into(), plain.into()));
        let sent_on = MsError { message: "Login failed (301): This address sends on to https://vms.example. Type that address.".into(), status: Some(301), bad_login: false };
        assert_eq!(told(sent_on), ("This address sends on to https://vms.example. Type that address.".into(), "The Milestone management server answered with an error (301). The log of the service says more.".into()));
        assert_eq!(said(why_not("https://vms.example")(ms(404))).1, "No Milestone management server answers at https://vms.example (404 Not Found). Check the address.");
        // Every other failure of Milestone stays what it was.
        assert_eq!((gone("This camera")(ms(500)).0, ApiError::from(ms(502)).0, refused(ms(500)).0, devadmin::lost("x")(ms(500)).0), (StatusCode::BAD_GATEWAY, StatusCode::BAD_GATEWAY, StatusCode::BAD_GATEWAY, StatusCode::BAD_GATEWAY));
        // What Milestone does not allow the user who is signed in: a 403 with a plain sentence, without the request.
        let forbidden = MsError { message: "PATCH cameras/1 failed (403): You do not have sufficient permissions to complete the operation.".into(), status: Some(403), bad_login: false };
        for made in [ApiError::from(forbidden.clone()), refused(forbidden.clone()), gone("This camera")(forbidden.clone()), devadmin::lost("x")(forbidden.clone())] {
            assert_eq!(said(made), (StatusCode::FORBIDDEN, "Milestone does not allow you to do this: You do not have sufficient permissions to complete the operation".into()));
        }
        assert_eq!(super::said(&ms(403)), "Milestone does not allow you to do this: raw text of the request");
        assert_eq!(super::said(&MsError { message: "POST x failed (403): ".into(), status: Some(403), bad_login: false }), "Milestone does not allow you to do this: it gave no reason");
        assert_eq!(super::said(&ms(500)), "GET cameras/x failed (500): raw text of the request");
        assert_eq!(devadmin::lost("x")(MsError { message: "PATCH x failed (400): Property: Name - too long".into(), status: Some(400), bad_login: false }).0, StatusCode::BAD_REQUEST);
        assert_eq!(ApiError::from(MsError::new("https://x did not answer")).0, StatusCode::BAD_GATEWAY);
    }

    // ---------- through the router, as a browser or a script reaches the service

    use crate::recorders::tests::{stand_in, temp_store};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    /// What a stand-in was asked: who or what, and the line or the body.
    type Calls = Arc<Mutex<Vec<(String, String)>>>;

    const TOKEN: &str = "{\"access_token\":\"t\",\"expires_in\":3600}";

    /// Signs `user` in without asking anyone: the session `token` with a client of that user's own at `base`.
    pub(super) fn sign_in(app: &App, token: &str, user: &str, admin: bool, base: &str) -> Me {
        let client = Milestone::for_user(&ConnectionSettings { server_url: base.into(), username: user.into(), password: Some("x".into()), ..Default::default() }).unwrap();
        let me = Me::new(user.into(), format!("S-{user}"), admin, Arc::new(client));
        app.sessions.lock().unwrap().insert(token.into(), Session::new(me.clone(), false));
        me
    }

    /// The service on a port of its own, over http, with one session ("oxc_session=tok" of "tester",
    /// an administrator, whose own client goes to `milestone` too), with the service
    /// connected to `milestone` when one is given. `whole`: with everything main.rs puts before
    /// the routes; without it `to_the_end` is left out, to see what that is there for.
    pub(super) async fn served(name: &str, milestone: Option<&str>, whole: bool) -> (App, std::net::SocketAddr) {
        let store = temp_store(name);
        let (listener, port, moves) = crate::port::at_start(&store, "127.0.0.1:0".parse().unwrap()).await.unwrap();
        let address = port.listen();
        let conn = Arc::new(Conn::new(store.clone()));
        let recorders = Arc::new(crate::recorders::Recorders::new(conn.clone(), store.clone()));
        let live = crate::live::Live::new(conn.clone(), recorders.clone(), store.clone());
        let app: App = Arc::new(AppState {
            store: store.clone(),
            conn: conn.clone(),
            worker: Arc::new(Worker::default()),
            reports: Arc::new(crate::report::Reports::new(std::env::temp_dir().join(format!("oxc-test-reports-{name}")), store.clone(), conn.clone(), recorders.clone())),
            archive: crate::archive::Archive::new(live.clone()),
            exports: crate::export::Exports::new(live.clone(), std::env::temp_dir().join(format!("oxc-test-exports-{name}"))),
            sounds: crate::sound::Sounds::new(live.clone()),
            searches: crate::metasearch::Searches::new(live.clone()),
            ptz: crate::ptz::Ptz::new(live.clone()),
            wall: crate::wall::Wall::new(store.clone(), conn.clone()),
            live,
            recorders,
            sysstatus: crate::sysstatus::SysStatus::default(),
            io: crate::iostatus::IoStatus::default(),
            mobile: Default::default(),
            mip: Default::default(),
            sessions: Mutex::new(HashMap::new()),
            signins: Default::default(),
            external: Default::default(),
            secure: false,
            tls: None,
            place: Place::new(std::env::temp_dir().join(format!("oxc-test-data-{name}")), port),
            statistics: Arc::new(crate::statistics::Statistics::new(std::env::temp_dir().join(format!("oxc-test-statistics-{name}.db")))),
        });
        if let Some(base) = milestone {
            let service = ConnectionSettings { server_url: base.into(), username: "service".into(), password: Some("x".into()), ..Default::default() };
            conn.connect(service.clone()).await.expect("the stand-in answers");
            store.save_connection(&service).unwrap();
        }
        sign_in(&app, "tok", "tester", true, milestone.unwrap_or("http://127.0.0.1:9"));
        let router = if whole { guarded(routes(), &app) } else { routes().layer(axum::middleware::from_fn_with_state(app.clone(), guard)) }.with_state(app.clone());
        // As `main` serves it: the requests carry the router the assistant's tools are sent through.
        let router = router.layer(Extension(crate::assistant::Inside(guarded(routes(), &app).with_state(app.clone()))));
        tokio::spawn(crate::port::serve(router, listener, None, moves, std::future::pending()));
        (app, address)
    }

    /// A request as it goes over the wire: `Host` is the address unless `headers` names another.
    fn wire(address: std::net::SocketAddr, method: &str, path: &str, headers: &[(&str, &str)], body: &str) -> String {
        let mut head = format!("{method} {path} HTTP/1.1\r\nConnection: close\r\nContent-Length: {}\r\n", body.len());
        if !headers.iter().any(|(name, _)| name.eq_ignore_ascii_case("host")) {
            head += &format!("Host: {address}\r\n");
        }
        headers.iter().for_each(|(name, value)| head += &format!("{name}: {value}\r\n"));
        format!("{head}\r\n{body}")
    }

    /// Sends one request and reads the answer: the status and the `error` of its body (or the body).
    pub(super) async fn ask(address: std::net::SocketAddr, method: &str, path: &str, headers: &[(&str, &str)], body: &str) -> (u16, String) {
        let mut stream = tokio::net::TcpStream::connect(address).await.unwrap();
        stream.write_all(wire(address, method, path, headers, body).as_bytes()).await.unwrap();
        let mut all = String::new();
        stream.read_to_string(&mut all).await.unwrap();
        let status = all.split(' ').nth(1).and_then(|s| s.parse().ok()).unwrap_or(0);
        let text = all.split_once("\r\n\r\n").map(|(_, body)| body.to_string()).unwrap_or_default();
        (status, serde_json::from_str::<Value>(&text).ok().and_then(|v| v["error"].as_str().map(String::from)).unwrap_or(text))
    }

    #[tokio::test]
    async fn who_is_not_signed_in_cannot_fill_the_memory_with_bodies() {
        let (_app, at) = served("bodies", None, true).await;
        let json = ("Content-Type", "application/json");
        let large = format!("{{\"username\":\"{}\",\"password\":\"x\"}}", "a".repeat(100_000));
        assert!(ask(at, "POST", "/api/login", &[json], &large).await.1.contains("The request is too large."));
        // Who is signed in may send as much: it gets as far as the route.
        let (status, said) = ask(at, "POST", "/api/groups", &[json, ("Cookie", "oxc_session=tok")], &large).await;
        assert!(status != 403 && !said.contains("too large"), "{status} {said}");
        // A body that never ends is given up.
        let never = axum::body::Body::from_stream(futures::stream::pending::<Result<axum::body::Bytes, std::io::Error>>());
        let refused = tokio::time::timeout(Duration::from_secs(5), whole_body(never, 10, Duration::from_millis(50))).await.expect("it is given up").unwrap_err();
        assert_eq!(refused.status(), StatusCode::REQUEST_TIMEOUT);
    }

    #[tokio::test]
    async fn a_password_sent_as_a_number_is_not_said_back_or_logged() {
        let (app, at) = served("number-password", None, true).await;
        let headers = [("Content-Type", "application/json"), ("Cookie", "oxc_session=tok")];
        for (method, path) in [("POST", "/api/login"), ("POST", "/api/basicusers"), ("PUT", "/api/hardware/0d7c3a52-4b1e-4c57-9a35-2f6f3c1f7a10/password")] {
            let (status, said) = ask(at, method, path, &headers, r#"{"name":"x","username":"x","onDevice":false,"password":7731882046}"#).await;
            assert_eq!(status, 422, "{path}: {said}");
            assert!(said.contains("expected a string") && !said.contains("7731882046"), "{path}: {said}");
        }
        assert!(!crate::log::seen().iter().any(|l| l.contains("7731882046")), "the log has the password");
        drop(app);
    }

    #[tokio::test]
    async fn the_guard_stands_before_every_route() {
        let (app, at) = served("guard", None, true).await;
        let own = format!("http://{at}");
        let (json, cookie) = (("Content-Type", "application/json"), ("Cookie", "oxc_session=tok"));
        let foreign = "This request did not come from the page of this service";
        // A write from the page of another site, with the session: refused, and nothing is saved.
        assert_eq!(ask(at, "POST", "/api/groups", &[("Origin", "https://evil.example"), cookie, json], "{\"name\":\"x\"}").await, (403, foreign.into()));
        assert_eq!(ask(at, "POST", "/api/groups", &[("Sec-Fetch-Site", "cross-site"), cookie, json], "{\"name\":\"x\"}").await, (403, foreign.into()));
        assert_eq!(ask(at, "DELETE", "/api/settings/connection", &[("Origin", "null"), cookie], "").await.0, 403);
        // A form of another page cannot send JSON: what is sent as text is not taken, also from the own page.
        assert_eq!(ask(at, "POST", "/api/groups", &[("Origin", &own), cookie, ("Content-Type", "text/plain")], "{\"name\":\"x\"}").await, (415, "The request must be JSON, with Content-Type: application/json.".into()));
        assert_eq!(ask(at, "POST", "/api/groups", &[("Origin", &own), cookie, json], "{\"name\":").await, (400, "The request is not valid JSON.".into()));
        assert_eq!(ask(at, "POST", "/api/groups", &[("Origin", &own), json], "{\"name\":\"x\"}").await, (401, "Sign in first".into()));
        assert!(app.store.groups().is_empty());
        // The page itself and a script get through, body and all (it is read before the work starts).
        assert_eq!(ask(at, "POST", "/api/groups", &[("Origin", &own), ("Sec-Fetch-Site", "same-origin"), cookie, json], "{\"name\":\"Night shift\"}").await.0, 200);
        assert_eq!(ask(at, "POST", "/api/groups", &[cookie, json], "{\"name\":\"Day shift\"}").await.0, 200);
        assert_eq!(app.store.groups().iter().map(|g| g.name.as_str()).collect::<Vec<_>>(), ["Day shift", "Night shift"]);
        assert_eq!(app.store.audit_page("Group created", 0, 10).0.iter().map(|a| a.user.as_str()).collect::<Vec<_>>(), ["tester", "tester"]);
        // Reading: not for the page of another site (some of it is written into Activity); the own page, a typed address and a script may.
        for site in ["cross-site", "same-site"] {
            assert_eq!(ask(at, "GET", "/api/audit", &[("Sec-Fetch-Site", site), cookie], "").await, (403, foreign.into()), "{site}");
        }
        for headers in [vec![cookie], vec![("Sec-Fetch-Site", "same-origin"), cookie], vec![("Sec-Fetch-Site", "none"), cookie]] {
            assert_eq!(ask(at, "GET", "/api/audit", &headers, "").await.0, 200, "{headers:?}");
        }
        assert_eq!(ask(at, "GET", "/api/audit", &[], "").await.0, 401);
        assert_eq!(ask(at, "GET", "/api/cameras/..%2Froles", &[cookie], "").await, (400, "This address is not valid".into()));
        // An address is taken by its letters as they come: one that spells an administrators-only
        // area with "%" reaches nothing, for nobody, and is not what `admin_only` would let through.
        sign_in(&app, "plain", "plain user", false, "http://127.0.0.1:9");
        for spelled in ["/api/%73ettings/connection", "/api/settings%2Fconnection", "/api/log%2fsettings", "/api/%61udit", "/api/settings/%63onnection"] {
            for who in ["oxc_session=plain", "oxc_session=tok"] {
                assert_eq!(ask(at, "GET", spelled, &[("Cookie", who)], "").await, (400, "This address is not valid".into()), "{spelled}");
            }
        }
        // And without that refusal the router itself finds no route for such an address (it does not decode before it matches).
        let bare = routes().with_state(app.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let bare_at = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, bare.into_make_service_with_connect_info::<std::net::SocketAddr>()).await });
        assert_eq!(ask(bare_at, "GET", "/api/%73ettings/connection", &[], "").await.0, 404);
        assert_eq!(ask(bare_at, "GET", "/api/settings/connection", &[], "").await.0, 200);
        // Every answer says that its type is meant as said; nothing of the API is kept by a browser.
        let (_, head, _) = ask_whole(at, "GET", "/api/status", &[cookie], "").await;
        assert_eq!((header(&head, "x-content-type-options"), header(&head, "cache-control"), header(&head, "strict-transport-security")), (Some("nosniff"), Some("no-store"), None), "{head}");
        // Also who is not signed in learns which page the service carries: a page from before an upgrade loads itself anew.
        assert_eq!(header(&head, "x-page-build"), Some(crate::PAGE_BUILD.as_str()), "{head}");
        assert_eq!(crate::PAGE_BUILD.len(), 16);
        // Over HTTPS neither: the browser would hold it for the whole host name, on every port.
        let mut over_https = HeaderMap::new();
        secure_headers(&mut over_https);
        assert_eq!((over_https.len(), over_https.contains_key("x-content-type-options"), over_https.contains_key("strict-transport-security")), (1, true, false));
        assert_eq!((cookie_name(true), cookie_name(false)), ("__Host-oxc_session".to_string(), "oxc_session".to_string()));
    }

    /// Every route of `routes()`, read from its own lines: (method, address with an id for every place).
    fn every_route() -> Vec<(String, String)> {
        let filled = |path: &str| path.split('/').map(|part| if part.starts_with('{') { "c11c11cc-111c-cccc-1111-11c111111111" } else { part }).collect::<Vec<_>>().join("/");
        route_templates().into_iter().map(|(method, path)| (method, filled(&path))).collect()
    }

    /// The same with the places as they are written: (method, template).
    fn route_templates() -> Vec<(String, String)> {
        let source = include_str!("api.rs").replace("\r\n", "\n"); // a checkout with Windows line endings reads the same
        let from = source.find("pub fn routes() -> Router<App> {").unwrap();
        let body = &source[from..from + source[from..].find("\n}\n").unwrap()];
        let mut all = vec![];
        for line in body.lines().filter_map(|l| l.trim().strip_prefix(".route(\"")) {
            let (path, handlers) = line.split_once("\", ").unwrap();
            for method in ["get", "post", "put", "delete"] {
                if handlers.starts_with(&format!("{method}(")) || handlers.contains(&format!(".{method}(")) {
                    all.push((method.to_uppercase(), path.to_string()));
                }
            }
        }
        all
    }

    #[test]
    fn every_route_is_a_tool_of_the_assistant_or_says_why_not() {
        use crate::assistant::{tools, Class, Place};
        let routes = route_templates();
        for (method, path) in &routes {
            let as_tool = tools::all().filter(|t| t.method == method && t.path == path).count();
            let not = tools::not_tools().filter(|(m, p, _)| m == method && p == path).count();
            // Several write tools may send to one route (a name, a switch); a read is one tool's.
            let once = if not == 0 { as_tool == 1 || (as_tool > 1 && method == "PUT") } else { not == 1 && as_tool == 0 };
            assert!(once, "{method} {path}: {as_tool} times a tool, {not} times not one");
        }
        let there = |method: &str, path: &str| routes.iter().any(|(m, p)| m == method && p == path);
        for (method, path, why) in tools::not_tools() {
            assert!(there(method, path) && !why.is_empty(), "no such route: {method} {path}");
        }
        let mut names = std::collections::HashSet::new();
        for tool in tools::all() {
            let name = tool.name;
            assert!(names.insert(name) && name != "tools_open" && (1..=64).contains(&name.len()) && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_'), "the name {name}");
            assert!(tools::AREAS.iter().any(|(area, _)| *area == tool.area) && !tool.about.is_empty() && !tool.says.is_empty(), "{name}");
            let mut places: Vec<&str> = tool.path.split('/').filter_map(|part| part.strip_prefix('{')?.strip_suffix('}')).collect();
            let mut takes: Vec<&str> = tool.takes.iter().filter(|p| p.place == Place::Path).map(|p| p.name).collect();
            places.sort();
            takes.sort();
            // The address of a write is made for each item of its card (`proposals`), not of the arguments.
            assert!(tool.class == Class::Write || places == takes, "{name}: the places of its address");
            assert!(tool.takes.iter().all(|p| p.place != Place::Path || p.needed), "{name}: a place is always needed");
            match tool.class {
                Class::Read => assert!(tool.method == "GET" && there(tool.method, tool.path), "{name}: a read is a GET of a route"),
                Class::Write => assert!(tool.method == "PUT" && there(tool.method, tool.path), "{name}: a write is a PUT of a route"),
                Class::Page => assert!(tool.method.is_empty() && tool.path.is_empty() && name.starts_with("page_"), "{name}: a page tool has no route"),
            }
        }
    }

    #[test]
    fn what_is_never_a_tool_of_the_assistant() {
        for tool in crate::assistant::tools::all() {
            let (method, path) = (tool.method, tool.path);
            let signs_in = ["/api/login", "/api/logout", "/api/setup", "/api/privacy/approve"].contains(&path) || path.starts_with("/api/signin/");
            let guarded = path.starts_with("/api/settings/connection") || path.starts_with("/api/settings/certificate") || path.starts_with("/api/settings/assistant") || path.starts_with("/api/assistant/");
            let licence = path.starts_with("/api/licenses") && method != "GET";
            let file = path.ends_with("/csv") || path.ends_with("/pdf") || path.ends_with("/file") || path.ends_with("/video") || path.ends_with("/picture") || path.ends_with("/export")
                || ["/api/reports/{id}/{kind}", "/api/settings/report/{id}"].contains(&path) || path.starts_with("/api/viewing/maptiles/") || path.starts_with("/api/viewing/mapassets/");
            let socket = ["/api/live/{camera}", "/api/archive", "/api/sound/{camera}", "/api/ptz/{camera}", "/api/archive/search", "/api/wall"].contains(&path);
            assert!(!(signs_in || guarded || licence || file || socket), "{}: {method} {path} is never a tool", tool.name);
        }
    }

    #[tokio::test]
    async fn a_tool_of_the_assistant_goes_through_the_guard_with_the_session_of_who_asks() {
        use crate::assistant::{run, tools, Asker, Inside, Outcome};
        let (app, at) = served("assistant-run", None, true).await;
        sign_in(&app, "plain", "plain user", false, "http://127.0.0.1:9");
        let inside = Inside(guarded(routes(), &app).with_state(app.clone()));
        // Activity: a read of the service's own data, which needs no Milestone, and only an administrator's.
        let name = tools::all().find(|t| t.path == "/api/audit").expect("Activity is a tool").name;
        let asker = |cookie: &str| Asker { cookie: cookie.to_string(), rid: "rid0assist01".into(), admin: true, changes: false };
        let none = Value::Null;
        app.store.audit("tester", "Group created", "Night", true);
        match run(&inside, &asker("oxc_session=tok"), name, &none).await {
            Outcome::Answer(answer) => assert!(answer.to_string().contains("Group created"), "{answer}"),
            Outcome::Refused(said) => panic!("refused: {said}"),
            Outcome::Page(_) => panic!("not for the page"),
            Outcome::Changes(_) => panic!("no write"),
        }
        for (cookie, sentence) in [("", "Sign in first"), ("oxc_session=gone", "Sign in first"), ("oxc_session=plain", ADMIN_ONLY)] {
            assert!(matches!(run(&inside, &asker(cookie), name, &none).await, Outcome::Refused(said) if said == sentence), "{cookie:?}");
        }
        // No entry of the assistant names anybody at first.
        let (status, session, _) = ask_cookie(at, "GET", "/api/session", &[("Cookie", "oxc_session=tok")], "").await;
        assert_eq!((status, &session["assistant"]), (200, &json!(false)));
    }

    #[tokio::test]
    async fn no_route_answers_who_is_not_signed_in_or_comes_from_another_page() {
        let (app, at) = served("guard-all", None, true).await;
        sign_in(&app, "plain", "plain user", false, "http://127.0.0.1:9");
        let routes = every_route();
        assert!(routes.len() > 120 && routes.contains(&("DELETE".into(), "/api/exports/c11c11cc-111c-cccc-1111-11c111111111".into())) && routes.contains(&("PUT".into(), "/api/log/settings".into())), "{} routes read", routes.len());
        let open = ["/api/session", "/api/login", "/api/logout", "/api/setup", "/api/clientlog", "/api/signin/providers", "/api/signin/start", "/api/signin/finish"];
        let json = ("Content-Type", "application/json");
        for (method, path) in &routes {
            // From the page of another site, with the session of an administrator: never.
            let foreign = if method == "GET" { ("Sec-Fetch-Site", "cross-site") } else { ("Origin", "https://evil.example") };
            assert_eq!(ask(at, method, path, &[foreign, ("Cookie", "oxc_session=tok"), json], "{}").await.0, 403, "{method} {path} from another page");
            if open.contains(&path.as_str()) {
                continue;
            }
            // Without a session: nothing, whatever the route.
            assert_eq!(ask(at, method, path, &[json], "{}").await, (401, "Sign in first".into()), "{method} {path} without a session");
            // What is OpenXClient's own: not for who is no administrator, reading included.
            let own = ["/api/settings", "/api/statistics", "/api/log", "/api/folders", "/api/milestone/recorders", "/api/windows", "/api/audit", "/api/reports", "/api/groups", "/api/workschedules", "/api/walls", "/api/warnings", "/api/viewing/viewgroups", "/api/loginproviders", "/api/milestone/events", "/api/viewitems", "/api/status/mobile", "/api/status/online"].iter().any(|top| path == top || path.starts_with(&format!("{top}/"))) || path.ends_with("/remove-unreadable");
            let (status, said) = ask(at, method, path, &[("Cookie", "oxc_session=plain"), json], "{}").await;
            assert_eq!(status == 403 && said == ADMIN_ONLY, own, "{method} {path} for who is no administrator: {status} {said}");
        }
        // Each address gave one line at most ten times a minute; the rest is counted, not written.
        let signins = SignIns::default();
        let now = Instant::now();
        let written: Vec<Option<u64>> = (0..25).map(|_| signins.unsigned_written("203.0.113.7", now)).collect();
        assert!(written[..10].iter().all(|w| *w == Some(0)) && written[10..].iter().all(Option::is_none));
        assert_eq!((signins.unsigned_written("203.0.113.8", now), signins.unsigned_written("203.0.113.7", now + Duration::from_secs(61))), (Some(0), Some(15)));
        // An address that never asks again has its count said when it is forgotten, and is forgotten.
        let gone = SignIns::default();
        (0..25).for_each(|_| { gone.unsigned_written("203.0.113.9", now); });
        gone.unsigned_written("203.0.113.10", now);
        let mut refused = gone.unsigned.lock().unwrap();
        assert!(SignIns::forget_unsigned(&mut refused, now + Duration::from_secs(30)).is_empty() && refused.len() == 2);
        assert_eq!(SignIns::forget_unsigned(&mut refused, now + Duration::from_secs(61)), [("203.0.113.9".to_string(), 15)]);
        assert!(refused.is_empty());
        drop(refused);
        // More addresses in one minute than are kept count of: the ones beyond share one count, and the map stays as large.
        let many = SignIns::default();
        (0..UNSIGNED_ADDRESSES + 500).for_each(|n| { many.unsigned_written(&format!("2001:db8::{n:x}"), now); });
        assert_eq!(many.unsigned.lock().unwrap().len(), UNSIGNED_ADDRESSES + 1);
        assert_eq!(many.unsigned.lock().unwrap().get("(others)").map(|o| (o.1, o.2)), Some((500, 490)));
    }

    #[tokio::test]
    async fn requests_without_a_sign_in_get_a_few_lines_a_minute_whatever_they_are_answered() {
        let fake = fake_milestone();
        let (app, at) = served("unsigned", Some(&fake.base), true).await;
        let lines = |of: &str| crate::log::seen().iter().filter(|l| l.contains(of)).cloned().collect::<Vec<_>>();
        // Answered 200 to anybody, a thousand times from one address: ten lines, the rest is counted.
        for _ in 0..1000 {
            assert_eq!(ask(at, "GET", "/api/signin/providers?probe=unsigned-17", &[], "").await.0, 200);
        }
        assert_eq!(lines("/api/signin/providers?probe=unsigned-17").len(), UNSIGNED_PER_MINUTE as usize);
        // Who is signed in is written every time, and nothing of the others is counted on those lines.
        let admin = [("Cookie", "oxc_session=tok")];
        for _ in 0..30 {
            assert_eq!(ask(at, "GET", "/api/audit?probe=signed-17", &admin, "").await.0, 200);
        }
        let signed = lines("/api/audit?probe=signed-17");
        assert!(signed.len() == 30 && !signed.iter().any(|l| l.contains("before_and_not_written")), "{}", signed.len());
        // The count is said with the next line that is written of the address: after its minute.
        app.signins.unsigned.lock().unwrap().values_mut().for_each(|of| of.0 -= Duration::from_secs(61));
        assert_eq!(ask(at, "GET", "/api/signin/providers?probe=later-17", &[], "").await.0, 200);
        let later = lines("/api/signin/providers?probe=later-17");
        assert!(later.len() == 1 && later[0].trim_end().ends_with(" unsigned_before_and_not_written=990"), "{later:?}");
    }

    #[tokio::test]
    async fn guessing_is_counted_before_milestone_is_asked_and_by_name_and_address() {
        let fake = fake_milestone();
        let (app, at) = served("burst", Some(&fake.base), true).await;
        // Twelve at once for one name: five reach Milestone, whatever their order.
        let body = json!({ "username": "sub", "password": "wrong" }).to_string();
        let answers = join_all((0..12).map(|_| ask(at, "POST", "/api/login", &[("Content-Type", "application/json")], &body))).await;
        let count = |status: u16| answers.iter().filter(|a| a.0 == status).count();
        assert_eq!((count(401), count(429), fake.tokens.lock().unwrap().get("sub").copied()), (5, 7, Some(5)), "{answers:?}");
        // The right password is refused too for the rest of the minute, from this address; nobody else is held back.
        assert_eq!(log_in(at, "sub", "pw", false).await.0, 429);
        assert_eq!(log_in(at, "boss", "pw", false).await.0, 200);
        // By name and address, by address, and for all: each on its own, and a right one does not count.
        let (signins, now) = (SignIns::default(), Instant::now());
        for _ in 0..5 {
            assert!(signins.begin("Anna", "203.0.113.1", false, now).is_ok());
        }
        assert_eq!(signins.begin("anna", "203.0.113.1", false, now).unwrap_err().0, StatusCode::TOO_MANY_REQUESTS);
        assert!(signins.begin("anna", "203.0.113.2", false, now).is_ok(), "her own address is not locked by a stranger's guesses");
        assert!(signins.begin("anna", "203.0.113.1", false, now + Duration::from_secs(61)).is_ok(), "a new minute");
        let spray = SignIns::default();
        assert_eq!((0..25).filter(|n| spray.begin(&format!("user{n}"), "203.0.113.3", false, now).is_ok()).count(), 20);
        let fine = SignIns::default();
        for _ in 0..50 {
            let keys = fine.begin("anna", "203.0.113.4", false, now).unwrap();
            fine.succeeded(&keys);
        }
        // What a full count refuses is not counted into the wider ones: one address that sends
        // hundreds fills its own count, and everybody else still gets in.
        let flood = SignIns::default();
        assert_eq!((0..300).filter(|n| flood.begin(&format!("user{n}"), "203.0.113.5", false, now).is_ok()).count(), 20);
        assert_eq!((0..300).filter(|_| flood.begin("anna", "203.0.113.5", false, now).is_ok()).count(), 0);
        assert!(flood.begin("anna", "203.0.113.6", false, now).is_ok() && flood.tried.lock().unwrap()["all"].0 == 21);
        assert_eq!(flood.tried.lock().unwrap().keys().filter(|k| k.starts_with("name ")).count(), 21, "nothing is kept of a refused name");
        // The computer of the service itself is held back by name only, and is not in the count of all.
        let local = SignIns::default();
        assert_eq!((0..150).filter(|n| local.begin(&format!("user{n}"), if n % 2 == 0 { "127.0.0.1" } else { "::1" }, false, now).is_ok()).count(), 150);
        assert_eq!((0..8).filter(|_| local.begin("anna", "127.0.0.1", false, now).is_ok()).count(), 5);
        assert!(local.begin("anna", "203.0.113.6", false, now).is_ok());
        // An attempt takes itself off however it ends, unless Milestone said the password is wrong.
        let kept = SignIns::default();
        (0..50).for_each(|_| drop(kept.attempt("anna", "203.0.113.4", false).unwrap()));
        for _ in 0..5 {
            kept.attempt("anna", "203.0.113.4", false).unwrap().wrong = true;
        }
        assert_eq!(kept.attempt("anna", "203.0.113.4", false).err().map(|e| e.0), Some(StatusCode::TOO_MANY_REQUESTS));
        // A name that no name is long is not sent on.
        let long = json!({ "username": "n".repeat(257), "password": "x" }).to_string();
        assert_eq!(ask(at, "POST", "/api/login", &[("Content-Type", "application/json")], &long).await, (400, "A user name has at most 256 characters and no line breaks".into()));
        assert_eq!(app.signins.at_once.available_permits(), SIGN_INS_AT_ONCE);
    }

    #[tokio::test]
    async fn this_computer_is_counted_like_any_address_when_the_request_was_passed_on() {
        // Behind a proxy on the computer of the service everybody comes from 127.0.0.1.
        let now = Instant::now();
        let proxied = SignIns::default();
        assert_eq!((0..150).filter(|n| proxied.begin(&format!("user{n}"), "127.0.0.1", true, now).is_ok()).count(), 20);
        assert_eq!(proxied.tried.lock().unwrap()["all"].0, 20);
        // Through the route: the count of the address is full, so a passed-on sign-in is refused
        // whichever header says so, and one typed at the computer itself still gets in.
        let fake = fake_milestone();
        let (app, at) = served("passed-on", Some(&fake.base), true).await;
        app.signins.tried.lock().unwrap().insert("address 127.0.0.1".into(), (TRIES_PER_ADDRESS, now));
        let body = json!({ "username": "boss", "password": "pw" }).to_string();
        for header in ["X-Forwarded-For", "Forwarded", "X-Real-IP", "Via", "X-Forwarded-Host"] {
            assert_eq!(ask(at, "POST", "/api/login", &[("Content-Type", "application/json"), (header, "203.0.113.20")], &body).await.0, 429, "{header}");
        }
        assert_eq!(fake.tokens.lock().unwrap().get("boss").copied(), None, "Milestone was not asked");
        assert_eq!(log_in(at, "boss", "pw", false).await.0, 200);
    }

    #[test]
    fn an_attempt_that_ends_late_is_not_taken_off_the_count_of_the_next_minute() {
        let (signins, now) = (SignIns::default(), Instant::now());
        let slow = signins.begin("anna", "203.0.113.7", false, now).unwrap();
        // Its minute is over and a new count began, with two wrong guesses in it.
        let later = now + Duration::from_secs(61);
        (0..2).for_each(|_| drop(signins.begin("anna", "203.0.113.7", false, later).unwrap()));
        signins.succeeded(&slow);
        assert!(signins.tried.lock().unwrap().values().all(|(count, since)| *count == 2 && *since == later));
        // Within its own minute it is taken off as before.
        let fast = signins.begin("anna", "203.0.113.7", false, later).unwrap();
        signins.succeeded(&fast);
        assert!(signins.tried.lock().unwrap().values().all(|(count, _)| *count == 2));
    }

    /// Windows accounts beside basic users: who is whose is told by the name that was typed, one
    /// person is one user however it was typed, and nothing of the handshake is written anywhere.
    #[tokio::test]
    async fn a_windows_account_signs_in_by_its_name_and_is_one_user_however_it_is_typed() {
        let token = |name: &str, sid: &str| {
            let claims = base64::Engine::encode(&base64::engine::general_purpose::URL_SAFE_NO_PAD, json!({ "sub": sid, "name": name }).to_string());
            (200, json!({ "access_token": format!("h.{claims}.s"), "expires_in": 3600 }).to_string())
        };
        let over = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let gone = over.clone();
        let windows = move |_: &str, name: &str| match name.to_lowercase().as_str() {
            "anna" | "anna@corp.example" if !gone.load(std::sync::atomic::Ordering::SeqCst) => token("CORP\\anna", "S-1-5-21-1-2-3-1001"),
            "hans" => (400, "{\"error\":\"invalid_grant\"}".into()),
            _ => (401, "<html>0xc000006d</html>".into()),
        };
        let forms = Arc::new(Mutex::new(Vec::<String>::new()));
        let posted = forms.clone();
        let (base, seen) = crate::windows_login::tests::stand_in_with_windows(windows, move |head, body| {
            let path = head.split(' ').nth(1).unwrap_or("");
            match path.trim_start_matches("/api/rest/v1/") {
                "/API/IDP/connect/token" => {
                    let user = body.split('&').find_map(|f| f.strip_prefix("username=")).unwrap_or("").to_string();
                    posted.lock().unwrap().push(user.clone());
                    if user == "nobody" { (400, "{\"error\":\"invalid_grant\"}".into()) } else { token(&user.replace("%40", "@"), "S-BASIC") }
                }
                "sites" => (200, "{\"array\":[{\"name\":\"stand-in\",\"version\":\"26.2\"}]}".into()),
                "basicUsers" => (200, json!({ "array": [{ "sid": "S-BASIC", "name": "bert@vms.example", "isExternal": false }, { "sid": "S-EXT", "name": "anna@corp.example", "isExternal": true }] }).to_string()),
                p if p.starts_with("effectivePermissions/") => (200, "{\"data\":{\"isAdministrator\":true,\"objectPermissions\":[]}}".into()),
                _ => (200, "{\"array\":[]}".into()),
            }
        });
        let (app, at) = served("windows-login", Some(&base), true).await;
        let mut cookies = vec![];
        for typed in ["CORP\\anna", ".\\ANNA", "anna@corp.example"] {
            let (status, said, cookie, _) = log_in(at, typed, "Windows-Secret-8820", false).await;
            assert_eq!((status, &said["user"], &said["admin"]), (200, &json!("CORP\\anna"), &json!(true)), "{typed}: {said}");
            cookies.push(cookie);
        }
        {
            let sessions = app.sessions.lock().unwrap();
            let own: Vec<&Me> = sessions.values().map(|s| &s.me).filter(|m| m.user == "CORP\\anna").collect();
            assert!(own.len() == 3 && own.iter().all(|m| m.sid() == "S-1-5-21-1-2-3-1001" && m.client.login_key() == own[0].client.login_key() && m.client.tag() == "as=CORP\\anna"));
        }
        // A basic user keeps the other way, also with an "@" in the name, and can be named as Milestone names it.
        forms.lock().unwrap().clear();
        for (typed, user) in [("bert@vms.example", "bert@vms.example"), ("[BASIC]\\anna", "anna"), ("berta", "berta")] {
            assert_eq!(log_in(at, typed, "pw", false).await.1["user"], json!(user));
        }
        assert_eq!(*forms.lock().unwrap(), ["bert%40vms.example", "anna", "berta"]);
        // Windows took the password and Milestone has no role for the account: no wrong password.
        for _ in 0..7 {
            assert_eq!(ask(at, "POST", "/api/login", &[("Content-Type", "application/json")], "{\"username\":\"CORP\\\\hans\",\"password\":\"x\"}").await, (403, windows_login::NO_ROLE.into()));
        }
        // Wrong ones are one count for every spelling, and no other way is tried after one that failed.
        forms.lock().unwrap().clear();
        seen.lock().unwrap().clear();
        let mut answers = vec![];
        for typed in ["CORP\\nobody", ".\\nobody", "nobody@corp.example", "nobody", "corp\\NOBODY", "OTHER\\nobody"] {
            answers.push(log_in(at, typed, "wrong", false).await.0);
        }
        assert_eq!((answers, forms.lock().unwrap().len(), seen.lock().unwrap().len()), (vec![401, 401, 401, 401, 401, 429], 1, 8));
        // The token is renewed the same way; once Windows no longer takes the account the session is over.
        let client = { let sessions = app.sessions.lock().unwrap(); let me = sessions.values().find(|s| s.me.user == "CORP\\anna").unwrap(); me.me.client.clone() };
        assert!(client.token(true).await.is_ok() && !client.gave_up());
        over.store(true, std::sync::atomic::Ordering::SeqCst);
        assert!(client.token(true).await.unwrap_err().bad_login && client.gave_up());
        // The service account: kept under the name that says what it is, and it connects with that again.
        over.store(false, std::sync::atomic::Ordering::SeqCst);
        let set = json!({ "serverUrl": base, "username": "anna@corp.example", "password": "Windows-Secret-8820", "acceptInvalidCertificates": false, "reconcileIntervalSeconds": 60 }).to_string();
        let boss = [("Cookie", "oxc_session=tok"), ("Content-Type", "application/json")];
        assert_eq!(ask(at, "PUT", "/api/settings/connection", &boss, &set).await.0, 200);
        assert_eq!(app.store.connection().unwrap().username, "CORP\\anna");
        assert!(app.conn.connect_stored().await);
        assert_eq!(ask(at, "PUT", "/api/settings/connection", &boss, &set.replace("anna@corp", "nobody@corp")).await, (400, "Wrong user name or password".into()));
        // Neither the password nor a word of the handshake is written.
        let written = crate::log::seen().join("") + &app.store.audit_page("", 0, 500).0.iter().map(|a| a.detail.clone()).collect::<String>();
        assert!(written.contains("as=CORP\\anna") && !written.contains("Windows-Secret-8820") && !written.contains("TlRMTVNT") && !written.contains("Negotiate "));
    }

    #[tokio::test]
    async fn a_right_password_is_never_counted_as_a_wrong_one_whatever_fails_after_it() {
        // The password is taken, and then Milestone fails at what is read next.
        let milestone = stand_in(|head, _| if head.contains("/API/IDP/connect/token") { (200, TOKEN.into()) } else { (400, "{\"error\":{\"httpCode\":400,\"details\":[{\"errorText\":\"out of breath\"}]}}".into()) });
        let (app, at) = served("right-password", None, true).await;
        app.store.save_connection(&ConnectionSettings { server_url: milestone, username: "service".into(), password: Some("x".into()), ..Default::default() }).unwrap();
        let body = json!({ "username": "anna", "password": "right" }).to_string();
        for n in 0..8 {
            let (status, said) = ask(at, "POST", "/api/login", &[("Content-Type", "application/json")], &body).await;
            assert_eq!((status, said.as_str()), (502, "The Milestone management server answered with an error (400). The log of the service says more."), "attempt {n}");
        }
        assert!(app.signins.tried.lock().unwrap().values().all(|(count, _)| *count == 0));
    }

    #[tokio::test]
    async fn a_fresh_reading_asked_for_too_often_is_answered_with_what_there_is() {
        let fake = fake_milestone();
        let (_, at) = served("refresh", Some(&fake.base), true).await;
        let boss = log_in(at, "boss", "pw", false).await.2;
        let read = || fake.asked_by("boss", "GET /api/rest/v1/basicUsers");
        let mut fresh = 0;
        for n in 0..REFRESHES_A_MINUTE + 10 {
            let before = read();
            assert_eq!(ask(at, "GET", "/api/data?refresh=1", &[("Cookie", &boss)], "").await.0, 200, "request {n}");
            // `disabled` reads the users every time; a fresh reading reads them once more for the list.
            fresh += u32::from(read() - before > 1);
        }
        assert_eq!(fresh, REFRESHES_A_MINUTE);
    }

    #[tokio::test]
    async fn the_hourly_work_of_the_timer_does_not_wait_for_a_connection() {
        let (app, _) = served("tidy", None, true).await;
        // Without a connection the round of the task clean-up stays where it is (tried again in half a minute)...
        let (mut round, mut half_minutes, mut hours) = (0u32, 0u32, 0);
        for _ in 0..240 {
            hours += u32::from(hourly(&mut half_minutes));
            round = tidy_tasks(&app, round).await;
        }
        // ...and the certificate was still looked at in the first minute and once an hour.
        assert_eq!((round, hours), (0, 2));
    }

    #[tokio::test]
    async fn the_rights_of_a_session_follow_milestone_and_sessions_that_are_over_go_by_themselves() {
        let admin = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let refuses = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (says, no) = (admin.clone(), refuses.clone());
        let milestone = stand_in(move |head, _| {
            let line = head.lines().next().unwrap_or("");
            if line.contains("/API/IDP/connect/token") {
                (200, TOKEN.into())
            } else if line.contains("/effectivePermissions/") && no.load(std::sync::atomic::Ordering::SeqCst) {
                (403, json!({ "error": { "httpCode": 403, "details": [{ "errorText": "You do not have sufficient permissions to complete the operation." }] } }).to_string())
            } else if line.contains("/effectivePermissions/") {
                (200, json!({ "data": { "isAdministrator": says.load(std::sync::atomic::Ordering::SeqCst), "objectPermissions": [] } }).to_string())
            } else if line.contains("/securitynamespaces") {
                (200, "{\"array\":[]}".into())
            } else {
                (404, String::new())
            }
        });
        let (app, at) = served("rights", None, true).await;
        let anna = sign_in(&app, "anna-tok", "anna", true, &milestone);
        let cookie = [("Cookie", "oxc_session=anna-tok")];
        // As if the last asking had failed a while ago: the next request asks again.
        let long_ago = |me: &Me| {
            let mut asked = me.own.admin_asked.lock().unwrap();
            (asked.at, asked.ok, asked.asking) = (Instant::now() - SIGHT_RETRY - Duration::from_secs(1), false, false);
        };
        assert_eq!(ask(at, "GET", "/api/log/settings", &cookie, "").await.0, 200);
        // Taken out of the Administrators role in Milestone: asked again after five minutes, with any request.
        admin.store(false, std::sync::atomic::Ordering::SeqCst);
        assert_eq!(ask(at, "GET", "/api/log/settings", &cookie, "").await.0, 200, "not asked again yet");
        long_ago(&anna);
        ask(at, "GET", "/api/data/local", &cookie, "").await;
        for _ in 0..100 {
            if !anna.is_admin() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert_eq!(ask(at, "GET", "/api/log/settings", &cookie, "").await, (403, ADMIN_ONLY.into()));
        assert!(anna.sees(&app, false).await.is_some(), "and sees what Milestone lets this login see, like everyone");
        assert_eq!(ask_cookie(at, "GET", "/api/session", &cookie, "").await.1["admin"], false);
        assert_eq!(app.store.audit_page("Rights changed", 0, 10).0.iter().map(|a| (a.user.as_str(), a.detail.as_str())).collect::<Vec<_>>(), [("anna", "Milestone says this user is no longer an administrator")]);
        // Put back: the same way, also for who asks for nothing but what administrators may
        // (the refusal itself asks Milestone again).
        admin.store(true, std::sync::atomic::Ordering::SeqCst);
        long_ago(&anna);
        assert_eq!(ask(at, "GET", "/api/log/settings", &cookie, "").await.0, 403);
        for _ in 0..100 {
            if anna.is_admin() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert_eq!(ask(at, "GET", "/api/log/settings", &cookie, "").await.0, 200);
        // A Milestone that refuses the question (403) has answered it: no administrator.
        refuses.store(true, std::sync::atomic::Ordering::SeqCst);
        long_ago(&anna);
        ask(at, "GET", "/api/data/local", &cookie, "").await;
        for _ in 0..100 {
            if !anna.is_admin() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert_eq!(ask(at, "GET", "/api/log/settings", &cookie, "").await, (403, ADMIN_ONLY.into()));
        // A socket that stays open asks too, at each of its rights checks, and ends with its session.
        refuses.store(false, std::sync::atomic::Ordering::SeqCst);
        long_ago(&anna);
        assert!(anna.still_signed_in(&app, Some("anna-tok")) && !anna.still_signed_in(&app, Some("no-such")) && !anna.still_signed_in(&app, None));
        for _ in 0..100 {
            if anna.is_admin() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(anna.is_admin(), "the check of a socket alone brought the rights up to date");
        app.sessions.lock().unwrap().get_mut("anna-tok").unwrap().until = Instant::now() - Duration::from_secs(1);
        assert!(!anna.still_signed_in(&app, Some("anna-tok")), "a session that is over ends its sockets");
        // A Milestone that does not answer changes nothing for a while...
        let nobody = sign_in(&app, "ben-tok", "ben", true, "http://127.0.0.1:9");
        long_ago(&nobody);
        ask(at, "GET", "/api/data/local", &[("Cookie", "oxc_session=ben-tok")], "").await;
        for _ in 0..100 {
            if !nobody.own.admin_asked.lock().unwrap().asking && !nobody.own.admin_asked.lock().unwrap().ok {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(nobody.is_admin() && !nobody.own.admin_asked.lock().unwrap().ok);
        // ...and when it has said nothing for a quarter of an hour (here: a second) the session is
        // no administrator's until it answers.
        let wait_for_the_answer = |me: Me| async move {
            for _ in 0..400 {
                if !me.own.admin_asked.lock().unwrap().asking {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        };
        wait_for_the_answer(nobody.clone()).await;
        assert!(nobody.is_admin() && nobody.own.admin_asked.lock().unwrap().silent_since.is_some());
        tokio::time::sleep(ADMIN_KEPT_FOR + Duration::from_millis(100)).await;
        long_ago(&nobody);
        ask(at, "GET", "/api/data/local", &[("Cookie", "oxc_session=ben-tok")], "").await;
        wait_for_the_answer(nobody.clone()).await;
        assert!(!nobody.is_admin());
        assert_eq!(app.store.audit_page("Rights changed", 0, 10).0.iter().filter(|a| a.user == "ben").map(|a| (a.detail.as_str(), a.success)).collect::<Vec<_>>(), [("Milestone has not said for 15 minutes whether this user is still an administrator: no administrator until it answers", false)]);

        // A session nobody comes back to is dropped by the timer, and its client (with the password) with it.
        let held = Arc::downgrade(&sign_in(&app, "left-tok", "left", false, "http://127.0.0.1:9").client);
        app.sessions.lock().unwrap().get_mut("left-tok").unwrap().until = Instant::now() - Duration::from_secs(1);
        assert!(held.upgrade().is_some());
        drop_expired(&app);
        assert!(!app.sessions.lock().unwrap().contains_key("left-tok") && held.upgrade().is_none());
    }

    #[test]
    fn the_log_page_finds_a_user_by_the_field_not_by_any_text() {
        assert!(names_user("post /api/login status=200 ms=191 user=anna admin=false peer=192.0.2.1", "anna"));
        assert!(names_user("patch cameras/1 status=200 ms=5 as=anna", "anna") && names_user("x user=\"anna keller\" ok=true", "anna keller"));
        // An address somebody asked for is not the field, and another name that starts alike is another name.
        assert!(!names_user("get /api/x?user=anna status=401 ms=0 user=- admin=false", "anna"));
        assert!(!names_user("post /api/login status=200 user=annabel admin=false", "anna") && !names_user("said=\"no user=anna here\" user=ben", "carl"));
    }


    // ---------- who signs in, and with whose login things are done

    const ADMINS: &str = "aaaaaaaa-0000-4000-8000-00000000000a";
    const GUARDS: &str = "aaaaaaaa-0000-4000-8000-00000000000b";
    const CAM1: &str = "cccccccc-0000-4000-8000-000000000001";
    const CAM2: &str = "cccccccc-0000-4000-8000-000000000002";
    const CAMERA_NS: &str = "623d03f8-c5d5-46bc-a2f4-4c03562d4f85";

    /// A stand-in for Milestone with four logins: "service" and "boss" are built-in administrators,
    /// "sub" may read the configuration (and change camera 1, not camera 2), "op" may not read it.
    /// A token ends in the name of its user, so every request says whose login it came with.
    struct Fake {
        base: String,
        /// Every request to the API: (user, request line).
        asked: Calls,
        /// How often each user asked for a token.
        tokens: Arc<Mutex<HashMap<String, usize>>>,
        /// The users whose password was changed since their first token: no further token, and the one they have is refused.
        changed: Arc<Mutex<Vec<String>>>,
        /// What was sent to change a basic user.
        written: Arc<Mutex<Vec<Value>>>,
    }

    impl Fake {
        fn asked_by(&self, user: &str, start: &str) -> usize {
            self.asked.lock().unwrap().iter().filter(|(who, line)| who == user && line.starts_with(start)).count()
        }
    }

    fn fake_milestone() -> Fake {
        let (asked, tokens, changed) = (Arc::new(Mutex::new(vec![])), Arc::new(Mutex::new(HashMap::new())), Arc::new(Mutex::new(Vec::<String>::new())));
        let written = Arc::new(Mutex::new(Vec::<Value>::new()));
        let (a, t, c, w) = (asked.clone(), tokens.clone(), changed.clone(), written.clone());
        let forbidden = || (403, json!({ "error": { "httpCode": 403, "details": [{ "errorText": "You do not have sufficient permissions to complete the operation.", "errorTextId": "VMO61008" }] } }).to_string());
        let member = |name: &str| json!({ "sid": format!("S-{name}"), "displayName": name, "name": name, "identityType": "BasicUser", "relations": { "self": { "id": format!("id-{name}") } } });
        let base = stand_in(move |head, body| {
            let line = head.lines().next().unwrap_or("").to_string();
            if line.contains("/API/IDP/connect/token") {
                let field = |name: &str| body.split('&').find_map(|pair| pair.strip_prefix(&format!("{name}="))).unwrap_or("").to_string();
                let user = field("username");
                let count = { let mut all = t.lock().unwrap(); let n = all.entry(user.clone()).or_insert(0usize); *n += 1; *n };
                // As 2026 R2 answers a right password that has to be changed first.
                if field("password") == "expired" {
                    return (400, "{\"error\":\"invalid_grant\",\"error_description\":\"invalid_username_or_password\",\"error_code\":\"ChangePassword\"}".into());
                }
                if field("password") == "wrong" || !["service", "boss", "sub", "op"].contains(&user.as_str()) || (count > 1 && c.lock().unwrap().contains(&user)) {
                    return (400, "{\"error\":\"invalid_grant\"}".into());
                }
                let claims = base64::Engine::encode(&base64::engine::general_purpose::URL_SAFE_NO_PAD, json!({ "sub": format!("S-{user}"), "name": user }).to_string());
                return (200, json!({ "access_token": format!("h.{claims}.{user}"), "expires_in": 3600 }).to_string());
            }
            let user = head.lines().find_map(|l| l.to_lowercase().starts_with("authorization:").then(|| l.rsplit('.').next().unwrap_or("").trim().to_string())).unwrap_or_default();
            a.lock().unwrap().push((user.clone(), line.clone()));
            if c.lock().unwrap().contains(&user) {
                return (401, String::new());
            }
            let admin = user == "service" || user == "boss";
            let path = line.split(' ').nth(1).unwrap_or("").trim_start_matches("/api/rest/v1/").to_string();
            let get = line.starts_with("GET ");
            let masks = |list: &[(&str, u64)]| (200, json!({ "data": { "isAdministrator": admin, "objectPermissions": if admin { vec![] } else { list.iter().map(|(id, mask)| json!({ "id": id.to_uppercase(), "mask": mask })).collect::<Vec<_>>() } } }).to_string());
            match path.as_str() {
                "sites" => (200, "{\"array\":[{\"name\":\"stand-in\",\"version\":\"26.2\"}]}".into()),
                "roles" | "basicUsers" if user == "op" => forbidden(),
                "roles" => (200, json!({ "array": [{ "id": ADMINS, "name": "Administrators", "roleType": "Adminstrative" }, { "id": GUARDS, "name": "Guards", "roleType": "UserDefined" }] }).to_string()),
                p if p.starts_with("basicUsers/s-op") => { w.lock().unwrap().push(json!([user, p, serde_json::from_str::<Value>(body).unwrap_or_default()])); (200, "{\"state\":\"Success\"}".into()) }
                p if p.starts_with("basicUsers/s-sub") && body.contains("Weak") => (400, json!({ "error": { "httpCode": 400, "details": [{ "errorText": format!("The password {body} is too weak") }] } }).to_string()),
                p if p.starts_with("basicUsers/s-sub") => { w.lock().unwrap().push(json!([user, p, serde_json::from_str::<Value>(body).unwrap_or_default()])); (200, "{\"state\":\"Success\"}".into()) }
                "basicUsers" => (200, json!({ "array": (["service", "boss", "sub", "op"].map(|n| json!({ "sid": format!("S-{n}"), "displayName": n, "name": n, "status": "Enabled" }))) }).to_string()),
                p if get && p.starts_with("basicUsers/s-1-5-21-1-2-3-") && p.ends_with('9') => forbidden(),
                // The flag of "boss" is on already.
                p if get && p.starts_with("basicUsers/s-1-5-21-1-2-3-") => { let n = ["service", "boss", "sub", "op"][p.as_bytes()[p.len() - 1] as usize % 4]; (200, json!({ "data": { "name": n, "description": "x", "forcePasswordChange": n == "boss" } }).to_string()) }
                p if p.starts_with("basicUsers/s-1-5-21-1-2-3-") => { w.lock().unwrap().push(serde_json::from_str(body).unwrap_or_default()); (200, "{\"data\":{}}".into()) }
                p if p == format!("roles/{ADMINS}/users") => (200, json!({ "array": [member("service"), member("boss")] }).to_string()),
                p if p == format!("roles/{GUARDS}/users") => (200, json!({ "array": [member("sub")] }).to_string()),
                p if p == format!("roles/{GUARDS}") => (200, json!({ "data": { "id": GUARDS, "name": "Guards", "roleType": "UserDefined" } }).to_string()),
                p if p == format!("effectivePermissions/{}", catalog::MANAGEMENT_SERVER) => masks(&[]),
                "securitynamespaces" => (200, json!({ "array": [
                    { "id": CAMERA_NS, "resourceType": "cameras", "securityActions": [{ "name": "GENERIC_READ", "securityMask": 1 }, { "name": "VIEW_LIVE", "securityMask": 4 }, { "name": "PLAYBACK", "securityMask": 16 }, { "name": "READ_SEQUENCES", "securityMask": 128 }, { "name": "EXPORT", "securityMask": 512 }, { "name": "PTZ_CONTROL", "securityMask": 8388608 }, { "name": "ACTIVATE_PTZ_PRESET", "securityMask": 16777216 }] },
                    { "id": "ns-hardware", "resourceType": "hardware", "securityActions": [{ "name": "GENERIC_READ", "securityMask": 1 }, { "name": "GENERIC_WRITE", "securityMask": 2, "visible": false }] },
                    { "id": "ns-recorders", "resourceType": "recordingServers", "securityActions": [{ "name": "GENERIC_READ", "securityMask": 1 }, { "name": "GENERIC_WRITE", "securityMask": 2, "visible": false }, { "name": "ADMIN_HARDWARE", "securityMask": 8, "visible": false }] },
                    { "id": "ns-inputs", "resourceType": "inputEvents", "securityActions": [{ "name": "GENERIC_READ", "securityMask": 1 }] },
                    { "id": "ns-outputs", "resourceType": "outputs", "securityActions": [{ "name": "GENERIC_READ", "securityMask": 1 }] },
                    { "id": "ns-metadata", "resourceType": "metadata", "securityActions": [{ "name": "GENERIC_READ", "securityMask": 1 }, { "name": "PLAYBACK", "securityMask": 16 }, { "name": "READ_SEQUENCES", "securityMask": 128 }] },
                    // Edit has other bits here than on devices, as on 2026 R2.
                    { "id": catalog::MANAGEMENT_SERVER, "resourceType": "sites", "securityActions": [{ "name": "GENERIC_READ", "securityMask": 2 }, { "name": "GENERIC_WRITE", "securityMask": 4, "visible": false }] }] }).to_string()),
                // The logs of Milestone are for administrators there.
                // A search for "Many" finds 1200 records, a page of them at a time.
                p if p.starts_with("/API/logs/v1/") && admin && body.contains("Many") => {
                    let number = |name: &str| body.split('&').find_map(|pair| pair.strip_prefix(&format!("{name}="))).and_then(|v| v.parse::<i64>().ok()).unwrap_or(0);
                    if body.contains("count") {
                        return (200, "{\"c\":\"1200\"}".into());
                    }
                    let newest = chrono::DateTime::parse_from_rfc3339("2026-12-10T12:00:00Z").unwrap();
                    (200, (number("offset")..1200.min(number("offset") + number("limit"))).map(|n| json!({ "_time": (newest - chrono::Duration::seconds(n)).to_rfc3339(), "Description": format!("=Many {n}"), "Resource ID": "hidden" }).to_string() + "\n").collect())
                }
                p if p.starts_with("/API/logs/v1/") => if admin { (200, String::new()) } else { forbidden() },
                // The event log: two events of a camera and one of a recording server, the last page.
                "eventTypes" => (200, json!({ "array": [{ "id": "6EB95DD6-7CCC-4BCE-99F8-AF0D0B582D77", "displayName": "Motion Started" }] }).to_string()),
                p if p.starts_with("events?") => (200, json!({ "array": [
                    { "type": "6eb95dd6-7ccc-4bce-99f8-af0d0b582d77", "source": format!("cameras/{CAM1}"), "sourceName": "Gate", "message": "Motion Started", "time": "2026-12-10T12:00:02Z", "localId": 3, "id": "e3" },
                    { "type": "6eb95dd6-7ccc-4bce-99f8-af0d0b582d77", "source": format!("cameras/{CAM1}"), "sourceName": "Gate", "message": "=Motion Started", "time": "2026-12-10T12:00:01Z", "localId": 2, "id": "e2" },
                    { "type": "1dd4f1ab-3cda-4f5c-93d7-b0c78d2bc6ad", "source": "recordingServers/0b4e2a51-6a01-4e8f-9b0a-3b7c4f1e2d90", "sourceName": "Recorder", "message": "Database", "time": "2026-12-10T12:00:00Z", "localId": 1, "id": "e1" }],
                    "_links": { "prev": null, "next": null } }).to_string()),
                // The sub-administrator reads both cameras, watches the first, plays back and moves the second
                // (no export, no presets), and has bits on a third it may not read.
                p if p == format!("effectivePermissions/{CAMERA_NS}") => masks(&[(CAM1, 5), (CAM2, 1 + 16 + 128 + 8388608), ("cccccccc-0000-4000-8000-000000000003", 4 + 16 + 512)]),
                "effectivePermissions/ns-hardware" => masks(&[("h1", 1), ("h2", 2)]),
                // Read of one recording server and "Manage hardware" of another: of none both.
                "effectivePermissions/ns-recorders" => masks(&[("r1", 1), ("r2", 8)]),
                "effectivePermissions/ns-inputs" => masks(&[("i1", 1), ("i2", 2)]),
                "effectivePermissions/ns-outputs" => masks(&[("o1", 1)]),
                // A metadata device it may play but not look up, and one it may only read.
                "effectivePermissions/ns-metadata" => masks(&[(CAM1, 1 + 16), (CAM2, 1)]),
                p if get && (p == format!("cameras/{CAM1}") || p == format!("cameras/{CAM2}")) => (200, json!({ "data": { "name": "Gate", "description": "" } }).to_string()),
                p if line.starts_with("PATCH ") && p == format!("cameras/{CAM1}") => (200, "{}".into()),
                p if line.starts_with("PATCH ") && p == format!("cameras/{CAM2}") && !admin => forbidden(),
                _ => (404, String::new()),
            }
        });
        Fake { base, asked, tokens, changed, written }
    }

    /// As `ask`, with what the answer says about the cookie: its `Set-Cookie` line, when it has one.
    async fn ask_cookie(address: std::net::SocketAddr, method: &str, path: &str, headers: &[(&str, &str)], body: &str) -> (u16, Value, Option<String>) {
        let mut stream = tokio::net::TcpStream::connect(address).await.unwrap();
        stream.write_all(wire(address, method, path, headers, body).as_bytes()).await.unwrap();
        let mut all = String::new();
        stream.read_to_string(&mut all).await.unwrap();
        let (head, text) = all.split_once("\r\n\r\n").unwrap_or((&all, ""));
        let cookie = head.lines().find_map(|l| l.to_lowercase().starts_with("set-cookie:").then(|| l[11..].trim().to_string()));
        (all.split(' ').nth(1).and_then(|s| s.parse().ok()).unwrap_or(0), serde_json::from_str(text).unwrap_or(Value::Null), cookie)
    }

    /// Signs in through the route, as the page does: the status, the answer, and the `Cookie` header to send from then on.
    async fn log_in(at: std::net::SocketAddr, user: &str, password: &str, remember: bool) -> (u16, Value, String, String) {
        let body = json!({ "username": user, "password": password, "remember": remember }).to_string();
        let (status, answer, set) = ask_cookie(at, "POST", "/api/login", &[("Content-Type", "application/json")], &body).await;
        let set = set.unwrap_or_default();
        (status, answer, set.split(';').next().unwrap_or("").to_string(), set)
    }

    /// A stand-in for Milestone with an identity provider: signs "EXT-1" in for the code
    /// "right-code", once. `state.nonce` is what the ID token carries; `used` what was sent to the
    /// token endpoint; `refresh`: the refresh tokens that are still good.
    struct Identity {
        base: String,
        nonce: Arc<Mutex<String>>,
        sent: Arc<Mutex<Vec<String>>>,
        refresh: Arc<Mutex<Vec<String>>>,
    }

    fn identity_milestone() -> Identity {
        let (nonce, sent, refresh) = (Arc::new(Mutex::new(String::new())), Arc::new(Mutex::new(vec![])), Arc::new(Mutex::new(vec![])));
        let (n, s, r) = (nonce.clone(), sent.clone(), refresh.clone());
        let base = stand_in(move |head, body| {
            let line = head.lines().next().unwrap_or("").to_string();
            let path = line.split(' ').nth(1).unwrap_or("").to_string();
            let token = |user: &str, idp: &str| format!("h.{}.Access-Secret-8831-{user}", base64::Engine::encode(&base64::engine::general_purpose::URL_SAFE_NO_PAD, json!({ "sub": user, "name": if user == "EXT-1" { "CORP\\boss" } else { user }, "idp": idp }).to_string()));
            let given = |idp: &str| {
                let next = format!("Refresh-Secret-8832-{}", s.lock().unwrap().len());
                r.lock().unwrap().push(next.clone());
                let claims = json!({ "iss": "http://vms/IDP", "aud": "VmsWebClient", "sub": "ext-1", "nonce": *n.lock().unwrap(), "exp": Utc::now().timestamp() + 300 });
                json!({ "access_token": token("EXT-1", idp), "expires_in": 3600, "refresh_token": next, "id_token": external::tests::signed(json!({ "alg": "RS256", "kid": "one" }), &claims) }).to_string()
            };
            let field = |name: &str| body.split('&').find_map(|pair| pair.strip_prefix(&format!("{name}="))).unwrap_or("").to_string();
            match path.as_str() {
                "/API/IDP/connect/token" => (200, json!({ "access_token": token("service", "local"), "expires_in": 3600 }).to_string()),
                "/idp/.well-known/openid-configuration" => (200, json!({ "issuer": "http://vms/IDP" }).to_string()),
                "/idp/.well-known/openid-configuration/jwks" => (200, json!({ "keys": external::tests::keys() }).to_string()),
                "/idp/.well-known/openid-configuration/externalproviders" => (200, json!([{ "loginProviderId": "0d7c3a52-4b1e-4c57-9a35-2f6f3c1f7a10", "displayName": "Entra ID" }]).to_string()),
                p if p.starts_with("/idp/connect/authorize?") => (302, if p.contains("oxc.example") { "/idp/Identity/Account/Login?ReturnUrl=x".into() } else { "/idp/Error?errorId=1".into() }),
                "/idp/connect/token" => {
                    s.lock().unwrap().push(body.to_string());
                    let old = field("refresh_token");
                    let good = if field("grant_type") == "refresh_token" { let mut all = r.lock().unwrap(); let had = all.len(); all.retain(|t| *t != old); all.len() < had } else { field("code") == "right-code" };
                    if good { (200, given("0d7c3a52-4b1e-4c57-9a35-2f6f3c1f7a10")) } else { (400, "{\"error\":\"invalid_grant\"}".into()) }
                }
                p if p.starts_with("/api/rest/v1/effectivePermissions") => (200, json!({ "data": { "isAdministrator": !head.contains("8831-EXT"), "objectPermissions": [] } }).to_string()),
                "/api/rest/v1/sites" => (200, "{\"array\":[{\"name\":\"stand-in\",\"version\":\"26.2\"}]}".into()),
                // "Sign-in over": the token is no longer taken.
                "/api/rest/v1/cameraGroups" => (401, String::new()),
                _ => (200, "{\"array\":[]}".into()),
            }
        });
        Identity { base, nonce, sent, refresh }
    }

    /// The way through Milestone's pages: starts a sign-in, and gives (the cookie, the state) of it.
    async fn begin_external(at: std::net::SocketAddr, fake: &Identity) -> (String, String) {
        let own = [("Host", "oxc.example"), ("Origin", "https://oxc.example"), ("Content-Type", "application/json")];
        let (_, offered, _) = ask_cookie(at, "GET", "/api/signin/providers", &[], "").await;
        assert_eq!(offered[0]["name"], "Entra ID");
        assert!(!offered.to_string().contains("0d7c3a52"), "the id of the provider is not said: {offered}");
        let (status, answer, set) = ask_cookie(at, "POST", "/api/signin/start", &own, &json!({ "choice": offered[0]["choice"] }).to_string()).await;
        assert_eq!(status, 200, "{answer}");
        let set = set.unwrap();
        assert!(set.contains("HttpOnly; SameSite=Strict; Max-Age=600"), "{set}");
        let go = reqwest::Url::parse(answer["go"].as_str().unwrap()).unwrap();
        let of = |name: &str| go.query_pairs().find(|(k, _)| k == name).map(|(_, v)| v.to_string()).unwrap_or_default();
        assert_eq!((go.path(), of("client_id"), of("redirect_uri"), of("response_type"), of("code_challenge_method"), of("prompt"), of("acr_values")), ("/idp/connect/authorize", "VmsWebClient".into(), "https://oxc.example/index.html".into(), "code".into(), "S256".into(), "login".into(), "idp:0d7c3a52-4b1e-4c57-9a35-2f6f3c1f7a10".into()));
        *fake.nonce.lock().unwrap() = of("nonce");
        (set.split(';').next().unwrap().to_string(), of("state"))
    }

    async fn finish_external(at: std::net::SocketAddr, cookie: &str, body: Value) -> (u16, Value, Vec<String>) {
        let (head, text) = {
            let mut stream = tokio::net::TcpStream::connect(at).await.unwrap();
            stream.write_all(wire(at, "POST", "/api/signin/finish", &[("Content-Type", "application/json"), ("Cookie", cookie)], &body.to_string()).as_bytes()).await.unwrap();
            let mut all = String::new();
            stream.read_to_string(&mut all).await.unwrap();
            let (head, text) = all.split_once("\r\n\r\n").unwrap();
            (head.to_string(), text.to_string())
        };
        let set = head.lines().filter(|l| l.to_lowercase().starts_with("set-cookie:")).map(|l| l[11..].trim().to_string()).collect();
        (head.split(' ').nth(1).unwrap().parse().unwrap(), serde_json::from_str(&text).unwrap_or(Value::Null), set)
    }

    #[tokio::test]
    async fn who_signs_in_through_an_identity_provider_gets_a_session_and_no_token() {
        let fake = identity_milestone();
        let (app, at) = served("external", Some(&fake.base), true).await;
        app.sessions.lock().unwrap().clear();
        let (cookie, state) = begin_external(at, &fake).await;
        // Another browser cannot finish it, and does not use it up.
        let (status, said, _) = finish_external(at, "oxc_signin=other", json!({ "code": "right-code", "state": state })).await;
        assert_eq!((status, said["error"].as_str().unwrap().starts_with("This sign-in is not known here")), (401, true), "{said}");
        assert!(fake.sent.lock().unwrap().is_empty(), "the code went nowhere");
        let (status, answer, set) = finish_external(at, &cookie, json!({ "code": "right-code", "state": state })).await;
        // What is theirs here goes by the name: one who calls himself like a Windows administrator is another.
        assert_eq!((status, answer["user"].as_str(), answer["admin"].as_bool()), (200, Some("CORP\\boss (external)"), Some(false)), "{answer}");
        assert!(set.iter().any(|c| c.starts_with("oxc_session=")) && set.iter().any(|c| c.starts_with("oxc_signin=;") && c.contains("Max-Age=0")), "{set:?}");
        assert!(!answer.to_string().contains("Secret"));
        let sent = fake.sent.lock().unwrap()[0].clone();
        assert!(sent.contains("grant_type=authorization_code") && sent.contains("code_verifier=") && sent.contains("redirect_uri=https%3A%2F%2Foxc.example%2Findex.html") && !sent.contains("password"), "{sent}");
        assert_eq!(app.store.audit_page("Signed in", 0, 5).0[0].detail, "Through an external identity provider. Not an administrator: Milestone decides what this login may see and change");
        // The same once more: the state is used up.
        assert_eq!(finish_external(at, &cookie, json!({ "code": "right-code", "state": state })).await.0, 401);
        // The token is renewed with the refresh token, each good once; one that is refused ends the session with its own sentence.
        let session = set.iter().find(|c| c.starts_with("oxc_session=")).unwrap().split(';').next().unwrap().to_string();
        let client = app.sessions.lock().unwrap().values().find(|s| s.me.user.starts_with("CORP")).unwrap().me.client.clone();
        assert_eq!((client.milestone_name(), client.login_key().ends_with("|corp\\boss (external)")), ("CORP\\boss", true));
        client.token(true).await.unwrap();
        client.token(true).await.unwrap();
        assert_eq!(fake.sent.lock().unwrap().iter().filter(|s| s.contains("grant_type=refresh_token")).count(), 2);
        assert_eq!(fake.refresh.lock().unwrap().len(), 1, "each one was used up");
        assert!(client.secrets().iter().any(|s| s.starts_with("Refresh-Secret")), "the server report looks for it");
        fake.refresh.lock().unwrap().clear();
        assert_eq!(client.token(true).await.unwrap_err().message, crate::milestone::EXTERNAL_LOGIN_OVER);
        let (status, said) = ask(at, "GET", "/api/data", &[("Cookie", &session)], "").await;
        assert_eq!(status, 401, "{said}");
        let asked = fake.sent.lock().unwrap().len();
        assert!(client.token(true).await.is_err() && fake.sent.lock().unwrap().len() == asked, "it is not asked again");
        let log = crate::log::seen().join("");
        let activity = format!("{:?}", app.store.audit_page("", 0, 100).0.iter().map(|a| format!("{} {}", a.action, a.detail)).collect::<Vec<_>>());
        for secret in ["Access-Secret-8831", "Refresh-Secret-8832", "right-code", state.as_str(), cookie.split_once('=').unwrap().1] {
            assert!(!log.contains(secret) && !activity.contains(secret), "{secret} was written down");
        }
    }

    #[tokio::test]
    async fn an_external_sign_in_that_does_not_hold_signs_nobody_in() {
        let fake = identity_milestone();
        let (app, at) = served("external-no", Some(&fake.base), true).await;
        app.sessions.lock().unwrap().clear();
        let json = ("Content-Type", "application/json");
        // A page Milestone sends nobody back to: the sentence names the address, nothing is begun.
        let choice = ask_cookie(at, "GET", "/api/signin/providers", &[], "").await.1[0]["choice"].as_str().unwrap().to_string();
        let (status, said) = ask(at, "POST", "/api/signin/start", &[("Host", "other.example"), ("Origin", "https://other.example"), json], &json!({ "choice": choice }).to_string()).await;
        assert!(status == 409 && said.contains("https://other.example/index.html"), "{status} {said}");
        assert_eq!(ask(at, "POST", "/api/signin/start", &[("Host", "oxc.example"), ("Origin", "http://oxc.example"), json], &json!({ "choice": choice }).to_string()).await.0, 400);
        assert_eq!(ask(at, "POST", "/api/signin/start", &[("Host", "oxc.example"), ("Origin", "https://oxc.example"), json], "{\"choice\":\"0d7c3a52-4b1e-4c57-9a35-2f6f3c1f7a10\"}").await.0, 404);
        // The nonce of another sign-in in the ID token.
        let (cookie, state) = begin_external(at, &fake).await;
        *fake.nonce.lock().unwrap() = "another".into();
        let (status, said, _) = finish_external(at, &cookie, json!({ "code": "right-code", "state": state })).await;
        assert!(status == 502 && said["error"].as_str().unwrap().contains("could not be checked"), "{said}");
        // Cancelled there, and with words of somebody in the address.
        let (cookie, state) = begin_external(at, &fake).await;
        assert_eq!(finish_external(at, &cookie, json!({ "error": "access_denied", "state": state })).await.1["error"], "The sign-in through Entra ID was cancelled.");
        let (cookie, state) = begin_external(at, &fake).await;
        let (_, said, _) = finish_external(at, &cookie, json!({ "error": "<b>Call 555-0100</b>", "state": state })).await;
        assert!(!said.to_string().contains("555"), "{said}");
        // A wrong code is a wrong attempt: after five the address waits, right code or not.
        for _ in 0..5 {
            let (cookie, state) = begin_external(at, &fake).await;
            assert_eq!(finish_external(at, &cookie, json!({ "code": "wrong", "state": state })).await.0, 401);
        }
        let (cookie, state) = begin_external(at, &fake).await;
        assert_eq!(finish_external(at, &cookie, json!({ "code": "right-code", "state": state })).await.0, 429);
        assert!(app.sessions.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn the_first_setup_stores_the_service_account_and_signs_nobody_in() {
        let fake = fake_milestone();
        let (app, at) = served("setup", None, true).await;
        app.sessions.lock().unwrap().clear();
        let json = [("Content-Type", "application/json")];
        let setup = |server: &str, user: &str, password: &str| json!({ "serverUrl": server, "username": user, "password": password, "acceptInvalidCertificates": false, "remember": true, "terms": terms::VERSION }).to_string();
        let (_, before, _) = ask_cookie(at, "GET", "/api/session", &[], "").await;
        assert_eq!((&before["setup"], &before["user"], &before["admin"], &before["serverUrl"]), (&json!(true), &Value::Null, &json!(false), &Value::Null));
        // The terms of use come with it, and nothing is set up without them.
        assert_eq!(before["terms"]["version"], terms::VERSION);
        assert_eq!(ask(at, "POST", "/api/setup", &json, &json!({ "serverUrl": fake.base, "username": "service", "password": "pw" }).to_string()).await, (400, "Accept the terms of use first.".into()));
        // Nobody signs in before the service has its account.
        let early = ask(at, "POST", "/api/login", &json, &json!({ "username": "boss", "password": "pw" }).to_string()).await;
        assert!(early.0 == 409 && early.1.starts_with("The service account is not set up yet."), "{early:?}");
        // Only on the computer of the service, under an address of that computer itself.
        let other = [("Host", "openxclient.evil.example:5290"), ("Origin", "http://openxclient.evil.example:5290"), ("Content-Type", "application/json")];
        let refused = ask(at, "POST", "/api/setup", &other, &setup(&fake.base, "service", "pw")).await;
        assert!(refused.0 == 403 && refused.1.starts_with("The first setup chooses the Milestone server"), "{refused:?}");
        // Nor through something that passes requests on: every visitor would come from this computer then.
        for forwarding in ["X-Forwarded-For", "Forwarded", "X-Real-IP", "Via"] {
            let refused = ask(at, "POST", "/api/setup", &[("Content-Type", "application/json"), (forwarding, "203.0.113.9")], &setup(&fake.base, "service", "pw")).await;
            assert!(refused.0 == 403 && refused.1.starts_with("The first setup chooses the Milestone server"), "{forwarding}: {refused:?}");
        }
        // Some other web server, and one with a login but without the API: no Milestone there. A wrong password stays what it is.
        let nothing = stand_in(|_, _| (404, "<html>Not Found</html>".into()));
        assert_eq!(ask(at, "POST", "/api/setup", &json, &setup(&nothing, "setup-404-a", "pw")).await, (502, format!("No Milestone management server answers at {nothing} (404 Not Found). Check the address.")));
        let claims = base64::Engine::encode(&base64::engine::general_purpose::URL_SAFE_NO_PAD, json!({ "sub": "S-1-5-21-1-2-3-1001", "name": "admin" }).to_string());
        let half = stand_in(move |head, _| if head.contains("/API/IDP/connect/token") { (200, json!({ "access_token": format!("h.{claims}.s"), "expires_in": 3600 }).to_string()) } else { (404, String::new()) });
        assert_eq!(ask(at, "POST", "/api/setup", &json, &setup(&half, "setup-404-b", "pw")).await, (502, format!("No Milestone management server answers at {half} (404 Not Found). Check the address.")));
        assert_eq!(ask(at, "POST", "/api/setup", &json, &setup(&fake.base, "service", "wrong")).await, (401, "Wrong user name or password".into()));
        // The service account must be a built-in administrator: said so, and nothing is stored.
        assert_eq!(ask(at, "POST", "/api/setup", &json, &setup(&fake.base, "sub", "pw")).await, (403, NOT_AN_ADMINISTRATOR.into()));
        assert!(app.store.connection().is_none() && app.conn.client().is_none() && terms::owed(&app));
        // It is stored and the service connects with it. Nobody is signed in by that: no cookie, no session, whatever was ticked.
        let (status, answer, cookie) = ask_cookie(at, "POST", "/api/setup", &json, &setup(&format!("{}/", fake.base), " service ", "pw")).await;
        assert_eq!((status, &answer["ok"], cookie), (200, &json!(true), None));
        assert!(app.sessions.lock().unwrap().is_empty());
        let stored = app.store.connection().unwrap();
        assert_eq!((stored.server_url.as_str(), stored.username.as_str(), stored.password.as_deref()), (fake.base.as_str(), "service", Some("pw")));
        assert!(app.conn.connected());
        let (_, after, _) = ask_cookie(at, "GET", "/api/session", &[], "").await;
        // Who is not signed in learns that the service is set up, not where its Milestone is.
        assert_eq!((&after["setup"], &after["user"], &after["serverUrl"], &after["terms"]), (&json!(false), &Value::Null, &Value::Null, &Value::Null));
        assert!(!terms::owed(&app));
        assert_eq!(ask(at, "GET", "/api/audit", &[], "").await, (401, "Sign in first".into()));
        // Once: after that an administrator changes it under Configuration.
        assert_eq!(ask(at, "POST", "/api/setup", &json, &setup(&fake.base, "boss", "pw")).await.0, 409);
        // Then everyone signs in with their own account.
        let (status, answer, boss, _) = log_in(at, "boss", "pw", false).await;
        assert_eq!((status, &answer["user"], &answer["admin"]), (200, &json!("boss"), &json!(true)));
        assert_eq!(ask_cookie(at, "GET", "/api/session", &[("Cookie", &boss)], "").await.1["serverUrl"].as_str(), Some(fake.base.as_str()));
    }

    #[tokio::test]
    async fn who_may_read_the_configuration_signs_in_and_works_with_their_own_login() {
        let fake = fake_milestone();
        let (app, at) = served("own-login", Some(&fake.base), true).await;
        let json = ("Content-Type", "application/json");
        // An operator: Milestone does not let it read the configuration. Said plainly, and written down.
        let (status, answer, _, set) = log_in(at, "op", "pw", true).await;
        assert_eq!((status, answer["error"].as_str(), set.as_str()), (403, Some(NO_CONFIGURATION), ""));
        assert_eq!(app.store.audit_page("Sign-in refused", 0, 10).0.iter().map(|a| (a.user.as_str(), a.success)).collect::<Vec<_>>(), [("op", false)]);
        assert_eq!(log_in(at, "sub", "wrong", false).await.0, 401);
        // A sub-administrator gets in, as no administrator. Not remembered: the cookie goes with the browser.
        let (status, answer, sub, set) = log_in(at, "sub", "pw", false).await;
        assert_eq!((status, &answer["user"], &answer["admin"]), (200, &json!("sub"), &json!(false)));
        assert!(set.contains("HttpOnly") && set.contains("SameSite=Strict") && !set.contains("Max-Age") && !set.contains("Expires") && !set.contains("Secure"), "{set}");
        // Remembered: the cookie stays 30 days, and the session lasts as long from its last use.
        let (status, answer, boss, set) = log_in(at, "boss", "pw", true).await;
        assert_eq!((status, &answer["admin"]), (200, &json!(true)));
        assert!(set.contains("HttpOnly") && set.contains("SameSite=Strict") && set.contains("Max-Age=2592000"), "{set}");
        {
            let sessions = app.sessions.lock().unwrap();
            let of = |cookie: &str| sessions.get(cookie.trim_start_matches("oxc_session=")).unwrap();
            let (now, hours) = (Instant::now(), |n: u64| Duration::from_secs(n * 3600));
            assert!(!of(&sub).remember && !of(&sub).over(now + hours(11)) && of(&sub).over(now + hours(13)));
            assert!(of(&boss).remember && !of(&boss).over(now + hours(29 * 24)) && of(&boss).over(now + hours(31 * 24)));
            assert!(of(&sub).me.user == "sub" && !of(&sub).me.admin && of(&boss).me.admin);
        }
        // Used all the time, a session that is not remembered still ends a day after the login; a remembered one after 90 days.
        let mut busy = Session::new(sign_in(&app, "spare", "spare", false, &fake.base), false);
        busy.until = Instant::now() + Duration::from_secs(100 * 24 * 3600);
        assert!(!busy.over(Instant::now() + Duration::from_secs(23 * 3600)) && busy.over(Instant::now() + Duration::from_secs(25 * 3600)));
        busy.remember = true;
        assert!(!busy.over(Instant::now() + Duration::from_secs(89 * 24 * 3600)) && busy.over(Instant::now() + Duration::from_secs(91 * 24 * 3600)));
        app.sessions.lock().unwrap().remove("spare");
        // The page learns who it is and whether an administrator; a remembered cookie is renewed by that, the other is not sent again.
        let (_, said, renewed) = ask_cookie(at, "GET", "/api/session", &[("Cookie", &boss)], "").await;
        assert_eq!((&said["user"], &said["admin"], &said["setup"]), (&json!("boss"), &json!(true), &json!(false)));
        assert!(renewed.is_some_and(|set| set.starts_with(&boss) && set.contains("Max-Age=2592000") && set.contains("HttpOnly")));
        assert_eq!(said["may"], json!({ "cameras": true, "hardware": true, "recorders": true, "management": true, "addHardware": true, "rules": true, "alarmDefinitions": true, "userEvents": true, "trigger": true, "microphones": true, "speakers": true, "metadata": true, "inputs": true, "outputs": true, "switchOutputs": true }));
        let (_, said, renewed) = ask_cookie(at, "GET", "/api/session", &[("Cookie", &sub)], "").await;
        assert_eq!((&said["user"], &said["admin"], renewed), (&json!("sub"), &json!(false), None));
        // What the user may edit, by its own effective permissions: a hardware with the Edit bits
        // is yes, recording servers without them is no, and what Milestone does not say (cameras:
        // no such action named; the management server: an empty list) is not known. Asked once a minute.
        // Adding hardware asks for Read and "Manage hardware" of one recording server, not for Edit.
        assert_eq!(said["may"], json!({ "cameras": null, "hardware": true, "recorders": false, "management": null, "addHardware": false, "rules": null, "alarmDefinitions": null, "userEvents": null, "trigger": null, "microphones": null, "speakers": null, "metadata": null, "inputs": null, "outputs": null, "switchOutputs": null }), "{said}");
        let asked = fake.asked_by("sub", "GET /api/rest/v1/effectivePermissions/");
        ask_cookie(at, "GET", "/api/session", &[("Cookie", &sub)], "").await;
        assert_eq!((fake.asked_by("sub", "GET /api/rest/v1/effectivePermissions/"), fake.asked_by("boss", "GET /api/rest/v1/effectivePermissions/ns-")), (asked, 0));
        assert_eq!(ask_cookie(at, "GET", "/api/session", &[], "").await.1["may"], Value::Null);

        // What is OpenXClient's own is for administrators only, reading included, whatever the page shows.
        let admins = "Only members of the Administrators role in Milestone may do this";
        for (method, path, body) in [("POST", "/api/groups", "{\"name\":\"Night\"}"), ("DELETE", "/api/groups/c11c11cc-111c-cccc-1111-11c111111111", ""), ("POST", "/api/workschedules", "{}"), ("PUT", "/api/reports/settings", "{}"), ("POST", "/api/reports/run", "{}"),
            ("GET", "/api/settings/connection", ""), ("PUT", "/api/settings/connection", "{}"), ("GET", "/api/log/settings", ""), ("PUT", "/api/log/settings", "{\"level\":\"debug\"}"), ("POST", "/api/settings/report", "{\"days\":1}"), ("GET", "/api/settings/report/0123456789abcdef", ""), ("GET", "/api/log", ""), ("GET", "/api/folders", ""), ("GET", "/api/milestone/recorders", ""), ("POST", "/api/windows/resolve", "[]"),
            ("GET", "/api/audit", ""), ("GET", "/api/audit?q=boss", ""), ("GET", "/api/reports", ""), ("GET", "/api/reports/20261210-060000/pdf", ""), ("GET", "/api/reports/20261210-060000/csv", ""), ("GET", "/api/settings/certificate", "")] {
            assert_eq!(ask(at, method, path, &[("Cookie", &sub), json], body).await, (403, admins.into()), "{method} {path}");
        }
        assert!(app.store.groups().is_empty());
        // Of what the service keeps itself, who is no administrator gets the shape and nothing in it.
        let gate = UserRef { sid: "S-1-5-21-9".into(), display_name: "Gate Keeper".into(), account: "VMS\\gate".into(), kind: MemberKind::Windows };
        app.store.save_group(&mut UserGroup { name: "Kept from the others".into(), members: vec![gate], ..Default::default() });
        for path in ["/api/data/local", "/api/data"] {
            let (status, own, _) = ask_cookie(at, "GET", path, &[("Cookie", &sub)], "").await;
            assert_eq!((status, &own["groups"], &own["work"]["schedules"], &own["work"]["locked"]), (200, &json!([]), &json!([]), &json!([])), "{path}");
            let (_, all, _) = ask_cookie(at, "GET", path, &[("Cookie", &boss)], "").await;
            assert_eq!(all["groups"][0]["name"], "Kept from the others", "{path}");
            // Who is only in a user group is named to administrators alone: the groups are nobody else's to see.
            let named = |data: &Value| data["users"].as_array().is_some_and(|all| all.iter().any(|u| u["displayName"] == "Gate Keeper"));
            assert_eq!((named(&own), named(&all)), (false, path == "/api/data"), "{path}");
        }
        let (status, said, _) = ask_cookie(at, "GET", "/api/status", &[("Cookie", &sub)], "").await;
        assert_eq!((status, &said["connected"], &said["lastError"], &said["lastReconcile"], &said["stored"]), (200, &json!(true), &Value::Null, &Value::Null, &Value::Null));
        assert_eq!(ask_cookie(at, "GET", "/api/status", &[("Cookie", &boss)], "").await.1["stored"], true);
        app.store.groups().iter().for_each(|g| app.store.delete_group(g.id));
        assert_eq!(ask(at, "GET", "/api/settings/connection", &[("Cookie", &boss)], "").await.0, 200);
        assert_eq!(ask(at, "POST", "/api/groups", &[("Cookie", &boss), json], "{\"name\":\"Night\"}").await.0, 200);
        assert!(admin_only(&Method::DELETE, "/api/reports/x") && admin_only(&Method::GET, "/api/reports/x/pdf") && admin_only(&Method::GET, "/api/audit") && admin_only(&Method::GET, "/api/workschedules") && admin_only(&Method::GET, "/api/settings") && admin_only(&Method::GET, "/api/status/mobile") && admin_only(&Method::GET, "/api/status/online"));
        assert_eq!((ask(at, "GET", "/api/status/mobile", &[("Cookie", &sub)], "").await.0, ask(at, "GET", "/api/status/mobile", &[("Cookie", &boss)], "").await.0), (403, 200));
        for open in ["/api/groupsx", "/api/cameras/x", "/api/auditx", "/api/session", "/api/clientlog", "/api/viewing/xprotect", "/api/exports", "/api/live/x", "/api/archive", "/api/ptz/x", "/api/data/local", "/api/status", "/api/roleeditor/roles/x"] {
            assert!(!admin_only(&Method::GET, open) && !admin_only(&Method::PUT, open), "{open}");
        }

        // A change goes to Milestone with the login of who makes it, never with that of the service.
        let camera = format!("/api/cameras/{CAM1}");
        assert_eq!(ask(at, "PUT", &camera, &[("Cookie", &sub), json], "{\"description\":\"north gate\"}").await.0, 200);
        assert_eq!((fake.asked_by("sub", "PATCH /api/rest/v1/cameras/"), fake.asked_by("service", "PATCH "), fake.asked_by("service", "GET /api/rest/v1/cameras/"), fake.asked_by("boss", "PATCH ")), (1, 0, 0, 0));
        // What Milestone does not allow this user is a plain sentence, and a failed entry under their name.
        let forbidden = ask(at, "PUT", &format!("/api/cameras/{CAM2}"), &[("Cookie", &sub), json], "{\"description\":\"x\"}").await;
        assert_eq!(forbidden, (403, "Milestone does not allow you to do this: You do not have sufficient permissions to complete the operation".into()));
        assert_eq!(app.store.audit_page("Camera changed", 0, 10).0.iter().rev().map(|a| (a.user.as_str(), a.success)).collect::<Vec<_>>(), [("sub", true), ("sub", false)]);
        // What a page shows is read with that login too, and every login has its own token.
        let (service_asked, sub_asked) = (fake.asked_by("service", ""), fake.asked_by("sub", "GET /api/rest/v1/basicUsers"));
        let (_, data, _) = ask_cookie(at, "GET", "/api/data", &[("Cookie", &sub)], "").await;
        assert_eq!((data["roles"].as_array().map(Vec::len), data["users"].as_array().map(Vec::len)), (Some(2), Some(4)));
        assert_eq!((fake.asked_by("sub", "GET /api/rest/v1/basicUsers") - sub_asked, fake.asked_by("service", "") - service_asked), (2, 0));
        assert_eq!(fake.tokens.lock().unwrap().get("sub"), Some(&2), "the wrong password, then one token for the whole session");
        // Whom Milestone shows neither users nor roles gets the same shape with nothing in it, and no failure.
        sign_in(&app, "op-tok", "op", false, &fake.base);
        let (status, data, _) = ask_cookie(at, "GET", "/api/data", &[("Cookie", "oxc_session=op-tok")], "").await;
        assert_eq!((status, &data["users"], &data["roles"], &data["memberships"], &data["disabled"], &data["groups"]), (200, &json!([]), &json!([]), &json!([]), &json!([]), &json!([])), "{data}");
        assert!(data["access"].is_object() || data["access"].is_array(), "{data}");
        assert_eq!(fake.asked_by("service", "") - service_asked, 0);

        // One user has only so many sessions: the one used longest ago goes.
        let before = app.sessions.lock().unwrap().len();
        let first = log_in(at, "sub", "pw", true).await.2;
        for _ in 0..SESSIONS_PER_USER - 1 {
            assert_eq!(log_in(at, "sub", "pw", true).await.0, 200);
        }
        assert_eq!(app.sessions.lock().unwrap().values().filter(|s| s.me.user == "sub").count(), SESSIONS_PER_USER);
        let after = app.sessions.lock().unwrap().len();
        assert_eq!((after, ask(at, "GET", "/api/status", &[("Cookie", &first)], "").await.0, ask(at, "GET", "/api/status", &[("Cookie", &sub)], "").await.0), (before - 1 + SESSIONS_PER_USER, 200, 401));

        // A cookie of an earlier run of the service: the page is told that it was restarted. One of this run: that it ended.
        let (_, said, _) = ask_cookie(at, "GET", "/api/session", &[("Cookie", "oxc_session=0123abcd00000000000000000000000000000000")], "").await;
        assert_eq!((&said["user"], &said["why"]), (&Value::Null, &json!("restarted")));
        assert_eq!(ask(at, "POST", "/api/logout", &[("Cookie", &boss), json], "{}").await.0, 200);
        let (_, said, _) = ask_cookie(at, "GET", "/api/session", &[("Cookie", &boss)], "").await;
        assert_eq!((&said["user"], &said["why"]), (&Value::Null, &json!("ended")));
        assert_eq!(ask_cookie(at, "GET", "/api/session", &[], "").await.1["why"], Value::Null);
    }

    #[tokio::test]
    async fn a_password_that_has_to_be_changed_first_is_said_so_and_is_no_wrong_attempt() {
        let fake = fake_milestone();
        let (app, at) = served("expired", Some(&fake.base), true).await;
        // More often than a name may be guessed at a minute.
        for _ in 0..6 {
            assert_eq!(ask(at, "POST", "/api/login", &[("Content-Type", "application/json")], "{\"username\":\"sub\",\"password\":\"expired\"}").await, (403, NEW_PASSWORD_FIRST.into()));
        }
        let entry = app.store.audit_page("", 0, 1).0.remove(0);
        assert_eq!((entry.user.as_str(), entry.action.as_str(), entry.detail.as_str(), entry.success), ("sub", "Sign-in refused", "Has to set a new password first", false));
        assert_eq!(ask(at, "POST", "/api/login", &[("Content-Type", "application/json")], "{\"username\":\"sub\",\"password\":\"wrong\"}").await, (401, "Wrong user name or password".into()));
    }

    #[tokio::test]
    async fn who_has_to_set_a_new_password_sets_it_at_the_sign_in_and_is_in() {
        let fake = fake_milestone();
        let (app, at) = served("newpassword", Some(&fake.base), true).await;
        let json = [("Content-Type", "application/json")];
        let ask_with = |user: &str, old: &str, new: &str| json!({ "username": user, "password": old, "newPassword": new }).to_string();
        // The page is told to ask for it.
        let (status, said, _) = ask_cookie(at, "POST", "/api/login", &json, &ask_with("sub", "expired", "")).await;
        assert_eq!((status, &said["newPassword"]), (403, &json!(true)));
        // Nothing is set with a wrong old password, with the same one again, or for the login of the service.
        assert_eq!(ask(at, "POST", "/api/login", &json, &ask_with("sub", "wrong", "Fresh-Secret-8821")).await.0, 401);
        assert_eq!(ask(at, "POST", "/api/login", &json, &ask_with("sub", "expired", "expired")).await.0, 400);
        assert!(ask(at, "POST", "/api/login", &json, &ask_with("service", "expired", "Fresh-Secret-8821")).await.1.starts_with("This is the login of the service itself."));
        assert!(fake.written.lock().unwrap().is_empty());
        // Milestone's reason is said, without the password it repeats, and the fields stay.
        let (status, said, _) = ask_cookie(at, "POST", "/api/login", &json, &ask_with("sub", "expired", "Weak-Secret-8820")).await;
        assert!(status == 400 && said["newPassword"] == true && said["error"].as_str().unwrap().contains("too weak") && !said.to_string().contains("8820"), "{status} {said}");
        let read_at = app.conn.changes();
        let (status, said, cookie) = ask_cookie(at, "POST", "/api/login", &json, &ask_with("sub", "expired", "Fresh-Secret-8821")).await;
        assert!(status == 200 && said["user"] == "sub" && cookie.is_some(), "{status} {said}");
        assert_eq!(app.conn.changes(), read_at, "a new password of one's own is in nothing that is kept: nothing is read again for it");
        assert_eq!(*fake.written.lock().unwrap(), [json!(["service", "basicUsers/s-sub?task=ChangePasswordBasicUser", { "password": "Fresh-Secret-8821" }]), json!(["service", "basicUsers/s-sub", { "forcePasswordChange": false }])]);
        let entries: Vec<(String, String, bool)> = app.store.audit_page("Basic user updated", 0, 5).0.into_iter().map(|a| (a.user, a.detail, a.success)).collect();
        assert_eq!(entries[0], ("sub".into(), "sub; new password at the next sign-in: on -> off (password changed)".into(), true));
        assert!(entries.len() == 2 && !entries[1].2 && entries[1].1.contains("too weak"), "{entries:?}");
        let kept = crate::log::seen().join("") + &format!("{entries:?}");
        assert!(!kept.contains("Secret-8820") && !kept.contains("Secret-8821"));
        // Set, but the sign-in itself is refused ("op" may not read the configuration): the page is told that it is set.
        let (status, said, _) = ask_cookie(at, "POST", "/api/login", &json, &ask_with("op", "expired", "Fresh-Secret-8821")).await;
        assert_eq!((status, &said["passwordSet"], &said["newPassword"]), (403, &json!(true), &Value::Null), "{said}");
        fake.written.lock().unwrap().truncate(2);
        // A password that needs no change is not changed by what is sent along.
        assert_eq!(ask(at, "POST", "/api/login", &json, &ask_with("boss", "right", "Fresh-Secret-8821")).await.0, 200);
        assert_eq!(fake.written.lock().unwrap().len(), 2);
    }

    #[tokio::test]
    async fn a_basic_user_is_asked_for_a_new_password_but_never_the_service_or_who_asks() {
        let fake = fake_milestone();
        let (app, at) = served("mustchange", Some(&fake.base), true).await;
        let cookie = log_in(at, "boss", "Boss-Own-5521", false).await.2;
        let me = [("Cookie", cookie.as_str()), ("Content-Type", "application/json")];
        // The last digit chooses the user of the stand-in: 0 the service, 1 who asks, 2 another one.
        let user = |n: u8| format!("/api/basicusers/S-1-5-21-1-2-3-{n}");
        assert_eq!(ask_json(at, "GET", &user(1), &me, "").await, (200, json!({ "description": "x", "mustChange": true })));
        for (n, why) in [(0, "This is the login of the service itself."), (1, "You cannot ask this of the user you are signed in with.")] {
            let (status, said) = ask(at, "PUT", &user(n), &me, "{\"description\":\"x\",\"mustChange\":true}").await;
            assert!(status == 400 && said.starts_with(why), "{status} {said}");
        }
        // Who it is cannot be read: it may be the login of the service.
        assert_eq!(ask(at, "PUT", &user(9), &me, "{\"description\":\"x\",\"mustChange\":true}").await.0, 403);
        assert!(fake.written.lock().unwrap().is_empty());
        assert_eq!(ask(at, "PUT", &user(2), &me, "{\"description\":\"x\",\"mustChange\":true}").await.0, 200);
        assert_eq!(app.store.audit_page("", 0, 1).0[0].detail, "sub; new password at the next sign-in: off -> on");
        // Nothing said about it: nothing is sent about it.
        assert_eq!(ask(at, "PUT", &user(2), &me, "{\"description\":\"y\"}").await.0, 200);
        assert_eq!(*fake.written.lock().unwrap(), [json!({ "description": "x", "forcePasswordChange": true }), json!({ "description": "y" })]);
    }

    #[tokio::test]
    async fn the_login_of_the_service_is_not_deleted_given_a_password_or_taken_out_of_the_administrators() {
        let fake = fake_milestone();
        let (app, at) = served("ownlogin", Some(&fake.base), true).await;
        let cookie = log_in(at, "boss", "Boss-Own-5521", false).await.2;
        let me = [("Cookie", cookie.as_str()), ("Content-Type", "application/json")];
        // The last digit chooses the user of the stand-in: 0 the service, 1 who asks, 2 another one, 9 one that cannot be read.
        let user = |n: u8| format!("/api/basicusers/S-1-5-21-1-2-3-{n}");
        let (status, said) = ask(at, "PUT", &user(0), &me, "{\"description\":\"x\",\"password\":\"Other-Secret-8831\"}").await;
        assert_eq!((status, said.as_str()), (400, "This is the login of the service itself. Change its password in Management Client, then enter it under Configuration."));
        // Who it is cannot be read: it may be the login of the service.
        assert_eq!(ask(at, "PUT", &user(9), &me, "{\"description\":\"x\",\"password\":\"Other-Secret-8831\"}").await.0, 403);
        for (n, why) in [(0, "This is the login of the service itself. Deleted, OpenXClient could no longer work."), (1, "You cannot delete the user you are signed in with.")] {
            let (status, said) = ask(at, "DELETE", &user(n), &me, "").await;
            assert!(status == 400 && said.starts_with(why), "{status} {said}");
        }
        let (status, said) = ask(at, "DELETE", &format!("/api/roles/{ADMINS}/members/S-service"), &me, "").await;
        assert!(status == 400 && said.starts_with("This is the login of the service itself. Outside the role 'Administrators', OpenXClient could no longer work."), "{status} {said}");
        // Nothing of it reached Milestone, and Activity has each refusal with why.
        assert!(fake.written.lock().unwrap().is_empty());
        assert_eq!((fake.asked_by("boss", "DELETE "), fake.asked_by("boss", "POST "), fake.asked_by("boss", "PATCH ")), (0, 0, 0));
        let entries: Vec<(String, String, bool)> = app.store.audit_page("", 0, 4).0.into_iter().map(|e| (e.action, e.detail, e.success)).collect();
        let told = |n: usize, action: &str, start: &str| entries[n].0 == action && entries[n].1.starts_with(start) && !entries[n].2;
        assert!(told(0, "Removed from role", "service ← 'Administrators' (This is the login of the service itself") && told(1, "Basic user deleted", "boss (You cannot delete") && told(2, "Basic user deleted", "service (This is the login of the service itself") && told(3, "Basic user updated", "service (This is the login of the service itself"), "{entries:?}");
        assert!(!format!("{entries:?}").contains("Secret-8831"));
        // Its description may be changed, another administrator leaves the role, and another user is deleted.
        assert_eq!(ask(at, "PUT", &user(0), &me, "{\"description\":\"y\"}").await.0, 200);
        assert_eq!(*fake.written.lock().unwrap(), [json!({ "description": "y" })]);
        ask(at, "DELETE", &format!("/api/roles/{ADMINS}/members/S-boss"), &me, "").await;
        assert_eq!(fake.asked_by("boss", &format!("POST /api/rest/v1/roles/{ADMINS}/users?task=RemoveRoleMember")), 1);
        ask(at, "DELETE", &user(2), &me, "").await;
        assert_eq!(fake.asked_by("boss", "DELETE /api/rest/v1/basicUsers/"), 1);
    }

    #[tokio::test]
    async fn a_fault_under_the_lock_of_the_sessions_does_not_end_every_request_after_it() {
        let fake = fake_milestone();
        let (app, at) = served("poisoned", Some(&fake.base), true).await;
        let cookie = log_in(at, "boss", "Boss-Own-5521", false).await.2;
        let held = app.clone();
        let fault = std::thread::spawn(move || {
            let _sessions = held.sessions.lock().unwrap();
            panic!("a fault while the sessions are held, made by this test");
        });
        assert!(fault.join().is_err() && app.sessions.is_poisoned());
        // Who is signed in is still answered, a new sign-in works, and so does the sign-out.
        assert_eq!(ask(at, "GET", "/api/session", &[("Cookie", cookie.as_str())], "").await.0, 200);
        let other = log_in(at, "sub", "Sub-Own-5522", false).await;
        assert_eq!(other.0, 200);
        assert_eq!(ask(at, "POST", "/api/logout", &[("Cookie", other.2.as_str())], "").await.0, 200);
        assert!(!app.sessions.lock().unwrap_or_else(|e| e.into_inner()).values().any(|s| s.me.user == "sub"));
        assert_eq!(app.conn.settings().map(|s| s.username), Some("service".into()));
    }

    #[tokio::test]
    async fn a_role_saved_without_a_change_sends_nothing_and_a_change_is_named_in_activity() {
        let fake = fake_milestone();
        let (app, at) = served("rolesave", Some(&fake.base), true).await;
        let cookie = log_in(at, "boss", "Boss-Own-5521", false).await.2;
        let me = [("Cookie", cookie.as_str()), ("Content-Type", "application/json")];
        let role = format!("/api/roleeditor/roles/{GUARDS}");
        let read = json!({ "id": GUARDS, "name": "Guards", "description": "", "allowSmartClientLogOn": false });
        let (status, said) = ask_json(at, "PUT", &role, &me, &json!({ "name": "Guards", "description": "", "read": read }).to_string()).await;
        assert_eq!((status, &said["name"], fake.asked_by("boss", "PATCH ") + fake.asked_by("boss", "POST "), app.store.audit_page("Role updated", 0, 5).1), (200, &json!("Guards"), 0, 0), "{said}");
        // Two things changed here: those two are written, and Activity names them.
        assert_eq!(ask(at, "PUT", &role, &me, &json!({ "name": "Guards", "description": "night", "allowSmartClientLogOn": true, "read": read }).to_string()).await.0, 200);
        assert_eq!((fake.asked_by("boss", "PATCH "), fake.asked_by("boss", "POST ")), (1, 0));
        assert_eq!(app.store.audit_page("Role updated", 0, 5).0[0].detail, "Guards: description: \"\" -> \"night\", sign-in with Smart Client: off -> on");
    }

    #[tokio::test(start_paused = true)]
    async fn what_a_user_may_edit_is_read_to_its_end_once_whoever_stops_waiting_and_kept() {
        use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
        let client = Arc::new(Milestone::for_user(&ConnectionSettings { server_url: "http://vms.example".into(), username: "sub".into(), password: Some("x".into()), ..Default::default() }).unwrap());
        let (rounds, ended) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        // Twelve requests of 2 s each, one after the other.
        let slow = || {
            let (rounds, ended) = (rounds.clone(), ended.clone());
            async move {
                rounds.fetch_add(1, SeqCst);
                tokio::time::sleep(Duration::from_secs(24)).await;
                ended.fetch_add(1, SeqCst);
                json!({ "cameras": true })
            }
        };
        let me = Me::new("sub".into(), "S-1-5-21-1-2-3-1001".into(), false, client.clone());
        // Two ask at once: one reading, and both stop waiting after five seconds with "not known".
        let started = tokio::time::Instant::now();
        let (one, two) = tokio::join!(me.may_read(slow()), me.may_read(slow()));
        assert!(one["cameras"].is_null() && two["cameras"].is_null() && one.as_object().unwrap().len() == crate::milestone::MAY.len(), "{one} {two}");
        assert_eq!((started.elapsed(), rounds.load(SeqCst), ended.load(SeqCst)), (MAY_WITHIN, 1, 0));
        // Another asking while it runs waits for the same one.
        assert!(me.may_read(slow()).await["cameras"].is_null());
        assert_eq!((started.elapsed(), rounds.load(SeqCst)), (2 * MAY_WITHIN, 1));
        // Nobody waits any more: it runs to its end all the same, and the next asking has what it read, without another round.
        tokio::time::sleep(Duration::from_secs(15)).await;
        assert_eq!(ended.load(SeqCst), 1, "no reading is given up because who asked stopped waiting");
        let asked = tokio::time::Instant::now();
        assert_eq!((me.may_read(slow()).await, asked.elapsed(), rounds.load(SeqCst)), (json!({ "cameras": true }), Duration::ZERO, 1));
        // A session that ends meanwhile: the reading ends, and there is nothing it could be stored into.
        let leaving = Me::new("sub".into(), "S-1-5-21-1-2-3-1001".into(), false, client.clone());
        let kept = Arc::downgrade(&leaving.own);
        assert!(leaving.may_read(slow()).await["cameras"].is_null());
        drop(leaving);
        tokio::time::sleep(Duration::from_secs(30)).await;
        assert_eq!((rounds.load(SeqCst), ended.load(SeqCst), kept.upgrade().is_none()), (2, 2, true));
        // A reading that never ends is given up after its own limit, is "not known", and the next asking starts one again.
        let hung = Me::new("sub".into(), "S-1-5-21-1-2-3-1001".into(), false, client);
        assert!(hung.may_read(std::future::pending()).await["cameras"].is_null());
        tokio::time::sleep(MAY_READ_WITHIN).await;
        {
            let mut kept = hung.own.may.lock().unwrap();
            assert!(kept.reading.is_none() && kept.known.as_ref().is_some_and(|(may, _)| may["cameras"].is_null()));
            kept.known = None; // the quarter of a minute it is kept is over
        }
        assert!(hung.may_read(slow()).await["cameras"].is_null());
        assert_eq!(rounds.load(SeqCst), 3);
    }

    #[test]
    fn the_login_of_the_service_is_known_by_its_name_or_by_its_sid() {
        let windows = ServiceLogin { name: "DOMAIN\\svc".into(), sid: "S-1-5-21-1-2-3-77".into() };
        // A role may list a Windows account under another spelling: the SID says it.
        assert!(windows.is("svc@domain.example", "s-1-5-21-1-2-3-77") && windows.is("domain\\SVC", "") && !windows.is("svc", "S-1-5-21-1-2-3-78"));
        let basic = ServiceLogin { name: "svc".into(), sid: String::new() };
        assert!(basic.is("[BASIC]\\Svc", "S-1") && basic.is(" svc ", "") && !basic.is("DOMAIN\\svc", "") && !basic.is("", ""));
        assert!(!ServiceLogin { name: String::new(), sid: String::new() }.is("", ""));
    }

    #[tokio::test]
    async fn the_first_start_tour_is_shown_once_per_installation_to_the_first_who_signs_in() {
        let fake = fake_milestone();
        let (app, at) = served("tour", Some(&fake.base), true).await;
        sign_in(&app, "op-tok", "op", false, &fake.base);
        sign_in(&app, "boss-tok", "boss", true, &fake.base);
        let own = format!("http://{at}");
        let owed = |cookie: &'static str| async move { ask_cookie(at, "GET", "/api/session", &[("Cookie", cookie)], "").await.1["tour"].clone() };
        assert_eq!((owed("oxc_session=op-tok").await, owed("oxc_session=boss-tok").await, owed("").await), (json!(true), json!(true), json!(false)));
        // Not signed in, or from another page: refused, and nothing is marked.
        assert_eq!(ask(at, "POST", "/api/tour/shown", &[("Origin", &own), ("Content-Type", "application/json")], "{}").await, (401, "Sign in first".into()));
        assert_eq!(ask(at, "POST", "/api/tour/shown", &[("Origin", "https://evil.example"), ("Cookie", "oxc_session=op-tok"), ("Content-Type", "application/json")], "{}").await.0, 403);
        assert!(app.store.setting(TOUR_SHOWN).is_none());
        // The first caller, not an administrator, shows it; the next one, an administrator, does not.
        let shown = |cookie: &'static str| { let own = own.clone(); async move { ask_cookie(at, "POST", "/api/tour/shown", &[("Origin", &own), ("Cookie", cookie), ("Content-Type", "application/json")], "{}").await } };
        let (status, first, _) = shown("oxc_session=op-tok").await;
        assert_eq!((status, first["show"].clone()), (200, json!(true)));
        let (status, second, _) = shown("oxc_session=boss-tok").await;
        assert_eq!((status, second["show"].clone()), (200, json!(false)));
        assert_eq!(shown("oxc_session=op-tok").await.1["show"], json!(false));
        let kept: Value = serde_json::from_str(&app.store.setting(TOUR_SHOWN).unwrap()).unwrap();
        assert!(kept["user"] == "op" && kept["time"].is_string(), "{kept}");
        assert_eq!((owed("oxc_session=op-tok").await, owed("oxc_session=boss-tok").await), (json!(false), json!(false)));
        // One log line says who saw it; no Activity entry.
        assert!(crate::log::seen().iter().any(|l| l.contains("first-start tour shown user=op")));
        assert!(app.store.audit_page("tour", 0, 10).0.is_empty());
    }

    #[tokio::test]
    async fn a_member_of_a_user_group_that_asks_gives_a_reason_before_recordings_are_opened() {
        use tokio_tungstenite::tungstenite::client::IntoClientRequest;
        use tokio_tungstenite::tungstenite::Error as WsError;
        let fake = fake_milestone();
        let (app, at) = served("reasons", Some(&fake.base), true).await;
        sign_in(&app, "sub-tok", "sub", false, &fake.base);
        sign_in(&app, "op-tok", "op", false, &fake.base);
        sign_in(&app, "boss-tok", "boss", true, &fake.base);
        let member = |name: &str| UserRef { sid: format!("S-{name}"), display_name: name.into(), account: name.into(), kind: MemberKind::Basic };
        // A group that asks, with "sub"; another one with "op" that does not ask.
        let mut asking = UserGroup { name: "Night".into(), members: vec![member("sub")], ask_reason: true, ..Default::default() };
        app.store.save_group(&mut asking);
        app.store.save_group(&mut UserGroup { name: "Day".into(), members: vec![member("op")], ..Default::default() });
        let session = |cookie: &'static str| async move { ask_cookie(at, "GET", "/api/session", &[("Cookie", cookie)], "").await.1["reason"].clone() };
        assert_eq!((session("oxc_session=sub-tok").await, session("oxc_session=op-tok").await, session("oxc_session=boss-tok").await), (json!(true), json!(false), json!(false)));

        let open = |cookie: &'static str, query: String| async move {
            let mut request = format!("ws://{at}/api/archive?cameras={CAM2}&time=1700000000000{query}").into_client_request().unwrap();
            request.headers_mut().insert("Origin", format!("http://{at}").parse().unwrap());
            request.headers_mut().insert("Cookie", format!("oxc_session={cookie}").parse().unwrap());
            match tokio_tungstenite::connect_async(request).await {
                // Taken: its first word says whether recordings come, or that a reason is owed (and then it is closed with its own code).
                Ok((mut socket, _)) => {
                    use futures::StreamExt;
                    use tokio_tungstenite::tungstenite::Message as WsMessage;
                    let first = tokio::time::timeout(Duration::from_secs(5), socket.next()).await.ok().flatten().and_then(Result::ok);
                    let word: Value = match first {
                        Some(WsMessage::Text(text)) => serde_json::from_str(text.as_str()).unwrap_or(Value::Null),
                        _ => Value::Null,
                    };
                    if word["state"] != "reason" {
                        return (101, String::new());
                    }
                    let code = match tokio::time::timeout(Duration::from_secs(5), socket.next()).await.ok().flatten().and_then(Result::ok) {
                        Some(WsMessage::Close(Some(frame))) => u16::from(frame.code),
                        other => panic!("no close after the word about the reason: {other:?}"),
                    };
                    (code, word["text"].as_str().unwrap_or_default().to_string())
                }
                Err(WsError::Http(response)) => (response.status().as_u16(), String::from_utf8_lossy(response.body().as_deref().unwrap_or_default()).to_string()),
                Err(e) => panic!("{e}"),
            }
        };
        // Without a reason, or with nothing but spaces: refused through the socket, so the page can ask (a refused
        // upgrade is only "the connection broke" to a browser). Others are not asked.
        let first = reasons::ARCHIVE_FIRST.to_string();
        assert_eq!(open("sub-tok", String::new()).await, (crate::archive::REASON_OWED, first.clone()));
        assert_eq!(open("sub-tok", "&reason=%20%0A".into()).await, (crate::archive::REASON_OWED, first));
        assert!(app.archive.open() == 0, "no view of recordings was opened");
        assert_eq!(open("boss-tok", String::new()).await.0, 101);
        // With a reason: opened, and the reason is in the entry, one line, cut at 500 characters.
        let long = format!("Theft%0Aat%20the%20gate%20{}", "x".repeat(600));
        assert_eq!(open("sub-tok", format!("&reason={long}")).await.0, 101);
        let mut entry = None;
        for _ in 0..100 {
            entry = app.store.audit_page("reason", 0, 10).0.into_iter().find(|e| e.action == "Archive opened" && e.user == "sub");
            if entry.is_some() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let entry = entry.expect("an entry with the reason");
        let reason = format!("Theft | at the gate {}", "x".repeat(500 - "Theft | at the gate ".len()));
        assert!(entry.detail.ends_with(&format!("; reason: \"{reason}\"")), "{}", entry.detail);
        assert!(crate::log::seen().iter().any(|l| l.contains(" audit ") && l.contains("action=\"Archive opened\"") && l.contains("Theft | at the gate")), "the reason is in the log");

        // An export: refused without a reason; with one it goes on to the next question (here: Milestone does not allow it).
        let json = ("Content-Type", "application/json");
        let now = chrono::Utc::now().timestamp_millis();
        let export = |reason: Value| json!({ "camera": CAM2, "from": now - 120_000, "to": now - 60_000, "reason": reason }).to_string();
        assert_eq!(ask(at, "POST", "/api/exports", &[("Cookie", "oxc_session=sub-tok"), json], &export(Value::Null)).await, (403, reasons::EXPORT_FIRST.into()));
        assert_eq!(ask(at, "POST", "/api/exports", &[("Cookie", "oxc_session=sub-tok"), json], &export(json!(""))).await, (403, reasons::EXPORT_FIRST.into()));
        assert_eq!(ask(at, "POST", "/api/exports", &[("Cookie", "oxc_session=sub-tok"), json], &export(json!("Asked by the police"))).await, (403, viewing::NO_EXPORT.into()));
        assert_eq!(ask(at, "POST", "/api/exports", &[("Cookie", "oxc_session=op-tok"), json], &export(Value::Null)).await, (403, viewing::NO_EXPORT.into()));

        // The switch of the group, through its route: audited, and then nobody is asked.
        let own = format!("http://{at}");
        let body = json!({ "id": asking.id, "name": "Night", "members": [member("sub")], "askReason": false }).to_string();
        assert_eq!(ask(at, "POST", "/api/groups", &[("Cookie", "oxc_session=boss-tok"), ("Origin", &own), json], &body).await.0, 200);
        assert!(app.store.audit_page("Group updated", 0, 10).0.iter().any(|e| e.detail == "Night (1 members); ask for a reason: on -> off"));
        assert_eq!(session("oxc_session=sub-tok").await, json!(false));
        assert_eq!(open("sub-tok", String::new()).await.0, 101);
        // A group of an earlier version, without the field, does not ask.
        assert!(!serde_json::from_str::<UserGroup>("{\"name\":\"Old\"}").unwrap().ask_reason);
    }

    #[tokio::test]
    async fn live_video_is_only_for_cameras_the_user_may_watch() {
        use tokio_tungstenite::tungstenite::client::IntoClientRequest;
        use tokio_tungstenite::tungstenite::Error as WsError;
        let fake = fake_milestone();
        let (app, at) = served("own-live", Some(&fake.base), true).await;
        let sub = sign_in(&app, "sub-tok", "sub", false, &fake.base);
        let boss = sign_in(&app, "boss-tok", "boss", true, &fake.base);
        // What the user may read and watch, asked with their own token; nothing to filter by for an administrator.
        let seen = sub.sees(&app, false).await.unwrap();
        let set = |ids: &[&str]| ids.iter().map(|id| id.to_string()).collect::<std::collections::HashSet<_>>();
        assert_eq!(*seen, Visible { cameras: set(&[CAM1, CAM2]), live: set(&[CAM1]), playback: set(&[CAM2]), sequences: set(&[CAM2]), export: set(&[]), ptz: set(&[CAM2]), preset: set(&[]), preset_edit: set(&[]), preset_lock: set(&[]), bookmarks: set(&[]), bookmark_add: set(&[]), bookmark_edit: set(&[]), bookmark_delete: set(&[]), locks: set(&[]), lock_add: set(&[]), lock_delete: set(&[]), lift: set(&[]), retrieve: set(&[]), hardware: set(&["h1"]), recorders: set(&["r1"]), inputs: set(&["i1"]), outputs: set(&["o1"]) });
        assert!(boss.sees(&app, false).await.is_none());
        assert_eq!((fake.asked_by("sub", "GET /api/rest/v1/effectivePermissions/"), fake.asked_by("boss", "GET "), fake.asked_by("service", "GET /api/rest/v1/effectivePermissions/")), (5, 0, 0));
        // Kept for the session: asked again only when told to, or after a change through the service.
        sub.sees(&app, false).await;
        assert_eq!(fake.asked_by("sub", "GET /api/rest/v1/effectivePermissions/"), 5);
        app.conn.invalidate();
        sub.sees(&app, false).await;
        sub.sees(&app, true).await;
        assert_eq!(fake.asked_by("sub", "GET /api/rest/v1/effectivePermissions/"), 15);
        assert_eq!((sub.camera_name(&app, "cccccccc-0000-4000-8000-000000000009").await, sub.hardware_name(&app, "h9").await), (None, None));

        let open = |camera: &'static str, cookie: &'static str| async move {
            let mut request = format!("ws://{at}/api/live/{camera}?size=tile").into_client_request().unwrap();
            request.headers_mut().insert("Origin", format!("http://{at}").parse().unwrap());
            request.headers_mut().insert("Cookie", format!("oxc_session={cookie}").parse().unwrap());
            request.headers_mut().insert("X-Request-Id", "rid0livesock1".parse().unwrap());
            match tokio_tungstenite::connect_async(request).await {
                Ok(_) => (101, String::new()),
                Err(WsError::Http(response)) => (response.status().as_u16(), String::from_utf8_lossy(response.body().as_deref().unwrap_or_default()).to_string()),
                Err(e) => panic!("{e}"),
            }
        };
        // A camera the user may read but not watch, and one it may not even read: no video. Not signed in: none either.
        assert_eq!(open(CAM2, "sub-tok").await, (403, format!("{{\"error\":\"{NO_LIVE}\"}}")));
        assert_eq!(open("cccccccc-0000-4000-8000-000000000003", "sub-tok").await.0, 403);
        assert_eq!(open(CAM1, "nobody").await.0, 401);
        assert_eq!(open(CAM1, "sub-tok").await.0, 101);
        assert_eq!(open(CAM2, "boss-tok").await.0, 101);
        // What a socket writes into Activity carries the id of the request that opened it.
        let mut started = vec![];
        for _ in 0..100 {
            started = app.store.audit_page("Live view started", 0, 10).0;
            if started.len() >= 2 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(started.len() >= 2 && started.iter().all(|e| e.rid == "rid0livesock1"), "{started:?}");
        // What the service does by itself has none: the field is empty, not a dash.
        app.store.audit("", "Stand-in of the worker", "", true);
        assert_eq!(app.store.audit_page("Stand-in of the worker", 0, 1).0[0].rid, "");
        // The status of one camera out of what the service read: not for a camera the user may not read.
        assert_eq!(ask(at, "GET", "/api/status/devices/cccccccc-0000-4000-8000-000000000003", &[("Cookie", "oxc_session=sub-tok")], "").await.0, 404);
    }

    #[tokio::test]
    async fn a_login_milestone_no_longer_takes_ends_the_session_without_another_try() {
        let fake = fake_milestone();
        let (app, at) = served("renewal", Some(&fake.base), true).await;
        let (status, _, sub, _) = log_in(at, "sub", "pw", true).await;
        assert_eq!((status, fake.tokens.lock().unwrap().get("sub").copied()), (200, Some(1)));
        let role = format!("/api/roleeditor/roles/{GUARDS}");
        assert_eq!(ask(at, "GET", &role, &[("Cookie", &sub)], "").await.0, 200);
        // The password is changed in Milestone: the token is refused, and a new one is asked for once.
        fake.changed.lock().unwrap().push("sub".into());
        assert_eq!(ask(at, "GET", &role, &[("Cookie", &sub)], "").await, (401, crate::milestone::LOGIN_OVER.into()));
        assert_eq!(fake.tokens.lock().unwrap().get("sub").copied(), Some(2));
        // The session is over, remembered or not, and the login is never tried again: nothing that could lock the account.
        assert!(!app.sessions.lock().unwrap().values().any(|s| s.me.user == "sub"));
        for _ in 0..3 {
            assert_eq!(ask(at, "GET", &role, &[("Cookie", &sub)], "").await, (401, "Sign in first".into()));
        }
        assert_eq!(fake.tokens.lock().unwrap().get("sub").copied(), Some(2));
        assert_eq!(app.store.audit_page("Signed out", 0, 10).0.iter().map(|a| (a.user.as_str(), a.detail.as_str())).collect::<Vec<_>>(), [("sub", "Milestone no longer accepts this login")]);
        let (_, said, _) = ask_cookie(at, "GET", "/api/session", &[("Cookie", &sub)], "").await;
        assert_eq!((&said["user"], &said["why"]), (&Value::Null, &json!("ended")));
        // A client that gave up stays so for whatever still holds it (a change that runs to its end).
        let client = Milestone::for_user(&ConnectionSettings { server_url: fake.base.clone(), username: "sub".into(), password: Some("x".into()), ..Default::default() }).unwrap();
        assert!(client.site().await.unwrap_err().bad_login && client.gave_up());
        let again = client.site().await.unwrap_err();
        assert_eq!((again.message.as_str(), fake.tokens.lock().unwrap().get("sub").copied()), (crate::milestone::LOGIN_OVER, Some(3)));
        // The login of the service is another client with a token of its own, and goes on.
        assert!(app.conn.need().ok().unwrap().site().await.is_ok() && fake.tokens.lock().unwrap().get("service") == Some(&1));
    }

    #[tokio::test]
    async fn a_sign_in_that_was_under_way_when_the_server_was_changed_gives_no_session() {
        let asked = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let seen = asked.clone();
        let old = stand_in(move |head, _| {
            let line = head.lines().next().unwrap_or("");
            if line.contains("connect/token") {
                let claims = base64::Engine::encode(&base64::engine::general_purpose::URL_SAFE_NO_PAD, json!({ "sub": "S-anna", "name": "anna" }).to_string());
                (200, json!({ "access_token": format!("h.{claims}.x"), "expires_in": 3600 }).to_string())
            } else if line.contains("/effectivePermissions/") {
                seen.store(true, std::sync::atomic::Ordering::SeqCst);
                std::thread::sleep(Duration::from_millis(600));
                (200, "{\"data\":{\"isAdministrator\":true,\"objectPermissions\":[]}}".into())
            } else {
                (200, "{\"array\":[{\"name\":\"old\",\"version\":\"26.2\"}]}".into())
            }
        });
        let new = fake_milestone();
        let (app, at) = served("moved-meanwhile", Some(&old), true).await;
        let signing_in = tokio::spawn(async move { log_in(at, "anna", "pw", false).await });
        while !asked.load(std::sync::atomic::Ordering::SeqCst) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        // As `put_connection` does it: the new server is in force, then every session ends.
        app.conn.connect(ConnectionSettings { server_url: new.base.clone(), username: "service".into(), password: Some("x".into()), ..Default::default() }).await.unwrap();
        app.sessions.lock().unwrap().clear();
        let (status, answer, _, set) = signing_in.await.unwrap();
        assert_eq!((status, set.as_str()), (409, ""), "{answer}");
        assert!(app.sessions.lock().unwrap().is_empty(), "an administrator of the server before is nobody at the new one");
    }

    #[tokio::test]
    async fn two_who_change_a_user_group_at_once_lose_nothing_and_what_was_deleted_is_not_saved_again() {
        let base = stand_in(|head, _| {
            let line = head.lines().next().unwrap_or("");
            if line.contains("connect/token") {
                return (200, TOKEN.into());
            }
            if line.contains("/roles") {
                std::thread::sleep(Duration::from_millis(200));
            }
            (200, "{\"array\":[]}".into())
        });
        let (app, at) = served("groups-at-once", Some(&base), true).await;
        let tester = [("Cookie", "oxc_session=tok"), ("Content-Type", "application/json")];
        let mut group = UserGroup { name: "Night".into(), ..Default::default() };
        app.store.save_group(&mut group);
        let path = format!("/api/groups/{}/members", group.id);
        let one = |sid: &str| json!({ "members": [{ "sid": sid, "displayName": sid, "account": sid, "kind": "Basic" }] }).to_string();
        let (first, second) = (one("S-a"), one("S-b"));
        let (first, second) = tokio::join!(ask(at, "POST", &path, &tester, &first), ask(at, "POST", &path, &tester, &second));
        assert_eq!((first.0, second.0), (200, 200), "{first:?} {second:?}");
        assert_eq!(app.store.group(group.id).unwrap().members.len(), 2);
        // A page that still shows what somebody else deleted does not bring it back by saving it.
        app.store.delete_group(group.id);
        assert_eq!(ask(at, "POST", "/api/groups", &tester, &json!({ "id": group.id, "name": "Night" }).to_string()).await, (404, "The group no longer exists".into()));
        let schedule = json!({ "id": Uuid::new_v4(), "name": "Guards", "start": "07:00", "end": "19:00", "enabled": true, "days": {} }).to_string();
        assert_eq!(ask(at, "POST", "/api/workschedules", &tester, &schedule).await, (404, "This work schedule no longer exists".into()));
        assert!(app.store.groups().is_empty() && app.store.work_schedules().is_empty() && app.store.audit_page("Work schedule", 0, 10).0.is_empty());
        // Without an id something new is made, and with the id it got it is changed.
        assert_eq!(ask(at, "POST", "/api/workschedules", &tester, "{\"name\":\"Guards\"}").await.0, 200);
        let made = app.store.work_schedules().remove(0);
        assert_eq!(ask(at, "POST", "/api/workschedules", &tester, &json!({ "id": made.id, "name": "Guards 2" }).to_string()).await.0, 200);
        assert_eq!(app.store.work_schedules().iter().map(|w| (w.id, w.name.as_str())).collect::<Vec<_>>(), [(made.id, "Guards 2")]);
    }

    #[tokio::test]
    async fn a_dismissed_warning_is_gone_for_every_administrator_and_said_in_activity() {
        let base = stand_in(|head, _| {
            let path = head.split(' ').nth(1).unwrap_or("").trim_start_matches("/api/rest/v1/").to_string();
            let anna = json!({ "sid": "S-anna", "displayName": "Anna", "name": "anna", "identityType": "BasicUser", "status": "Enabled" });
            let answer = match path.as_str() {
                p if p.contains("/connect/token") => return (200, TOKEN.into()),
                "roles" | "roles?includeChildren=users" => json!({ "array": [{ "id": GUARDS, "name": "Guards", "roleType": "UserDefined", "users": [anna] }, { "id": CAM1, "name": "Night", "roleType": "UserDefined", "users": [anna] }] }),
                "basicUsers" => json!({ "array": [anna] }),
                _ => json!({ "array": [] }),
            };
            (200, answer.to_string())
        });
        let (app, at) = served("dismiss-warning", Some(&base), true).await;
        let tester = [("Cookie", "oxc_session=tok"), ("Content-Type", "application/json")];
        let warned = || async { ask_cookie(at, "GET", "/api/data", &tester, "").await.1["access"]["S-ANNA"]["warnings"].as_array().map(Vec::len) };
        assert_eq!(warned().await, Some(1));
        assert_eq!(ask(at, "POST", "/api/warnings/dismiss", &tester, "{\"sids\":[]}").await.0, 400);
        let before = app.store.changes();
        for _ in 0..2 {
            assert_eq!(ask(at, "POST", "/api/warnings/dismiss", &tester, "{\"sids\":[\"s-anna\",\"S-nobody\"]}").await.0, 200);
        }
        assert_eq!(warned().await, Some(0));
        // Said once, and other pages are told to read again.
        let said = app.store.audit_page("dismissed", 0, 10).0;
        assert_eq!((said.len(), said[0].action.as_str(), said[0].detail.as_str(), app.store.changes()), (1, "Warning dismissed", "Anna", before + 1));
    }

    /// A stand-in for Milestone with one camera group that takes a device in `slow` milliseconds, and how many it took.
    fn slow_groups(group: &'static str, slow: u64) -> (String, Arc<std::sync::atomic::AtomicUsize>) {
        let taken = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let count = taken.clone();
        let base = stand_in(move |head, _| {
            let line = head.lines().next().unwrap_or("");
            if line.contains("/API/IDP/connect/token") {
                (200, TOKEN.into())
            } else if line.contains("/api/rest/v1/sites") {
                (200, "{\"array\":[{\"name\":\"stand-in\",\"version\":\"26.2\"}]}".into())
            } else if line.starts_with(&format!("GET /api/rest/v1/cameraGroups/{group} ")) {
                (200, "{\"data\":{\"name\":\"Gates\"}}".into())
            } else if line.starts_with(&format!("POST /api/rest/v1/cameraGroups/{group}/cameras ")) {
                std::thread::sleep(Duration::from_millis(slow));
                count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                (200, "{}".into())
            } else {
                (404, String::new())
            }
        });
        (base, taken)
    }

    #[tokio::test]
    async fn a_change_runs_to_its_end_when_the_browser_has_gone() {
        use std::sync::atomic::Ordering::SeqCst;
        const GROUP: &str = "aaaaaaaa-0000-4000-8000-000000000001";
        let body = json!({ "ids": ["bbbbbbbb-0000-4000-8000-000000000001", "bbbbbbbb-0000-4000-8000-000000000002", "bbbbbbbb-0000-4000-8000-000000000003"] }).to_string();
        let path = format!("/api/devicegroups/cameras/{GROUP}/members");
        let headers = [("Cookie", "oxc_session=tok"), ("Content-Type", "application/json")];
        let written = |app: &App| app.store.audit_page("Device group members added", 0, 10).0.into_iter().map(|a| (a.user, a.detail, a.success)).collect::<Vec<_>>();
        // Sends the request and hangs up while the first of three devices is being put into the group.
        let hang_up = |at: std::net::SocketAddr| {
            let request = wire(at, "POST", &path, &headers, &body);
            async move {
                let mut stream = tokio::net::TcpStream::connect(at).await.unwrap();
                stream.write_all(request.as_bytes()).await.unwrap();
                tokio::time::sleep(Duration::from_millis(150)).await;
            }
        };
        let (milestone, taken) = slow_groups(GROUP, 300);
        let (app, at) = served("to-the-end", Some(&milestone), true).await;
        let read_at = app.conn.changes();
        hang_up(at).await;
        assert!(written(&app).is_empty() && taken.load(SeqCst) < 3, "the browser went before the work was done");
        for _ in 0..100 {
            if !written(&app).is_empty() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert_eq!(written(&app), [("tester".to_string(), "Gates: 3 cameras".to_string(), true)]);
        assert_eq!(taken.load(SeqCst), 3);
        // A camera in a group gets what roles may on the group: what was read for everyone is stale.
        assert!(app.conn.changes() > read_at);
        // The job is off the list of what the stopping service waits for once it has ended.
        let listed = || JOBS.lock().unwrap().values().any(|job| job.contains("to-the-end") || job.contains(GROUP));
        for _ in 0..50 {
            if !listed() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert!(!listed());
        // What `to_the_end` is there for: without it the same request stops where it waited, and Activity never hears of it.
        let (milestone, taken) = slow_groups(GROUP, 300);
        let (app, at) = served("not-to-the-end", Some(&milestone), false).await;
        hang_up(at).await;
        tokio::time::sleep(Duration::from_millis(1500)).await;
        assert!(written(&app).is_empty() && taken.load(SeqCst) < 3, "{} taken", taken.load(SeqCst));
    }

    #[tokio::test]
    async fn the_stopping_service_waits_for_a_change_that_is_half_way_and_a_panic_is_written_down() {
        let job = Job::new("PUT /api/test/slow by tester".into());
        let began = Instant::now();
        let ends = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(600)).await;
            drop(job);
        });
        // Only its own: the list is one for the whole run, and other tests have requests under way.
        let own = || jobs_running().into_iter().filter(|job| job.contains("/api/test/")).collect::<Vec<_>>();
        finish(Duration::from_secs(10), own).await;
        assert!(began.elapsed() >= Duration::from_millis(550) && began.elapsed() < Duration::from_secs(5), "{:?}", began.elapsed());
        ends.await.unwrap();
        // One that never ends is waited for no longer than the limit.
        let _stuck = Job::new("POST /api/test/stuck".into());
        let began = Instant::now();
        finish(Duration::from_millis(400), own).await;
        assert!(began.elapsed() >= Duration::from_millis(400) && began.elapsed() < Duration::from_secs(3));
        // A handler that panics: a 500 with a sentence, a failed entry in Activity, and the service goes on.
        let app: App = served("panic", None, true).await.0;
        let boom = Router::new().route("/api/test/boom", post(|| async { if true { panic!("boom") } })).layer(axum::middleware::from_fn_with_state(app.clone(), to_the_end)).with_state(app.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let at = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, boom).await });
        assert_eq!(ask(at, "POST", "/api/test/boom", &[], "{}").await, (500, "The request stopped unexpectedly. Look in Activity and in Management Client for what came of it.".into()));
        let entry = &app.store.audit_page("Request stopped unexpectedly", 0, 10).0[0];
        assert!(entry.detail.starts_with("POST /api/test/boom: ") && !entry.success, "{}", entry.detail);
        assert_eq!(ask(at, "POST", "/api/test/boom", &[], "{}").await.0, 500, "and it still answers");
    }

    #[test]
    fn a_part_is_changed_only_where_that_is_meant() {
        assert_eq!(part_changes(&HARDWARE, "hardwareDriverSettings", &json!({ "hardwareDriverSettings": { "httpSPort": 443 } }), None).unwrap(), ["hardwareDriverSettings.httpSPort: 443"]);
        assert_eq!(part_changes(&HARDWARE, "hardwarePtzSettings", &json!({ "hardwarePtzDeviceSetting": [{}, { "ptzEnabled": true }] }), None).unwrap(), ["hardwarePtzDeviceSetting 2.ptzEnabled: true"]);
        assert!(part_changes(&CAMERA, "settings", &json!({}), None).unwrap().is_empty());
        // Picture areas are said by their size, and a camera is related to nothing but audio and metadata.
        assert_eq!(part_changes(&CAMERA, "motionDetections", &json!({ "gridSize": "Grid16X16", "excludeRegions": format!("11{}", "0".repeat(254)) }), None).unwrap(), ["gridSize: \"Grid16X16\"", "excludeRegions: 2 of 256 cells"]);
        let mask = format!("<mask><methods><solid id=\"0\" motionDetection=\"false\" removable=\"false\" /></methods><grid size=\"8x8\"><cells>{}</cells></grid></mask>", "<cell x=\"1\" y=\"2\" methodId=\"0\" />".repeat(3));
        assert_eq!(part_changes(&CAMERA, "privacyProtections", &json!({ "privacyMaskXml": mask }), None).unwrap(), ["privacyMaskXml: a mask of 3 cells"]);
        assert!(device_password("s3cret pass").is_ok() && device_password("").is_err() && device_password(&"x".repeat(65)).is_err() && device_password("a\nb").is_err());
        assert!(related_devices(&json!({ "shortcut": 4 })).is_ok());
        assert!(related_devices(&json!({ "related": [{ "type": "metadata", "id": "d4d44ddd-4d44-dddd-4444-44ddd4d4d44d" }] })).is_ok());
        for wrong in [json!({ "related": [{ "type": "cameras", "id": "d4d44ddd-4d44-dddd-4444-44ddd4d4d44d" }] }), json!({ "related": [{ "type": "metadata", "id": "x" }] }), json!({ "related": "none" })] {
            assert!(related_devices(&wrong).is_err(), "{wrong}");
        }
        // Not a part of this kind, not an object, and never a password.
        assert!(part_changes(&HARDWARE, "settings", &json!({ "a": 1 }), None).is_err());
        assert!(part_changes(&CAMERA, "hardwareDriverSettings", &json!({ "a": 1 }), None).is_err());
        assert!(part_changes(&CAMERA, "settings", &json!([1]), None).is_err());
        assert!(part_changes(&HARDWARE, "hardwareDriverSettings", &json!({ "hardwareDriverSettings": { "tlsCertificatePassword": "x" } }), None).is_err());
        let refusal = refused(MsError { message: "PATCH cameras/1/settings/1 failed (400): Property: Codec - invalid value".into(), status: Some(400), bad_login: false });
        assert_eq!((refusal.0, &refusal.1["error"]), (StatusCode::BAD_REQUEST, &json!("Milestone did not accept this: codec - invalid value")));
        assert_eq!(refused(MsError { message: "PATCH cameras/1 failed (500): boom".into(), status: Some(500), bad_login: false }).0, StatusCode::BAD_GATEWAY);
    }

    /// The Areas of the Roles page: behind the guard, read with the user's own login, and a saved
    /// overall security makes that role be read again (and only that role).
    #[tokio::test]
    async fn the_overall_security_of_all_roles_is_read_with_the_users_login_and_again_after_a_save() {
        const ROLE: &str = "aaaaaaaa-0000-4000-8000-0000000000b1";
        const OTHER: &str = "aaaaaaaa-0000-4000-8000-0000000000b2";
        let readings: Calls = Arc::new(Mutex::new(vec![]));
        let seen = readings.clone();
        let base = stand_in(move |head, body| {
            let line = head.lines().next().unwrap_or("").to_string();
            if line.contains("/API/IDP/connect/token") {
                return (200, "{\"access_token\":\"t\",\"expires_in\":3600}".into());
            }
            let path = line.split(' ').nth(1).unwrap_or("").trim_start_matches("/api/rest/v1/").to_string();
            let said: Value = serde_json::from_str(body).unwrap_or(Value::Null);
            if let Some(role) = path.strip_prefix("roles/").and_then(|p| p.strip_suffix("?task=ChangeOverallSecurityPermissions")) {
                if said.as_object().is_some_and(|o| o.len() == 1) {
                    seen.lock().unwrap().push((role.to_string(), head.lines().find(|l| l.to_lowercase().starts_with("authorization")).unwrap_or("").to_string()));
                    return (400, json!({ "params": { "securityNamespace": said["securityNamespace"], "GENERIC_READ": "Allow" } }).to_string());
                }
                return (200, "{}".into());
            }
            match path.as_str() {
                "roles" => (200, json!({ "array": [{ "id": ROLE, "name": "Guards", "roleType": "UserDefined" }, { "id": OTHER, "name": "Reception", "roleType": "UserDefined" }] }).to_string()),
                p if p == format!("roles/{ROLE}") => (200, json!({ "data": { "id": ROLE, "name": "Guards", "roleType": "UserDefined" } }).to_string()),
                "securitynamespaces" => (200, json!({ "array": [] }).to_string()),
                _ => (404, String::new()),
            }
        });
        let (app, at) = served("overall-of-all-roles", None, true).await;
        sign_in(&app, "tok-ov", "viewer", false, &base);
        let head = [("Cookie", "oxc_session=tok-ov"), ("Content-Type", "application/json")];
        assert_eq!(ask(at, "GET", "/api/roleeditor/overall", &[], "").await.0, 401, "behind the guard");
        let until_read = || async {
            for _ in 0..500 {
                let (status, answer) = ask(at, "GET", "/api/roleeditor/overall", &head, "").await;
                assert_eq!(status, 200, "{answer}");
                let said: Value = serde_json::from_str(&answer).unwrap();
                if said["reading"] == false && said["total"].as_u64() > Some(0) && said["done"] == said["total"] {
                    return said;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            panic!("the reading did not end");
        };
        let areas = catalog::NAMESPACES.len();
        let said = until_read().await;
        assert_eq!(said["roles"][ROLE][catalog::MANAGEMENT_SERVER]["GENERIC_READ"], "Allow");
        assert_eq!(readings.lock().unwrap().len(), 2 * areas);
        // Not an administrator in OpenXClient's eyes, and still asked: Milestone decides, with the user's own token.
        assert!(readings.lock().unwrap().iter().all(|(_, auth)| auth.to_lowercase() == "authorization: bearer t"));
        let before = readings.lock().unwrap().len();
        let (status, answer) = ask(at, "PUT", &format!("/api/roleeditor/roles/{ROLE}/overall"), &head, &json!([{ "namespaceId": CAMERA_NS, "namespaceName": "Cameras", "values": { "GENERIC_READ": "Deny" } }]).to_string()).await;
        assert_eq!(status, 200, "{answer}");
        // The save read the area once (what it may write); then the role is read again, the other role not.
        until_read().await;
        let again: Vec<String> = readings.lock().unwrap()[before..].iter().map(|r| r.0.clone()).collect();
        assert_eq!(again.len(), areas + 1, "{again:?}");
        assert!(again.iter().all(|r| r == ROLE));
    }

    /// Through the route: the body that reaches Milestone names the role and the changed permission only.
    #[tokio::test]
    async fn saving_permissions_sends_the_changed_ones_and_a_group_takes_them_like_a_device() {
        const ROLE: &str = "aaaaaaaa-0000-4000-8000-00000000000a";
        const CAM: &str = "cccccccc-0000-4000-8000-000000000001";
        const GROUP: &str = "dddddddd-0000-4000-8000-000000000001";
        let sent: Arc<Mutex<Vec<(String, Value)>>> = Arc::new(Mutex::new(vec![]));
        let seen = sent.clone();
        let written_overall: Arc<Mutex<Vec<Value>>> = Arc::new(Mutex::new(vec![]));
        let overall_seen = written_overall.clone();
        let base = stand_in(move |head, body| {
            let line = head.lines().next().unwrap_or("").to_string();
            if line.contains("/API/IDP/connect/token") {
                return (200, "{\"access_token\":\"t\",\"expires_in\":3600}".into());
            }
            let path = line.split(' ').nth(1).unwrap_or("").trim_start_matches("/api/rest/v1/").to_string();
            let said: Value = serde_json::from_str(body).unwrap_or(Value::Null);
            if path.ends_with("task=ChangeOverallSecurityPermissions") {
                // Only the area: a reading. With values: a write.
                if said.as_object().is_some_and(|o| o.len() == 1) {
                    return (400, json!({ "params": { "securityNamespace": said["securityNamespace"], "GENERIC_READ": "None", "VIEW_LIVE": "None" } }).to_string());
                }
                overall_seen.lock().unwrap().push(said);
                return (200, "{}".into());
            }
            if path.ends_with("task=ChangeSecurityPermissions") {
                // Only the role: a reading, answered with what is set. Anything more: a write.
                if said.as_object().is_some_and(|o| o.len() == 1) {
                    return (400, json!({ "params": { "userPath": {}, "GENERIC_READ": false, "VIEW_LIVE": false, "PLAYBACK": false, "ptz_CONTROL": false } }).to_string());
                }
                seen.lock().unwrap().push((path, said));
                return (200, "{}".into());
            }
            match path.as_str() {
                p if p == format!("roles/{ROLE}") => (200, json!({ "data": { "id": ROLE, "name": "Guards", "roleType": "UserDefined" } }).to_string()),
                "cameras" => (200, json!({ "array": [{ "id": CAM, "name": "Gate" }] }).to_string()),
                p if p.starts_with("cameraGroups?includeChildren=cameraGroups,cameras(id)") => (200, json!({ "array": [{ "id": GROUP.to_uppercase(), "name": "Site", "cameras": [{ "id": CAM }],
                    "cameraGroups": [{ "id": "dddddddd-0000-4000-8000-000000000002", "name": "Yard", "cameras": [] }] }] }).to_string()),
                _ => (404, String::new()),
            }
        });
        let (app, at) = served("permission-changes", None, true).await;
        sign_in(&app, "tok2", "editor", true, &base);
        let audits = || app.store.audit_page("", 0, 10).0.into_iter().map(|a| format!("{}: {}", a.action, a.detail)).collect::<Vec<_>>();
        let head = [("Cookie", "oxc_session=tok2"), ("Content-Type", "application/json")];
        // The page shows Read and Live ticked (from a group) and sends the row as it is on the camera itself, plus Playback.
        // The names the request gives are not what Activity says: it names things as Milestone does.
        let body = json!([{ "deviceId": CAM, "deviceName": "Forged name", "before": { "GENERIC_READ": false, "VIEW_LIVE": false, "PLAYBACK": false }, "values": { "GENERIC_READ": false, "VIEW_LIVE": false, "PLAYBACK": true } }]).to_string();
        // Each of these saves throws away what was read for everyone: who sees which camera follows the permissions at once.
        let read_at = app.conn.changes();
        let (status, answer) = ask(at, "PUT", &format!("/api/roleeditor/roles/{ROLE}/devices/cameras"), &head, &body).await;
        assert_eq!(status, 200, "{answer}");
        assert!(app.conn.changes() > read_at, "saved device permissions make the shared reading stale");
        let read_at = app.conn.changes();
        let body = json!([{ "groupId": GROUP, "groupName": "Forged name", "before": { "GENERIC_READ": false, "ptz_CONTROL": false }, "values": { "GENERIC_READ": true, "PTZ_CONTROL": true } }]).to_string();
        let (status, answer) = ask(at, "PUT", &format!("/api/roleeditor/roles/{ROLE}/groups/cameras"), &head, &body).await;
        assert_eq!(status, 200, "{answer}");
        assert!(app.conn.changes() > read_at, "saved group permissions make the shared reading stale");
        assert!(!audits().iter().any(|a| a.contains("Forged name")), "{:?}", audits());
        let role = json!({ "type": "roles", "id": ROLE });
        assert_eq!(*sent.lock().unwrap(), vec![
            (format!("cameras/{CAM}?task=ChangeSecurityPermissions"), json!({ "userPath": role, "PLAYBACK": true })),
            (format!("cameraGroups/{GROUP}?task=ChangeSecurityPermissions"), json!({ "userPath": role, "GENERIC_READ": true, "ptz_CONTROL": true })),
        ]);
        let said = audits();
        assert!(said.iter().any(|a| a == "Group permissions changed: Guards: group “Site” (cameras): Read off → on, PTZ control off → on"), "{said:?}");
        assert!(said.iter().any(|a| a.starts_with("Device permissions changed: Guards: 1 camera (Gate: Playback off → on")), "{said:?}");
        // The groups of the kind, parents first, with what was read of them (nothing yet: the write threw it out).
        let (status, answer) = ask(at, "GET", &format!("/api/roleeditor/roles/{ROLE}/groups/cameras"), &head, "").await;
        let tree: Value = serde_json::from_str(&answer).unwrap();
        assert_eq!((status, tree["groups"][0]["path"].as_str(), tree["groups"][1]["path"].as_str(), tree["groups"][1]["parent"].as_str(), &tree["groups"][0]["devices"][0], &tree["groups"][0]["values"]), (200, Some("Site"), Some("Site / Yard"), Some(GROUP), &json!(CAM), &Value::Null));
        // A key that is no permission stops the whole request before anything is written.
        let before = sent.lock().unwrap().len();
        let body = json!([{ "groupId": GROUP, "groupName": "Site", "values": { "GENERIC_READ": false } }, { "groupId": GROUP, "groupName": "Site", "values": { "confirm": true } }]).to_string();
        assert_eq!(ask(at, "PUT", &format!("/api/roleeditor/roles/{ROLE}/groups/cameras"), &head, &body).await.0, 400);
        assert_eq!(sent.lock().unwrap().len(), before, "the first group is not written when the second is wrong");
        // A list longer than a page ever sends is not taken, before anything is asked or written.
        let many: Vec<Value> = (0..501).map(|n| json!({ "deviceId": format!("cccccccc-0000-4000-8000-{n:012}"), "values": { "PLAYBACK": true } })).collect();
        assert_eq!(ask(at, "PUT", &format!("/api/roleeditor/roles/{ROLE}/devices/cameras"), &head, &json!(many).to_string()).await, (400, "At most 500 devices are taken at once.".into()));
        assert_eq!(sent.lock().unwrap().len(), before);
        // The overall security: only areas this service knows, permissions Milestone names for them, and Allow, Deny or None.
        let overall = |body: Value| { let path = format!("/api/roleeditor/roles/{ROLE}/overall"); async move { ask(at, "PUT", &path, &head, &body.to_string()).await } };
        assert_eq!(overall(json!([{ "namespaceId": "11111111-0000-4000-8000-000000000001", "namespaceName": "Forged", "values": { "GENERIC_READ": "Allow" } }])).await, (400, "This security area is not known.".into()));
        assert_eq!(overall(json!([{ "namespaceId": CAMERA_NS, "namespaceName": "Forged", "values": { "confirm": "Allow" } }])).await.0, 400);
        assert_eq!(overall(json!([{ "namespaceId": CAMERA_NS, "namespaceName": "Forged", "values": { "GENERIC_READ": "Yes" } }])).await, (400, "A permission is Allow, Deny or None.".into()));
        let read_at = app.conn.changes();
        let (status, answer) = overall(json!([{ "namespaceId": CAMERA_NS, "namespaceName": "Forged", "values": { "generic_read": "Allow" } }])).await;
        assert_eq!(status, 200, "{answer}");
        assert!(app.conn.changes() > read_at, "saved overall security makes the shared reading stale");
        let wrote = written_overall.lock().unwrap().clone();
        // The area as it is at that moment, with what was changed laid over it.
        assert_eq!(wrote, vec![json!({ "securityNamespace": CAMERA_NS, "GENERIC_READ": "Allow", "VIEW_LIVE": "None" })], "once, in Milestone's spelling");
        assert!(audits().iter().any(|a| a == "Overall security changed: Guards: Cameras"), "{:?}", audits());
        // The page had read View live as Deny and did not change it; somebody else set it to None meanwhile: only what
        // was changed here is written, the stale value is not carried back.
        let (status, answer) = overall(json!([{ "namespaceId": CAMERA_NS, "namespaceName": "Cameras", "values": { "GENERIC_READ": "Deny", "VIEW_LIVE": "Deny" }, "before": { "GENERIC_READ": "None", "VIEW_LIVE": "Deny" } }])).await;
        assert_eq!(status, 200, "{answer}");
        assert_eq!(written_overall.lock().unwrap().last(), Some(&json!({ "securityNamespace": CAMERA_NS, "GENERIC_READ": "Deny", "VIEW_LIVE": "None" })));
    }

    #[tokio::test]
    async fn items_take_permissions_like_devices_and_only_those_of_their_own_kind() {
        const ROLE: &str = "aaaaaaaa-0000-4000-8000-00000000000a";
        const WALL: &str = "cccccccc-0000-4000-8000-000000000001";
        const RELAY: &str = "cccccccc-0000-4000-8000-000000000002";
        const OTHER: &str = "cccccccc-0000-4000-8000-000000000003";
        const TOP: &str = "cccccccc-0000-4000-8000-000000000004";
        const KIND: &str = "dddddddd-0000-4000-8000-000000000001";
        const BARE: &str = "dddddddd-0000-4000-8000-000000000002";
        let wall_ns = catalog::ITEM_KINDS[0].2;
        let sent: Arc<Mutex<Vec<(String, Value)>>> = Arc::new(Mutex::new(vec![]));
        let seen = sent.clone();
        let base = stand_in(move |head, body| {
            let line = head.lines().next().unwrap_or("").to_string();
            if line.contains("/connect/token") {
                return (200, TOKEN.into());
            }
            let path = line.split(' ').nth(1).unwrap_or("").trim_start_matches("/api/rest/v1/").to_string();
            let said: Value = serde_json::from_str(body).unwrap_or(Value::Null);
            if path.ends_with("task=ChangeOverallSecurityPermissions") {
                if said.as_object().is_some_and(|o| o.len() > 1) {
                    seen.lock().unwrap().push((path, said));
                    return (200, "{}".into());
                }
                return (400, json!({ "params": { "securityNamespace": "x", "GENERIC_READ": "Allow", "OPERATE": "None" } }).to_string());
            }
            if path.ends_with("task=ChangeSecurityPermissions") {
                if said.as_object().is_some_and(|o| o.len() == 1) {
                    let params = if path.starts_with("videoWalls") { json!({ "userPath": {}, "GENERIC_READ": false, "OPERATE": false }) } else { json!({ "userPath": {}, "GENERIC_READ": true, "GENERIC_WRITE": false }) };
                    return (400, json!({ "params": params }).to_string());
                }
                seen.lock().unwrap().push((path, said));
                return (200, "{}".into());
            }
            let item = |id: &str, name: &str, kind: &str| json!({ "Id": id, "displayName": name, "Payload": "<x password=\"hunter2\"/>", "relations": { "self": { "id": id }, "parent": { "id": kind.to_uppercase() } } });
            match path.as_str() {
                "sites" => (200, json!({ "array": [{ "name": "stand-in", "version": "26.2" }] }).to_string()),
                "securitynamespaces" => (200, json!({ "array": [
                    { "id": wall_ns, "displayName": "Smart Wall", "resourceType": "videoWalls", "securityActions": [{ "name": "GENERIC_READ", "displayName": "Read", "securityMask": 1 }, { "name": "OPERATE", "displayName": "Operate", "securityMask": 8 }, { "name": "ADMIN_SECURITY", "displayName": "Manage security", "visible": false, "securityMask": 32 }] },
                    { "id": KIND, "displayName": "Relays", "resourceType": KIND, "securityActions": [{ "name": "GENERIC_WRITE", "displayName": "Manage", "securityMask": 1 }, { "name": "GENERIC_READ", "displayName": "Read", "securityMask": 2 }] }] }).to_string()),
                "mipKinds" => (200, json!({ "array": [{ "id": KIND, "displayName": "Relay", "pluginName": "Intercom", "securityActionNames": "Manage,Read" }, { "id": BARE, "displayName": "Page", "pluginName": "Intercom", "securityActionNames": "" }] }).to_string()),
                "mipItems" => (200, json!({ "array": [item(RELAY, "Gate relay", KIND), item(OTHER, "Start", BARE)] }).to_string()),
                p if p == format!("mipKinds/{KIND}/mipItems") => (200, json!({ "array": [item(RELAY, "Gate relay", KIND)] }).to_string()),
                "videoWalls" => (200, json!({ "array": [{ "id": WALL, "name": "Control room" }] }).to_string()),
                // The private group of a user takes no permissions, nor does a group in another.
                "viewGroups?includeChildren=viewGroups,views" => (200, json!({ "array": [{ "id": OTHER, "name": "[BASIC]\\anna", "displayName": "Private", "relations": {} },
                    { "id": TOP, "name": "Guards", "displayName": "Guards", "relations": {}, "viewGroups": [{ "id": RELAY, "name": "Inner", "relations": { "parent": { "id": TOP } } }] }] }).to_string()),
                "userDefinedEvents" | "matrix" => (200, json!({ "array": [] }).to_string()),
                "accessControlGroups?includeChildren=accessControlGroups,accessControlUnits" => (400, String::new()),
                p if p == format!("effectivePermissions/{wall_ns}?roleId={ROLE}") => (200, json!({ "data": { "objectPermissions": [{ "id": WALL.to_uppercase(), "mask": 9 }] } }).to_string()),
                p if p == format!("effectivePermissions/{KIND}?roleId={ROLE}") => (200, json!({ "data": { "objectPermissions": [{ "id": RELAY, "mask": 2 }] } }).to_string()),
                p if p == format!("roles/{ROLE}") => (200, json!({ "data": { "id": ROLE, "name": "Guards", "roleType": "UserDefined" } }).to_string()),
                _ => (404, String::new()),
            }
        });
        let (app, at) = served("item-permissions", None, true).await;
        sign_in(&app, "tok2", "editor", true, &base);
        let head = [("Cookie", "oxc_session=tok2"), ("Content-Type", "application/json")];
        let read = |path: String| async move { let (status, said) = ask(at, "GET", &path, &head, "").await; (status, serde_json::from_str::<Value>(&said).unwrap_or(json!(said))) };
        assert_eq!(ask(at, "GET", "/api/roleeditor/items", &[], "").await.0, 401, "behind the guard");

        // Only kinds with something in them that takes permissions; never what a plug-in keeps in its items.
        let (status, said) = read("/api/roleeditor/items".into()).await;
        assert_eq!((status, &said), (200, &json!({ "kinds": [
            { "key": "videoWalls", "name": "Smart Walls", "plugin": "", "items": [{ "id": WALL, "name": "Control room" }] },
            { "key": "viewGroups", "name": "View groups", "plugin": "", "items": [{ "id": TOP, "name": "Guards" }] },
            { "key": KIND, "name": "Relay", "plugin": "Intercom", "items": [{ "id": RELAY, "name": "Gate relay" }] }] })));

        // The areas of the plug-ins apart from those of XProtect, with the plug-in's own names of the permissions.
        let (_, said) = read(format!("/api/roleeditor/roles/{ROLE}/overall/{KIND}")).await;
        assert_eq!((said["namespaceName"].as_str(), said["labels"]["GENERIC_WRITE"].as_str()), (Some("Intercom: Relays"), Some("Manage")), "{said}");

        // What the role can do, where the overall security gives it, and the names Milestone shows.
        let of = |kind: &str| format!("/api/roleeditor/roles/{ROLE}/items/{kind}");
        let (status, said) = read(of("videoWalls")).await;
        assert_eq!((status, &said["devices"][WALL], &said["overall"]), (200, &json!({ "GENERIC_READ": true, "OPERATE": true }), &json!(["GENERIC_READ"])), "{said}");
        let (_, said) = read(of(KIND)).await;
        assert_eq!((&said["devices"][RELAY], &said["labels"]["GENERIC_WRITE"]), (&json!({ "GENERIC_READ": true, "GENERIC_WRITE": false }), &json!("Manage")), "{said}");
        assert_eq!(read(format!("{}/{RELAY}", of(KIND))).await, (200, json!({ "GENERIC_READ": true, "GENERIC_WRITE": false })));
        for wrong in ["cameras", "recordingServers", BARE, "x"] {
            assert_eq!(read(of(wrong)).await.0, 404, "{wrong}");
        }

        // Saved: only what changed, on the item, with an entry that names it as Milestone does.
        let body = |id: &str, key: &str| json!([{ "deviceId": id, "deviceName": "Forged", "before": { "GENERIC_READ": true, "GENERIC_WRITE": false }, "values": { "GENERIC_READ": true, (key): true } }]).to_string();
        let read_at = app.conn.changes();
        let (status, said) = ask(at, "PUT", &of(KIND), &head, &body(RELAY, "GENERIC_WRITE")).await;
        assert_eq!(status, 200, "{said}");
        assert!(app.conn.changes() > read_at, "saved item permissions make the shared reading stale");
        assert_eq!(*sent.lock().unwrap(), vec![(format!("mipItems/{RELAY}?task=ChangeSecurityPermissions"), json!({ "userPath": { "type": "roles", "id": ROLE }, "GENERIC_WRITE": true }))]);
        let last = app.store.audit_page("Item permissions changed", 0, 10).0;
        assert_eq!((last.len(), last[0].detail.as_str(), last[0].success), (1, "Guards: Intercom: Relay (Gate relay: Manage off → on)", true));
        // An item of another kind, a permission this kind does not have, too many: nothing goes out.
        assert_eq!(ask(at, "PUT", &of(KIND), &head, &body(OTHER, "GENERIC_WRITE")).await.0, 404);
        assert_eq!(ask(at, "PUT", &of(KIND), &head, &body(RELAY, "OPERATE")).await.0, 400);
        let many: Vec<Value> = (0..501).map(|n| json!({ "deviceId": format!("cccccccc-0000-4000-8000-{n:012}"), "values": {} })).collect();
        assert_eq!(ask(at, "PUT", &of(KIND), &head, &json!(many).to_string()).await.0, 400);
        assert_eq!(sent.lock().unwrap().len(), 1);

        // The overall security knows the areas of the plug-ins too, after those of XProtect, named with the plug-in.
        let (status, said) = ask(at, "PUT", &format!("/api/roleeditor/roles/{ROLE}/overall"), &head, &json!([{ "namespaceId": KIND, "namespaceName": "Forged", "values": { "GENERIC_READ": "Deny" } }]).to_string()).await;
        assert_eq!(status, 200, "{said}");
        assert_eq!(sent.lock().unwrap()[1].1, json!({ "securityNamespace": KIND, "GENERIC_READ": "Deny", "OPERATE": "None" }), "the area as it is, with the change");
        assert_eq!(app.store.audit_page("Overall security changed", 0, 1).0[0].detail, "Guards: Intercom: Relays");
    }

    // ---------- the log: what a request leaves in it, and what never gets there

    /// One request, with everything that came back: (status, head, body).
    async fn ask_whole(address: std::net::SocketAddr, method: &str, path: &str, headers: &[(&str, &str)], body: &str) -> (u16, String, Vec<u8>) {
        let mut stream = tokio::net::TcpStream::connect(address).await.unwrap();
        stream.write_all(wire(address, method, path, headers, body).as_bytes()).await.unwrap();
        let mut all = vec![];
        stream.read_to_end(&mut all).await.unwrap();
        let cut = all.windows(4).position(|w| w == b"\r\n\r\n").unwrap_or(all.len());
        let head = String::from_utf8_lossy(&all[..cut]).to_string();
        (head.split(' ').nth(1).and_then(|s| s.parse().ok()).unwrap_or(0), head, all[(cut + 4).min(all.len())..].to_vec())
    }

    fn header<'a>(head: &'a str, name: &str) -> Option<&'a str> {
        head.lines().find_map(|l| l.split_once(':').filter(|(key, _)| key.eq_ignore_ascii_case(name)).map(|(_, value)| value.trim()))
    }

    /// The lines of the log that belong to one request, as their texts.
    fn lines_of(rid: &str) -> Vec<(String, String, String)> {
        crate::log::seen().iter().filter_map(|l| crate::log::fields(l).filter(|f| f.3 == rid).map(|f| (f.1.to_string(), f.2.to_string(), f.4.trim_end().to_string()))).collect()
    }

    #[tokio::test]
    async fn a_request_is_followed_by_its_id_through_the_route_milestone_and_activity() {
        let fake = fake_milestone();
        let (app, at) = served("request-id", Some(&fake.base), true).await;
        let json = ("Content-Type", "application/json");
        let boss = log_in(at, "boss", "pw", false).await.2;
        // The page names its request; the answer names it again.
        let (status, head, _) = ask_whole(at, "PUT", &format!("/api/cameras/{CAM1}?note=x&token=Query-Secret-551"), &[("Cookie", &boss), json, ("X-Request-Id", "rid0camera01")], "{\"description\":\"north gate\"}").await;
        assert_eq!((status, header(&head, "x-request-id")), (200, Some("rid0camera01")));
        let lines = lines_of("rid0camera01");
        let of = |part: &str, start: &str| lines.iter().filter(|l| l.1 == part && l.2.starts_with(start)).map(|l| l.2.clone()).collect::<Vec<_>>();
        // Milestone was asked with the login of who did it, and every request to it is one line.
        let sent = of("milestone", "PATCH cameras/");
        assert!(sent.len() == 1 && sent[0].contains(" status=200 ms=") && sent[0].ends_with("as=boss"), "{lines:?}");
        assert!(!of("milestone", "GET cameras/").is_empty(), "{lines:?}");
        // Activity, in the log and in the database, with the same id.
        assert_eq!(of("audit", "action=\"Camera changed\" user=boss ok=true").len(), 1, "{lines:?}");
        let written = app.store.audit_page("Camera changed", 0, 10).0;
        assert_eq!((written[0].rid.as_str(), written[0].user.as_str()), ("rid0camera01", "boss"));
        assert_eq!(app.store.audit_page("rid0camera01", 0, 10).1, 1, "found by its reference");
        // The end of the request: what, how it ended, how long, who. A value of the address that is a secret is not written.
        let end = of("api", "PUT /api/cameras/");
        assert!(end.len() == 1 && end[0].starts_with(&format!("PUT /api/cameras/{CAM1}?note=x&token=*** status=200 ms=")) && end[0].contains(" user=boss admin=true peer=127.0.0.1"), "{end:?}");
        assert!(lines.iter().all(|l| l.0 == "INFO"), "{lines:?}");

        // What is refused says why, as a warning; an id the page did not send is made, and one that is no id is not taken.
        let (status, head, _) = ask_whole(at, "PUT", &format!("/api/cameras/{CAM2}"), &[("Cookie", &log_in(at, "sub", "pw", false).await.2), json, ("X-Request-Id", "no id\"x y")], "{\"description\":\"x\"}").await;
        let made = header(&head, "x-request-id").unwrap_or("").to_string();
        assert!(status == 403 && made.len() == 12 && made.bytes().all(|c| c.is_ascii_hexdigit()), "{head}");
        let lines = lines_of(&made);
        let end = lines.iter().find(|l| l.1 == "api").unwrap();
        assert!(end.0 == "WARN" && end.2.contains(" status=403 ") && end.2.contains(" user=sub admin=false ") && end.2.contains("said=\"Milestone does not allow you to do this: You do not have sufficient permissions to complete the operation\""), "{end:?}");
        assert!(lines.iter().any(|l| l.1 == "milestone" && l.0 == "WARN" && l.2.starts_with("PATCH cameras/") && l.2.contains("status=403") && l.2.contains("as=sub")), "{lines:?}");
        assert!(lines.iter().any(|l| l.1 == "audit" && l.0 == "WARN" && l.2.contains("ok=false")), "{lines:?}");
        // Nobody signed in, and a page of another site: one line each, with why.
        let (_, head, _) = ask_whole(at, "GET", "/api/audit", &[("X-Request-Id", "rid0nobody01")], "").await;
        assert_eq!(header(&head, "x-request-id"), Some("rid0nobody01"));
        let end = lines_of("rid0nobody01");
        assert!(end.len() == 1 && end[0].2.starts_with("GET /api/audit status=401 ") && end[0].2.contains("user=- ") && end[0].2.contains("said=\"Sign in first\""), "{end:?}");
        // What the page asks again and again is no line at the usual level; a failure of it is.
        ask_whole(at, "GET", "/api/status", &[("Cookie", &boss), ("X-Request-Id", "rid0polled01")], "").await;
        assert!(lines_of("rid0polled01").is_empty());
        // Signing in and out: who, how, and never the password or the cookie.
        let (_, head, _) = ask_whole(at, "POST", "/api/login", &[json, ("X-Request-Id", "rid0login001")], "{\"username\":\"boss\",\"password\":\"wrong\"}").await;
        assert_eq!(header(&head, "x-request-id"), Some("rid0login001"));
        let lines = lines_of("rid0login001");
        assert!(lines.iter().any(|l| l.1 == "api" && l.0 == "WARN" && l.2.starts_with("POST /api/login status=401 ")) && lines.iter().any(|l| l.2.contains("sign-in refused") && l.2.contains("user=boss")), "{lines:?}");
        ask_whole(at, "POST", "/api/logout", &[("Cookie", &boss), json, ("X-Request-Id", "rid0logout01")], "{}").await;
        assert!(lines_of("rid0logout01").iter().any(|l| l.1 == "audit" && l.2.starts_with("action=\"Signed out\" user=boss")), "{:?}", lines_of("rid0logout01"));
        let all = crate::log::seen().join("");
        assert!(!all.contains("Query-Secret-551") && !all.contains(boss.trim_start_matches("oxc_session=")), "a secret of the address or the cookie is in the log");
    }

    #[tokio::test]
    async fn what_a_browser_reports_is_one_short_clean_line_and_only_so_many() {
        let (_app, at) = served("clientlog", None, true).await;
        let (json, cookie) = (("Content-Type", "application/json"), ("Cookie", "oxc_session=tok"));
        let agent = ("User-Agent", "Mozilla/5.0 Chrome/131.0.0.0");
        let body = json!({ "kind": "decoder", "message": "Decoding failed\nwith password=Browser-Secret-661 and a\ttab", "page": "/#viewing", "ref": "rid0client01", "source": "/js/live.js:370:12", "stack": "x".repeat(5000), "more": "not taken" }).to_string();
        assert_eq!(ask(at, "POST", "/api/clientlog", &[cookie, json, agent, ("X-Request-Id", "rid0report01")], &body).await.0, 200);
        let lines = lines_of("rid0report01");
        let said = lines.iter().find(|l| l.1 == "client").map(|l| l.2.clone()).unwrap_or_default();
        assert!(lines.iter().any(|l| l.1 == "client" && l.0 == "WARN"), "{lines:?}");
        assert!(said.starts_with("kind=decoder user=tester page=/#viewing message=\"Decoding failed | with password=*** and a tab\" ref=rid0client01 source=/js/live.js:370:12 stack=") && said.contains("peer=127.0.0.1 agent=\"Mozilla/5.0 Chrome/131.0.0.0\""), "{said}");
        assert!(said.len() < 3600 && !said.contains("not taken") && !said.contains("Browser-Secret-661"), "{}", said.len());
        // A kind that is no word is "error"; what is no JSON or too long is not taken.
        assert_eq!(ask(at, "POST", "/api/clientlog", &[cookie, json, ("X-Request-Id", "rid0report02")], "{\"kind\":\"x y=1\",\"message\":\"m\"}").await.0, 200);
        assert!(lines_of("rid0report02").iter().any(|l| l.2.starts_with("kind=error user=tester")));
        assert_eq!(ask(at, "POST", "/api/clientlog", &[cookie, json], "not json").await.0, 400);
        assert_eq!(ask(at, "POST", "/api/clientlog", &[cookie, json], &json!({ "message": "y".repeat(9000) }).to_string()).await.0, 413);
        // From the page of another site: not at all.
        assert_eq!(ask(at, "POST", "/api/clientlog", &[cookie, json, ("Origin", "https://evil.example")], "{\"message\":\"m\"}").await.0, 403);
        // Twenty a minute from one user, however many tabs; the others still get through.
        assert!(client_log_takes("someone else", Instant::now()));
        let mut taken = 0;
        for n in 0..30 {
            taken += usize::from(ask(at, "POST", "/api/clientlog", &[cookie, json], &format!("{{\"message\":\"flood {n}\"}}")).await.0 == 200);
        }
        assert!((16..=18).contains(&taken), "{taken} more were taken after the first ones");
        assert_eq!(ask(at, "POST", "/api/clientlog", &[cookie, json], "{\"message\":\"m\"}").await, (429, "Too many reports. Wait a minute".into()));
        let now = Instant::now();
        assert!(client_log_takes("a third", now) && client_log_takes("tester", now + Duration::from_secs(61)));
    }

    #[tokio::test]
    async fn statistics_are_read_set_and_deleted_by_administrators_only_and_each_change_is_in_activity() {
        use crate::statistics::{Point, Sample, Val};
        let fake = fake_milestone();
        let (app, at) = served("statistics", Some(&fake.base), true).await;
        let admin = [("Cookie", "oxc_session=tok"), ("Content-Type", "application/json")];
        let sub = log_in(at, "sub", "pw", false).await.2;
        for (method, path, body) in [("GET", "/api/statistics/service", ""), ("GET", "/api/statistics/cameras?each=bps&ids=a,b", ""), ("GET", "/api/statistics/service/csv", ""), ("GET", "/api/statistics/settings", ""), ("PUT", "/api/statistics/settings", "{\"keep\":false}"), ("DELETE", "/api/statistics", "")] {
            assert_eq!(ask(at, method, path, &[("Cookie", &sub), ("Content-Type", "application/json")], body).await.0, 403, "{method} {path}");
        }
        // Nothing written yet: the page says so.
        let (status, read, _) = ask_cookie(at, "GET", "/api/statistics/service", &admin, "").await;
        assert_eq!((status, &read["empty"]), (200, &json!(true)), "{read}");
        let now = chrono::Utc::now().timestamp();
        app.statistics.write(now - now % 30 - 60, Sample { points: vec![Point { key: "svc.people".into(), label: String::new(), fine: true, val: Val::Gauge(3.0) }, Point { key: "svc.live".into(), label: String::new(), fine: true, val: Val::Gauge(2.0) }], states: None });
        let (status, read, _) = ask_cookie(at, "GET", &format!("/api/statistics/service?from={}&to={}", (now - 3600) * 1000, now * 1000), &admin, "").await;
        assert!(status == 200 && read["viewing"]["live"].as_array().is_some_and(|l| l.contains(&json!(2.0))), "{read}");
        assert_eq!(ask(at, "GET", "/api/statistics/nothing", &admin, "").await.0, 400);
        assert_eq!(ask(at, "GET", "/api/statistics/service?from=NaN", &admin, "").await.0, 400, "a half-typed range is no range");
        // A size out of bounds is refused, and said in Activity.
        assert_eq!(ask(at, "PUT", "/api/statistics/settings", &admin, "{\"maxMb\":10}").await.0, 400);
        assert_eq!(app.store.audit_page("Statistics settings changed", 0, 10).0.first().map(|a| a.success), Some(false));
        let (status, file) = ask(at, "GET", &format!("/api/statistics/service/csv?from={}&to={}", (now - 3600) * 1000, now * 1000), &admin, "").await;
        assert!(status == 200 && file.contains("People"), "{file}");
        assert_eq!(app.store.audit_page("Statistics downloaded", 0, 10).1, 1);
        // Settings: said once per change, and nothing for a save that changes nothing.
        let (status, set, _) = ask_cookie(at, "PUT", "/api/statistics/settings", &admin, "{\"keep\":false,\"maxMb\":2048}").await;
        assert_eq!((status, &set["keep"], &set["maxMb"]), (200, &json!(false), &json!(2048)), "{set}");
        ask_cookie(at, "PUT", "/api/statistics/settings", &admin, "{\"keep\":false}").await;
        assert_eq!(app.store.audit_page("Statistics settings changed", 0, 10).1, 2, "the refusal and the one change");
        // Delete all: gone, and in Activity.
        let (status, after, _) = ask_cookie(at, "DELETE", "/api/statistics", &admin, "").await;
        assert_eq!((status, &after["since"]), (200, &Value::Null), "{after}");
        assert_eq!(app.store.audit_page("Statistics deleted", 0, 10).1, 1);
        assert_eq!(ask_cookie(at, "GET", "/api/statistics/service", &admin, "").await.1["empty"], json!(true));
    }

    #[tokio::test]
    async fn a_size_below_what_the_statistics_take_deletes_the_oldest_only_when_confirmed() {
        let fake = fake_milestone();
        let (app, at) = served("statsize", Some(&fake.base), true).await;
        use crate::statistics::{Point, Sample, Val};
        let admin = [("Cookie", "oxc_session=tok"), ("Content-Type", "application/json")];
        let now = chrono::Utc::now().timestamp();
        let old = now - now % 30 - 3 * 86400;
        app.statistics.delete_all().unwrap(); // what an earlier run that failed left
        app.statistics.write(old, Sample { points: vec![Point { key: "svc.people".into(), label: String::new(), fine: false, val: Val::Gauge(3.0) }], states: None });
        // 130 MB are taken.
        app.statistics.pad(130 * 1048576);
        let since = |said: &Value| said["since"].as_i64().unwrap_or(0) / 1000;
        // A smaller size with room for what there is needs no confirmation.
        let (status, said, _) = ask_cookie(at, "PUT", "/api/statistics/settings", &admin, "{\"maxMb\":200}").await;
        assert_eq!((status, &said["maxMb"], since(&said)), (200, &json!(200), old), "{said}");
        // Below what is taken, unconfirmed: refused with a sentence, nothing stored, nothing deleted, and said in Activity.
        let (status, said) = ask(at, "PUT", "/api/statistics/settings", &admin, "{\"maxMb\":100}").await;
        assert!(status == 400 && said.contains("deletes the oldest of them for good") && said.ends_with("Nothing was changed."), "{said}");
        let (_, said, _) = ask_cookie(at, "GET", "/api/statistics/settings", &admin, "").await;
        assert_eq!((&said["maxMb"], since(&said)), (&json!(200), old), "{said}");
        let (rows, _) = app.store.audit_page("Statistics settings changed", 0, 10);
        assert_eq!(rows.iter().map(|a| (a.detail.split(" (").next().unwrap_or(""), a.success)).collect::<Vec<_>>(), [("at most: 100 MB", false), ("at most: 1024 MB -> 200 MB", true)]);
        // Confirmed: stored, and the oldest days are gone.
        let (status, said, _) = ask_cookie(at, "PUT", "/api/statistics/settings", &admin, "{\"maxMb\":100,\"confirm\":true}").await;
        assert_eq!((status, &said["maxMb"]), (200, &json!(100)), "{said}");
        assert!(since(&said) > old, "{said}");
        app.statistics.delete_all().unwrap();
    }

    #[tokio::test]
    async fn the_log_is_set_and_read_by_administrators_only() {
        let fake = fake_milestone();
        let (app, at) = served("log-settings", Some(&fake.base), true).await;
        let json = ("Content-Type", "application/json");
        let admin = [("Cookie", "oxc_session=tok"), json];
        let sub = log_in(at, "sub", "pw", false).await.2;
        for (method, path, body) in [("GET", "/api/log/settings", ""), ("PUT", "/api/log/settings", "{\"level\":\"debug\"}"), ("GET", "/api/log?rid=x", "")] {
            assert_eq!(ask(at, method, path, &[("Cookie", &sub), json], body).await.0, 403, "{method} {path}");
        }
        let (_, now, _) = ask_cookie(at, "GET", "/api/log/settings", &admin, "").await;
        assert_eq!((&now["level"], &now["fileMb"], &now["keepDays"], &now["totalMb"]), (&json!("info"), &json!(20), &json!(30), &json!(500)), "{now}");
        // The detail of one part, for an hour: at once, and not kept for the next start. (The level
        // itself stays as it is here: the other tests write into the same log.)
        let (status, set, _) = ask_cookie(at, "PUT", "/api/log/settings", &admin, "{\"level\":\"info\",\"parts\":[\"Zz_Test\",\"no good!\"],\"revert\":true}").await;
        assert_eq!((status, &set["level"], &set["parts"], set["revertInSeconds"].as_i64().is_some_and(|s| (3590..=3600).contains(&s))), (200, &json!("info"), &json!(["zz_test"]), true), "{set}");
        assert!(crate::log::on(crate::log::Level::Debug, "zz_test") && !crate::log::on(crate::log::Level::Debug, "milestone"));
        assert_eq!(app.store.setting("logLevel").as_deref(), Some("{}"));
        let (_, set, _) = ask_cookie(at, "PUT", "/api/log/settings", &admin, "{\"level\":\"info\",\"parts\":[]}").await;
        assert_eq!((&set["parts"], &set["revertInSeconds"], app.store.setting("logLevel").as_deref()), (&json!([]), &Value::Null, Some("{\"level\":\"INFO\",\"parts\":[]}")), "{set}");
        assert!(!crate::log::on(crate::log::Level::Debug, "zz_test"));
        // At Normal nothing is pending, also when the page asks for it; and what changes nothing is no entry.
        let (status, set, _) = ask_cookie(at, "PUT", "/api/log/settings", &admin, "{\"level\":\"info\",\"parts\":[],\"revert\":true}").await;
        assert_eq!((status, &set["level"], &set["revertInSeconds"]), (200, &json!("info"), &Value::Null), "{set}");
        assert_eq!(app.store.audit_page("Log settings changed", 0, 10).1, 2);
        // Detail goes back after an hour also when the page says it shall not.
        let (_, set, _) = ask_cookie(at, "PUT", "/api/log/settings", &admin, "{\"level\":\"info\",\"parts\":[\"zz_test\"],\"revert\":false}").await;
        assert!(set["revertInSeconds"].as_i64().is_some_and(|s| (3590..=3600).contains(&s)), "{set}");
        ask_cookie(at, "PUT", "/api/log/settings", &admin, "{\"level\":\"info\",\"parts\":[\"zz_test\"]}").await;
        ask_cookie(at, "PUT", "/api/log/settings", &admin, "{\"level\":\"info\",\"parts\":[]}").await;
        assert_eq!(app.store.audit_page("Log settings changed", 0, 10).1, 4);
        // How large the files get: within bounds, kept, and said in Activity.
        let (status, set, _) = ask_cookie(at, "PUT", "/api/log/settings", &admin, "{\"fileMb\":5,\"keepDays\":7,\"totalMb\":1}").await;
        // (No log file is open in a test: what the answer says about the files is not looked at here.)
        assert_eq!(status, 200, "{set}");
        let kept: Value = serde_json::from_str(&app.store.setting("logLimits").unwrap()).unwrap();
        assert_eq!((&kept["fileMb"], &kept["keepDays"]), (&json!(5), &json!(7)));
        assert!(kept["totalMb"].as_u64().is_some_and(|mb| mb >= 10), "never less than two files: {kept}");
        let limits = apply_log_settings(&app.store);
        assert_eq!((limits.file_bytes, limits.keep_days), (5 * 1048576, 7));
        assert_eq!(ask(at, "PUT", "/api/log/settings", &admin, "{\"level\":\"loud\"}").await, (400, "The level is one of error, warn, info and debug.".into()));
        // Saved again as it is, or with nothing in it: answered, and no further entry.
        let (status, same, _) = ask_cookie(at, "PUT", "/api/log/settings", &admin, &json!({ "level": "info", "parts": [], "fileMb": 5, "keepDays": 7, "totalMb": kept["totalMb"] }).to_string()).await;
        assert_eq!((status, &same["level"]), (200, &json!("info")), "{same}");
        assert_eq!(ask_cookie(at, "PUT", "/api/log/settings", &admin, "{}").await.0, 200);
        assert_eq!(app.store.audit_page("Log settings changed", 0, 10).1, 5);
        // The page reads the log and its settings every few seconds: no line of that, whatever the level.
        crate::log::set_level(crate::log::Level::Info, vec!["api".into()], None);
        ask_whole(at, "GET", "/api/log/settings", &[("Cookie", "oxc_session=tok"), ("X-Request-Id", "rid0logpoll01")], "").await;
        ask_whole(at, "GET", "/api/log?take=1", &[("Cookie", "oxc_session=tok"), ("X-Request-Id", "rid0logpoll01")], "").await;
        ask_whole(at, "GET", "/api/status", &[("Cookie", "oxc_session=tok"), ("X-Request-Id", "rid0logpoll01")], "").await;
        let lines = lines_of("rid0logpoll01");
        crate::log::set_level(crate::log::Level::Info, vec![], None);
        assert!(lines.iter().any(|l| l.2.contains("GET /api/status ")) && !lines.iter().any(|l| l.2.contains("GET /api/log")), "{lines:?}");
        // The page of the log gets the lines as their fields, and finds a request by its reference and a user by name.
        ask_whole(at, "POST", "/api/groups", &[("Cookie", "oxc_session=tok"), json, ("X-Request-Id", "rid0logpage1")], "{\"name\":\"Night\"}").await;
        let (status, page, _) = ask_cookie(at, "GET", "/api/log?rid=rid0logpage1&user=tester&level=info", &admin, "").await;
        assert_eq!(status, 200);
        assert!(page["rows"].is_array() && page["atMost"].as_u64() == Some(500 * 1048576), "{page}");
    }

    fn activity_of(report: &str) -> String {
        report.lines().filter(|l| l.contains(",boss,") || l.contains(",service,")).collect::<Vec<_>>().join("\n")
    }

    const NOTIFY: &str = "4e7c3a52-4b1e-4c57-9a35-2f6f3c1f7a13";
    const UNREADABLE_RULE: &str = "3e7c3a52-4b1e-4c57-9a35-2f6f3c1f7a14";

    /// The tasks a stand-in started (name, cleaned up).
    type Echoed = Arc<Mutex<Vec<(String, bool)>>>;

    /// A Milestone that says back whatever it was sent, as the real one does with a password
    /// (measured on 2026 R2): a task that starts answers 200 with the body it got and the record
    /// it made; the record says the body again until it is cleaned up, and a task that fails
    /// names it in its error; a request it refuses says it back in the words of the refusal.
    /// Gives its address, every task it started (name, cleaned up) and the bodies it was sent.
    fn echoing_milestone() -> (String, Echoed) {
        const MOBILE_KIND: &str = "9947f340-397c-483b-9e03-f27253f7f403";
        let tasks: Arc<Mutex<Vec<(String, bool)>>> = Arc::new(Mutex::new(vec![]));
        let bodies: Arc<Mutex<Vec<Value>>> = Arc::new(Mutex::new(vec![]));
        let started = tasks.clone();
        let base = stand_in(move |head, body| {
            let line = head.lines().next().unwrap_or("").to_string();
            if line.contains("/API/IDP/connect/token") {
                let field = |name: &str| body.split('&').find_map(|pair| pair.strip_prefix(&format!("{name}="))).unwrap_or("").to_string();
                if field("password") == "wrong" {
                    return (400, format!("{{\"error\":\"invalid_grant\",\"error_description\":\"no login for {}\"}}", body.replace('"', "")));
                }
                let claims = base64::Engine::encode(&base64::engine::general_purpose::URL_SAFE_NO_PAD, json!({ "sub": format!("S-{}", field("username")), "name": field("username") }).to_string());
                return (200, json!({ "access_token": format!("h.{claims}.Token-Secret-8800"), "expires_in": 3600 }).to_string());
            }
            let path = line.split(' ').nth(1).unwrap_or("").trim_start_matches("/api/rest/v1/").to_string();
            let sent: Value = serde_json::from_str(body).unwrap_or(Value::Null);
            let refusal = || (400, json!({ "error": { "httpCode": 400, "details": [{ "errorText": format!("Could not do {path} with {body}"), "errorTextId": "VMO1" }] } }).to_string());
            if let Some((_, task)) = path.split_once("?task=") {
                let mut all = started.lock().unwrap();
                if task == "TaskCleanup" {
                    let number: usize = path.trim_start_matches("tasks/").split('?').next().and_then(|n| n.parse().ok()).unwrap_or(0);
                    if let Some(one) = all.get_mut(number.wrapping_sub(1)) {
                        one.1 = true;
                    }
                    return (200, "{\"result\":{\"state\":\"Success\"}}".into());
                }
                // The password of a basic user is changed at once, without a record; one task is refused outright.
                if task == "ChangePasswordBasicUser" {
                    return (200, json!({ "result": { "state": "Error", "errorText": format!("The password {} is too simple", sent["password"].as_str().unwrap_or("")) } }).to_string());
                }
                if task == "ReplaceHardware" {
                    return refusal();
                }
                all.push((task.to_string(), false));
                bodies.lock().unwrap().push(sent.clone());
                let mut echo = sent;
                echo["state"] = "Idle".into();
                echo["path"] = json!({ "type": "tasks", "id": all.len().to_string() });
                return (200, json!({ "result": echo }).to_string());
            }
            if let Some(number) = path.strip_prefix("tasks/").and_then(|n| n.parse::<usize>().ok()) {
                let (Some((task, _)), Some(sent)) = (started.lock().unwrap().get(number - 1).cloned(), bodies.lock().unwrap().get(number - 1).cloned()) else { return (404, String::new()) };
                let mut record = sent.clone();
                record["taskType"] = task.clone().into();
                match task.as_str() {
                    // A scan finds the device and says the login it was asked with; an express scan lists what it found, logins and all.
                    "HardwareScan" => { record["state"] = "Success".into(); record["hardwareScanValidated"] = true.into(); record["hardwareDriverPath"] = json!({ "type": "hardwareDrivers", "id": "9b7c3a52-4b1e-4c57-9a35-2f6f3c1f7a11" }); }
                    "HardwareScanExpress" => { record["state"] = "Success".into(); record["task"] = json!([{ "hardwareAddress": "http://198.51.100.86/", "userName": sent["primaryUserName"], "password": sent["primaryPassword"], "hardwareScanValidated": true }]); }
                    "ChangePasswordHardware" => record["state"] = "Success".into(),
                    // Adding fails, and Milestone names what it was sent in the reason.
                    _ => { record["state"] = "Error".into(); record["errorText"] = format!("{task} failed with {sent}").into(); }
                }
                return (200, json!({ "data": record }).to_string());
            }
            // The SOAP Configuration API repeats what it was sent, the login included, in its fault.
            if path.contains("ConfigurationApiServiceOAuth.svc") {
                return (500, format!("<s:Envelope><s:Body><s:Fault><faultcode>s:Client</faultcode><faultstring>Could not do it: {} {body}</faultstring></s:Fault></s:Body></s:Envelope>", head.replace('\r', "").replace('\n', " ")));
            }
            if !line.starts_with("GET ") {
                // The description of a basic user is taken, so that its password comes next; everything else is refused with its own words.
                return if line.starts_with("PATCH ") && path.starts_with("basicUsers/") { (200, "{\"data\":{}}".into()) } else { refusal() };
            }
            match path.as_str() {
                "sites" => (200, "{\"array\":[{\"name\":\"stand-in\",\"version\":\"26.2\"}]}".into()),
                p if p.starts_with("effectivePermissions/") => (200, "{\"data\":{\"isAdministrator\":true,\"objectPermissions\":[]}}".into()),
                p if p.starts_with("licenseInformations") => (200, json!({ "array": [{ "slc": "M01-C01-262-01-AB12CD", "displayName": "XProtect", "relations": { "self": { "type": "licenseInformations", "id": "11111111-2222-4333-8444-555555555555" } } }] }).to_string()),
                p if p.starts_with("hardware/") => (200, "{\"data\":{\"name\":\"Gate hardware\",\"password\":\"Kept-Secret-8801\"}}".into()),
                // Who a basic user is: without the name no password is set for it.
                p if p.starts_with("basicUsers/") => (200, "{\"data\":{\"name\":\"anna\"}}".into()),
                // A notification profile with a value named like a secret (none has one on 2026 R2; a later version may).
                p if p.starts_with("storages/") && !p.contains("archiveStorages") => (200, json!({ "data": { "id": NOTIFY, "name": "Main", "encryptionMethod": "None", "diskPath": "D:\\Main", "relations": { "parent": { "type": "recordingServers", "id": NOTIFY } } } }).to_string()),
                "loginProviders?disabled" => (200, json!({ "array": [{ "id": UNREADABLE_RULE, "name": "Entra ID", "clientId": "oxc", "clientSecret": "Provider-Kept-8821", "clientSecretHasValue": true }] }).to_string()),
                "mailNotificationProfiles" => (200, json!({ "array": [{ "id": NOTIFY, "name": "Night mail", "smtpPassword": "Notify-Kept-8816", "accessKey": "Notify-Kept-8816" }] }).to_string()),
                p if p.starts_with("mailNotificationProfiles/") => (200, json!({ "data": { "id": NOTIFY, "name": "Night mail", "subject": "Alarm", "smtpPassword": "Notify-Kept-8816", "accessKey": "Notify-Kept-8816" }, "definitions": { "name": { "canSet": true, "valueType": "string" }, "subject": { "canSet": true, "valueType": "string" }, "smtpPassword": { "canSet": true, "valueType": "string" }, "accessKey": { "canSet": true, "valueType": "string" } } }).to_string()),
                p if p == format!("mipKinds/{MOBILE_KIND}/mipItems") => (200, json!({ "array": [{ "Id": "7a7c3a52-4b1e-4c57-9a35-2f6f3c1f7a12", "Name": "Mobile", "WebClient": "True", "SystemInfoPassword": "Mobile-Secret-8813", "TwoStepsVerificationEMailProviderPassword": "Mobile-Secret-8813" }] }).to_string()),
                _ => (200, "{\"array\":[]}".into()),
            }
        });
        (base, tasks)
    }

    #[tokio::test]
    async fn a_device_check_is_only_for_who_may_add_hardware_to_that_recording_server() {
        const REC: &str = "5f1c7a0e-93b4-4f0e-8a51-6f0a2b9d4c33";
        // A login that may read the recording server; `mask` is what it may do with it.
        let milestone = |mask: u64| {
            crate::recorders::tests::stand_in(move |head, _| {
                let line = head.lines().next().unwrap_or("");
                if line.contains("/API/IDP/connect/token") {
                    (200, json!({ "access_token": "t", "expires_in": 3600 }).to_string())
                } else if line.contains("/securitynamespaces") {
                    let actions = json!([{ "name": "GENERIC_READ", "securityMask": 1 }, { "name": "ADMIN_HARDWARE", "securityMask": 8 }]);
                    (200, json!({ "array": [{ "id": "ns-rec", "resourceType": "recordingServers", "securityActions": actions }] }).to_string())
                } else if line.contains("/effectivePermissions/ns-rec") {
                    (200, json!({ "data": { "objectPermissions": [{ "id": REC, "mask": mask }] } }).to_string())
                } else if line.contains(&format!("/recordingServers/{REC}")) {
                    (200, json!({ "data": { "id": REC } }).to_string())
                } else {
                    (404, String::new())
                }
            })
        };
        let (app, at) = served("check-right", None, true).await;
        sign_in(&app, "reads", "check-reads", false, &milestone(1));
        sign_in(&app, "adds", "check-adds", false, &milestone(9));
        let nothing = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        for (path, body) in [("rtsp", json!({ "url": format!("rtsp://127.0.0.1:{nothing}/a") })), ("onvif", json!({ "address": "127.0.0.1", "port": nothing }))] {
            let route = format!("/api/recorders/{REC}/check/{path}");
            let as_who = |cookie: &'static str| [("Cookie", cookie), ("Content-Type", "application/json")];
            assert_eq!(ask(at, "POST", &route, &as_who("oxc_session=reads"), &body.to_string()).await, (403, "Milestone does not allow you to add hardware to this recording server.".into()));
            let (status, said) = ask(at, "POST", &route, &as_who("oxc_session=adds"), &body.to_string()).await;
            assert!(status == 200 && said.contains("Nothing answers"), "{status} {said}");
            // A recording server this login cannot read.
            let other = format!("/api/recorders/0d7c3a52-4b1e-4c57-9a35-2f6f3c1f7a10/check/{path}");
            assert_eq!(ask(at, "POST", &other, &as_who("oxc_session=adds"), &body.to_string()).await.0, 404);
        }
        let route = format!("/api/recorders/{REC}/check/rtsp");
        let (status, _) = ask(at, "POST", &route, &[("Cookie", "oxc_session=adds"), ("Content-Type", "application/json")], &json!({ "url": "http://192.0.2.7/" }).to_string()).await;
        assert_eq!(status, 400);
        // It writes nothing, so Activity has nothing of it.
        assert!(app.store.audit_page("check-adds", 0, 10).0.is_empty());
    }

    #[tokio::test]
    async fn ten_device_checks_a_minute_are_the_most_for_a_user_both_routes_together() {
        const REC: &str = "5f1c7a0e-93b4-4f0e-8a51-6f0a2b9d4c33";
        // It has no recording server: a check ends before anything goes to a device.
        let milestone = crate::recorders::tests::stand_in(|head, _| {
            if head.contains("/API/IDP/connect/token") {
                (200, json!({ "access_token": "t", "expires_in": 3600 }).to_string())
            } else {
                (404, String::new())
            }
        });
        let (app, at) = served("check-limit", None, true).await;
        sign_in(&app, "often", "check-often", true, &milestone);
        let headers = [("Cookie", "oxc_session=often"), ("Content-Type", "application/json")];
        for n in 0..11 {
            let (path, body) = if n % 2 == 0 { ("rtsp", json!({ "url": "rtsp://192.0.2.7/a" })) } else { ("onvif", json!({ "address": "192.0.2.7" })) };
            let (status, said) = ask(at, "POST", &format!("/api/recorders/{REC}/check/{path}"), &headers, &body.to_string()).await;
            assert_eq!(status == 429, n == 10, "{n}: {status} {said}");
        }
    }

    #[tokio::test]
    async fn no_password_token_cookie_licence_code_or_key_reaches_the_log_or_activity() {
        let (milestone, tasks) = echoing_milestone();
        let json = ("Content-Type", "application/json");
        const MOBILE: &str = "7a7c3a52-4b1e-4c57-9a35-2f6f3c1f7a12";
        const HW: &str = "0d7c3a52-4b1e-4c57-9a35-2f6f3c1f7a10";
        const REC: &str = "5f1c7a0e-93b4-4f0e-8a51-6f0a2b9d4c33";
        const DRIVER: &str = "9b7c3a52-4b1e-4c57-9a35-2f6f3c1f7a11";
        let secrets = ["Disk-Secret-8824", "Setup-Secret-8802", "Login-Secret-8803", "Conn-Secret-8804", "User-Secret-8805", "Other-Secret-8806", "Hw-Secret-8807", "Add-Secret-8808", "Pfx-Secret-8809", "KEYMATERIAL8810", "Kept-Secret-8801", "Token-Secret-8800", "M01-C01-262-01-AB12CD", "Report-Secret-8811", "Query-Secret-8812", "Mobile-Secret-8813", "Express-Secret-8814", "Replace-Secret-8815", "Notify-Kept-8816", "Notify-Secret-8817", "Notify-Secret-8818", "Windows-Secret-8819", "Provider-Secret-8820", "Provider-Kept-8821", "Licence-Secret-8822", "Approve-Secret-8823", "Assistant-Secret-8825", "Check-Secret-8826"];
        // A device that asks for a login and says back whatever it is sent, the login included.
        let echoing = crate::rtspcheck::fake::device(|request| {
            let said = if request.starts_with("POST ") {
                // The time it gives, so that the logins are tried; everything else is refused.
                let (code, body) = if request.contains("GetSystemDateAndTime") { (200, "<Envelope/>") } else { (401, request) };
                format!("HTTP/1.1 {code} X\r\nWWW-Authenticate: Digest realm=\"cam\", nonce=\"n\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).into_bytes()
            } else {
                crate::rtspcheck::fake::rtsp(401, "WWW-Authenticate: Basic realm=\"cam\"\r\n", request)
            };
            (said, request.starts_with("POST "))
        });

        // The first setup, wrong and right.
        let (app, at) = served("secrets", None, true).await;
        app.sessions.lock().unwrap().clear();
        let setup = |password: &str| json!({ "serverUrl": milestone, "username": "service", "password": password, "terms": terms::VERSION }).to_string();
        assert_eq!(ask(at, "POST", "/api/setup", &[json], &setup("wrong")).await.0, 401);
        assert_eq!(ask(at, "POST", "/api/setup", &[json], &setup("Setup-Secret-8802")).await.0, 200);
        // Signing in, wrong and right; the cookie of the session is a secret as well.
        assert_eq!(log_in(at, "boss", "wrong", false).await.0, 401);
        let (status, _, cookie, _) = log_in(at, "boss", "Login-Secret-8803", true).await;
        assert_eq!(status, 200);
        // With a Windows account, at a server that repeats what it is sent instead of speaking with Windows.
        assert_ne!(log_in(at, "CORP\\boss", "Windows-Secret-8819", true).await.0, 200);
        let session = cookie.trim_start_matches("oxc_session=").to_string();
        let me = [("Cookie", cookie.as_str()), json];
        // A rule this service wrote and Milestone could then not read: an administrator removes it through SOAP.
        app.store.set_setting("rules.unreadable", &json!([{ "id": UNREADABLE_RULE, "name": "Broken rule" }]).to_string());
        // Every route that takes or reads a secret. Milestone says each one back in its error.
        let asked: Vec<(&str, String, String)> = vec![
            ("POST", "/api/basicusers".into(), json!({ "name": "new user", "description": "", "password": "User-Secret-8805" }).to_string()),
            ("PUT", "/api/basicusers/S-1-5-21-1-2-3-1001".into(), json!({ "description": "x", "password": "Other-Secret-8806" }).to_string()),
            ("PUT", format!("/api/hardware/{HW}/password"), json!({ "password": "Hw-Secret-8807", "onDevice": false }).to_string()),
            ("PUT", format!("/api/hardware/{HW}"), json!({ "name": "Gate", "password": "Hw-Secret-8807" }).to_string()),
            ("GET", format!("/api/hardware/{HW}"), String::new()),
            ("POST", format!("/api/recorders/{REC}/hardware"), json!({ "address": "198.51.100.87", "driverId": DRIVER, "userName": "root", "password": "Add-Secret-8808" }).to_string()),
            ("POST", format!("/api/recorders/{REC}/scan"), json!({ "address": "198.51.100.87", "drivers": [5], "userName": "root", "password": "Add-Secret-8808", "credentials": [{ "userName": "root", "password": "Add-Secret-8808" }] }).to_string()),
            ("POST", format!("/api/recorders/{REC}/scan/express"), json!({ "logins": [{ "userName": "root", "password": "Express-Secret-8814" }, { "userName": "admin", "password": "Express-Secret-8814" }] }).to_string()),
            ("POST", format!("/api/recorders/{REC}/check/rtsp"), json!({ "url": format!("rtsp://127.0.0.1:{echoing}/cam?key=Check-Secret-8826"), "userName": "root", "password": "Check-Secret-8826" }).to_string()),
            ("POST", format!("/api/recorders/{REC}/check/onvif"), json!({ "address": "127.0.0.1", "port": echoing, "userName": "root", "password": "Check-Secret-8826" }).to_string()),
            ("POST", format!("/api/hardware/{HW}/replace"), json!({ "address": "198.51.100.85", "port": 80, "userName": "root", "password": "Replace-Secret-8815", "driver": 5 }).to_string()),
            ("GET", format!("/api/mobile/{MOBILE}"), String::new()),
            ("PUT", format!("/api/mobile/{MOBILE}"), json!({ "WebClient": "False", "SystemInfoPassword": "Mobile-Secret-8813" }).to_string()),
            ("PUT", format!("/api/mobile/{MOBILE}"), json!({ "WebClient": "False" }).to_string()),
            ("POST", "/api/settings/certificate".into(), json!({ "certificate": "-----BEGIN CERTIFICATE-----\nMIIB\n-----END CERTIFICATE-----", "key": "-----BEGIN PRIVATE KEY-----\nKEYMATERIAL8810\n-----END PRIVATE KEY-----" }).to_string()),
            ("POST", "/api/settings/certificate".into(), json!({ "pfx": "S0VZTUFURVJJQUw4ODEw", "password": "Pfx-Secret-8809" }).to_string()),
            ("GET", "/api/licenses".into(), String::new()),
            ("POST", "/api/privacy/approve".into(), json!({ "camera": "cccccccc-0000-4000-8000-000000000001", "username": "approver", "password": "Approve-Secret-8823" }).to_string()),
            ("POST", format!("/api/storages/{HW}/encryption"), json!({ "do": "encrypt", "method": "Light", "password": "Disk-Secret-8824", "confirm": true }).to_string()),
            ("POST", "/api/licenses/activate".into(), json!({ "userName": "owner@mail.example", "password": "Licence-Secret-8822", "automatic": true }).to_string()),
            ("GET", "/api/audit?password=Query-Secret-8812&access_token=Query-Secret-8812".into(), String::new()),
            ("POST", "/api/clientlog".into(), json!({ "message": "the page saw Authorization: Bearer Report-Secret-8811 and pwd=Report-Secret-8811" }).to_string()),
            ("GET", "/api/events/notificationprofiles".into(), String::new()),
            ("GET", format!("/api/events/notificationprofiles/{NOTIFY}"), String::new()),
            ("PUT", format!("/api/events/notificationprofiles/{NOTIFY}"), json!({ "changes": { "subject": "Gate", "smtpPassword": "Notify-Secret-8817", "accessKey": "Notify-Secret-8818" } }).to_string()),
            ("POST", "/api/events/notificationprofiles".into(), json!({ "values": { "name": "Day mail", "smtpPassword": "Notify-Secret-8817", "accessKey": "Notify-Secret-8818" } }).to_string()),
            ("POST", format!("/api/rules/{UNREADABLE_RULE}/remove-unreadable"), String::new()),
            ("GET", "/api/loginproviders".into(), String::new()),
            ("POST", "/api/loginproviders".into(), json!({ "name": "Entra ID", "authority": "https://login.example/tenant", "clientId": "oxc", "clientSecret": "Provider-Secret-8820" }).to_string()),
            ("PUT", format!("/api/loginproviders/{UNREADABLE_RULE}"), json!({ "clientSecret": "Provider-Secret-8820", "clientId": "oxc2" }).to_string()),
            // A model server that says back what it was sent, as Milestone does: its key is nowhere either.
            ("POST", "/api/settings/assistant/test".into(), json!({ "address": format!("{milestone}/v1"), "model": "test-model", "apiKey": "Assistant-Secret-8825" }).to_string()),
            ("POST", "/api/settings/assistant/models".into(), json!({ "address": format!("{milestone}/v1"), "apiKey": "Assistant-Secret-8825" }).to_string()),
            ("POST", "/api/settings/assistant/entries".into(), json!({ "name": "Local model", "address": format!("{milestone}/v1"), "model": "test-model", "apiKey": "Assistant-Secret-8825", "sends": true }).to_string()),
            ("PUT", "/api/settings/connection".into(), json!({ "serverUrl": milestone, "username": "service", "password": "wrong", "acceptInvalidCertificates": false, "reconcileIntervalSeconds": 60 }).to_string()),
            ("PUT", "/api/settings/connection".into(), json!({ "serverUrl": milestone, "username": "service", "password": "Conn-Secret-8804", "acceptInvalidCertificates": false, "reconcileIntervalSeconds": 60 }).to_string()),
        ];
        let mut answers = String::new();
        for (n, (method, path, body)) in asked.iter().enumerate() {
            let (status, said) = ask(at, method, path, &[me[0], me[1], ("X-Request-Id", &format!("rid0secret{n:02}"))], body).await;
            assert!(status != 401 && status != 404 && status != 405, "{method} {path}: {status} {said}");
            // What the page is told has none of them either (the licence page shows the code to an administrator: that is its purpose).
            if !path.starts_with("/api/licenses") {
                answers.push_str(&format!("{status} {said}\n"));
            }
            assert!(!said.contains("Licence-Secret-8822"), "{path}: {said}");
            assert!(!lines_of(&format!("rid0secret{n:02}")).is_empty(), "{method} {path} left no line");
        }
        // A server report is made of all of it.
        let (status, made, _) = ask_cookie(at, "POST", "/api/settings/report", &me, "{\"days\":1}").await;
        assert_eq!(status, 200, "{made}");
        let (_, _, zip) = ask_whole(at, "GET", &format!("/api/settings/report/{}", made["id"].as_str().unwrap()), &[me[0]], "").await;
        let report: String = support::tests::unzip(&zip).into_iter().map(|(name, text)| format!("{name}\n{text}\n")).collect();
        assert!(report.contains("Hardware password changed") && report.contains("Signed in"), "Activity is in it: {}", activity_of(&report));

        let log = crate::log::seen().join("");
        let activity: String = app.store.audit_page("", 0, 500).0.iter().map(|a| format!("{} {} {} {}\n", a.user, a.action, a.detail, a.rid)).collect();
        // Milestone was asked, started the tasks, said every login back (at the start, in the record, in the reason of a failure and in a refusal), and each record was cleaned up.
        assert!(log.contains("POST basicUsers status=400") && log.contains("?task=ChangePasswordHardware status=200") && log.contains("?task=AddHardware status=200") && log.contains("?task=ReplaceHardware status=400") && log.contains("?task=ChangePasswordBasicUser status=200"), "Milestone was asked");
        let started = tasks.lock().unwrap().clone();
        for task in ["ChangePasswordHardware", "AddHardware", "HardwareScan", "HardwareScanExpress"] {
            assert!(started.iter().any(|(name, cleaned)| name == task && *cleaned), "{task} was started and its record cleaned up: {started:?}");
        }
        assert!(started.iter().all(|(_, cleaned)| *cleaned) && app.store.open_tasks().is_empty(), "no record with a password is left: {started:?}");
        for said in ["Hardware password changed", "Hardware added", "Hardware scanned", "Hardware detected", "Hardware replaced", "Mobile server changed", "Basic user updated", "Notification profile changed", "Unreadable rule removed", "Assistant added"] {
            assert!(activity.contains(said), "{said} is in Activity: {activity}");
        }
        // A write that was refused says why, with what Milestone repeated of the login taken out.
        for said in ["Basic user created", "Basic user updated", "Hardware added", "Hardware replaced", "Mobile server changed", "Identity provider created", "Identity provider changed"] {
            let refused: Vec<String> = app.store.audit_page(said, 0, 50).0.into_iter().filter(|a| !a.success).map(|a| a.detail).collect();
            assert!(!refused.is_empty() && refused.iter().all(|d| d.ends_with(')') && (d.contains("ould not do ") || d.contains(" failed with ") || d.contains("is too simple")) && (d.contains("***") || said == "Mobile server changed")), "{said}: {refused:?}");
        }
        // A secret of a notification profile is only said to have changed; the SOAP request (its envelope, its login) is said nowhere.
        assert!(activity.contains("smtpPassword: (changed)") && activity.contains("accessKey: (changed)") && activity.contains("subject: \"Alarm\" -> \"Gate\""), "{activity}");
        assert!(log.contains("SOAP ConfigurationApi GetItem status=500") && activity.contains("Broken rule"), "the SOAP request was sent: {activity}");
        for markup in ["Envelope", "RuleFolder"] {
            for (name, text) in [("the log", &log), ("Activity", &activity), ("an answer to the page", &answers)] {
                assert!(!text.contains(markup), "{markup} is in {name}: {}", text.lines().find(|l| l.contains(markup)).unwrap_or(""));
            }
        }
        // Sent to the device as Basic asks: the pair in Base64, which is the password as well.
        let basic = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, "root:Check-Secret-8826");
        for secret in secrets.iter().copied().chain([session.as_str(), basic.as_str()]) {
            for (name, text) in [("the log", &log), ("Activity", &activity), ("an answer to the page", &answers), ("the server report", &report)] {
                assert!(!text.contains(secret), "{secret} is in {name}: {}", text.lines().find(|l| l.contains(secret)).unwrap_or(""));
            }
        }
    }

    #[tokio::test]
    async fn a_provider_is_written_as_far_as_it_differs_and_a_role_by_its_claims() {
        const IDP: &str = "0d7c3a52-4b1e-4c57-9a35-2f6f3c1f7a10";
        let written: Calls = Arc::new(Mutex::new(vec![]));
        let w = written.clone();
        let base = stand_in(move |head, body| {
            let line = head.lines().next().unwrap_or("").to_string();
            let path = line.split(' ').nth(1).unwrap_or("").trim_start_matches("/api/rest/v1/").to_string();
            if line.contains("/connect/token") {
                return (200, "{\"access_token\":\"t\",\"expires_in\":3600}".into());
            }
            if !line.starts_with("GET ") {
                w.lock().unwrap().push((line.trim_end_matches(" HTTP/1.1").replace("/api/rest/v1/", ""), body.to_string()));
                // As 2026 R2 answers, with its line breaks.
                return if body.contains("nope") { (400, json!({ "error": { "httpCode": 400, "details": [{ "errorText": "Could not add claim to the role.\r\n\r\nA claim with the name 'nope' does not exist" }] } }).to_string()) } else { (200, "{\"result\":{\"state\":\"Success\"}}".into()) };
            }
            match path.as_str() {
                "loginProviders?disabled" => (200, json!({ "array": [{ "id": IDP, "name": "Entra ID", "authority": "https://login.example/a", "clientId": "oxc", "clientSecretHasValue": true, "callbackPath": "/signin-oidc", "scopes": ["email"], "promptForLogin": true, "enabled": true }] }).to_string()),
                p if p.ends_with("/registeredClaims") => (200, json!({ "array": [{ "id": 2, "name": "role10" }, { "id": 1, "name": "role9", "displayName": "Role" }] }).to_string()),
                "roles?includeChildren=claims" => (200, json!({ "array": [{ "id": GUARDS, "name": "Guards", "Claim": [{ "claimProvider": IDP.to_uppercase(), "claimName": "role9", "claimValue": "guards" }] }, { "id": "other", "name": "Others" }] }).to_string()),
                p if p.ends_with("/claims") => (200, json!({ "array": [{ "claimProvider": IDP, "claimName": "role9", "claimValue": "guards" }] }).to_string()),
                p if p == format!("roles/{GUARDS}") => (200, json!({ "data": { "id": GUARDS, "name": "Guards", "roleType": "UserDefined" } }).to_string()),
                _ => (200, "{\"array\":[]}".into()),
            }
        });
        let (app, at) = served("loginproviders", Some(&base), true).await;
        let me = [("Cookie", "oxc_session=tok"), ("Content-Type", "application/json")];
        let (_, all, _) = ask_cookie(at, "GET", "/api/loginproviders", &me, "").await;
        assert_eq!((all["items"][0]["hasSecret"].clone(), all["items"][0]["claims"][0]["name"].clone(), all["items"][0]["claims"][0]["id"].clone()), (json!(true), json!("role9"), json!("1")), "{all}");
        assert_eq!((&all["items"][0]["claims"][0]["roles"], &all["items"][0]["claims"][1]["roles"]), (&json!([{ "id": GUARDS, "name": "Guards" }]), &json!([])), "which roles go by a claim");
        let of = format!("/api/loginproviders/{IDP}");
        // Nothing differs, nothing is sent; a key that is not in the list is refused.
        assert_eq!(ask(at, "PUT", &of, &me, &json!({ "name": "Entra ID", "scopes": ["email"], "clientSecret": "" }).to_string()).await.0, 200);
        assert_eq!(ask(at, "PUT", &of, &me, "{\"clientSecretType\":\"X509Thumbprint\"}").await.0, 422);
        assert_eq!(ask(at, "PUT", &of, &me, "{\"authority\":\"http://login.example\"}").await.0, 400);
        assert!(written.lock().unwrap().is_empty());
        assert_eq!(ask(at, "PUT", &of, &me, &json!({ "name": "Entra ID", "clientId": "new", "clientSecret": "Once-Secret-8822" }).to_string()).await.0, 200);
        assert_eq!(written.lock().unwrap().pop().map(|(line, body)| (line, serde_json::from_str::<Value>(&body).unwrap())), Some((format!("PATCH loginProviders/{IDP}"), json!({ "clientId": "new", "clientSecret": "Once-Secret-8822" }))));
        assert_eq!(app.store.audit_page("Identity provider changed", 0, 5).0[0].detail, "Entra ID; clientId: \"oxc\" -> \"new\", clientSecret: (changed)");
        // Of a role.
        let claims = format!("/api/roleeditor/roles/{GUARDS}/claims");
        assert_eq!(ask(at, "POST", &claims, &me, &json!({ "provider": IDP, "name": "role9", "value": "guards" }).to_string()).await, (200, "{\"ok\":true}".into()));
        assert_eq!(ask(at, "POST", &format!("{claims}/remove"), &me, &json!({ "provider": IDP, "name": "role9", "value": "guards" }).to_string()).await, (200, "{\"ok\":true}".into()));
        let lines: Vec<String> = written.lock().unwrap().iter().map(|(line, body)| format!("{line} {body}")).collect();
        assert!(lines[0].starts_with(&format!("POST roles/{GUARDS}/claims?task=AddRoleClaim {{")) && lines[0].contains("\"claimValue\":\"guards\"") && lines[1].contains("?task=RemoveRoleClaim"), "{lines:?}");
        let (status, said) = ask(at, "POST", &claims, &me, &json!({ "provider": IDP, "name": "nope", "value": "x" }).to_string()).await;
        assert!(status == 400 && said.ends_with("does not exist"), "{said}");
        let said: Vec<String> = app.store.audit_page("role", 0, 10).0.iter().map(|a| format!("{} {}", a.action, a.detail)).collect();
        assert!(said.contains(&"Claim added to role role9 = guards → 'Guards'".to_string()) && said.contains(&"Claim removed from role role9 = guards ← 'Guards'".to_string()), "{said:?}");
    }

    /// Every write Milestone refuses is in Activity with Milestone's reason, whatever it was about.
    #[tokio::test]
    async fn activity_names_the_reason_of_every_write_milestone_refuses() {
        const X: &str = "0d7c3a52-4b1e-4c57-9a35-2f6f3c1f7a10";
        const Y: &str = "5f1c7a0e-93b4-4f0e-8a51-6f0a2b9d4c33";
        let milestone = stand_in(|head, _| {
            let line = head.lines().next().unwrap_or("").to_string();
            if line.contains("/connect/token") {
                return (200, TOKEN.into());
            }
            if !line.starts_with("GET ") {
                return (400, json!({ "error": { "httpCode": 400, "details": [{ "errorText": "The disk (D:) is full. VMO60001" }] } }).to_string());
            }
            let path = line.split(' ').nth(1).unwrap_or("").trim_start_matches("/api/rest/v1/").to_string();
            let user = json!({ "sid": "S-1-5-21-1-2-3-1001", "name": "anna", "displayName": "anna", "identityType": "BasicUser", "status": "Enabled", "relations": { "self": { "id": "m1" } } });
            let storage = json!({ "id": Y, "name": "Second", "isDefault": false });
            match path.as_str() {
                "sites" => (200, json!({ "array": [{ "name": "stand-in", "version": "26.2" }] }).to_string()),
                "roles" | "roles?includeChildren=users" => (200, json!({ "array": [{ "id": GUARDS, "name": "Guards", "roleType": "UserDefined", "users": [user] }] }).to_string()),
                "basicUsers" => (200, json!({ "array": [user] }).to_string()),
                p if p.starts_with("effectivePermissions/") => (200, json!({ "data": { "isAdministrator": true, "objectPermissions": [] } }).to_string()),
                p if p.ends_with("/users") => (200, json!({ "array": [user] }).to_string()),
                p if p.ends_with("/storages") => (200, json!({ "array": [storage] }).to_string()),
                p if p == format!("storages/{Y}/archiveStorages") => (200, json!({ "array": [{ "id": X, "name": "Gate", "retainMinutes": 2880 }] }).to_string()),
                p if p.contains(X) && !p.ends_with("failoverRecorders?disabled") => (200, json!({ "data": { "id": X, "name": "Gate", "roleType": "UserDefined", "failoverSetting": "Disabled", "recordingStorage": { "type": "storages", "id": X }, "relations": { "parent": { "type": "recordingServers", "id": Y } } } }).to_string()),
                p if p.contains(Y) || p.contains(GUARDS) => (200, json!({ "data": { "id": Y, "name": "Guards", "roleType": "UserDefined", "relations": { "parent": { "type": "recordingServers", "id": Y } } } }).to_string()),
                _ => (200, json!({ "array": [] }).to_string()),
            }
        });
        let (app, at) = served("refused-writes", Some(&milestone), true).await;
        let me = [("Cookie", "oxc_session=tok"), ("Content-Type", "application/json")];
        let asked: Vec<(&str, String, Value, &str)> = vec![
            ("POST", "/api/devicegroups/cameras".into(), json!({ "name": "North" }), "Device group created"),
            ("PUT", format!("/api/devicegroups/cameras/{X}"), json!({ "name": "North" }), "Device group changed"),
            ("DELETE", format!("/api/devicegroups/cameras/{X}"), Value::Null, "Device group removed"),
            ("POST", format!("/api/devicegroups/cameras/{X}/members"), json!({ "ids": [Y] }), "Device group members added"),
            ("DELETE", format!("/api/devicegroups/cameras/{X}/members/{Y}"), Value::Null, "Device group member removed"),
            ("PUT", format!("/api/devices/cameras/{X}"), json!({ "name": "Yard" }), "Device changed"),
            ("PUT", format!("/api/devices/outputs/{X}"), json!({ "shortName": "Yard" }), "Device changed"),
            ("PUT", format!("/api/devices/microphones/{X}/settings"), json!({ "generalSettings": { "audioSource": "Line" } }), "Device changed"),
            ("PUT", format!("/api/devices/cameras/{X}/failover"), json!({ "setting": "LiveOnly" }), "Device changed"),
            ("PUT", format!("/api/cameras/{X}"), json!({ "name": "Yard" }), "Camera changed"),
            ("PUT", format!("/api/cameras/{X}/storage"), json!({ "to": { "storage": Y } }), "Camera changed"),
            ("PUT", format!("/api/hardware/{X}"), json!({ "name": "Yard" }), "Hardware changed"),
            ("DELETE", format!("/api/hardware/{X}"), json!({ "name": "Gate" }), "Hardware removed"),
            ("POST", format!("/api/hardware/{X}/update"), json!({}), "Hardware updated"),
            ("POST", format!("/api/hardware/{X}/move"), json!({ "recorder": Y }), "Hardware moved"),
            ("PUT", format!("/api/hardware/{X}/password"), json!({ "password": "pw" }), "Hardware password changed"),
            ("DELETE", format!("/api/recorders/{Y}"), json!({ "name": "Guards" }), "Recording server deleted"),
            ("POST", format!("/api/recorders/{Y}/storages"), json!({ "name": "Third", "diskPath": "D:\\Video", "maxSize": 1024, "retainMinutes": 1440 }), "Storage added"),
            ("DELETE", format!("/api/storages/{X}"), json!({ "name": "Gate" }), "Storage removed"),
            ("POST", format!("/api/storages/{X}/default"), json!({}), "Storage made default"),
            ("POST", format!("/api/storages/{Y}/archives"), json!({ "name": "Long", "diskPath": "D:\\Archive", "maxSize": 1024, "retainMinutes": 4320, "schedule": { "at": 0 } }), "Archive added"),
            ("PUT", format!("/api/archives/{X}"), json!({ "name": "Long" }), "Archive changed"),
            ("DELETE", format!("/api/archives/{X}"), json!({ "confirm": true }), "Archive deleted"),
            ("POST", "/api/failover/groups".into(), json!({ "name": "Spare" }), "Failover group created"),
            ("DELETE", format!("/api/failover/groups/{X}"), Value::Null, "Failover group deleted"),
            ("POST", format!("/api/failover/servers/{X}/move"), json!({ "group": Y, "position": 0 }), "Failover server moved"),
            ("POST", "/api/basicusers".into(), json!({ "name": "new", "password": "pw" }), "Basic user created"),
            ("PUT", "/api/basicusers/S-1-5-21-1-2-3-1001".into(), json!({ "description": "x" }), "Basic user updated"),
            ("PUT", "/api/basicusers/S-1-5-21-1-2-3-1001/enabled".into(), json!({ "enabled": false }), "User deactivated"),
            ("DELETE", "/api/basicusers/S-1-5-21-1-2-3-1001".into(), Value::Null, "Basic user deleted"),
            ("POST", format!("/api/roles/{GUARDS}/members"), json!({ "sids": ["S-1-5-21-1-2-3-1002"] }), "Added to role"),
            ("DELETE", format!("/api/roles/{GUARDS}/members/S-1-5-21-1-2-3-1001"), Value::Null, "Removed from role"),
            ("POST", "/api/roleeditor/roles".into(), json!({ "name": "Night" }), "Role created"),
            ("DELETE", format!("/api/roleeditor/roles/{GUARDS}"), Value::Null, "Role deleted"),
        ];
        for (method, path, body, action) in asked {
            let before = app.store.audit_page("", 0, 500).1;
            let (status, said) = ask(at, method, &path, &me, &if body.is_null() { String::new() } else { body.to_string() }).await;
            let (entries, now) = app.store.audit_page("", 0, 1);
            assert_eq!((status, now), (400, before + 1), "{method} {path}: {said}");
            assert_eq!((entries[0].action.as_str(), entries[0].success), (action, false), "{method} {path}");
            assert!(entries[0].detail.ends_with(" (Milestone did not accept this: the disk (D:) is full)"), "{method} {path}: {}", entries[0].detail);
        }
    }

    #[tokio::test]
    async fn a_hardware_is_removed_only_with_the_name_it_has_now() {
        const HW: &str = "0d7c3a52-4b1e-4c57-9a35-2f6f3c1f7a10";
        let deleted = Arc::new(Mutex::new(0));
        let d = deleted.clone();
        let milestone = stand_in(move |head, _| {
            let line = head.lines().next().unwrap_or("").to_string();
            if line.contains("/API/IDP/connect/token") {
                return (200, "{\"access_token\":\"t\",\"expires_in\":3600}".into());
            }
            if line.starts_with("DELETE ") {
                *d.lock().unwrap() += 1;
                return (200, json!({ "state": "Success" }).to_string());
            }
            if line.contains(&format!("/hardware/{HW}")) {
                return (200, json!({ "data": { "id": HW, "name": "Gate \"north\"", "address": "http://192.0.2.9/" } }).to_string());
            }
            (200, json!({ "array": [] }).to_string())
        });
        let (app, at) = served("hardware-named", Some(&milestone), true).await;
        let me = [("Cookie", "oxc_session=tok"), ("Content-Type", "application/json")];
        let last = |app: &App| { let a = app.store.audit_page("", 0, 1).0.remove(0); (a.action, a.detail, a.success) };
        let path = format!("/api/hardware/{HW}");
        for unnamed in [String::new(), "{}".into(), json!({ "name": "" }).to_string(), json!({ "name": "Gate" }).to_string(), json!({ "confirm": true }).to_string(), json!({ "name": HW }).to_string()] {
            assert_eq!(ask(at, "DELETE", &path, &me, &unnamed).await, (400, "This is not the name of the hardware. Nothing was removed.".into()), "{unnamed}");
            assert_eq!(last(&app), ("Hardware removed".into(), "Gate \"north\" (http://192.0.2.9/) (This is not the name of the hardware. Nothing was removed)".into(), false));
        }
        assert_eq!(*deleted.lock().unwrap(), 0, "nothing was sent to be removed");
        assert_eq!(ask(at, "DELETE", &path, &me, &json!({ "name": "Gate \"north\"" }).to_string()).await.0, 200);
        assert_eq!((*deleted.lock().unwrap(), last(&app)), (1, ("Hardware removed".into(), "Gate \"north\" (http://192.0.2.9/)".into(), true)));
    }

    #[tokio::test]
    async fn a_storage_is_moved_and_encrypted_after_a_yes_read_back_and_left_alone_meanwhile() {
        const MAIN: &str = "5f1c7a0e-93b4-4f0e-8a51-6f0a2b9d4c33";
        const LONG: &str = "6f1c7a0e-93b4-4f0e-8a51-6f0a2b9d4c34";
        const NORTH: &str = "7f1c7a0e-93b4-4f0e-8a51-6f0a2b9d4c35";
        // The task has a number no other test has: which tasks are followed is known once for the whole program, and the tests run side by side.
        // What the storage is like; whether a task does what it was asked for; whether it has ended.
        let disk = Arc::new(Mutex::new((json!({ "id": MAIN, "name": "Main", "diskPath": "D:\\Main", "encryptionMethod": "None", "maxSize": 1024, "retainMinutes": 1440, "isDefault": false, "relations": { "parent": { "type": "recordingServers", "id": NORTH } } }), true, true)));
        let sent = Arc::new(Mutex::new(Vec::<(String, Value)>::new()));
        let (d, w) = (disk.clone(), sent.clone());
        let milestone = stand_in(move |head, body| {
            let line = head.lines().next().unwrap_or("").to_string();
            if line.contains("/connect/token") {
                return (200, TOKEN.into());
            }
            let path = line.split(' ').nth(1).unwrap_or("").trim_start_matches("/api/rest/v1/").to_string();
            let asked: Value = serde_json::from_str(body).unwrap_or(Value::Null);
            let mut disk = d.lock().unwrap();
            if let Some((_, task)) = path.split_once("?task=").filter(|_| !path.starts_with("tasks/")) {
                w.lock().unwrap().push((path.clone(), asked.clone()));
                if asked["diskPath"] == "L:\\Lost" {
                    return (502, "{}".into());
                }
                if asked["newPassword"] == "Disk-Secret-1 and more" {
                    return (200, json!({ "result": { "state": "Error", "errorText": "Disk-Secret-1 and more is too simple" } }).to_string());
                }
                if asked["password"] == "wrong-one" {
                    return (400, json!({ "error": { "httpCode": 400, "details": [{ "errorText": "The password wrong-one is not right." }] } }).to_string());
                }
                if disk.1 {
                    match task {
                        "MoveRecordingStorage" => disk.0["diskPath"] = asked["diskPath"].clone(),
                        "EnableEncryption" | "ChangeEncryptionMethod" => disk.0["encryptionMethod"] = asked["encryptionMethod"].clone(),
                        "DisableEncryption" => disk.0["encryptionMethod"] = json!("None"),
                        _ => {}
                    }
                }
                return (200, json!({ "result": { "state": "InProgress", "path": { "type": "tasks", "id": "4141" }, "password": asked["password"] } }).to_string());
            }
            match path.as_str() {
                "sites" => (200, json!({ "array": [{ "name": "stand-in", "version": "26.2" }] }).to_string()),
                "tasks/4141" if disk.0["refuses"] == true => (403, "{}".into()),
                "tasks" => (200, json!({ "array": if disk.0["others"] == true { vec![json!({ "taskType": "MoveRecordingStorage", "state": "InProgress", "relations": { "self": { "type": "tasks", "id": "77" } } })] } else { vec![] } }).to_string()),
                p if p == format!("storages/{MAIN}") && disk.0["away"] == true => (503, "{}".into()),
                "tasks/4141" => (200, json!({ "data": { "id": "4141", "taskType": "Unheard", "displayName": "A task", "state": if disk.2 { "Completed" } else { "InProgress" } } }).to_string()),
                p if p.starts_with("tasks/4141?task=") => (200, json!({ "state": "Success" }).to_string()),
                p if p == format!("storages/{MAIN}") => (200, json!({ "data": disk.0 }).to_string()),
                p if p == format!("archiveStorages/{LONG}") => (200, json!({ "data": { "id": LONG, "name": "Long", "diskPath": "D:\\Long", "relations": { "parent": { "type": "storages", "id": MAIN } } } }).to_string()),
                p if p == format!("recordingServers/{NORTH}") => (200, json!({ "data": { "id": NORTH, "name": "North" } }).to_string()),
                p if p == format!("cameras/{CAM1}") => (200, json!({ "data": { "id": CAM1, "name": "Gate", "recordingStorage": { "type": "storages", "id": LONG }, "relations": { "parent": { "type": "hardware", "id": NORTH } } } }).to_string()),
                p if p == format!("hardware/{NORTH}") => (200, json!({ "data": { "id": NORTH, "name": "Box", "relations": { "parent": { "type": "recordingServers", "id": NORTH } } } }).to_string()),
                p if p == format!("recordingServers/{NORTH}/storages") => (200, json!({ "array": [disk.0.clone()] }).to_string()),
                p if p.starts_with("storageInformation/") => (200, json!({ "data": { "usedSpace": 2048 } }).to_string()),
                _ => (200, json!({ "array": [] }).to_string()),
            }
        });
        let (app, at) = served("storagetasks", Some(&milestone), true).await;
        let me = [("Cookie", "oxc_session=tok"), ("Content-Type", "application/json")];
        let last = || { let a = app.store.audit_page("", 0, 1).0.remove(0); (a.action, a.detail, a.success) };
        let (moved, coded) = (format!("/api/storages/{MAIN}/move"), format!("/api/storages/{MAIN}/encryption"));
        let post = |path: String, body: Value| async move { ask_json(at, "POST", &path, &me, &body.to_string()).await };

        // The question names what is moved, from where and to where; nothing is sent before the yes.
        let (status, said) = post(moved.clone(), json!({ "diskPath": "E:\\Video" })).await;
        assert!(status == 409 && said["needsConfirm"] == true && said["error"].as_str().unwrap().starts_with("Milestone moves “Main” with its recordings (2.0 GB) from D:\\Main to E:\\Video. "), "{said}");
        for wrong in ["Video", "d:\\main\\", "E:\\..\\x"] {
            assert_eq!(post(moved.clone(), json!({ "diskPath": wrong, "confirm": true })).await.0, 400, "{wrong}");
        }
        assert!(sent.lock().unwrap().is_empty());
        assert_eq!(post(moved.clone(), json!({ "diskPath": "E:\\Video", "confirm": true })).await, (200, json!({ "ok": true })));
        assert_eq!(sent.lock().unwrap().pop().unwrap(), (format!("storages/{MAIN}?task=MoveRecordingStorage"), json!({ "diskPath": "E:\\Video" })));
        assert_eq!(last(), ("Storage moved".into(), "North: Main: D:\\Main -> E:\\Video".into(), true));

        // Encrypted with a question, the passwords nowhere but in what Milestone was sent.
        let encrypt = json!({ "do": "encrypt", "method": "Light", "password": "Disk-Secret-1" });
        assert_eq!(post(coded.clone(), encrypt.clone()).await.0, 409);
        assert_eq!(post(coded.clone(), json!({ "do": "remove", "password": "x", "confirm": true })).await, (409, json!({ "error": "“Main” is not encrypted." })));
        let yes = |mut v: Value| { v["confirm"] = json!(true); v };
        assert_eq!(post(coded.clone(), yes(encrypt)).await.0, 200);
        assert_eq!(sent.lock().unwrap().pop().unwrap().1, json!({ "encryptionMethod": "Light", "password": "Disk-Secret-1" }));
        assert_eq!(last(), ("Storage encrypted".into(), "North: Main: Light".into(), true));
        let (status, said) = post(coded.clone(), json!({ "do": "method", "method": "Strong", "password": "wrong-one", "confirm": true })).await;
        assert!(status == 400 && !said.to_string().contains("wrong-one"), "{said}");
        assert!(!last().2 && last().0 == "Storage encryption changed" && !last().1.contains("wrong-one"), "{:?}", last());
        assert_eq!(post(coded.clone(), json!({ "do": "password", "password": "Disk-Secret-1", "newPassword": "Disk-Secret-2", "confirm": true })).await.0, 200);
        assert_eq!(sent.lock().unwrap().pop().unwrap().1, json!({ "oldPassword": "Disk-Secret-1", "newPassword": "Disk-Secret-2" }));

        // One password is the beginning of the other: nothing of the longer one is left.
        let (_, said) = post(coded.clone(), json!({ "do": "password", "password": "Disk-Secret-1", "newPassword": "Disk-Secret-1 and more", "confirm": true })).await;
        assert!(said["error"].as_str().unwrap().contains("*** is too simple") && !last().1.contains("and more"), "{said} {:?}", last());

        // A task that was stopped ends as "Completed" too: what is read back says that nothing was done.
        disk.lock().unwrap().1 = false;
        let (status, said) = post(coded.clone(), json!({ "do": "remove", "password": "Disk-Secret-2", "confirm": true })).await;
        assert!(status == 409 && said["error"].as_str().unwrap().contains("but still has “Light”"), "{said}");
        assert!(!last().2 && last().0 == "Storage encryption removed");

        // One that takes long is answered as running: the storage and its archives are left alone, and it is not stopped.
        (disk.lock().unwrap().1, disk.lock().unwrap().2) = (true, false);
        assert_eq!(post(moved.clone(), json!({ "diskPath": "F:\\Video", "confirm": true })).await, (200, json!({ "ok": true, "running": true })));
        let before = sent.lock().unwrap().len();
        disk.lock().unwrap().0["name"] = json!("Renamed"); // known by its id, whatever it is called meanwhile
        for (method, path, body) in [("POST", format!("/api/storages/{MAIN}/default"), json!({})), ("PUT", format!("/api/cameras/{CAM1}/storage"), json!({ "to": { "storage": MAIN } })), ("POST", moved.clone(), json!({ "diskPath": "G:\\Video", "confirm": true })), ("POST", coded.clone(), json!({ "do": "remove", "password": "x", "confirm": true })), ("POST", format!("/api/archives/{LONG}/move"), json!({ "diskPath": "G:\\Long", "confirm": true })),
            ("PUT", format!("/api/storages/{MAIN}"), json!({ "name": "Other" })), ("DELETE", format!("/api/storages/{MAIN}"), json!({ "name": "Renamed", "confirm": true }))] {
            let (status, said) = ask_json(at, method, &path, &me, &body.to_string()).await;
            assert_eq!((status, said["error"].as_str().unwrap_or("")), (409, "Milestone is at work on this storage (being moved). Wait until that has ended."), "{method} {path}");
        }
        let (status, said) = ask_json(at, "DELETE", &format!("/api/recorders/{NORTH}"), &me, "{\"name\":\"North\"}").await;
        assert!(status == 409 && said["error"].as_str().unwrap().starts_with("Milestone is at work on a storage of this recording server"), "{said}");
        assert_eq!(ask(at, "POST", "/api/tasks/4141/stop", &me, "").await.0, 409);
        assert_eq!(sent.lock().unwrap().len(), before);
        disk.lock().unwrap().2 = true;
        for _ in 0..100 {
            if last().0 == "Storage moved" && app.store.open_tasks().is_empty() { break; }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert_eq!(last(), ("Storage moved".into(), "North: Main: E:\\Video -> F:\\Video".into(), true));
        assert!(app.store.audit_page("Disk-Secret", 0, 10).1 == 0 && app.store.open_tasks().is_empty());

        // After a restart the timer follows it: not given up after a week while Milestone is at it, read back when it ended.
        let client = app.conn.client().unwrap();
        let left = || {
            app.store.task_opened("4141", "Moving the storage", client.base(), "boss", "North: Main");
            app.store.task_subject("4141", &json!({ "recorder": NORTH, "storage": MAIN, "archive": null, "said": "Being moved", "then": ["diskPath", "H:\\Video"] }).to_string());
        };
        left();
        disk.lock().unwrap().2 = false;
        devadmin::clean_left_tasks(&app.store, &client, chrono::Utc::now() + chrono::Duration::days(9)).await;
        assert_eq!((app.store.open_tasks().len(), post(moved.clone(), json!({ "diskPath": "G:\\Video", "confirm": true })).await.0), (1, 409));
        disk.lock().unwrap().2 = true;
        devadmin::clean_left_tasks(&app.store, &client, chrono::Utc::now()).await;
        assert!(!last().2 && last().0 == "Task ended" && last().1.contains("still has “F:\\Video”"), "{:?}", last());
        left();
        disk.lock().unwrap().0["diskPath"] = json!("H:\\Video");
        devadmin::clean_left_tasks(&app.store, &client, chrono::Utc::now()).await;
        assert!(last().2 && last().1.contains("went well in the end"), "{:?}", last());

        // Two at once: one is taken. One without an answer may run all the same: the storage stays left alone.
        let (one, two) = tokio::join!(post(moved.clone(), json!({ "diskPath": "I:\\Video", "confirm": true })), post(moved.clone(), json!({ "diskPath": "J:\\Video", "confirm": true })));
        let mut both = [one.0, two.0];
        both.sort_unstable();
        assert_eq!(both, [200, 409]);
        assert!(post(moved.clone(), json!({ "diskPath": "L:\\Lost", "confirm": true })).await.0 >= 500);
        // Until Milestone works on no storage any more: then it was never begun, or has ended.
        let busy = || async move { ask_json(at, "GET", &format!("/api/recorders/{NORTH}/busy"), &me, "").await.1["busy"].clone() };
        disk.lock().unwrap().0["others"] = json!(true);
        tokio::time::sleep(Duration::from_millis(2500)).await;
        assert_eq!((post(moved.clone(), json!({ "diskPath": "K:\\Video", "confirm": true })).await.0, busy().await), (409, json!([MAIN])));
        disk.lock().unwrap().0["others"] = json!(false);
        for _ in 0..80 {
            if busy().await == json!([]) { break; }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert_eq!(busy().await, json!([]));

        // Milestone is away when the timer reads back: nothing is said before it answers.
        left();
        (disk.lock().unwrap().0["diskPath"], disk.lock().unwrap().0["away"]) = (json!("H:\\Video"), json!(true));
        let before = last();
        devadmin::clean_left_tasks(&app.store, &client, chrono::Utc::now()).await;
        assert_eq!((last(), app.store.open_tasks().len()), (before, 1));
        disk.lock().unwrap().0["away"] = json!(false);
        for _ in 0..40 {
            devadmin::clean_left_tasks(&app.store, &client, chrono::Utc::now()).await;
            if app.store.open_tasks().is_empty() { break; }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
        assert!(last().2 && last().0 == "Task ended" && last().1.contains("went well in the end"), "{:?}", last());

        // Milestone refuses to say how the task is: left to the timer, which says so once, and the storage is free again.
        disk.lock().unwrap().0["refuses"] = json!(true);
        assert_eq!(post(moved.clone(), json!({ "diskPath": "M:\\Video", "confirm": true })).await.0, 200);
        for minutes in [0, 20, 25] {
            for _ in 0..60 { // until nobody follows it any more
                if app.store.open_tasks().iter().all(|t| !devadmin::followed(&t.id)) { break; }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            devadmin::clean_left_tasks(&app.store, &client, chrono::Utc::now() + chrono::Duration::minutes(minutes)).await;
            assert_eq!(busy().await, if minutes == 0 { json!([MAIN]) } else { json!([]) }, "{minutes}");
        }
        assert!(!last().2 && last().0 == "Task ended" && last().1.contains("stays unknown"), "{:?}", last());
        assert_eq!(app.store.audit_page("stays unknown", 0, 10).1, 1);
    }

    #[tokio::test]
    async fn the_devices_of_a_recording_server_come_with_its_hardware_in_one_request() {
        const REC: &str = "5f1c7a0e-93b4-4f0e-8a51-6f0a2b9d4c33";
        const OTHER: &str = "6f1c7a0e-93b4-4f0e-8a51-6f0a2b9d4c34";
        const STORE: &str = "7f1c7a0e-93b4-4f0e-8a51-6f0a2b9d4c35";
        let asked = Arc::new(Mutex::new(Vec::<String>::new()));
        let a = asked.clone();
        let milestone = stand_in(move |head, _| {
            let line = head.lines().next().unwrap_or("").to_string();
            if line.contains("/connect/token") {
                return (200, TOKEN.into());
            }
            let path = line.split(' ').nth(1).unwrap_or("").trim_start_matches("/api/rest/v1/").to_string();
            a.lock().unwrap().push(path.clone());
            let of = |rec: &str| json!({ "parent": { "type": "recordingServers", "id": rec } });
            let device = |id: &str, name: &str, enabled: bool| json!({ "id": id, "name": name, "enabled": enabled, "failoverSetting": "FullSupport", "recordingStorage": { "type": "storages", "id": STORE.to_uppercase() } });
            match path.as_str() {
                "sites" => (200, json!({ "array": [{ "name": "stand-in", "version": "26.2" }] }).to_string()),
                p if p.starts_with("hardware?disabled&includeChildren=") => (200, json!({ "array": [
                    { "id": "HW-1", "name": "Gate", "enabled": true, "relations": of(&REC.to_uppercase()), "cameras": [device("c1", "Gate left", true), device("c2", "Gate right", false)], "microphones": [device("m1", "Gate sound", true)], "speakers": [], "metadata": [device("d1", "Gate data", true)] },
                    { "id": "hw-2", "name": "Off", "enabled": false, "relations": of(REC), "cameras": [device("c3", "Yard", true)], "microphones": [], "speakers": [device("s1", "Yard horn", false)], "metadata": [] },
                    { "id": "hw-3", "name": "Bare", "enabled": true, "relations": of(REC) },
                    { "id": "hw-4", "name": "Elsewhere", "enabled": true, "relations": of(OTHER), "cameras": [device("c9", "Other", true)], "microphones": [device("m9", "Other sound", true)], "speakers": [], "metadata": [] },
                    { "id": "hw-5", "name": "Nowhere", "enabled": true, "cameras": [device("c8", "Lost", true)] }] }).to_string()),
                p if p.starts_with(&format!("recordingServers/{REC}/storages")) => (200, json!({ "array": [{ "id": STORE, "name": "Main", "isDefault": true }] }).to_string()),
                p if p.starts_with(&format!("recordingServers/{REC}?")) => (200, json!({ "data": { "id": REC, "name": "Recorder North" } }).to_string()),
                _ => (200, json!({ "array": [] }).to_string()),
            }
        });
        let (_app, at) = served("recorder-devices", Some(&milestone), true).await;
        let (status, read) = ask_json(at, "GET", &format!("/api/recorders/{REC}"), &[("Cookie", "oxc_session=tok")], "").await;
        assert_eq!(status, 200, "{read}");
        // By kind, each with its hardware; the disabled ones and those of a disabled hardware too; nothing of another recording server.
        let device = |kind: &str, id: &str, name: &str, enabled: bool, hardware: &str| json!({ "kind": kind, "id": id, "name": name, "enabled": enabled, "hardware": hardware, "failoverSetting": "FullSupport", "storage": STORE });
        assert_eq!(read["devices"], json!([
            device("cameras", "c1", "Gate left", true, "hw-1"), device("cameras", "c2", "Gate right", false, "hw-1"), device("cameras", "c3", "Yard", true, "hw-2"),
            device("microphones", "m1", "Gate sound", true, "hw-1"), device("speakers", "s1", "Yard horn", false, "hw-2"), device("metadata", "d1", "Gate data", true, "hw-1")]));
        assert_eq!(read["storages"][0]["devices"], json!(6));
        // One request for all of them: not a list per kind, and not the hardware of the recording server, which comes without devices.
        let asked = asked.lock().unwrap().clone();
        assert_eq!(asked.iter().filter(|p| p.starts_with("hardware")).collect::<Vec<_>>(), ["hardware?disabled&includeChildren=cameras(id,name,enabled,failoverSetting,recordingStorage),microphones(id,name,enabled,failoverSetting,recordingStorage),speakers(id,name,enabled,failoverSetting,recordingStorage),metadata(id,name,enabled,failoverSetting,recordingStorage)"]);
        assert!(!asked.iter().any(|p| ["cameras?", "microphones?", "speakers?", "metadata?"].iter().any(|list| p.starts_with(list)) || p.contains("/hardware")), "{asked:?}");
    }

    #[tokio::test]
    async fn a_recording_server_is_deleted_only_with_its_name_typed() {
        const REC: &str = "5f1c7a0e-93b4-4f0e-8a51-6f0a2b9d4c33";
        let writes = Arc::new(Mutex::new(Vec::<String>::new()));
        let w = writes.clone();
        let milestone = stand_in(move |head, _| {
            let line = head.lines().next().unwrap_or("").to_string();
            if line.contains("/connect/token") {
                return (200, TOKEN.into());
            }
            let path = line.split(' ').nth(1).unwrap_or("").trim_start_matches("/api/rest/v1/").to_string();
            if !line.starts_with("GET ") {
                w.lock().unwrap().push(format!("{} {path}", line.split(' ').next().unwrap_or("")));
                return (200, json!({ "state": "Success" }).to_string());
            }
            match path.as_str() {
                "sites" => (200, json!({ "array": [{ "name": "stand-in", "version": "26.2" }] }).to_string()),
                p if p == format!("recordingServers/{REC}") => (200, json!({ "data": { "id": REC, "name": "Recorder North" } }).to_string()),
                p if p.starts_with("recordingServers/") => (404, "{}".into()),
                _ => (200, json!({ "array": [] }).to_string()),
            }
        });
        let (app, at) = served("delete-recorder", Some(&milestone), true).await;
        let me = [("Cookie", "oxc_session=tok"), ("Content-Type", "application/json")];
        let path = format!("/api/recorders/{REC}");
        for body in ["", "{}", "{\"name\":\"\"}", "{\"name\":\"recorder north\"}", "{\"name\":\"Recorder\"}", "{\"confirm\":true}"] {
            let (status, said) = ask(at, "DELETE", &path, &me, body).await;
            assert!((400..500).contains(&status), "{body}: {status} {said}");
        }
        assert_eq!(ask(at, "DELETE", "/api/recorders/0d7c3a52-4b1e-4c57-9a35-2f6f3c1f7a10", &me, "{\"name\":\"Recorder North\"}").await.0, 404);
        assert!(writes.lock().unwrap().is_empty(), "{:?}", writes.lock().unwrap());
        assert_eq!(ask(at, "DELETE", &path, &me, "{\"name\":\" Recorder North \"}").await.0, 200);
        assert_eq!(*writes.lock().unwrap(), [format!("DELETE recordingServers/{REC}")]);
        let entry = app.store.audit_page("", 0, 1).0.remove(0);
        assert_eq!((entry.action.as_str(), entry.detail.as_str(), entry.success), ("Recording server deleted", "Recorder North", true));
    }

    #[test]
    fn each_kind_of_device_takes_only_its_own_properties_and_parts() {
        let takes = |kind: &Kind, key: &str, value: Value| item_changes(kind, &json!({ key: value })).is_ok();
        for kind in [&MICROPHONE, &SPEAKER, &METADATA, &INPUT, &OUTPUT] {
            let records = [MICROPHONE.resource, SPEAKER.resource, METADATA.resource].contains(&kind.resource);
            let word = kind.word;
            for (key, value) in [("name", json!("Gate")), ("shortName", json!("G")), ("description", json!("at the gate")), ("enabled", json!(false))] {
                assert!(takes(kind, key, value), "{word}: {key}");
            }
            for (key, value) in [("recordingEnabled", json!(true)), ("prebufferEnabled", json!(true)), ("prebufferSeconds", json!(3)), ("manualRecordingTimeoutEnabled", json!(true)), ("manualRecordingTimeoutMinutes", json!(5))] {
                assert_eq!(takes(kind, key, value), records, "{word}: {key}");
            }
            for (key, value) in [("recordingFramerate", json!(5)), ("prebufferInMemory", json!(true)), ("failoverSetting", json!("Disabled")), ("edgeStorageEnabled", json!(true)), ("recordingStorage", json!("x")), ("channel", json!(1)), ("icon", json!(1)), ("id", json!("x")), ("relations", json!({}))] {
                assert!(!takes(kind, key, value), "{word}: {key}");
            }
            let part = |part: &str| part_changes(kind, part, &json!({ "shortcut": 4 }), None).is_ok();
            assert!(part("settings") && part("hardwareDeviceEvents") && part("clientSettings") == records, "{word}");
            assert!(!["streams", "motionDetections", "privacyProtections", "customProperties", "ptzPresets", "", "settings/x"].into_iter().any(part), "{word}");
        }
        // A camera among the devices: its name and whether it is on, nothing else on this way.
        assert!(takes(&CAMERA_AS_DEVICE, "name", json!("Gate")) && takes(&CAMERA_AS_DEVICE, "enabled", json!(true)) && !takes(&CAMERA_AS_DEVICE, "description", json!("x")));
        assert!(part_changes(&CAMERA_AS_DEVICE, "settings", &json!({ "a": 1 }), None).is_err());
    }

    #[tokio::test]
    async fn the_recordings_of_a_metadata_device_are_for_who_may_play_them() {
        let fake = fake_milestone();
        let (_, at) = served("metadata-rights", Some(&fake.base), true).await;
        let (_, _, cookie, _) = log_in(at, "sub", "pw", false).await;
        let me = [("Cookie", cookie.as_str())];
        let get = |id: &str, what: &str| { let path = format!("/api/devices/metadata/{id}/{what}"); async move { ask(at, "GET", &path, &me, "").await } };
        // Read alone is not enough; with Playback the packets are asked for (no recording server here), the line not yet.
        for (id, what, status, word) in [(CAM2, "packets", 403, "play the recordings"), (CAM2, "recorded", 403, "look up"), (CAM1, "packets?before=5", 502, ""), (CAM1, "recorded", 403, "look up"), ("x", "packets", 404, ""), (CAM1, "packets?hours=x", 400, "")] {
            let (got, said) = get(id, what).await;
            assert!(got == status && said.contains(word), "{id} {what}: {got} {said}");
        }
    }

    #[tokio::test]
    async fn a_microphone_has_a_page_and_is_changed_with_one_entry_that_says_its_kind() {
        const MIC: &str = "0d7c3a52-4b1e-4c57-9a35-2f6f3c1f7a10";
        const BOX: &str = "5f1c7a0e-93b4-4f0e-8a51-6f0a2b9d4c33";
        let sent = Arc::new(Mutex::new(Vec::<(String, Value)>::new()));
        let kept = sent.clone();
        let milestone = stand_in(move |head, body| {
            let line = head.lines().next().unwrap_or("").to_string();
            if line.contains("/connect/token") {
                return (200, TOKEN.into());
            }
            let path = line.split(' ').nth(1).unwrap_or("").trim_start_matches("/api/rest/v1/").to_string();
            if !line.starts_with("GET ") {
                kept.lock().unwrap().push((format!("{} {path}", line.split(' ').next().unwrap_or("")), serde_json::from_str(body).unwrap_or_default()));
                return (200, "{}".into());
            }
            let mic = json!({ "id": MIC, "name": "Gate", "shortName": "", "enabled": true, "recordingStorage": { "type": "storages", "id": BOX }, "relations": { "parent": { "type": "hardware", "id": BOX } } });
            match path.as_str() {
                "sites" => (200, json!({ "array": [{ "name": "stand-in", "version": "26.2" }] }).to_string()),
                p if p == format!("microphones/{MIC}?definitions") => (200, json!({ "data": mic, "definitions": { "name": { "canSet": true, "valueType": "string" } } }).to_string()),
                p if p == format!("microphones/{MIC}") => (200, json!({ "data": mic }).to_string()),
                p if p == format!("hardware/{BOX}") => (200, json!({ "data": { "id": BOX, "name": "Encoder", "password": "pw-of-the-encoder", "relations": { "parent": { "type": "recordingServers", "id": CAM2 } } } }).to_string()),
                p if p == format!("recordingServers/{CAM2}") => (200, json!({ "data": { "id": CAM2, "name": "Rec", "description": "x" } }).to_string()),
                p if p == format!("storages/{BOX}") => (200, json!({ "data": { "id": BOX, "name": "Main" } }).to_string()),
                p if p == format!("cameras/{CAM1}") => (200, json!({ "data": { "id": CAM1, "name": "Yard", "enabled": true } }).to_string()),
                p if p.starts_with(&format!("microphones/{MIC}/settings")) => (200, json!({ "array": [{ "generalSettings": { "audioSource": "Mic" } }] }).to_string()),
                p if p.starts_with(&format!("microphones/{MIC}/clientSettings")) => (200, json!({ "array": [{ "shortcut": null, "related": [{ "type": "cameras", "id": CAM1 }] }] }).to_string()),
                _ => (404, String::new()),
            }
        });
        let (app, at) = served("device-page", Some(&milestone), true).await;
        let me = [("Cookie", "oxc_session=tok"), ("Content-Type", "application/json")];
        let (status, said) = ask(at, "GET", &format!("/api/devices/microphones/{MIC}"), &me, "").await;
        let page: Value = serde_json::from_str(&said).unwrap();
        assert_eq!((status, &page["device"]["name"], &page["hardware"]["name"], &page["recorder"], &page["storage"]["name"]), (200, &json!("Gate"), &json!("Encoder"), &json!({ "id": CAM2, "name": "Rec" }), &json!("Main")));
        assert_eq!((&page["cameras"], &page["hardwareDeviceEvents"]), (&json!([{ "id": CAM1, "name": "Yard", "enabled": true }]), &Value::Null));
        assert!(page["definitions"]["device"]["name"]["canSet"] == true && page["settings"][0]["generalSettings"]["audioSource"] == "Mic" && !said.contains("pw-of-the-encoder"), "{said}");
        // A camera has a page of its own, and what is no kind of device or no id has none.
        for path in [format!("/api/devices/cameras/{MIC}"), format!("/api/devices/roles/{MIC}"), "/api/devices/microphones/x".into(), format!("/api/devices/microphones/{CAM2}")] {
            assert_eq!(ask(at, "GET", &path, &me, "").await.0, 404, "{path}");
        }
        let before = app.conn.changes();
        let (status, said) = ask(at, "PUT", &format!("/api/devices/microphones/{MIC}"), &me, &json!({ "name": "Door", "prebufferSeconds": 5 }).to_string()).await;
        assert_eq!((status, serde_json::from_str::<Value>(&said).unwrap()["name"].clone()), (200, json!("Door")));
        assert!(app.conn.changes() > before, "what was kept of the devices is read again");
        assert_eq!(ask(at, "PUT", &format!("/api/devices/microphones/{MIC}/settings"), &me, &json!({ "generalSettings": { "audioSource": "Line" } }).to_string()).await.0, 200);
        assert_eq!(*sent.lock().unwrap(), [(format!("PATCH microphones/{MIC}"), json!({ "name": "Door", "prebufferSeconds": 5 })), (format!("PATCH microphones/{MIC}/settings/{MIC}"), json!({ "generalSettings": { "audioSource": "Line" } }))]);
        let entries: Vec<(String, String)> = app.store.audit_page("Device changed", 0, 10).0.into_iter().map(|a| (a.action, a.detail)).collect();
        assert_eq!(entries, [("Device changed".to_string(), "Gate (microphone), settings: generalSettings.audioSource: \"Mic\" -> \"Line\"".to_string()), ("Device changed".to_string(), "Gate (microphone): name: \"Gate\" -> \"Door\", prebufferSeconds: null -> 5".to_string())]);
        // What is not in the list of its kind, the related cameras and a part it does not have are refused before anything is sent.
        for (path, body) in [("", json!({ "recordingStorage": "x" })), ("/clientSettings", json!({ "related": [] })), ("/streams", json!({ "a": 1 })), ("/customProperties", json!({ "a": 1 }))] {
            assert_eq!(ask(at, "PUT", &format!("/api/devices/microphones/{MIC}{path}"), &me, &body.to_string()).await.0, 400, "{path}");
        }
        assert_eq!((sent.lock().unwrap().len(), app.store.audit_page("Device changed", 0, 10).1), (2, 2));
    }

    /// Milestone with three outputs (the second disabled, the third not to be switched by this user), which
    /// answers a switch with `answer`. Gives its address and what was sent that changes something.
    #[allow(clippy::type_complexity)]
    fn output_milestone(admin: bool, namespace: Value, answer: (u16, Value)) -> (String, Arc<Mutex<Vec<(String, Value)>>>) {
        let sent = Arc::new(Mutex::new(Vec::<(String, Value)>::new()));
        let kept = sent.clone();
        let base = stand_in(move |head, body| {
            let line = head.lines().next().unwrap_or("").to_string();
            if line.contains("/connect/token") {
                return (200, TOKEN.into());
            }
            let path = line.split(' ').nth(1).unwrap_or("").trim_start_matches("/api/rest/v1/").to_string();
            if line.starts_with("POST ") {
                kept.lock().unwrap().push((path, serde_json::from_str(body).unwrap_or(Value::Null)));
                return (answer.0, answer.1.to_string());
            }
            let output = |id: &str, name: &str, on: bool| (200, json!({ "data": { "id": id, "name": name, "enabled": on } }).to_string());
            match path.as_str() {
                "sites" => (200, json!({ "array": [{ "name": "stand-in", "version": "26.2" }] }).to_string()),
                "securitynamespaces" => (200, json!({ "array": [namespace] }).to_string()),
                "effectivePermissions/ns-out" if admin => (200, json!({ "data": { "isAdministrator": true, "objectPermissions": [] } }).to_string()),
                "effectivePermissions/ns-out" => (200, json!({ "data": { "isAdministrator": false, "objectPermissions": [{ "id": CAM1.to_uppercase(), "mask": 5 }, { "id": CAM2, "mask": 5 }, { "id": OUT3, "mask": 3 }] } }).to_string()),
                p if p == format!("outputs/{CAM1}") => output(CAM1, "Gate relay", true),
                p if p == format!("outputs/{CAM2}") => output(CAM2, "Siren", false),
                p if p == format!("outputs/{OUT3}") => output(OUT3, "Door", true),
                _ => (404, String::new()),
            }
        });
        (base, sent)
    }
    const OUT3: &str = "7a1d0c5e-2b34-4c6f-8e19-5d2f4b6a8c01";

    #[tokio::test]
    async fn an_output_is_switched_once_by_who_may_and_every_press_is_an_entry() {
        let rights = json!({ "id": "ns-out", "resourceType": "outputs", "securityActions": [{ "name": "GENERIC_READ", "securityMask": 1 }, { "name": "GENERIC_WRITE", "securityMask": 2 }, { "name": "ACTIVATE", "securityMask": 4 }] });
        let no_right_named = json!({ "id": "ns-out", "resourceType": "outputs", "securityActions": [{ "name": "GENERIC_READ", "securityMask": 1 }] });
        let done = (200, json!({ "result": { "state": "Success" } }));
        let me = [("Cookie", "oxc_session=tok"), ("Content-Type", "application/json")];
        let press = |what: &str| json!({ "do": what }).to_string();
        let way = |id: &str| format!("/api/devices/outputs/{id}/switch");

        let (milestone, sent) = output_milestone(false, rights.clone(), done.clone());
        let (app, at) = served("output-switch", Some(&milestone), false).await;
        let entries = || app.store.audit_page("Output ", 0, 20).0.into_iter().map(|a| (a.action, a.detail, a.success)).collect::<Vec<_>>();
        for (what, task, action) in [("activate", "Activate", "Output activated"), ("deactivate", "Deactivate", "Output deactivated"), ("trigger", "Trigger", "Output triggered")] {
            assert_eq!(ask(at, "POST", &way(CAM1), &me, &press(what)).await.0, 200, "{what}");
            assert_eq!(sent.lock().unwrap().last(), Some(&(format!("outputs/{CAM1}?task={task}"), json!({}))));
            assert_eq!(entries()[0], (action.to_string(), "Gate relay".to_string(), true));
        }
        // Disabled, not allowed, gone, no such word, no output: nothing goes out.
        for (id, what, status) in [(CAM2, "activate", 409), (OUT3, "activate", 403), ("7a1d0c5e-2b34-4c6f-8e19-5d2f4b6a8c99", "activate", 404), (CAM1, "TruncateStorage", 400), (CAM1, "", 400), ("x", "activate", 404)] {
            let (got, said) = ask(at, "POST", &way(id), &me, &press(what)).await;
            assert_eq!(got, status, "{id} {what}: {said}");
        }
        assert_eq!(sent.lock().unwrap().len(), 3);
        assert_eq!(entries()[..2], [("Output activated".to_string(), "Door (Milestone does not allow you to switch this output)".to_string(), false), ("Output activated".to_string(), "Siren (This output is disabled)".to_string(), false)]);
        assert_eq!(entries().len(), 5);

        // An administrator has an empty list and may. Who may is not told: nothing goes out.
        let (milestone, sent) = output_milestone(true, rights.clone(), done.clone());
        let (_app, at) = served("output-switch-admin", Some(&milestone), true).await;
        assert_eq!((ask(at, "POST", &way(OUT3), &me, &press("trigger")).await.0, sent.lock().unwrap().len()), (200, 1));
        let (milestone, sent) = output_milestone(true, no_right_named, done);
        let (_app, at) = served("output-switch-unknown", Some(&milestone), true).await;
        assert_eq!((ask(at, "POST", &way(CAM1), &me, &press("trigger")).await.0, sent.lock().unwrap().len()), (502, 0));

        // Milestone in trouble: sent once, and the answer says that it is not known.
        let (milestone, sent) = output_milestone(true, rights, (504, json!({})));
        let (app, at) = served("output-switch-late", Some(&milestone), true).await;
        let (status, said) = ask(at, "POST", &way(CAM1), &me, &press("activate")).await;
        assert!(status == 504 && said.contains("did not say whether the output was activated"), "{status} {said}");
        let last = app.store.audit_page("Output ", 0, 20).0;
        assert_eq!((sent.lock().unwrap().len(), last.len(), last[0].success), (1, 1, false));
    }

    /// Milestone with three cameras that the user may read ("Gate": edge storage on and the right to retrieve;
    /// "Yard": no right; `OUT3` "Door": the right, but the camera is disabled). The retrieval task is
    /// answered with `answer`, its record (`tasks/77`) with `ended`. Gives its address, the POSTs that change
    /// something and the clean-ups of task records.
    #[allow(clippy::type_complexity)]
    fn edge_milestone(answer: (u16, Value), ended: Value) -> (String, Arc<Mutex<Vec<(String, Value)>>>, Arc<Mutex<Vec<String>>>) {
        let (sent, cleaned) = (Arc::new(Mutex::new(Vec::<(String, Value)>::new())), Arc::new(Mutex::new(Vec::<String>::new())));
        let (kept, wiped) = (sent.clone(), cleaned.clone());
        let base = stand_in(move |head, body| {
            let line = head.lines().next().unwrap_or("").to_string();
            if line.contains("/connect/token") {
                return (200, TOKEN.into());
            }
            let path = line.split(' ').nth(1).unwrap_or("").trim_start_matches("/api/rest/v1/").to_string();
            if line.starts_with("POST ") && path.contains("task=TaskCleanup") {
                wiped.lock().unwrap().push(path);
                return (200, json!({ "result": { "state": "Success" } }).to_string());
            }
            if line.starts_with("POST ") {
                kept.lock().unwrap().push((path, serde_json::from_str(body).unwrap_or(Value::Null)));
                return (answer.0, answer.1.to_string());
            }
            let camera = |id: &str, name: &str, enabled: bool| (200, json!({ "data": { "id": id, "name": name, "enabled": enabled, "edgeStorageEnabled": false } }).to_string());
            match path.as_str() {
                "sites" => (200, json!({ "array": [{ "name": "stand-in", "version": "26.2" }] }).to_string()),
                "securitynamespaces" => (200, json!({ "array": [{ "id": "ns-cam", "resourceType": "cameras", "securityActions": [{ "name": "GENERIC_READ", "securityMask": 1 }, { "name": "READ_REMOTE_RECORDINGS", "securityMask": 64 }] }] }).to_string()),
                p if p.starts_with("effectivePermissions/") && !p.contains("ns-cam") => (200, json!({ "data": { "isAdministrator": false, "objectPermissions": [] } }).to_string()),
                "effectivePermissions/ns-cam" => (200, json!({ "data": { "isAdministrator": false, "objectPermissions": [{ "id": CAM1.to_uppercase(), "mask": 65 }, { "id": CAM2, "mask": 1 }, { "id": OUT3, "mask": 65 }] } }).to_string()),
                p if p == format!("cameras/{CAM1}") => camera(CAM1, "Gate", true),
                p if p == format!("cameras/{CAM2}") => camera(CAM2, "Yard", true),
                p if p == format!("cameras/{OUT3}") => camera(OUT3, "Door", false),
                "tasks/77" => (200, json!({ "data": ended.clone() }).to_string()),
                _ => (404, String::new()),
            }
        });
        (base, sent, cleaned)
    }

    /// Waits up to five seconds for the entries of `action` in Activity to reach `count`.
    async fn entries_come(app: &App, action: &str, count: usize) -> Vec<(String, bool)> {
        for _ in 0..50 {
            let found = app.store.audit_page(action, 0, 50).0;
            if found.len() >= count {
                return found.into_iter().map(|a| (a.detail, a.success)).collect();
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        app.store.audit_page(action, 0, 50).0.into_iter().map(|a| (a.detail, a.success)).collect()
    }

    #[tokio::test]
    async fn recordings_are_retrieved_from_a_camera_once_by_who_may_and_its_end_is_an_entry() {
        let started = (200, json!({ "result": { "state": "Idle", "path": { "type": "tasks", "id": "77" } } }));
        let (milestone, sent, cleaned) = edge_milestone(started, json!({ "state": "Success", "progress": 100 }));
        let (app, at) = served("edge-retrieve", Some(&milestone), false).await;
        sign_in(&app, "anna", "anna", false, &milestone);
        let me = [("Cookie", "oxc_session=anna"), ("Content-Type", "application/json")];
        let way = |id: &str| format!("/api/cameras/{id}/retrieve");
        let now = Utc::now().timestamp_millis();
        let (from, to) = (now - 120_000, now - 60_000);
        let span = json!({ "from": from, "to": to }).to_string();
        let words = |name: &str| format!("{name}: {} to {}", crate::models::moment(from), crate::models::moment(to));
        let action = "Recordings retrieved from the camera";

        // Who may is told so; a camera without the right, without edge storage, or not to be seen may not.
        for (id, may) in [(CAM1, true), (CAM2, false), (OUT3, false)] {
            let (status, said) = ask(at, "GET", &way(id), &me, "").await;
            assert_eq!((status, serde_json::from_str::<Value>(&said).unwrap()["may"].clone()), (200, json!(may)), "{id}");
        }
        assert_eq!(ask(at, "GET", &way("cccccccc-0000-4000-8000-000000000009"), &me, "").await.0, 404);

        // Refused before anything is sent: no right, a disabled camera (each an entry), no such camera, a span that is none (none).
        assert_eq!(ask(at, "POST", &way(CAM2), &me, &span).await.0, 403);
        assert_eq!(ask(at, "POST", &way(OUT3), &me, &span).await.0, 409);
        assert_eq!(ask(at, "POST", &way("cccccccc-0000-4000-8000-000000000009"), &me, &span).await.0, 404);
        for body in [json!({ "from": to, "to": from }), json!({ "from": now - 90_000_000, "to": now - 60_000 }), json!({ "from": now, "to": now + 120_000 }), json!({ "from": from, "to": to, "identifier": "x" })] {
            let status = ask(at, "POST", &way(CAM1), &me, &body.to_string()).await.0;
            assert!(status == 400 || status == 422, "{body}: {status}");
        }
        assert!(sent.lock().unwrap().is_empty());
        assert_eq!(entries_come(&app, action, 2).await, [(format!("{} (This camera is disabled)", words("Door")), false), (format!("{} (Milestone does not allow you to retrieve the recordings of this camera)", words("Yard")), false)]);

        // Started once with the body Milestone names; the route answers at once, the end is told when the task ended.
        let (status, said) = ask(at, "POST", &way(CAM1), &me, &span).await;
        assert_eq!((status, serde_json::from_str::<Value>(&said).unwrap()["done"].clone()), (200, json!(false)), "{said}");
        // A GUID of its own as the identifier: Milestone refuses an empty one.
        let posted = sent.lock().unwrap().clone();
        assert_eq!(posted.len(), 1);
        assert!(uuid::Uuid::parse_str(posted[0].1["identifier"].as_str().unwrap_or("")).is_ok(), "{posted:?}");
        let mut body = posted[0].1.clone();
        body["identifier"] = json!("");
        assert_eq!((posted[0].0.clone(), body), (format!("cameras/{CAM1}?task=RetrieveEdgeStorage"), json!({ "startTime": edge_stamp(from), "endTime": edge_stamp(to), "identifier": "", "relatedTasks": [] })));
        assert_eq!(entries_come(&app, action, 3).await[0], (words("Gate"), true));
        assert_eq!(*cleaned.lock().unwrap(), ["tasks/77?task=TaskCleanup"]);
        assert!(app.store.open_tasks().is_empty());
        assert_eq!(sent.lock().unwrap().len(), 1);

        // Several cameras in one request: a task each, in their order; one refused does not keep the others back.
        let several = |also: Value| json!({ "from": from, "to": to, "also": also }).to_string();
        assert_eq!(ask(at, "POST", &way(CAM1), &me, &several(json!([CAM2, CAM1]))).await.0, 400, "a camera twice");
        assert_eq!(ask(at, "POST", &way(CAM1), &me, &several(json!(["no camera"]))).await.0, 400);
        assert_eq!(sent.lock().unwrap().len(), 1);
        let (status, said) = ask(at, "POST", &way(CAM2), &me, &several(json!([CAM1, OUT3]))).await;
        let said: Value = serde_json::from_str(&said).unwrap();
        assert_eq!(status, 200, "{said}");
        assert_eq!(said["cameras"].as_array().unwrap().iter().map(|c| (c["id"].as_str().unwrap().to_string(), c["ok"] == true)).collect::<Vec<_>>(), [(CAM2.to_lowercase(), false), (CAM1.to_lowercase(), true), (OUT3.to_lowercase(), false)]);
        assert_eq!((said["ok"].clone(), said["cameras"][0]["said"].clone()), (json!(false), json!("Milestone does not allow you to retrieve the recordings of this camera.")));
        assert_eq!(sent.lock().unwrap().iter().map(|(path, _)| path.clone()).collect::<Vec<_>>(), vec![format!("cameras/{CAM1}?task=RetrieveEdgeStorage"); 2]);
    }

    #[tokio::test]
    async fn nothing_is_retrieved_from_a_camera_that_is_offline() {
        use crate::recorders::tests::{DEVICE_STATUS_REPLY, LOGIN_REPLY};
        // The cameras of the reply: the first runs, the second has no connection. The third is left out of it, as a camera that is not run.
        let [on, off, left_out] = ["33333333-0000-4000-8000-000000000001", "33333333-0000-4000-8000-000000000002", "33333333-0000-4000-8000-000000000003"];
        let sent = Arc::new(Mutex::new(Vec::<String>::new()));
        let answers = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let own = Arc::new(Mutex::new(String::new()));
        let (kept, up, me) = (sent.clone(), answers.clone(), own.clone());
        let milestone = stand_in(move |head, _| {
            let line = head.lines().next().unwrap_or("").to_string();
            let path = line.split(' ').nth(1).unwrap_or("").to_string();
            if path.contains("/connect/token") {
                return (200, TOKEN.into());
            }
            if path.to_lowercase().contains("servercommandserviceoauth.svc") {
                return (200, LOGIN_REPLY.into());
            }
            if path.contains("RecorderStatusService2.asmx") {
                return if up.load(std::sync::atomic::Ordering::SeqCst) { (200, DEVICE_STATUS_REPLY.into()) } else { (503, String::new()) };
            }
            let rest = path.trim_start_matches("/api/rest/v1/").to_string();
            if line.starts_with("POST ") {
                kept.lock().unwrap().push(rest);
                return (200, json!({ "result": { "state": "Success" } }).to_string());
            }
            let camera = |id: &str| json!({ "id": id, "name": format!("Camera {}", &id[35..]), "enabled": true, "relations": { "parent": { "type": "hardware", "id": "hw" } } });
            match rest.as_str() {
                "sites" => (200, json!({ "array": [{ "name": "stand-in", "version": "26.2" }] }).to_string()),
                "recordingServers" => (200, json!({ "array": [{ "id": "rec", "name": "Rec one", "enabled": true, "hostName": "ignored", "webServerUri": format!("{}/", me.lock().unwrap()), "activeWebServerUri": "" }] }).to_string()),
                "hardware?disabled" => (200, json!({ "array": [{ "id": "hw", "name": "Door", "enabled": true, "relations": { "parent": { "type": "recordingServers", "id": "rec" } } }] }).to_string()),
                "cameras?disabled" => (200, json!({ "array": Value::from([on, off, left_out].map(camera).to_vec()) }).to_string()),
                p => match [on, off, left_out].into_iter().find(|id| p == format!("cameras/{id}")) {
                    Some(id) => (200, json!({ "data": camera(id) }).to_string()),
                    None => (404, String::new()),
                },
            }
        });
        *own.lock().unwrap() = milestone.clone();
        let (app, at) = served("edge-offline", Some(&milestone), true).await;
        sign_in(&app, "edge-offline", "edge-offline-user", true, &milestone);
        let who = [("Cookie", "oxc_session=edge-offline"), ("Content-Type", "application/json")];
        let way = |id: &str| format!("/api/cameras/{id}/retrieve");
        let now = Utc::now().timestamp_millis();
        let body = |also: Value| json!({ "from": now - 120_000, "to": now - 60_000, "also": also }).to_string();

        for id in [off, left_out] {
            let (status, said) = ask(at, "POST", &way(id), &who, &body(json!([]))).await;
            assert!(status == 409 && said.contains("This camera is offline."), "{id}: {status} {said}");
        }
        assert!(sent.lock().unwrap().is_empty(), "no task for a camera that is offline");
        let entries = entries_come(&app, "Recordings retrieved from the camera", 2).await;
        assert!(entries.len() == 2 && entries.iter().all(|(detail, ok)| !ok && detail.ends_with("(This camera is offline)")), "{entries:?}");

        // Together with one that runs: that one alone gets its task.
        let (status, said) = ask(at, "POST", &way(off), &who, &body(json!([on]))).await;
        let said: Value = serde_json::from_str(&said).unwrap();
        assert_eq!((status, &said["cameras"][0]["said"], &said["cameras"][1]["ok"]), (200, &json!("This camera is offline."), &json!(true)), "{said}");
        assert_eq!(*sent.lock().unwrap(), [format!("cameras/{on}?task=RetrieveEdgeStorage")]);

        // The recording server does not say how the camera is: not known is no refusal, Milestone decides.
        answers.store(false, std::sync::atomic::Ordering::SeqCst);
        tokio::time::sleep(Duration::from_millis(2100)).await;
        assert_eq!(ask(at, "POST", &way(off), &who, &body(json!([]))).await.0, 200);
        assert_eq!(sent.lock().unwrap().len(), 2);
    }

    fn edge_stamp(ms: i64) -> String {
        chrono::DateTime::<Utc>::from_timestamp_millis(ms).unwrap().format("%Y-%m-%dT%H:%M:%S%.3fZ").to_string()
    }

    #[tokio::test]
    async fn a_retrieval_that_fails_is_an_entry_with_why_and_is_never_sent_again() {
        let now = Utc::now().timestamp_millis();
        let span = json!({ "from": now - 120_000, "to": now - 60_000 }).to_string();
        let me = [("Cookie", "oxc_session=tok"), ("Content-Type", "application/json")];
        let way = format!("/api/cameras/{CAM1}/retrieve");
        let action = "Recordings retrieved from the camera";

        // No answer: sent once, and not known whether it got through.
        let (milestone, sent, _) = edge_milestone((504, json!({})), json!({}));
        let (app, at) = served("edge-late", Some(&milestone), true).await;
        let (status, said) = ask(at, "POST", &way, &me, &span).await;
        assert!(status == 504 && said.contains("did not say whether it retrieves"), "{status} {said}");
        let entry = entries_come(&app, action, 1).await;
        assert_eq!((sent.lock().unwrap().len(), entry[0].1), (1, false));

        // Answered at once without a task record, with a failure: said at once.
        let (milestone, sent, _) = edge_milestone((200, json!({ "result": { "state": "Error", "errorText": "The camera has no recordings there" } })), json!({}));
        let (app, at) = served("edge-at-once", Some(&milestone), true).await;
        let (status, said) = ask(at, "POST", &way, &me, &span).await;
        assert!(status == 400 && said.contains("The camera has no recordings there"), "{status} {said}");
        assert_eq!(sent.lock().unwrap().len(), 1);
        assert!(entries_come(&app, action, 1).await[0].0.ends_with("(Retrieving the recordings failed: The camera has no recordings there)"));

        // A task that ends in an error: its entry says why, written when it ended.
        let (milestone, sent, cleaned) = edge_milestone((200, json!({ "result": { "state": "Idle", "path": { "type": "tasks", "id": "77" } } })), json!({ "state": "Error", "errorText": "The camera did not answer" }));
        let (app, at) = served("edge-error", Some(&milestone), true).await;
        assert_eq!(ask(at, "POST", &way, &me, &span).await.0, 200);
        let entry = entries_come(&app, action, 1).await;
        assert!(entry.len() == 1 && !entry[0].1 && entry[0].0.ends_with("(Retrieving the recordings failed: The camera did not answer)"), "{entry:?}");
        assert_eq!((sent.lock().unwrap().len(), cleaned.lock().unwrap().len()), (1, 1));
    }

    #[tokio::test]
    async fn one_user_retrieves_from_at_most_32_cameras_a_minute_and_each_camera_counts() {
        let (milestone, sent, _) = edge_milestone((200, json!({ "result": { "state": "Success" } })), json!({}));
        let (app, at) = served("edge-limit", Some(&milestone), true).await;
        let now = Utc::now().timestamp_millis();
        // A request of 16 cameras: the one of the address and 15 others (gone at the stand-in, but each one asked for).
        let also: Vec<String> = (1..16).map(|n| format!("dddddddd-0000-4000-8000-{n:012}")).collect();
        let sixteen = json!({ "from": now - 120_000, "to": now - 60_000, "also": also }).to_string();
        let one = json!({ "from": now - 120_000, "to": now - 60_000 }).to_string();
        // A user of its own: the counts are kept for the whole run.
        sign_in(&app, "edge-limit", "edge-limit-user", true, &milestone);
        let me = [("Cookie", "oxc_session=edge-limit"), ("Content-Type", "application/json")];
        for _ in 0..2 {
            assert_eq!(ask(at, "POST", &format!("/api/cameras/{CAM1}/retrieve"), &me, &sixteen).await.0, 200);
        }
        // 32 cameras in two requests: a third, of one camera, passes the limit and starts nothing.
        assert_eq!(ask(at, "POST", &format!("/api/cameras/{CAM1}/retrieve"), &me, &one).await.0, 429);
        assert_eq!(sent.lock().unwrap().len(), 2);
        // Refused whole and counted for nothing: a request that does not fit starts none of its cameras.
        let (user, what) = ("edge-limit-whole", "retrievals from cameras");
        assert!(not_too_often_by(user, what, 32, 20).is_ok());
        assert_eq!(not_too_often_by(user, what, 32, 13).unwrap_err().0, StatusCode::TOO_MANY_REQUESTS);
        assert!(not_too_often_by(user, what, 32, 12).is_ok());
    }

    /// A storage ("Main", 1 day) whose archives are kept as 2026 R2 keeps them: a POST ignores the
    /// schedule, and with `deaf` a PATCH of it too. Answers its address, the archives and the writes.
    #[allow(clippy::type_complexity)]
    fn archive_milestone(deaf: bool) -> (String, Arc<Mutex<Vec<Value>>>, Arc<Mutex<Vec<String>>>) {
        let (list, writes) = (Arc::new(Mutex::new(Vec::<Value>::new())), Arc::new(Mutex::new(vec![])));
        let (l, w) = (list.clone(), writes.clone());
        let base = stand_in(move |head, body| {
            let line = head.lines().next().unwrap_or("").to_string();
            if line.contains("/connect/token") {
                return (200, TOKEN.into());
            }
            let (method, path) = (line.split(' ').next().unwrap_or(""), line.split(' ').nth(1).unwrap_or("").trim_start_matches("/api/rest/v1/").to_string());
            let sent: Value = serde_json::from_str(body).unwrap_or(Value::Null);
            let mut list = l.lock().unwrap();
            if method != "GET" {
                w.lock().unwrap().push(format!("{method} {path}"));
            }
            let last = path.rsplit('/').next().unwrap_or("").to_string();
            let at = list.iter().position(|a| a["id"] == last.as_str());
            let ok = |v: Value| (200, v.to_string());
            match (method, path.as_str()) {
                ("GET", "sites") => ok(json!({ "array": [{ "name": "stand-in", "version": "26.2" }] })),
                ("GET", p) if p == format!("storages/{ARCHIVED}") => ok(json!({ "data": { "id": ARCHIVED, "name": "Main", "diskPath": "D:\\Main", "maxSize": 1024, "retainMinutes": 1440, "isDefault": false, "relations": { "parent": { "type": "recordingServers", "id": ARCHIVED } } } })),
                ("GET", p) if p == format!("storages/{ARCHIVED}/archiveStorages") => ok(json!({ "array": *list })),
                ("POST", p) if p == format!("storages/{ARCHIVED}/archiveStorages") => {
                    let mut new = sent;
                    new["id"] = json!(format!("{:08}-0000-4000-8000-000000000000", list.len() + 1));
                    new["archiveSchedule"] = json!({ "frequencyType": "Daily", "frequencyInterval": 1, "frequencySubDayType": "Once", "frequencySubDayInterval": 0, "activeStartTimeOfDay": 0, "activeEndTimeOfDay": 86399 });
                    new["relations"] = json!({ "parent": { "type": "storages", "id": ARCHIVED } });
                    list.push(new.clone());
                    ok(json!({ "result": { "id": new["id"], "state": "Success", "path": { "type": "archiveStorages", "id": new["id"] } } }))
                }
                ("GET", p) if p.starts_with("archiveStorageInformation/") => ok(json!({ "data": { "anyTablesWithData": "ContainsData", "usedSpace": 2048 } })),
                ("GET", p) if p.starts_with("archiveStorages/") && at.is_some() => ok(json!({ "data": list[at.unwrap()] })),
                ("PATCH", p) if p.starts_with("archiveStorages/") && at.is_some() => {
                    for (k, v) in sent.as_object().unwrap().iter().filter(|(k, _)| !deaf || *k != "archiveSchedule") {
                        list[at.unwrap()][k] = v.clone();
                    }
                    ok(json!({ "data": list[at.unwrap()] }))
                }
                ("DELETE", p) if p.starts_with(&format!("storages/{ARCHIVED}/archiveStorages/")) && at.is_some() => {
                    list.remove(at.unwrap());
                    ok(json!({ "state": "Success" }))
                }
                ("DELETE", _) => ok(json!({ "state": "Success" })),
                _ => ok(json!({ "array": [] })),
            }
        });
        (base, list, writes)
    }
    const ARCHIVED: &str = "5f1c7a0e-93b4-4f0e-8a51-6f0a2b9d4c33";

    #[tokio::test]
    async fn an_archive_is_made_with_its_schedule_and_changed_and_deleted_only_after_what_it_costs_was_agreed_to() {
        let (milestone, list, writes) = archive_milestone(false);
        let (app, at) = served("archives", Some(&milestone), true).await;
        let me = [("Cookie", "oxc_session=tok"), ("Content-Type", "application/json")];
        let last = |app: &App| { let a = app.store.audit_page("", 0, 1).0.remove(0); (a.action, a.detail, a.success) };
        let new = |name: &str, keep: u64, more: Value| {
            let mut body = json!({ "name": name, "diskPath": "D:\\Archive", "maxSize": 4096, "retainMinutes": keep, "schedule": { "every": 4, "from": 0, "to": 86399 } });
            body.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            body.to_string()
        };
        let add = format!("/api/storages/{ARCHIVED}/archives");
        // Not longer than the storage: told with its name, nothing sent.
        assert_eq!(ask(at, "POST", &add, &me, &new("Week", 1440, json!({}))).await, (400, "The retention time must be longer than that of “Main” (24 hours).".into()));
        assert!(writes.lock().unwrap().is_empty());
        assert_eq!(ask(at, "POST", &add, &me, &new("Week", 10080, json!({}))).await.0, 200);
        assert_eq!(list.lock().unwrap()[0]["archiveSchedule"], json!({ "frequencyType": "Daily", "frequencyInterval": 1, "frequencyRecurrenceFactor": 1, "frequencyRelativeInterval": "First", "frequencySubDayType": "Hour", "frequencySubDayInterval": 4, "activeStartTimeOfDay": 0, "activeEndTimeOfDay": 86399 }), "the POST alone leaves Milestone's own");
        assert_eq!(last(&app), ("Archive added".into(), "Main / Week at D:\\Archive, up to 4.0 GB, keeps 7 days, every 4 hours from 00:00 to 23:59".into(), true));
        assert_eq!(ask(at, "POST", &add, &me, &new("Other", 10080, json!({}))).await.0, 400, "two of one retention time");
        // Fewer pictures are a loss: asked first, then taken.
        let sent = writes.lock().unwrap().len();
        let (status, answer) = ask_json(at, "POST", &add, &me, &new("Year", 525600, json!({ "frames": 5 }))).await;
        assert_eq!((status, &answer["needsConfirm"], writes.lock().unwrap().len()), (409, &json!(true), sent), "{answer}");
        assert_eq!(ask(at, "POST", &add, &me, &new("Year", 525600, json!({ "frames": 5, "confirm": true }))).await.0, 200);
        let (week, year) = ("/api/archives/00000001-0000-4000-8000-000000000000", "/api/archives/00000002-0000-4000-8000-000000000000");
        // Between its neighbours, only what is listed, and less only after a yes.
        assert_eq!(ask(at, "PUT", week, &me, "{\"retainMinutes\":525600}").await, (400, "The retention time must be shorter than that of “Year” (365 days).".into()));
        assert_eq!(ask(at, "PUT", week, &me, "{\"diskPath\":\"E:\\\\\"}").await, (400, "diskPath cannot be changed here".into()));
        let sent = writes.lock().unwrap().len();
        for costs in ["{\"maxSize\":1024}", "{\"retainMinutes\":2880}", "{\"frames\":1}"] {
            let (status, answer) = ask_json(at, "PUT", week, &me, costs).await;
            assert_eq!((status, &answer["needsConfirm"]), (409, &json!(true)), "{costs}: {answer}");
        }
        assert_eq!(ask(at, "PUT", week, &me, "{\"maxSize\":4096}").await.0, 200, "as it is already");
        assert_eq!(writes.lock().unwrap().len(), sent);
        assert_eq!(ask(at, "PUT", week, &me, "{\"maxSize\":1024,\"schedule\":{\"at\":3600},\"confirm\":true}").await.0, 200);
        let (action, detail, ok) = last(&app);
        assert!(action == "Archive changed" && ok && detail.contains("maxSize: 4096 -> 1024") && detail.contains("schedule: every 4 hours from 00:00 to 23:59 -> every day at 01:00"), "{detail}");
        // Only the last one, and never without the question.
        assert_eq!(ask(at, "DELETE", week, &me, "{\"confirm\":true}").await, (409, "Only the last archive of a storage can be deleted. Delete “Year” first.".into()));
        assert_eq!(ask(at, "DELETE", year, &me, "").await, (409, "The archive holds 2.0 GB of recordings. They cannot be brought back. From then on recordings are deleted when “Week” no longer keeps them.".into()));
        assert_eq!(list.lock().unwrap().len(), 2);
        assert_eq!(ask(at, "DELETE", year, &me, "{\"confirm\":true}").await.0, 200);
        assert_eq!((last(&app), list.lock().unwrap().len()), (("Archive deleted".into(), "Main / Year at D:\\Archive".into(), true), 1));
        // A storage takes its archives with it: said before.
        let storage = format!("/api/storages/{ARCHIVED}");
        let sent = writes.lock().unwrap().len();
        // Only with the name it has now, whatever else is said: refused, written down, nothing sent.
        for unnamed in ["", "{\"confirm\":true}", "{\"name\":\"Mian\",\"confirm\":true}", "{\"name\":\"\"}"] {
            assert_eq!(ask(at, "DELETE", &storage, &me, unnamed).await, (400, "This is not the name of the storage. Nothing was removed.".into()), "{unnamed}");
            assert_eq!(last(&app), ("Storage removed".into(), "Main at D:\\Main (This is not the name of the storage. Nothing was removed)".into(), false));
        }
        assert_eq!(ask(at, "DELETE", &storage, &me, "{\"name\":\"Main\"}").await, (409, "The archives of “Main” are deleted with it: “Week”. The recordings in all of them cannot be brought back.".into()));
        assert_eq!(writes.lock().unwrap().len(), sent);
        assert_eq!(ask(at, "DELETE", &storage, &me, "{\"name\":\"Main\",\"confirm\":true}").await.0, 200);
        assert_eq!(last(&app).1, "Main at D:\\Main; with its archives “Week”");
    }

    #[tokio::test]
    async fn an_archive_whose_schedule_milestone_does_not_keep_is_said_to_exist_without_it() {
        let (milestone, list, _) = archive_milestone(true);
        let (app, at) = served("archives-deaf", Some(&milestone), true).await;
        let me = [("Cookie", "oxc_session=tok"), ("Content-Type", "application/json")];
        let (status, answer) = ask_json(at, "POST", &format!("/api/storages/{ARCHIVED}/archives"), &me, &json!({ "name": "Week", "diskPath": "D:\\Archive", "maxSize": 4096, "retainMinutes": 10080, "schedule": { "at": 3600 } }).to_string()).await;
        assert_eq!((status, &answer["made"]["name"], list.lock().unwrap().len()), (502, &json!("Week"), 1), "{answer}");
        assert!(answer["error"].as_str().unwrap().starts_with("The archive “Week” exists now, but its schedule was not set: Milestone took the change but did not keep it"), "{answer}");
        let (entries, _) = app.store.audit_page("Archive", 0, 10);
        assert!(entries.len() == 1 && !entries[0].success && entries[0].detail.contains("exists now"), "one entry that says what is there");
    }

    #[test]
    fn the_reason_of_a_refused_write_stands_in_one_pair_of_brackets_and_is_found_again() {
        for (detail, why, whole) in [
            ("Gate (camera)", "It is full.", "Gate (camera) (It is full)"),
            ("Gate", "Port (80) is taken", "Gate (Port (80) is taken)"),
            // Brackets that do not belong together would hide where the reason begins.
            ("Gate", "a) first, (second", "Gate (a first, second)"),
            ("Gate", "pwd=hunter2 is wrong", "Gate (pwd=*** is wrong)"),
        ] {
            assert_eq!(with_why(detail, why), whole);
            assert_eq!(without_why(whole), detail);
        }
        assert_eq!((without_why("Gate"), without_why("Gate)"), without_why("")), ("Gate", "Gate)", ""));
        let long = with_why("Gate", &format!("({})", "ü".repeat(2000)));
        assert!(long.chars().count() < 620 && without_why(&long) == "Gate", "{long}");
    }

    /// The licence tasks as the OpenAPI text describes them: a task answered with its record, which
    /// repeats the password of My Milestone until it is cleaned up. `file`: whether RequestLicense hands one out.
    fn licence_milestone(file: bool) -> (String, Arc<Mutex<Vec<String>>>) {
        let sent = Arc::new(Mutex::new(Vec::<String>::new()));
        let s = sent.clone();
        let base = stand_in(move |head, body| {
            let line = head.lines().next().unwrap_or("").to_string();
            if line.contains("/API/IDP/connect/token") {
                return (200, json!({ "access_token": "h.e30.t", "expires_in": 3600 }).to_string());
            }
            let path = line.split(' ').nth(1).unwrap_or("").trim_start_matches("/api/rest/v1/").to_string();
            const ID: &str = "11111111-2222-4333-8444-555555555555";
            if line.starts_with("POST ") {
                s.lock().unwrap().push(format!("{path} {body}"));
            }
            let answer = match path.as_str() {
                "licenseInformations" => json!({ "array": [{ "slc": "M01-C01-262-01-AB12CD", "displayName": "XProtect", "activationAutomatic": true, "relations": { "self": { "type": "licenseInformations", "id": ID } } }] }),
                p if p.starts_with(&format!("licenseInformations/{ID}?task=")) => {
                    let mut echo: Value = serde_json::from_str(body).unwrap_or_default();
                    echo["state"] = json!("Idle");
                    echo["path"] = json!({ "type": "tasks", "id": "41" });
                    json!({ "result": echo })
                }
                "tasks/41" => {
                    let asked = s.lock().unwrap().iter().rev().find(|x| x.contains("?task=")).cloned().unwrap_or_default();
                    let mut record = json!({ "state": "Success", "progress": 100 });
                    // Refused, saying the login back as 2026 R2 does with passwords in other tasks.
                    if asked.contains("Refused-Secret-7705") {
                        record = json!({ "state": "Error", "userName": "owner@mail.example", "password": "Refused-Secret-7705", "errorText": "My Milestone refused owner@mail.example with Refused-Secret-7705." });
                    }
                    if asked.contains("ActivateLicense") && !asked.contains("Refused-Secret-7705") {
                        record["password"] = json!("Licence-Secret-7701");
                    }
                    if asked.contains("RequestLicense") && file {
                        record["license"] = json!("PD94bWwgdmVyc2lvbj0iMS4wIj8+PGxpY2Vuc2VSZXF1ZXN0Pjwvc2xjPk0wMS1DMDEtMjYyLTAxLUFCMTJDRDwvc2xjPjwvbGljZW5zZVJlcXVlc3Q+");
                    }
                    json!({ "data": record })
                }
                "tasks/41?task=TaskCleanup" => json!({ "result": { "state": "Success" } }),
                _ if line.starts_with("GET ") => json!({ "array": [] }),
                _ => return (404, String::new()),
            };
            (200, answer.to_string())
        });
        (base, sent)
    }

    #[tokio::test]
    async fn the_licence_is_activated_requested_and_changed_by_administrators_only_without_the_login_of_my_milestone_anywhere() {
        let (milestone, sent) = licence_milestone(true);
        let (app, at) = served("licence-tasks", None, true).await;
        // The service account cleans up the records of tasks.
        app.conn.connect(ConnectionSettings { server_url: milestone.clone(), username: "service".into(), password: Some("x".into()), ..Default::default() }).await.expect("the stand-in answers");
        // A name of its own: the per-minute counts are kept per user for the whole run, and other tests sign in as "boss".
        sign_in(&app, "boss-licence-7702", "licence-boss", true, &milestone);
        sign_in(&app, "sub-licence-7703", "sub", false, &milestone);
        let json = ("Content-Type", "application/json");
        let boss = [("Cookie", "oxc_session=boss-licence-7702"), json];
        let activate = json!({ "userName": "owner@mail.example", "password": "Licence-Secret-7701", "automatic": true }).to_string();
        // Not for who is no administrator, and nothing sent for them.
        assert_eq!(ask(at, "POST", "/api/licenses/activate", &[("Cookie", "oxc_session=sub-licence-7703"), json], &activate).await, (403, licenses::ADMINS_ONLY.into()));
        assert!(sent.lock().unwrap().is_empty());
        // Checked before anything goes out.
        assert_eq!(ask(at, "POST", "/api/licenses/activate", &boss, "{\"userName\":\"x\"}").await, (400, "Give the user name and password of My Milestone.".into()));
        assert_eq!(ask(at, "POST", "/api/licenses/change", &boss, "{\"license\":\"not base64!\"}").await, (400, "The file did not arrive whole. Choose it again.".into()));
        assert_eq!(ask(at, "POST", "/api/licenses/truncate", &boss, "{}").await.0, 404);
        for junk in ["====", "PGxpYz4===", "PG=xYz4=", "PGxpYz4"] {
            assert_eq!(ask(at, "POST", "/api/licenses/change", &boss, &json!({ "license": junk }).to_string()).await.0, 400, "{junk}");
        }
        assert!(sent.lock().unwrap().is_empty());

        // Online: the login goes to Milestone as it came, the record that repeats it is cleaned up, and the page is answered.
        let (status, said) = ask(at, "POST", "/api/licenses/activate", &boss, &activate).await;
        assert_eq!(status, 200, "{said}");
        assert!(!said.contains("Licence-Secret-7701") && said.contains("\"slc\""), "{said}");
        {
            let sent = sent.lock().unwrap();
            assert!(sent.iter().any(|x| x.starts_with("licenseInformations/11111111-2222-4333-8444-555555555555?task=ActivateLicense ") && x.contains("\"activationAutomatic\":true") && x.contains("\"userName\":\"owner@mail.example\"")), "{sent:?}");
            assert!(sent.iter().any(|x| x.starts_with("tasks/41?task=TaskCleanup")), "the record with the password is cleaned up: {sent:?}");
        }
        // The other ways: each its task, each its entry.
        let (status, said) = ask(at, "POST", "/api/licenses/request", &boss, "{}").await;
        let file: Value = serde_json::from_str(&said).unwrap();
        assert!(status == 200 && file["file"].as_str().is_some_and(|f| f.starts_with("PD94bWwg")), "{said}");
        assert_eq!(ask(at, "POST", "/api/licenses/stop-automatic", &boss, "{}").await.0, 200);
        assert_eq!(ask(at, "POST", "/api/licenses/activated", &boss, "{\"license\":\"PGxpYz4=\"}").await.0, 200);
        assert_eq!(ask(at, "POST", "/api/licenses/change", &boss, "{\"license\":\"PGxp\\nYz4=\"}").await.0, 200);
        let tasks: Vec<String> = sent.lock().unwrap().iter().filter_map(|x| x.split_once("?task=").map(|(_, t)| t.split(' ').next().unwrap_or("").to_string())).filter(|t| t != "TaskCleanup").collect();
        assert_eq!(tasks, ["ActivateLicense", "RequestLicense", "StopAutomaticLicenseActivation", "UpdateLicense", "ChangeLicense"]);
        assert!(sent.lock().unwrap().iter().any(|x| x.contains("ChangeLicense {\"license\":\"PGxpYz4=\"}")), "the file without its line breaks");
        let entries: Vec<(String, bool)> = app.store.audit_page("licen", 0, 20).0.into_iter().map(|a| (format!("{}: {}", a.action, a.detail), a.success)).collect();
        for (action, detail) in [("Licence activated online", "automatic activation: on"), ("Licence request file made", ""), ("Automatic licence activation stopped", ""), ("Activated licence file taken", "5 bytes"), ("Licence file changed", "5 bytes")] {
            assert!(entries.iter().any(|(e, ok)| *ok && e == &format!("{action}: {detail}")), "{action}: {entries:?}");
        }
        // Refused: the reason is said, without the login it repeats.
        let refused = json!({ "userName": "owner@mail.example", "password": "Refused-Secret-7705" }).to_string();
        let (status, said) = ask(at, "POST", "/api/licenses/activate", &boss, &refused).await;
        assert!(status == 400 && said.contains("My Milestone refused") && !said.contains("owner@mail.example") && !said.contains("Refused-Secret-7705"), "{status} {said}");
        assert!(app.store.audit_page("Licence activated online", 0, 5).0.iter().any(|a| !a.success && a.detail.contains("My Milestone refused")));
        let entries: Vec<(String, bool)> = app.store.audit_page("licen", 0, 20).0.into_iter().map(|a| (format!("{}: {}", a.action, a.detail), a.success)).collect();
        let everything = format!("{entries:?}{:?}", crate::log::seen());
        for secret in ["Licence-Secret-7701", "Refused-Secret-7705", "owner@mail.example"] {
            assert!(!everything.contains(secret), "the login of My Milestone is nowhere: {secret}");
        }
        // Its user name, and only that, is kept after the activation that worked: shown to administrators, to nobody else.
        assert_eq!(licenses::login_kept(&app.store).map(|v| v["user"].clone()), Some(json!("owner@mail.example")));
        assert!(!app.store.setting(licenses::LOGIN_KEPT).unwrap_or_default().contains("Secret"));
        let (_, page) = ask(at, "GET", "/api/licenses", &boss, "").await;
        assert!(page.contains("\"activatedAs\":{") && page.contains("owner@mail.example"), "{page}");
        let (_, page) = ask(at, "GET", "/api/licenses", &[("Cookie", "oxc_session=sub-licence-7703"), json], "").await;
        assert!(!page.contains("owner@mail.example") && !page.contains("activatedAs"), "{page}");

        // A request that hands out no file says so, and Activity has it as not done.
        let (milestone, _) = licence_milestone(false);
        sign_in(&app, "boss-licence-7704", "licence-boss2", true, &milestone);
        let (status, said) = ask(at, "POST", "/api/licenses/request", &[("Cookie", "oxc_session=boss-licence-7704"), json], "{}").await;
        assert_eq!((status, said.as_str()), (502, "Milestone made the request but handed out no file. Make it in Management Client."));
        assert!(app.store.audit_page("Licence request file made", 0, 5).0.iter().any(|a| !a.success));
    }

    // ---------- the server report

    /// A Milestone with a few things that have names.
    fn named_milestone() -> String {
        stand_in(|head, body| {
            let line = head.lines().next().unwrap_or("").to_string();
            if line.contains("/API/IDP/connect/token") {
                let user = body.split('&').find_map(|pair| pair.strip_prefix("username=")).unwrap_or("").to_string();
                let claims = base64::Engine::encode(&base64::engine::general_purpose::URL_SAFE_NO_PAD, json!({ "sub": format!("S-{user}"), "name": user }).to_string());
                return (200, json!({ "access_token": format!("h.{claims}.Report-Token-7700"), "expires_in": 3600 }).to_string());
            }
            let path = line.split(' ').nth(1).unwrap_or("").trim_start_matches("/api/rest/v1/").to_string();
            let anna = json!({ "sid": "S-1-5-21-1-2-3-1001", "name": "anna.keller", "displayName": "Anna Keller", "identityType": "BasicUser", "status": "Enabled", "relations": { "self": { "id": "m1" } } });
            let licence = json!({ "slc": "M02-C02-262-02-ZZ99ZZ", "displayName": "XProtect Corporate 2026 R2", "relations": { "self": { "type": "licenseInformations", "id": "11111111-2222-4333-8444-555555555555" } } });
            let answer = match path.as_str() {
                "sites" => json!({ "array": [{ "id": "a0000000-0000-4000-8000-000000000001", "name": "HQ-Site", "version": "26.2.0.1" }] }),
                "recordingServers" => json!({ "array": [{ "id": "5f1c7a0e-93b4-4f0e-8a51-6f0a2b9d4c33", "name": "REC-ALPHA", "hostName": "rec-alpha.corp.example", "webServerUri": "http://rec-alpha.corp.example:7563/", "version": "26.2.0.1", "enabled": true }] }),
                "hardware?disabled" => json!({ "array": [{ "id": "0d7c3a52-4b1e-4c57-9a35-2f6f3c1f7a10", "name": "Axis Gate (198.51.100.40)", "address": "http://198.51.100.40/", "userName": "root-cam", "enabled": true }] }),
                "cameras?disabled" => json!({ "array": [{ "name": "Gate North Camera", "enabled": true }, { "name": "Yard East Camera", "enabled": false }] }),
                "roles?includeChildren=users" => json!({ "array": [{ "id": ADMINS, "name": "Administrators", "roleType": "Adminstrative" }, { "id": GUARDS, "name": "Night Guards", "roleType": "UserDefined", "users": [anna] }] }),
                "basicUsers" => json!({ "array": [anna] }),
                "licenseInformations" => json!({ "array": [licence] }),
                p if p.ends_with("/licenseInstalledProducts") => json!({ "array": [{ "slc": "M02-C02-262-02-ZZ99ZZ", "productDisplayName": "XProtect Corporate", "expirationDate": "Unrestricted" }] }),
                p if p.starts_with("effectivePermissions/") => json!({ "data": { "isAdministrator": true, "objectPermissions": [] } }),
                _ if line.starts_with("GET ") => json!({ "array": [] }),
                _ => return (404, String::new()),
            };
            (200, answer.to_string())
        })
    }

    #[tokio::test]
    async fn the_server_report_has_everything_for_administrators_and_nothing_that_is_secret() {
        let milestone = named_milestone();
        let (app, at) = served("server-report", None, true).await;
        let _ = std::fs::remove_dir_all(app.place.data.join("support"));
        let service = ConnectionSettings { server_url: milestone.clone(), username: "service".into(), password: Some("Service-Pw-9931".into()), ..Default::default() };
        app.conn.connect(service.clone()).await.expect("the stand-in answers");
        app.store.save_connection(&service).unwrap();
        sign_in(&app, "session-token-of-anna-5512", "anna.keller", false, &milestone);
        app.store.audit("tester", "Marker", "typed Service-Pw-9931 by mistake, cookie session-token-of-anna-5512, from 198.51.100.205", true);
        app.store.audit("anna.keller", "Marker", "Gate North Camera at REC-ALPHA (rec-alpha.corp.example), licence M02-C02-262-02-ZZ99ZZ", true);
        app.store.audit("anna.keller", "Notification profile changed", "Night mail: recipients: [\"night.lead@mail.corp.example\"] -> [\"ward.boss@mail.corp.example\"]", true);
        app.store.audit("anna.keller", "Archive opened", &format!("Gate North Camera{}", reasons::because("Burglary \"case 7\" | told by Peter Pan")), true);
        // A name that Activity alone does not teach: the detail of an entry with many users is too long for it.
        app.store.try_save_wall(&mut crate::wall::Entry { name: "Westwing Lobby".into(), ..Default::default() }).unwrap();
        app.store.audit("anna.keller", "XVideo-Wall entry created", &format!("Westwing Lobby: when Motion from Gate; to {}; shows nothing", "somebody, ".repeat(50)), true);
        let json = ("Content-Type", "application/json");
        let admin = [("Cookie", "oxc_session=tok"), json];
        // Not for who is no administrator, not from another page, and only the days there are.
        for (method, path, body) in [("POST", "/api/settings/report", "{\"days\":1}"), ("GET", "/api/settings/report/0123", "")] {
            assert_eq!(ask(at, method, path, &[("Cookie", "oxc_session=session-token-of-anna-5512"), json], body).await, (403, ADMIN_ONLY.into()));
            assert_eq!(ask(at, method, path, &[json], body).await.0, 401);
        }
        assert_eq!(ask(at, "POST", "/api/settings/report", &[admin[0], json, ("Origin", "https://evil.example")], "{\"days\":1}").await.0, 403);
        assert_eq!(ask(at, "POST", "/api/settings/report", &admin, "{\"days\":2}").await, (400, "The days of logs are 1, 3, 7 or 14.".into()));
        assert_eq!(ask(at, "GET", "/api/settings/report/0123456789abcdef0123456789abcdef", &admin, "").await.0, 404);

        let fetch = |anonymise: bool| async move {
            let (status, made, _) = ask_cookie(at, "POST", "/api/settings/report", &admin, &json!({ "days": 3, "anonymise": anonymise }).to_string()).await;
            assert_eq!(status, 200, "{made}");
            let path = format!("/api/settings/report/{}", made["id"].as_str().unwrap());
            let (status, head, zip) = ask_whole(at, "GET", &path, &[admin[0]], "").await;
            assert_eq!((status, header(&head, "content-type"), header(&head, "content-length")), (200, Some("application/zip"), Some(zip.len().to_string().as_str())), "{head}");
            assert!(header(&head, "content-disposition").is_some_and(|d| d.starts_with("attachment; filename=\"OpenXClient-server-report-") && d.ends_with(".zip\"")) && made["size"].as_u64() == Some(zip.len() as u64), "{head}");
            // Once: the link does not work a second time, and the file is gone.
            assert_eq!(ask(at, "GET", &path, &[admin[0]], "").await.0, 404);
            support::tests::unzip(&zip)
        };
        let files = fetch(false).await;
        assert_eq!(files.keys().map(String::as_str).collect::<Vec<_>>(), ["activity.csv", "db.txt", "errors.txt", "logs/client.log", "manifest.txt", "milestone.json", "open-tasks.csv", "reports.csv", "schedules.json", "system.json"]);
        assert!(std::fs::read_dir(app.place.data.join("support")).map(|d| d.count()).unwrap_or(0) == 0, "nothing is left on the disk");
        let system: Value = serde_json::from_str(&files["system.json"]).unwrap();
        assert_eq!((&system["version"], &system["milestoneRequests"]["slots"]["atMost"], &system["settings"]["connection"]["passwordStored"], &system["settings"]["connection"]["username"], &system["listen"]["address"]), (&json!(env!("CARGO_PKG_VERSION")), &json!(6), &json!(true), &json!("service"), &json!(app.place.port.listen().to_string())), "{system}");
        assert!(system["now_running"]["sessions"].as_array().is_some_and(|s| s.len() == 2) && system["milestoneRequests"]["breakers"].is_array() && system["os"]["version"].as_str().is_some_and(|v| v.starts_with("10.")) && system["memoryBytes"]["inUse"].as_u64() > Some(0), "{system}");
        let ms: Value = serde_json::from_str(&files["milestone.json"]).unwrap();
        assert_eq!((&ms["sites"][0]["name"], &ms["recordingServers"][0]["name"], &ms["recordingServers"][0]["version"], &ms["hardware"]["all"], &ms["cameras"], &ms["roles"], &ms["basicUsers"]), (&json!("HQ-Site"), &json!("REC-ALPHA"), &json!("26.2.0.1"), &json!(1), &json!({ "all": 2, "enabled": 1, "disabled": 1 }), &json!({ "all": 2, "members": 1 }), &json!(1)), "{ms}");
        let reads = ms["timingsOfReadsDoneNow"].as_array().unwrap();
        assert!(reads.len() >= 9 && reads.iter().all(|r| r["ok"] == true && r["ms"].is_u64()), "{reads:?}");
        assert!(ms["licence"].is_object() && !files["milestone.json"].to_lowercase().contains("slc"), "the licence, without its code: {}", ms["licence"]);
        assert!(files["activity.csv"].starts_with("time,user,action,ok,request,detail\r\n") && files["activity.csv"].contains("tester,Marker,true,,\"typed *** by mistake, cookie ***, from 198.51.100.205\""), "{}", files["activity.csv"]);
        assert!(files["activity.csv"].contains("licence ***\"\r\n") && files["db.txt"].contains("integrity_check: ok") && files["db.txt"].contains("audit"), "{}\n{}", files["db.txt"], files["activity.csv"]);
        let manifest = &files["manifest.txt"];
        assert!(manifest.contains("By: tester") && manifest.contains("Days of logs: 3") && manifest.contains("Names and addresses anonymised: no") && files.keys().all(|name| manifest.contains(&format!("  {name}"))), "{manifest}");
        for (name, text) in &files {
            for secret in ["Service-Pw-9931", "session-token-of-anna-5512", "M02-C02-262-02-ZZ99ZZ", "Report-Token-7700"] {
                assert!(!text.contains(secret), "{secret} is in {name}");
            }
        }
        let written = app.store.audit_page("Server report downloaded", 0, 10).0;
        assert!(written.len() == 1 && written[0].user == "tester" && written[0].success && written[0].detail.starts_with("Logs of the last 3 days: "), "{written:?}");

        // Anonymised: nobody and nothing is named, and everyone has the same stand-in in every file.
        let files = fetch(true).await;
        for (name, text) in &files {
            for named in ["anna.keller", "Anna Keller", "REC-ALPHA", "rec-alpha", "corp.example", "198.51.100.40", "198.51.100.205", "Gate North Camera", "Yard East Camera", "Axis Gate", "HQ-Site", "Night Guards", "tester", "root-cam", "Service-Pw-9931", "session-token-of-anna-5512", "M02-C02-262-02-ZZ99ZZ", "night.lead@", "ward.boss@", "Burglary", "Peter Pan", "Westwing Lobby"] {
                assert!(!text.to_lowercase().contains(&named.to_lowercase()), "{named} is in {name}: {}", text.lines().find(|l| l.to_lowercase().contains(&named.to_lowercase())).unwrap_or(""));
            }
        }
        let system: Value = serde_json::from_str(&files["system.json"]).unwrap();
        let sessions: Vec<&str> = system["now_running"]["sessions"].as_array().unwrap().iter().filter_map(|s| s["user"].as_str()).collect();
        let anna = files["activity.csv"].lines().find(|l| l.contains(",Marker,") && l.contains("camera-")).and_then(|l| l.split(',').nth(1)).unwrap_or("").to_string();
        let tester = files["activity.csv"].lines().find(|l| l.contains(",Marker,") && l.contains("by mistake")).and_then(|l| l.split(',').nth(1)).unwrap_or("").to_string();
        assert!(anna.starts_with("user-") && tester.starts_with("user-") && anna != tester && sessions.contains(&anna.as_str()) && sessions.contains(&tester.as_str()), "{anna} {tester} {sessions:?}");
        assert!(files["manifest.txt"].contains(&format!("By: {tester}")) && files["manifest.txt"].contains("Names and addresses anonymised: yes"), "{}", files["manifest.txt"]);
        let marker = files["activity.csv"].lines().find(|l| l.contains("camera-")).unwrap_or("").to_string();
        let ms: Value = serde_json::from_str(&files["milestone.json"]).unwrap();
        let (recorder, site) = (ms["recordingServers"][0]["name"].as_str().unwrap_or(""), ms["sites"][0]["name"].as_str().unwrap_or(""));
        assert!(recorder.starts_with("recorder-") && site.starts_with("site-") && marker.contains(&format!("at {recorder} (host-")) && ms["recordingServers"][0]["version"] == json!("26.2.0.1"), "{marker} / {recorder} {site}");
        assert!(files["activity.csv"].contains("from ip-"), "{}", files["activity.csv"]);
        // E-mail addresses and the reason of an opening have stand-ins of their own, the same in Activity and in the log.
        assert!(files["activity.csv"].contains("recipients: [\"\"mail-1\"\"] -> [\"\"mail-2\"\"]") && files["activity.csv"].contains("reason: \"\"reason-1\"\""), "{}", files["activity.csv"]);
        assert_eq!(app.store.audit_page("Server report downloaded", 0, 10).0[0].detail.split(':').next(), Some("Logs of the last 3 days, names and addresses anonymised"));
    }

    const VG_GUARDS: &str = "dddddddd-0000-4000-8000-000000000001";
    const VG_NIGHT: &str = "dddddddd-0000-4000-8000-000000000002";
    const VG_INNER: &str = "dddddddd-0000-4000-8000-000000000003";
    const VG_TWICE: &str = "dddddddd-0000-4000-8000-000000000004";
    const VG_TWICE_TOO: &str = "dddddddd-0000-4000-8000-000000000005";
    const VG_PRIVATE: &str = "dddddddd-0000-4000-8000-000000000006";
    const ROLE_GUARDS: &str = "eeeeeeee-0000-4000-8000-000000000001";
    const ROLE_NIGHT: &str = "eeeeeeee-0000-4000-8000-000000000002";
    const ROLE_TWICE: &str = "eeeeeeee-0000-4000-8000-000000000003";
    const ROLE_SOLO: &str = "eeeeeeee-0000-4000-8000-000000000004";

    /// What the stand-in below was sent and holds: its view groups, the requests that changed
    /// something, and whether it lists its tasks.
    #[derive(Default)]
    struct Tidy {
        groups: Vec<Value>,
        sent: Vec<String>,
        tasks_hidden: bool,
        /// The tasks that were told to stop, and are from then on.
        stopped: Vec<String>,
        /// The id of a view group that the list shows empty and that has a view when it is read by itself.
        filled_meanwhile: Option<String>,
    }

    /// A Milestone with what is left behind there (as measured on 2026 R2): a view group per
    /// role with nothing but the name in common, the private view group of a user, and the
    /// records of the task it runs for every deleted user. Takes every login.
    fn tidy_milestone() -> (String, Arc<Mutex<Tidy>>) {
        let group = |id: &str, name: &str| json!({ "id": id, "name": name, "displayName": name, "relations": { "self": { "type": "viewGroups", "id": id } } });
        let mut night = group(VG_NIGHT, "Night");
        night["viewGroups"] = json!([{ "id": VG_INNER, "name": "Inner", "relations": { "parent": { "type": "viewGroups", "id": VG_NIGHT }, "self": { "type": "viewGroups", "id": VG_INNER } }, "views": [{ "id": "v1", "name": "Gates" }] }]);
        let mut private = group(VG_PRIVATE, "[BASIC]\\anna");
        private["displayName"] = json!("Private");
        let state = Arc::new(Mutex::new(Tidy { groups: vec![group(VG_TWICE, "Twice"), night, group(&VG_GUARDS.to_uppercase(), "Guards"), private, group(VG_TWICE_TOO, "Twice")], ..Default::default() }));
        let held = state.clone();
        let base = stand_in(move |head, body| {
            let line = head.lines().next().unwrap_or("").to_string();
            if line.contains("/API/IDP/connect/token") {
                let user = body.split('&').find_map(|pair| pair.strip_prefix("username=")).unwrap_or("").to_string();
                let claims = base64::Engine::encode(&base64::engine::general_purpose::URL_SAFE_NO_PAD, json!({ "sub": format!("S-{user}"), "name": user }).to_string());
                return (200, json!({ "access_token": format!("h.{claims}.{user}"), "expires_in": 3600 }).to_string());
            }
            let method = line.split(' ').next().unwrap_or("").to_string();
            let path = line.split(' ').nth(1).unwrap_or("").trim_start_matches("/api/rest/v1/").to_string();
            let mut all = held.lock().unwrap();
            if method != "GET" {
                all.sent.push(format!("{method} {path}"));
            }
            let record = |id: &str, kind: &str, state: &str, cleaned: bool| json!({ "taskType": kind, "state": state, "progress": 100, "alreadyCleaned": cleaned, "displayName": "Delete user in Identity Provider", "relations": { "self": { "type": "tasks", "id": id } } });
            let role = |name: &str| (200, json!({ "data": { "id": "x", "name": name, "roleType": "UserDefined" } }).to_string());
            match (method.as_str(), path.as_str()) {
                ("GET", "sites") => (200, "{\"array\":[{\"name\":\"stand-in\",\"version\":\"26.2\"}]}".into()),
                ("GET", "roles") | ("GET", "basicUsers") => (200, "{\"array\":[]}".into()),
                ("GET", p) if p == format!("roles/{ROLE_GUARDS}") => role("Guards"),
                ("GET", p) if p == format!("roles/{ROLE_NIGHT}") => role("Night"),
                ("GET", p) if p == format!("roles/{ROLE_TWICE}") => role("Twice"),
                ("GET", p) if p == format!("roles/{ROLE_SOLO}") => role("Solo"),
                ("DELETE", p) if p.starts_with("roles/") => (200, "{\"state\":\"Success\"}".into()),
                ("GET", "viewGroups?includeChildren=viewGroups,views") => (200, json!({ "array": all.groups }).to_string()),
                ("GET", p) if p.starts_with("viewGroups/") => {
                    let id = p.trim_start_matches("viewGroups/").split('?').next().unwrap_or("").to_string();
                    let inner = all.groups.iter().flat_map(|g| g["viewGroups"].as_array().cloned().unwrap_or_default());
                    match all.groups.iter().cloned().chain(inner).find(|g| g["id"].as_str().is_some_and(|have| have.eq_ignore_ascii_case(&id))) {
                        Some(mut found) => {
                            if all.filled_meanwhile.as_deref().is_some_and(|late| late.eq_ignore_ascii_case(&id)) {
                                found["views"] = json!([{ "id": "v9", "name": "Saved just now" }]);
                            }
                            (200, json!({ "data": found }).to_string())
                        }
                        None => (404, json!({ "error": { "httpCode": 404, "details": [{ "errorText": p }] } }).to_string()),
                    }
                }
                ("DELETE", p) if p.starts_with("viewGroups/") => {
                    let id = p.trim_start_matches("viewGroups/").to_string();
                    all.groups.retain(|g| !g["id"].as_str().is_some_and(|have| have.eq_ignore_ascii_case(&id)));
                    (200, "{\"state\":\"Success\"}".into())
                }
                // A user that is deleted: here Milestone names the task it runs for it.
                ("DELETE", p) if p.starts_with("basicUsers/") => (200, json!({ "state": "Idle", "path": { "type": "tasks", "id": "7" } }).to_string()),
                ("GET", p) if p.starts_with("basicUsers/") => (200, json!({ "data": { "name": "ward-night" } }).to_string()),
                ("POST", "basicUsers") => (400, json!({ "error": { "httpCode": 400, "details": [{ "errorText": "Password not complex enough (VMO61014).", "errorTextId": "VMO61014" }] } }).to_string()),
                ("POST", p) if p.starts_with("tasks/") && p.ends_with("?task=TaskStop") => {
                    all.stopped.push(p.trim_start_matches("tasks/").split('?').next().unwrap_or("").to_string());
                    (200, "{\"result\":{\"state\":\"Success\"}}".into())
                }
                ("GET", "tasks/12") => (200, json!({ "data": record("12", "DeleteIdpUser", if all.stopped.iter().any(|id| id == "12") { "Completed" } else { "InProgress" }, false) }).to_string()),
                ("GET", "tasks/18") => (200, json!({ "data": record("18", "UpdateFirmwareHardware", "InProgress", false) }).to_string()),
                ("GET", "tasks/19") => (200, json!({ "data": record("19", "StorageRetrieval", if all.stopped.iter().any(|id| id == "19") { "Completed" } else { "Idle" }, false) }).to_string()),
                ("GET", "tasks/20") => (200, json!({ "data": record("20", "ReplaceHardware", "InProgress", false) }).to_string()),
                ("GET", "tasks/21") => (200, json!({ "data": record("21", "SomethingNew", "InProgress", false) }).to_string()),
                ("GET", "tasks/7") => (200, json!({ "data": record("7", "DeleteIdpUser", "Success", false) }).to_string()),
                ("GET", "tasks") if all.tasks_hidden => (403, json!({ "error": { "httpCode": 403, "details": [{ "errorText": "You do not have sufficient permissions to complete the operation." }] } }).to_string()),
                ("GET", "tasks") => (200, json!({ "array": [record("11", "DeleteIdpUser", "Success", false), record("12", "DeleteIdpUser", "InProgress", false), record("13", "AddHardware", "Success", false),
                    record("14", "DeleteIdpUser", "Success", true), record("15", "DeleteIdpUser", "Error", false), record("16", "DeleteIdpUser", "Success", false), record("17", "deleteidpuser", "Success", false)] }).to_string()),
                ("POST", p) if p.starts_with("tasks/") && p.ends_with("?task=TaskCleanup") => (200, "{\"result\":{\"state\":\"Success\"}}".into()),
                _ => (404, String::new()),
            }
        });
        (base, state)
    }

    #[tokio::test]
    async fn a_deleted_role_takes_its_empty_view_group_along_and_no_other() {
        let (base, milestone) = tidy_milestone();
        let (app, at) = served("role-view-group", Some(&base), true).await;
        let tester = [("Cookie", "oxc_session=tok"), ("Content-Type", "application/json")];
        // One group at the top with exactly the name of the role and nothing in it: it goes with the role.
        let (status, said, _) = ask_cookie(at, "DELETE", &format!("/api/roleeditor/roles/{ROLE_GUARDS}"), &tester, "").await;
        assert_eq!((status, said), (200, json!({ "ok": true, "viewGroup": "deleted", "viewGroupNote": null })));
        // A group that holds something stays, and so do two of one name: which one was the role's?
        let (_, said, _) = ask_cookie(at, "DELETE", &format!("/api/roleeditor/roles/{ROLE_NIGHT}"), &tester, "").await;
        assert_eq!(said, json!({ "ok": true, "viewGroup": "kept", "viewGroupNote": "The view group “Night” was kept: it holds 1 view group and 1 view." }));
        let (_, said, _) = ask_cookie(at, "DELETE", &format!("/api/roleeditor/roles/{ROLE_TWICE}"), &tester, "").await;
        assert_eq!(said, json!({ "ok": true, "viewGroup": "kept", "viewGroupNote": "2 view groups are called “Twice”, so none of them was deleted." }));
        let (_, said, _) = ask_cookie(at, "DELETE", &format!("/api/roleeditor/roles/{ROLE_SOLO}"), &tester, "").await;
        assert_eq!(said, json!({ "ok": true, "viewGroup": "none", "viewGroupNote": null }));
        // A view saved into the group after the list was read: the group is read again by its
        // id right before it would go, and stays.
        milestone.lock().unwrap().filled_meanwhile = Some(VG_TWICE.into());
        milestone.lock().unwrap().groups.retain(|g| g["id"] != VG_TWICE_TOO);
        let (_, said, _) = ask_cookie(at, "DELETE", &format!("/api/roleeditor/roles/{ROLE_TWICE}"), &tester, "").await;
        assert_eq!(said, json!({ "ok": true, "viewGroup": "kept", "viewGroupNote": "The view group “Twice” was kept: it has 1 view." }));
        let sent = milestone.lock().unwrap().sent.clone();
        assert_eq!(sent.iter().filter(|l| l.contains("viewGroups")).collect::<Vec<_>>(), [&format!("DELETE viewGroups/{VG_GUARDS}")]);
        assert_eq!(sent.iter().filter(|l| l.starts_with("DELETE roles/")).count(), 5);
        let deleted = app.store.audit_page("View group deleted", 0, 10).0;
        assert_eq!(deleted.iter().map(|e| (e.user.as_str(), e.detail.as_str(), e.success)).collect::<Vec<_>>(), [("tester", "Guards", true)]);
        assert_eq!(app.store.audit_page("Role deleted", 0, 10).1, 5);
    }

    #[tokio::test]
    async fn only_an_administrator_deletes_a_view_group_and_only_an_empty_one_at_the_top() {
        let (base, milestone) = tidy_milestone();
        let (app, at) = served("view-groups", Some(&base), true).await;
        sign_in(&app, "plain-tok", "plain", false, &base);
        let tester = [("Cookie", "oxc_session=tok"), ("Content-Type", "application/json")];
        let plain = [("Cookie", "oxc_session=plain-tok"), ("Content-Type", "application/json")];
        let one = |id: &str| format!("/api/viewing/viewgroups/{id}");
        // Not for who is not signed in, not for who is no administrator, not from another page.
        assert_eq!((ask(at, "GET", "/api/viewing/viewgroups", &[], "").await.0, ask(at, "DELETE", &one(VG_TWICE), &[], "").await.0), (401, 401));
        assert_eq!(ask(at, "GET", "/api/viewing/viewgroups", &plain, "").await, (403, ADMIN_ONLY.into()));
        assert_eq!(ask(at, "DELETE", &one(VG_TWICE), &plain, "").await, (403, ADMIN_ONLY.into()));
        assert_eq!(ask(at, "DELETE", &one(VG_TWICE), &[("Cookie", "oxc_session=tok"), ("Origin", "https://evil.example")], "").await.0, 403);
        // The groups at the top with what they hold, by name; the private one of a user is not among them.
        let (status, list, _) = ask_cookie(at, "GET", "/api/viewing/viewgroups", &tester, "").await;
        assert_eq!((status, list), (200, json!({ "groups": [{ "id": VG_GUARDS, "name": "Guards", "views": 0, "groups": 0 }, { "id": VG_NIGHT, "name": "Night", "views": 1, "groups": 1 },
            { "id": VG_TWICE, "name": "Twice", "views": 0, "groups": 0 }, { "id": VG_TWICE_TOO, "name": "Twice", "views": 0, "groups": 0 }] })));
        // What holds something, is inside another one or is somebody's private group stays.
        assert_eq!(ask(at, "DELETE", &one(VG_NIGHT), &tester, "").await, (409, "This view group is not empty: it holds 1 view group and 1 view. Delete or move them in the Smart Client first.".into()));
        assert_eq!(ask(at, "DELETE", &one(VG_INNER), &tester, "").await, (409, "This view group is inside another one. Only an empty view group at the top level is deleted here.".into()));
        assert_eq!(ask(at, "DELETE", &one(VG_PRIVATE), &tester, "").await, (409, "This is the private view group of a user. It is not deleted here.".into()));
        assert_eq!(ask(at, "DELETE", &one("dddddddd-0000-4000-8000-0000000000ff"), &tester, "").await, (404, "This view group no longer exists".into()));
        assert_eq!(ask(at, "DELETE", &one("not-an-id"), &tester, "").await.0, 404);
        assert!(milestone.lock().unwrap().sent.is_empty() && app.store.audit_page("View group deleted", 0, 10).1 == 0);
        // An empty one at the top goes, and Activity says so with the id of the request.
        let gone = ask_whole(at, "DELETE", &one(VG_TWICE), &[("Cookie", "oxc_session=tok"), ("X-Request-Id", "rid0viewgrp01")], "").await;
        assert_eq!(gone.0, 200, "{}", gone.1);
        assert_eq!(milestone.lock().unwrap().sent, [format!("DELETE viewGroups/{VG_TWICE}")]);
        let deleted = app.store.audit_page("View group deleted", 0, 10).0;
        assert_eq!(deleted.iter().map(|e| (e.user.as_str(), e.detail.as_str(), e.success, e.rid.as_str())).collect::<Vec<_>>(), [("tester", "Twice", true, "rid0viewgrp01")]);
        assert_eq!(ask(at, "DELETE", &one(VG_TWICE), &tester, "").await.0, 404);
    }

    const XV_GROUP: &str = "dddddddd-0000-4000-8000-0000000000a1";
    const XV_GATES: &str = "dddddddd-0000-4000-8000-0000000000b1";
    const XV_CAM: &str = "cccccccc-0000-4000-8000-000000000001";
    /// A role's group at the top, and another user's private group.
    const XV_TOP: &str = "dddddddd-0000-4000-8000-0000000000a2";
    const XV_ANNA: &str = "dddddddd-0000-4000-8000-0000000000a3";
    const XV_GUARDS: &str = "eeeeeeee-0000-4000-8000-0000000000f1";
    const XV_NIGHT: &str = "eeeeeeee-0000-4000-8000-0000000000f2";

    /// What the stand-in of views below holds and was sent.
    #[derive(Default)]
    struct Views {
        views: Vec<Value>,
        sent: Vec<String>,
        bodies: Vec<Value>,
        made: u32,
        /// Views whose deletion Milestone refuses.
        stuck: Vec<String>,
        /// Milestone makes a view and does not say its id.
        silent: bool,
    }

    /// A Milestone with one private view group and its views, as measured on 2026 R2: a view is made
    /// by a POST into its group, read back by its id, renamed by a PATCH, deleted by a DELETE.
    fn views_milestone() -> (String, Arc<Mutex<Views>>) {
        let gates = json!({ "id": XV_GATES, "name": "Gates", "lastModified": "2026-12-01T10:00:00.0000000Z", "shortcut": "7", "viewLayoutType": "VideoOS.RemoteClient.Application.Data.ViewLayouts.ViewLayout2x1, VideoOS.RemoteClient.Application", "layoutCustomId": "x", "layoutIcon": "icon",
            "layoutViewItems": "<ViewItems><ViewItem><Position><X>0</X><Y>0</Y></Position><Size><Width>500</Width><Height>1000</Height></Size></ViewItem><ViewItem><Position><X>500</X><Y>0</Y></Position><Size><Width>500</Width><Height>1000</Height></Size></ViewItem></ViewItems>",
            "viewItem": [{ "viewItemPosition": 0, "viewItemDefinitionXml": "<viewitem id=\"m1\" displayname=\"Map\" type=\"VideoOS.RemoteClient.Plugin.Map.MapViewItem, VideoOS.RemoteClient.Plugin.Map\"><iteminfo mapguid=\"m\" /></viewitem>" },
                { "viewItemPosition": 1, "viewItemDefinitionXml": "<viewitem id=\"e1\" displayname=\"Empty ViewItem\" type=\"VideoOS.RemoteClient.Application.Data.Configuration.EmptyViewItem, VideoOS.RemoteClient.Application\"><properties /></viewitem>" }],
            "relations": { "parent": { "type": "viewGroups", "id": XV_GROUP }, "self": { "type": "views", "id": XV_GATES } } });
        let state = Arc::new(Mutex::new(Views { views: vec![gates], ..Default::default() }));
        let held = state.clone();
        let base = stand_in(move |head, body| {
            let line = head.lines().next().unwrap_or("").to_string();
            if line.contains("/API/IDP/connect/token") {
                return (200, json!({ "access_token": "h.e30.t", "expires_in": 3600 }).to_string());
            }
            let method = line.split(' ').next().unwrap_or("").to_string();
            let path = line.split(' ').nth(1).unwrap_or("").trim_start_matches("/api/rest/v1/").to_string();
            let mut all = held.lock().unwrap();
            if method != "GET" {
                all.sent.push(format!("{method} {path}"));
                all.bodies.push(serde_json::from_str(body).unwrap_or(Value::Null));
            }
            let id_of = |p: &str| p.trim_start_matches("views/").to_string();
            match (method.as_str(), path.as_str()) {
                ("GET", "sites") => (200, "{\"array\":[{\"name\":\"stand-in\",\"version\":\"26.2\"}]}".into()),
                ("GET", "roles") | ("GET", "basicUsers") => (200, "{\"array\":[]}".into()),
                // Anna is a guard; nobody is in the night role.
                ("GET", "roles?includeChildren=users") => (200, json!({ "array": [
                    { "id": XV_GUARDS.to_uppercase(), "name": "Guards", "users": [{ "sid": "S-anna", "displayName": "anna", "name": "anna", "identityType": "BasicUser" }] },
                    { "id": XV_NIGHT, "name": "Night", "users": [] }] }).to_string()),
                ("GET", "cameras?disabled") => (200, json!({ "array": [{ "id": XV_CAM, "name": "Gate North", "enabled": true }] }).to_string()),
                ("GET", p) if p == format!("viewGroups/{XV_GROUP}/views") => (200, json!({ "array": all.views }).to_string()),
                ("GET", p) if p.starts_with(&format!("viewGroups/{XV_GROUP}?")) => (200, json!({ "data": { "id": XV_GROUP, "name": "[BASIC]\\tester", "displayName": "Private", "relations": { "self": { "type": "viewGroups", "id": XV_GROUP } } } }).to_string()),
                ("GET", p) if p.starts_with(&format!("viewGroups/{XV_TOP}?")) => (200, json!({ "data": { "id": XV_TOP, "name": "Guards", "displayName": "Guards", "relations": { "self": { "type": "viewGroups", "id": XV_TOP } } } }).to_string()),
                ("GET", p) if p.starts_with(&format!("viewGroups/{XV_ANNA}?")) => (200, json!({ "data": { "id": XV_ANNA, "name": "[BASIC]\\anna", "displayName": "Private", "relations": { "self": { "type": "viewGroups", "id": XV_ANNA } } } }).to_string()),
                ("GET", p) if p == format!("viewGroups/{XV_TOP}/views") || p == format!("viewGroups/{XV_ANNA}/views") => (200, "{\"array\":[]}".into()),
                ("POST", p) if p == format!("viewGroups/{XV_GROUP}/views") => {
                    let name = serde_json::from_str::<Value>(body).unwrap_or(Value::Null)["name"].clone();
                    if all.views.iter().any(|v| v["name"] == name) {
                        return (400, json!({ "error": { "httpCode": 400, "details": [{ "errorText": "Bad request: Property: Name - View name already exists\r\nParameter name: Name" }] } }).to_string());
                    }
                    all.made += 1;
                    let id = format!("dddddddd-0000-4000-8000-0000000000c{}", all.made);
                    let mut view: Value = serde_json::from_str(body).unwrap_or(Value::Null);
                    view["id"] = json!(id);
                    for (at, item) in view["viewItem"].as_array_mut().into_iter().flatten().enumerate() {
                        item["viewItemPosition"] = json!(at);
                    }
                    view["relations"] = json!({ "parent": { "type": "viewGroups", "id": XV_GROUP }, "self": { "type": "views", "id": id } });
                    all.views.push(view.clone());
                    if all.silent {
                        return (201, json!({ "result": { "state": "Success" } }).to_string());
                    }
                    (201, json!({ "result": view }).to_string())
                }
                ("GET", p) if p.starts_with("views/") => match all.views.iter().find(|v| v["id"] == json!(id_of(p))) {
                    Some(v) => (200, json!({ "data": v }).to_string()),
                    None => (404, json!({ "error": { "httpCode": 404, "details": [{ "errorText": "Path not found" }] } }).to_string()),
                },
                ("PATCH", p) if p.starts_with("views/") => {
                    let name = serde_json::from_str::<Value>(body).unwrap_or(Value::Null)["name"].clone();
                    match all.views.iter_mut().find(|v| v["id"] == json!(id_of(p))) {
                        Some(v) => { v["name"] = name; (200, json!({ "data": v }).to_string()) }
                        None => (404, String::new()),
                    }
                }
                ("DELETE", p) if p.starts_with("views/") => {
                    let id = id_of(p);
                    if all.stuck.contains(&id) {
                        return (400, json!({ "error": { "httpCode": 400, "details": [{ "errorText": "The view is in use" }] } }).to_string());
                    }
                    all.views.retain(|v| v["id"] != json!(id));
                    (200, "{\"state\":\"Success\"}".into())
                }
                _ => (404, String::new()),
            }
        });
        (base, state)
    }

    /// A cell of Smart Map in a view: a geographic map of the enabled cameras the user may see where Milestone places them, with
    /// their cone, and the locations as saved positions. For every user, with their own rights; only read.
    #[tokio::test]
    async fn a_smart_map_cell_shows_the_placed_cameras_the_user_may_see_and_the_locations() {
        const PLACE: &str = "eeeeeeee-0000-4000-8000-000000000001";
        let asked = Arc::new(Mutex::new(Vec::<String>::new()));
        let a = asked.clone();
        let base = stand_in(move |head, _body| {
            let line = head.lines().next().unwrap_or("").to_string();
            if line.contains("/API/IDP/connect/token") {
                return (200, json!({ "access_token": "h.e30.t", "expires_in": 3600 }).to_string());
            }
            let path = line.split(' ').nth(1).unwrap_or("").trim_start_matches("/api/rest/v1/").to_string();
            a.lock().unwrap().push(line.clone());
            match path.as_str() {
                "sites" => (200, "{\"array\":[{\"name\":\"stand-in\",\"version\":\"26.2\"}]}".into()),
                "basicUsers" => (200, "{\"array\":[]}".into()),
                "roles?includeChildren=users" => (200, json!({ "array": [
                    { "id": ADMINS, "name": "Administrators", "users": [{ "sid": "S-tester", "displayName": "tester", "name": "tester", "identityType": "BasicUser" }] },
                    { "id": GUARDS, "name": "Guards", "users": [{ "sid": "S-anna", "displayName": "anna", "name": "anna", "identityType": "BasicUser" }] }] }).to_string()),
                "gisMapLocations" => (200, json!({ "array": [{ "id": PLACE.to_uppercase(), "name": "Gate", "scale": 2000.0, "positionX": 12.5, "positionY": 55.7 }] }).to_string()),
                "cameras?disabled" => (200, json!({ "array": [
                    { "id": CAM1.to_uppercase(), "name": "Gate", "enabled": true, "gisPoint": "POINT (12.5 55.7 0)", "coverageDirection": 0.25, "coverageFieldOfView": 0.3, "coverageDepth": 120.0 },
                    { "id": CAM2, "name": "Yard", "enabled": true, "gisPoint": "POINT EMPTY" },
                    { "id": "cccccccc-0000-4000-8000-000000000003", "name": "Vault", "enabled": true, "gisPoint": "POINT (12.6 55.8 0)" },
                    { "id": "cccccccc-0000-4000-8000-000000000004", "name": "Old", "enabled": false, "gisPoint": "POINT (12.7 55.9 0)" }] }).to_string()),
                "securitynamespaces" => (200, json!({ "array": [{ "id": CAMERA_NS, "resourceType": "cameras", "securityActions": [{ "name": "GENERIC_READ", "securityMask": 1 }, { "name": "VIEW_LIVE", "securityMask": 4 }] }] }).to_string()),
                // Anna reads Gate and Yard; Vault is not hers.
                p if p == format!("effectivePermissions/{CAMERA_NS}") => (200, json!({ "data": { "isAdministrator": false, "objectPermissions": [{ "id": CAM1.to_uppercase(), "mask": 5 }, { "id": CAM2.to_uppercase(), "mask": 1 }] } }).to_string()),
                _ => (404, String::new()),
            }
        });
        let (app, at) = served("smartmapcell", Some(&base), true).await;
        sign_in(&app, "anna", "anna", false, &base);
        assert_eq!(ask(at, "GET", "/api/viewing/smartmap", &[], "").await.0, 401);
        let (status, map) = ask_json(at, "GET", "/api/viewing/smartmap", &[("Cookie", "oxc_session=anna")], "").await;
        assert_eq!(status, 200, "{map}");
        assert_eq!((&map["kind"], &map["picture"], &map["drawing"]), (&json!("geo"), &Value::Null, &Value::Null));
        assert_eq!(map["items"]["cameras"], json!([{ "id": CAM1, "camera": CAM1, "kind": "default", "x": 12.5, "y": 55.7, "cone": { "dir": 90.0, "angle": 108.0, "range": 120.0 } }]));
        assert_eq!(map["items"]["places"][0]["id"], json!(PLACE));
        assert_eq!(map["items"]["places"][0]["name"], json!("Gate"));
        // The administrator sees every enabled camera that has a place.
        let (_, map) = ask_json(at, "GET", "/api/viewing/smartmap", &[("Cookie", "oxc_session=tok")], "").await;
        assert_eq!(map["items"]["cameras"].as_array().unwrap().iter().map(|c| c["camera"].as_str().unwrap()).collect::<Vec<_>>(), [CAM1, "cccccccc-0000-4000-8000-000000000003"]);
        assert!(asked.lock().unwrap().iter().all(|l| l.starts_with("GET ") || l.contains("connect/token")), "{:?}", asked.lock().unwrap());
    }

    /// What our maps take over of Smart Map: the cameras that have a place, with their cone, and the tile servers of the
    /// Smart Client profiles. For administrators; only read, and nothing of the keys of Bing or Google comes out.
    #[tokio::test]
    async fn smart_map_gives_administrators_its_placed_cameras_and_the_tile_servers_of_the_profiles_and_is_only_read() {
        let asked = Arc::new(Mutex::new(Vec::<String>::new()));
        let a = asked.clone();
        let base = stand_in(move |head, _body| {
            let line = head.lines().next().unwrap_or("").to_string();
            if line.contains("/API/IDP/connect/token") {
                return (200, json!({ "access_token": "h.e30.t", "expires_in": 3600 }).to_string());
            }
            let path = line.split(' ').nth(1).unwrap_or("").trim_start_matches("/api/rest/v1/").to_string();
            a.lock().unwrap().push(line.clone());
            let gis = |server: &str| json!({ "gisMapOpenStreetMapGeographicLayer": "Available", "gisMapOpenStreetMapAlternativeServer": server, "gisMapBingMapKey": "Bing-Secret-7711", "gisMapGoogleMapSigningSecret": "Google-Secret-7712" });
            match path.as_str() {
                "sites" => (200, "{\"array\":[{\"name\":\"stand-in\",\"version\":\"26.2\"}]}".into()),
                "clientProfiles" => (200, json!({ "array": [
                    { "id": "p1", "name": "Default", "clientProfileGisMap": gis("") },
                    { "id": "p2", "name": "Guards", "clientProfileGisMap": gis("https://tiles.vms.example") }] }).to_string()),
                "cameras?disabled" => (200, json!({ "array": [
                    { "id": CAM1.to_uppercase(), "name": "Gate", "enabled": true, "gisPoint": "POINT (12.5 55.7 0)", "coverageDirection": 0.25, "coverageFieldOfView": 0.3, "coverageDepth": 120.0 },
                    { "id": CAM2, "name": "Yard", "enabled": true, "gisPoint": "POINT EMPTY" },
                    { "id": "cccccccc-0000-4000-8000-000000000003", "name": "Dome", "enabled": true, "gisPoint": "POINT (12.6 55.8 0)" },
                    { "id": "cccccccc-0000-4000-8000-000000000004", "name": "Old", "enabled": false, "gisPoint": "POINT (12.7 55.9 0)" }] }).to_string()),
                "microphones?disabled" => (200, json!({ "array": [{ "id": CAM1.to_uppercase(), "gisPoint": "POINT (13.5 47.25)" }] }).to_string()),
                "outputs?disabled" => (200, json!({ "array": [{ "id": CAM1, "gisPoint": "POINT EMPTY" }] }).to_string()),
                "speakers?disabled" | "inputEvents?disabled" => (200, json!({ "array": [] }).to_string()),
                _ => (404, String::new()),
            }
        });
        let (app, at) = served("smartmap", Some(&base), true).await;
        sign_in(&app, "anna", "anna", false, &base);
        let admin = [("Cookie", "oxc_session=tok")];
        for path in ["/api/viewitems/smartmap/cameras", "/api/viewitems/smartmap/devices", "/api/viewitems/smartmap/servers"] {
            assert_eq!(ask(at, "GET", path, &[], "").await.0, 401);
            assert_eq!(ask(at, "GET", path, &[("Cookie", "oxc_session=anna")], "").await, (403, ADMIN_ONLY.into()));
        }
        let (status, got) = ask_json(at, "GET", "/api/viewitems/smartmap/cameras", &admin, "").await;
        assert_eq!((status, got), (200, json!({ "items": [
            { "id": "cccccccc-0000-4000-8000-000000000003", "name": "Dome", "enabled": true, "x": 12.6, "y": 55.8, "cone": null },
            { "id": CAM1, "name": "Gate", "enabled": true, "x": 12.5, "y": 55.7, "cone": { "dir": 90.0, "angle": 108.0, "range": 120.0 } },
            { "id": "cccccccc-0000-4000-8000-000000000004", "name": "Old", "enabled": false, "x": 12.7, "y": 55.9, "cone": null }] })));
        let (status, got) = ask_json(at, "GET", "/api/viewitems/smartmap/devices", &admin, "").await;
        assert_eq!((status, got), (200, json!({ "items": [{ "type": "microphones", "id": CAM1, "x": 13.5, "y": 47.25 }] })));
        // A microphone stands where Milestone has it, an output without a place there and an event of the same id where the map has them.
        let things: Vec<Value> = ["microphones", "outputs", "userDefinedEvents"].iter().enumerate().map(|(i, kind)| json!({ "id": format!("t{i}"), "type": kind, "item": CAM1, "name": "T", "x": 1.0, "y": 2.0 })).collect();
        for (kind, first) in [("geo", [13.5, 47.25]), ("floorplan", [1.0, 2.0])] {
            let mut m = crate::models::Map { id: Uuid::new_v4(), name: format!("{kind} things"), kind: kind.into(), items: json!({ "v": 1, "things": things }), ..Default::default() };
            app.store.try_save_map(&mut m).unwrap();
            let shown = ask_json(at, "GET", &format!("/api/viewing/maps/{}", m.id), &admin, "").await.1["items"]["things"].clone();
            assert_eq!([&shown[0]["x"], &shown[0]["y"], &shown[1]["x"], &shown[2]["y"]], [&json!(first[0]), &json!(first[1]), &json!(1.0), &json!(2.0)], "{kind}: {shown}");
        }
        // A geographic map shows a camera where Milestone has it now, whatever it was saved with; one without a place there stays, and a floor plan is left alone.
        // So does its view cone, unless the map shows none of it or Milestone has none.
        let own = json!({ "dir": 1.0, "angle": 2.0, "range": 0.5 });
        let kept = json!({ "v": 1, "cameras": [{ "id": "a1", "camera": CAM1, "x": 1.0, "y": 2.0, "cone": own }, { "id": "a2", "camera": CAM2, "x": 0.5, "y": 0.25, "cone": own }, { "id": "a3", "camera": CAM1, "x": 1.0, "y": 2.0 }], "links": [] });
        for (kind, gate) in [("geo", [12.5, 55.7]), ("floorplan", [1.0, 2.0])] {
            let mut m = crate::models::Map { id: Uuid::new_v4(), name: kind.into(), kind: kind.into(), items: kept.clone(), ..Default::default() };
            app.store.try_save_map(&mut m).unwrap();
            let editor = ask_json(at, "GET", &format!("/api/viewitems/maps/{}", m.id), &admin, "").await.1["map"]["items"]["cameras"].clone();
            let viewer = ask_json(at, "GET", &format!("/api/viewing/maps/{}", m.id), &admin, "").await.1["items"]["cameras"].clone();
            for shown in [editor, viewer] {
                assert_eq!([&shown[0]["x"], &shown[0]["y"], &shown[1]["x"], &shown[1]["y"]], [&json!(gate[0]), &json!(gate[1]), &json!(0.5), &json!(0.25)], "{kind}: {shown}");
                let theirs = json!({ "dir": 90.0, "angle": 108.0, "range": 120.0 });
                assert_eq!([&shown[0]["cone"], &shown[1]["cone"], &shown[2]["cone"]], [if kind == "geo" { &theirs } else { &own }, &own, &Value::Null], "{kind}: {shown}");
            }
        }
        let (status, got) = ask_json(at, "GET", "/api/viewitems/smartmap/servers", &admin, "").await;
        assert_eq!((status, &got), (200, &json!({ "items": [{ "url": "https://tiles.vms.example/{z}/{x}/{y}.png", "profiles": ["Guards"] }] })));
        assert!(asked.lock().unwrap().iter().all(|l| l.starts_with("GET ") || l.contains("connect/token")), "{:?}", asked.lock().unwrap());
    }

    #[tokio::test]
    async fn smart_map_locations_are_the_saved_positions_of_every_geographic_map() {
        const PLACE: &str = "dddddddd-0000-4000-8000-000000000001";
        const MADE: &str = "dddddddd-0000-4000-8000-000000000002";
        let wrote = Arc::new(Mutex::new(Vec::<(String, String)>::new()));
        let broken = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (w, b) = (wrote.clone(), broken.clone());
        let base = stand_in(move |head, body| {
            let line = head.lines().next().unwrap_or("").to_string();
            if line.contains("/API/IDP/connect/token") {
                return (200, json!({ "access_token": "h.e30.t", "expires_in": 3600 }).to_string());
            }
            if !line.starts_with("GET ") {
                w.lock().unwrap().push((line.split(" HTTP").next().unwrap_or("").replace("/api/rest/v1/", ""), body.to_string()));
            }
            let gate = json!({ "id": PLACE.to_uppercase(), "name": "Gate", "positionX": 16.5, "positionY": 48.25, "scale": 295_828_763.795_777 / 4096.0, "color": "#FFFF5611" });
            match line.split(' ').nth(1).unwrap_or("").trim_start_matches("/api/rest/v1/") {
                "sites" => (200, "{\"array\":[{\"name\":\"stand-in\",\"version\":\"26.2\"}]}".into()),
                "gisMapLocations" if line.starts_with("POST") => (201, json!({ "result": { "id": MADE } }).to_string()),
                p if p.starts_with("roles") || p == "basicUsers" => (200, json!({ "array": [] }).to_string()),
                // An answer that breaks off.
                "gisMapLocations" if b.load(std::sync::atomic::Ordering::SeqCst) => (200, "{\"array\":[{\"id\":".into()),
                "gisMapLocations" => (200, json!({ "array": [gate] }).to_string()),
                p if p.eq_ignore_ascii_case(&format!("gisMapLocations/{PLACE}")) => (200, json!({ "data": gate }).to_string()),
                p if p.starts_with("gisMapLocations/") => (400, json!({ "error": { "httpCode": 400, "details": [{ "errorText": "ItemNotFound" }] } }).to_string()),
                _ => (404, String::new()),
            }
        });
        let (app, at) = served("smartlocations", Some(&base), true).await;
        sign_in(&app, "anna", "anna", false, &base);
        let admin = [("Cookie", "oxc_session=tok"), ("Content-Type", "application/json")];
        let own = json!({ "id": "p1", "name": "Own", "x": 1.0, "y": 2.0, "zoom": 3.0 });
        let save = |kind: &str, items: Value| {
            let mut m = crate::models::Map { id: Uuid::new_v4(), name: Uuid::new_v4().to_string(), kind: kind.into(), items, ..Default::default() };
            app.store.try_save_map(&mut m).unwrap();
            m
        };
        let geo = save("geo", json!({ "v": 1, "places": [own] }));
        let start = |id: &str, place: &str| json!({ "id": id, "name": "L", "icon": "link", "target": geo.id.to_string(), "x": 0.5, "y": 0.5, "start": { "place": place } });
        let plan = save("floorplan", json!({ "v": 1, "places": [own], "links": [start("l1", PLACE), start("l2", "p1")] }));
        let shared = json!({ "id": PLACE, "name": "Gate", "x": 16.5, "y": 48.25, "zoom": 12.0, "shared": true });
        let editor = |id: Uuid| format!("/api/viewitems/maps/{id}");
        let viewer = |id: Uuid| format!("/api/viewing/maps/{id}");
        // In the editor and for who looks at the map; a floor plan has its own alone, and a link of it finds a location by its id.
        let got = ask_json(at, "GET", &editor(geo.id), &admin, "").await.1;
        assert_eq!((&got["map"]["items"]["places"], &got["left"], &got["unread"]), (&json!([own, shared]), &json!(0), &Value::Null));
        assert_eq!(ask_json(at, "GET", &viewer(geo.id), &admin, "").await.1["items"]["places"], json!([own, shared]));
        assert_eq!(ask_json(at, "GET", &editor(plan.id), &admin, "").await.1["map"]["items"]["places"], json!([own]));
        let links = ask_json(at, "GET", &viewer(plan.id), &admin, "").await.1["items"]["links"].clone();
        assert_eq!([&links[0]["start"], &links[1]["start"]], [&json!({ "x": 16.5, "y": 48.25, "zoom": 12.0 }), &json!({ "x": 1.0, "y": 2.0, "zoom": 3.0 })]);
        // Administrators only; each write is one of Milestone's with one entry of Activity.
        let all = "/api/viewitems/smartmap/locations";
        let new = json!({ "name": "Yard", "x": 1.5, "y": 2.5, "zoom": 12 }).to_string();
        assert_eq!(ask(at, "POST", all, &[("Cookie", "oxc_session=anna"), ("Content-Type", "application/json")], &new).await.0, 403);
        assert_eq!(ask_json(at, "POST", all, &admin, &new).await, (200, json!({ "ok": true, "id": MADE })));
        assert_eq!(ask(at, "POST", all, &admin, &json!({ "name": "Yard" }).to_string()).await.0, 400);
        assert_eq!(ask(at, "PUT", &format!("{all}/{PLACE}"), &admin, &json!({ "name": "West gate", "x": 16.5 }).to_string()).await.0, 200);
        assert_eq!(ask(at, "DELETE", &format!("{all}/{PLACE}"), &admin, "").await.0, 200);
        assert_eq!(ask(at, "DELETE", &format!("{all}/{MADE}"), &admin, "").await.0, 404);
        assert_eq!(app.store.audit_page("", 0, 10).0.iter().filter(|e| e.action.starts_with("Smart Map location") && e.success).map(|e| e.action.as_str()).collect::<Vec<_>>(), ["Smart Map location deleted", "Smart Map location changed", "Smart Map location created"]);
        {
            let wrote = wrote.lock().unwrap();
            let bodies: Vec<Value> = wrote.iter().map(|(_, b)| serde_json::from_str(b).unwrap_or_default()).collect();
            assert_eq!(wrote.iter().map(|w| w.0.clone()).collect::<Vec<_>>(), ["POST gisMapLocations".to_string(), format!("PATCH gisMapLocations/{PLACE}"), format!("DELETE gisMapLocations/{PLACE}")]);
            assert_eq!((&bodies[0]["positionX"], &bodies[0]["scale"], &bodies[1]), (&json!(1.5), &json!(295_828_763.795_777 / 4096.0), &json!({ "name": "West gate" })));
        }
        // A position of the map that became a location: the links of the other map follow it.
        let body = json!({ "items": { "places": [shared] }, "renamed": { "p1": MADE }, "modified": geo.modified }).to_string();
        let (status, after) = ask(at, "PUT", &editor(geo.id), &admin, &body).await;
        assert_eq!(status, 200, "{after}");
        let after: Value = serde_json::from_str(&after).unwrap();
        assert_eq!(after["items"]["places"], json!([]), "what is Milestone's is not kept");
        let links = app.store.map(plan.id).unwrap().items["links"].clone();
        assert_eq!([&links[0]["start"]["place"], &links[1]["start"]["place"]], [PLACE, MADE]);
        // An answer that breaks off is no answer without locations: it is said, and nothing is written.
        broken.store(true, std::sync::atomic::Ordering::SeqCst);
        let got = ask_json(at, "GET", &editor(geo.id), &admin, "").await.1;
        assert_eq!(got["map"]["items"]["places"], json!([]));
        assert!(got["unread"].as_str().is_some_and(|s| !s.is_empty()), "{got}");
        assert_eq!(wrote.lock().unwrap().len(), 3);
    }

    #[tokio::test]
    async fn an_express_scan_the_recording_server_breaks_off_is_started_once_more_and_then_said() {
        // The tasks end as their number says: the first breaks off, the second finds; the third and the fourth break off.
        let started = Arc::new(Mutex::new(0usize));
        let count = started.clone();
        let base = stand_in(move |head, _body| {
            let line = head.lines().next().unwrap_or("").to_string();
            let path = line.split(' ').nth(1).unwrap_or("").trim_start_matches("/api/rest/v1/").to_string();
            if path.contains("connect/token") {
                return (200, json!({ "access_token": "h.e30.t", "expires_in": 3600 }).to_string());
            }
            if path.ends_with("?task=HardwareScanExpress") {
                let mut n = count.lock().unwrap();
                *n += 1;
                return (200, json!({ "result": { "state": "Idle", "path": { "type": "tasks", "id": n.to_string() } } }).to_string());
            }
            match path.as_str() {
                "sites" => (200, "{\"array\":[{\"name\":\"stand-in\",\"version\":\"26.2\"}]}".into()),
                "tasks/2" => (200, json!({ "data": { "state": "Success", "task": [{ "hardwareAddress": "http://198.51.100.86/", "userName": "root", "hardwareScanValidated": true }] } }).to_string()),
                p if p.starts_with("tasks/") && !p.contains('?') => (200, json!({ "data": { "state": "Error", "errorText": "VMO60631: Unable to start scanning. Another scanning session is already running on the recording server." } }).to_string()),
                p if p.starts_with("tasks/") => (200, "{}".into()),
                _ => (404, String::new()),
            }
        });
        let (app, at) = served("expressagain", Some(&base), true).await;
        let admin = [("Cookie", "oxc_session=tok"), ("Content-Type", "application/json")];
        let path = "/api/recorders/aaaaaaaa-0000-4000-8000-000000000001/scan/express";
        let logins = json!({ "logins": [{ "userName": "root", "password": "x" }] }).to_string();
        let (status, got) = ask_json(at, "POST", path, &admin, &logins).await;
        assert_eq!((status, &got["rows"][0]["address"]), (200, &json!("http://198.51.100.86/")), "{got}");
        let (status, said) = ask(at, "POST", path, &admin, &logins).await;
        assert!(status == 400 && said.contains("broke off the search twice (VMO60631)"), "{status} {said}");
        assert_eq!(*started.lock().unwrap(), 4, "twice each time, not more");
        assert_eq!(app.store.audit_page("Hardware detected", 0, 50).0.len(), 2, "one entry a search");
    }

    #[tokio::test]
    async fn dashboards_are_made_by_administrators_seen_by_their_roles_and_audited() {
        let (base, milestone) = views_milestone();
        let (app, at) = served("dashboards", Some(&base), true).await;
        sign_in(&app, "anna", "anna", false, &base);
        let admin = [("Cookie", "oxc_session=tok"), ("Content-Type", "application/json")];
        let anna = [("Cookie", "oxc_session=anna"), ("Content-Type", "application/json")];
        let all = "/api/viewitems/dashboards";
        let one = |id: &Value| format!("/api/viewitems/dashboards/{}", id.as_str().unwrap());
        let lobby = json!({ "name": "Lobby", "roles": [XV_GUARDS.to_uppercase()], "widgets": [{ "kind": "clock", "note": "Night <b>shift</b>" }, { "kind": "image", "x": 4, "w": 8, "url": "https://example.com/radar.png" }] });
        // Not for who is no administrator, reading included.
        assert_eq!(ask(at, "GET", all, &anna, "").await, (403, ADMIN_ONLY.into()));
        assert_eq!(ask(at, "POST", all, &anna, &lobby.to_string()).await, (403, ADMIN_ONLY.into()));
        // Checked: a page of this computer is never shown, a role must be Milestone's.
        let local = json!({ "name": "Local", "widgets": [{ "kind": "image", "url": "https://127.0.0.1:5290/" }] });
        assert_eq!(ask(at, "POST", all, &admin, &local.to_string()).await.0, 400);
        assert_eq!(ask(at, "POST", all, &admin, &json!({ "name": "Ghost", "roles": ["eeeeeeee-0000-4000-8000-000000000009"] }).to_string()).await, (400, "A role of this dashboard is not known to Milestone. Choose it again.".into()));
        assert!(app.store.dashboards().is_empty());
        let (status, made) = ask_json(at, "POST", all, &admin, &lobby.to_string()).await;
        assert_eq!((status, &made["roles"], &made["widgets"][0]["note"]), (200, &json!([XV_GUARDS]), &json!("Night <b>shift</b>")), "{made}");
        assert_eq!(ask(at, "POST", all, &admin, &json!({ "name": "lobby" }).to_string()).await, (409, "A dashboard named “lobby” exists already.".into()));
        let (_, night) = ask_json(at, "POST", all, &admin, &json!({ "name": "Night desk" }).to_string()).await;
        // A user sees the dashboards of their roles, an administrator every one.
        let (_, seen) = ask_json(at, "GET", "/api/viewing/dashboards", &anna, "").await;
        assert_eq!(seen["items"].as_array().unwrap().iter().map(|d| d["name"].as_str().unwrap()).collect::<Vec<_>>(), ["Lobby"]);
        assert!(seen["items"][0].get("widgets").is_none());
        let (_, seen) = ask_json(at, "GET", "/api/viewing/dashboards", &admin, "").await;
        assert_eq!(seen["items"].as_array().unwrap().len(), 2);
        let shown = |id: &Value| format!("/api/viewing/dashboards/{}", id.as_str().unwrap());
        assert_eq!(ask_json(at, "GET", &shown(&made["id"]), &anna, "").await.1["widgets"][1]["url"], "https://example.com/radar.png");
        assert_eq!(ask(at, "GET", &shown(&night["id"]), &anna, "").await, (403, "This dashboard is not shared with you.".into()));
        assert_eq!(ask(at, "GET", &shown(&json!(Uuid::new_v4().to_string())), &anna, "").await.0, 404);
        // Changed: by what the page read, never over somebody else's change.
        let (status, changed) = ask_json(at, "PUT", &one(&made["id"]), &admin, &json!({ "name": "Front desk", "roles": [XV_GUARDS, XV_NIGHT], "modified": made["modified"] }).to_string()).await;
        assert_eq!(status, 200, "{changed}");
        assert_eq!(ask(at, "PUT", &one(&made["id"]), &admin, &json!({ "name": "Back desk", "modified": made["modified"] }).to_string()).await.0, 409);
        assert_eq!(ask(at, "PUT", &one(&made["id"]), &admin, &json!({ "name": "night DESK", "modified": changed["modified"] }).to_string()).await.0, 409);
        assert_eq!(app.store.dashboard(Uuid::parse_str(made["id"].as_str().unwrap()).unwrap()).unwrap().name, "Front desk");
        let (status, copied) = ask_json(at, "POST", &format!("{}/copy", one(&made["id"])), &admin, r#"{ "name": "Front desk 2" }"#).await;
        assert_eq!((status, &copied["roles"], copied["widgets"].as_array().map(Vec::len)), (200, &changed["roles"], Some(2)), "{copied}");
        assert_eq!(ask(at, "DELETE", &one(&copied["id"]), &admin, "").await.0, 200);
        assert_eq!(ask(at, "DELETE", &one(&copied["id"]), &admin, "").await.0, 404);
        assert!(milestone.lock().unwrap().sent.is_empty(), "nothing of a dashboard is written to Milestone");
        let audit: Vec<(String, String, bool)> = app.store.audit_page("Dashboard", 0, 20).0.into_iter().map(|a| (a.action, a.detail, a.success)).rev().collect();
        assert_eq!(audit.iter().map(|(a, _, _)| a.as_str()).collect::<Vec<_>>(), ["Dashboard created", "Dashboard created", "Dashboard created", "Dashboard created", "Dashboard created", "Dashboard changed", "Dashboard changed", "Dashboard changed", "Dashboard copied", "Dashboard deleted"], "{audit:?}");
        assert!(audit.iter().any(|(_, d, ok)| !ok && d.starts_with("Ghost (A role of this dashboard is not known")), "{audit:?}");
        assert!(audit.iter().any(|(_, d, ok)| !ok && d.ends_with("(A dashboard named “lobby” exists already)")), "{audit:?}");
        assert!(audit.iter().any(|(_, d, ok)| *ok && d == "Lobby: seen by Guards; 2 widgets"), "{audit:?}");
        assert!(audit.iter().any(|(_, d, ok)| *ok && d == "Lobby: name: \"Lobby\" -> \"Front desk\"; seen by: \"Guards\" -> \"Guards, Night\""), "{audit:?}");
        assert!(audit.iter().any(|(_, d, ok)| !ok && d.starts_with("Front desk (This dashboard was changed by somebody else meanwhile")), "{audit:?}");
        assert!(audit.iter().any(|(_, d, ok)| *ok && d == "Front desk → Front desk 2"), "{audit:?}");
    }

    #[tokio::test]
    async fn a_cell_of_a_view_names_a_dashboard_its_saver_sees_and_keeps_one_of_an_earlier_build_as_it_was() {
        const OLD: &str = "dddddddd-0000-4000-8000-0000000000b9";
        let (base, milestone) = views_milestone();
        let (app, at) = served("dashboard-cells", Some(&base), true).await;
        sign_in(&app, "anna", "anna", false, &base);
        let admin = [("Cookie", "oxc_session=tok"), ("Content-Type", "application/json")];
        let anna = [("Cookie", "oxc_session=anna"), ("Content-Type", "application/json")];
        let (_, lobby) = ask_json(at, "POST", "/api/viewitems/dashboards", &admin, &json!({ "name": "Lobby", "roles": [XV_GUARDS] }).to_string()).await;
        let (_, night) = ask_json(at, "POST", "/api/viewitems/dashboards", &admin, &json!({ "name": "Night desk", "roles": [XV_NIGHT] }).to_string()).await;
        // A view whose first cell holds a whole dashboard, as an earlier build wrote it.
        let earlier = format!("<viewitem id=\"o1\" displayname=\"OpenXClient dashboard\" type=\"VideoOS.RemoteClient.Application.MIP.PlatformViewItem, VideoOS.RemoteClient.Application\"><iteminfo><viewitem type=\"{}\"><properties><property name=\"dashboard\" value=\"{{&quot;v&quot;:1,&quot;widgets&quot;:[]}}\" /></properties></viewitem></iteminfo><properties /></viewitem>", dashboards::DASHBOARD_ITEM);
        {
            let mut all = milestone.lock().unwrap();
            let mut old = all.views[0].clone();
            old["id"] = json!(OLD);
            old["name"] = json!("Desk");
            old["viewItem"][0]["viewItemDefinitionXml"] = json!(earlier);
            all.views.push(old);
        }
        let one = |id: &str| format!("/api/viewing/xprotect/views/{id}");
        // Who may change the view puts in a dashboard only when it is shared with them.
        assert_eq!(ask(at, "PUT", &one(XV_GATES), &anna, &json!({ "cells": [{ "dashboard": night["id"] }, { "keep": 1 }] }).to_string()).await, (403, "This dashboard is not shared with you.".into()));
        assert_eq!(ask(at, "PUT", &one(XV_GATES), &anna, &json!({ "cells": [{ "dashboard": Uuid::new_v4().to_string() }, { "keep": 1 }] }).to_string()).await.0, 404);
        assert!(milestone.lock().unwrap().sent.is_empty());
        let (status, saved) = ask_json(at, "PUT", &one(XV_GATES), &anna, &json!({ "cells": [{ "dashboard": lobby["id"] }, { "keep": 1 }] }).to_string()).await;
        assert_eq!((status, &saved["view"]["cells"][0]["dashboard"]), (200, &lobby["id"]), "{saved}");
        let xml = milestone.lock().unwrap().bodies[0]["viewItem"][0]["viewItemDefinitionXml"].as_str().unwrap().to_string();
        assert!(xml.contains(dashboards::DASHBOARD_ITEM) && xml.contains(lobby["id"].as_str().unwrap()) && !xml.contains("widgets"), "{xml}");
        assert!(app.store.audit_page("XProtect view saved", 0, 10).0.iter().any(|e| e.success && e.detail.contains("2 cells, 0 cameras and 1 dashboard put in, 1 kept")));
        // The whole dashboard of an earlier build is shown as gone and kept as it was.
        let (status, kept) = ask_json(at, "PUT", &one(OLD), &anna, &json!({ "cells": [{ "keep": 0 }, null] }).to_string()).await;
        assert_eq!((status, &kept["view"]["cells"][0]["dashboardGone"]), (200, &json!(true)), "{kept}");
        let xml = milestone.lock().unwrap().bodies.iter().rev().find(|b| b["viewItem"].is_array()).unwrap()["viewItem"][0]["viewItemDefinitionXml"].as_str().unwrap().to_string();
        assert!(xml.contains(dashboards::DASHBOARD_ITEM) && xml.contains("name=\"dashboard\" value=\"{&quot;v&quot;:1,&quot;widgets&quot;:[]}\"") && !xml.contains("dashboardId"), "{xml}");
    }

    #[tokio::test]
    async fn a_view_of_xprotect_is_made_saved_anew_and_deleted_and_activity_says_each() {
        let (base, milestone) = views_milestone();
        let (app, at) = served("xviews", Some(&base), true).await;
        let tester = [("Cookie", "oxc_session=tok"), ("Content-Type", "application/json")];
        let grid = json!({ "cols": 2, "rows": 1, "cells": [{ "x": 0, "y": 0, "w": 1, "h": 1 }, { "x": 1, "y": 0, "w": 1, "h": 1 }] });
        let new_view = format!("/api/viewing/xprotect/groups/{XV_GROUP}/views");
        let one = |id: &str| format!("/api/viewing/xprotect/views/{id}");
        // Not for who is not signed in, nor from another page.
        assert_eq!(ask(at, "POST", &new_view, &[("Content-Type", "application/json")], "{}").await.0, 401);
        assert_eq!(ask(at, "DELETE", &one(XV_GATES), &[("Cookie", "oxc_session=tok"), ("Origin", "https://evil.example")], "").await.0, 403);
        // Checked before anything is sent: a name, a whole layout, as many cells as it has, cameras by their ids, no name twice in a group.
        assert_eq!(ask(at, "POST", &new_view, &tester, &json!({ "name": " ", "grid": grid }).to_string()).await.0, 400);
        assert_eq!(ask(at, "POST", &new_view, &tester, &json!({ "name": "Yard", "grid": grid, "cells": [null] }).to_string()).await, (400, "This layout has 2 cells, and 1 were sent".into()));
        assert_eq!(ask(at, "POST", &new_view, &tester, &json!({ "name": "Yard", "grid": { "cols": 2, "rows": 1, "cells": [{ "x": 0, "y": 0, "w": 1, "h": 1 }] } }).to_string()).await.0, 400);
        assert!(milestone.lock().unwrap().sent.is_empty());
        assert_eq!(ask(at, "POST", &new_view, &tester, &json!({ "name": "gates", "grid": grid }).to_string()).await, (409, "There is a view named “gates” in this folder already.".into()));
        assert!(milestone.lock().unwrap().sent.is_empty());
        // A new view: its layout drawn, its camera's item as the Smart Client writes it.
        let (status, made, _) = ask_cookie(at, "POST", &new_view, &tester, &json!({ "name": "Yard", "grid": grid, "cells": [XV_CAM, null] }).to_string()).await;
        assert_eq!((status, &made["view"]["name"], &made["view"]["cells"][0]["camera"], &made["view"]["cells"][1]["camera"]), (200, &json!("Yard"), &json!(XV_CAM), &Value::Null), "{made}");
        let body = milestone.lock().unwrap().bodies[0].clone();
        assert!(body["viewLayoutType"].as_str().unwrap().contains("ViewLayoutCustom") && body["layoutViewItems"].as_str().unwrap().matches("<ViewItem>").count() == 2 && body["layoutIcon"].as_str().unwrap().starts_with("iVBOR"), "{body}");
        assert!(body["viewItem"][0]["viewItemDefinitionXml"].as_str().unwrap().contains("lastknowncameradisplayname=\"Gate North\"") && body["viewItem"][1]["viewItemDefinitionXml"].as_str().unwrap().contains("EmptyViewItem"));
        // Another name alone is changed in place: the view keeps its id.
        let (status, renamed, _) = ask_cookie(at, "PUT", &one(XV_GATES), &tester, &json!({ "name": "Gates west" }).to_string()).await;
        assert_eq!((status, &renamed["view"]["id"], &renamed["view"]["name"], &renamed["replaced"]), (200, &json!(XV_GATES), &json!("Gates west"), &Value::Null), "{renamed}");
        assert_eq!(milestone.lock().unwrap().sent.last().unwrap(), &format!("PATCH views/{XV_GATES}"));
        // Changed meanwhile by somebody else, or another name that the group has: nothing is sent.
        let sent = milestone.lock().unwrap().sent.len();
        assert_eq!(ask(at, "PUT", &one(XV_GATES), &tester, &json!({ "cells": [{ "keep": 0 }, XV_CAM], "seen": "2026-01-01T00:00:00.0000000Z" }).to_string()).await.0, 409);
        assert_eq!(ask(at, "PUT", &one(XV_GATES), &tester, &json!({ "name": "yard" }).to_string()).await, (409, "There is a view named “yard” in this folder already.".into()));
        assert_eq!(milestone.lock().unwrap().sent.len(), sent);
        // Other cells: made anew in the same group first (under a name of its time: a group takes no name twice), the old one deleted after,
        // then the new one given its name; the map is kept as it was.
        let (status, saved, _) = ask_cookie(at, "PUT", &one(XV_GATES), &tester, &json!({ "cells": [{ "keep": 0 }, XV_CAM], "seen": "2026-12-01T10:00:00.0000000Z" }).to_string()).await;
        assert_eq!((status, &saved["replaced"], &saved["view"]["name"], &saved["view"]["cells"][0]["other"], &saved["view"]["cells"][1]["camera"]), (200, &json!(XV_GATES), &json!("Gates west"), &json!("Map"), &json!(XV_CAM)), "{saved}");
        let new_id = saved["view"]["id"].as_str().unwrap().to_string();
        let (sent, bodies) = { let m = milestone.lock().unwrap(); (m.sent.clone(), m.bodies.clone()) };
        assert_eq!(sent[sent.len() - 3..], [format!("POST viewGroups/{XV_GROUP}/views"), format!("DELETE views/{XV_GATES}"), format!("PATCH views/{new_id}")]);
        let again = &bodies[bodies.len() - 3];
        assert!(again["name"].as_str().unwrap().starts_with("Gates west (saving ") && bodies[bodies.len() - 1] == json!({ "name": "Gates west" }), "{again}");
        assert!(again["shortcut"] == json!("7") && again["layoutViewItems"].as_str().unwrap().contains("<Width>500</Width>") && again["viewLayoutType"].as_str().unwrap().contains("ViewLayout2x1"), "{again}");
        let map = again["viewItem"][0]["viewItemDefinitionXml"].as_str().unwrap();
        assert!(map.contains("mapguid=\"m\"") && !map.contains("id=\"m1\""), "{map}");
        // The old one cannot be deleted: both are there, and the answer and Activity say so.
        milestone.lock().unwrap().stuck.push(new_id.clone());
        let (status, both, _) = ask_cookie(at, "PUT", &one(&new_id), &tester, &json!({ "grid": { "cols": 1, "rows": 1, "cells": [{ "x": 0, "y": 0, "w": 1, "h": 1 }] }, "cells": [{ "keep": 1 }] }).to_string()).await;
        assert_eq!(status, 502, "{both}");
        assert!(both["error"].as_str().unwrap().contains("Both are there now") && both["made"]["name"].as_str().unwrap().starts_with("Gates west (saving ") && both["made"]["id"] != json!(new_id), "{both}");
        assert_eq!(milestone.lock().unwrap().views.iter().filter(|v| v["name"].as_str().unwrap().starts_with("Gates west")).count(), 2);
        // A delete, by the id.
        let third = both["made"]["id"].as_str().unwrap().to_string();
        assert_eq!(ask(at, "DELETE", &one(&third), &tester, "").await.0, 200);
        assert_eq!(ask(at, "DELETE", &one(&third), &tester, "").await, (404, "This view no longer exists".into()));
        let entries = |what: &str| app.store.audit_page(what, 0, 10).0.into_iter().rev().filter(|e| e.action == what).map(|e| (e.detail, e.success)).collect::<Vec<_>>();
        // A refusal once the group is known is written too, with its sentence.
        assert_eq!(entries("XProtect view created"), [
            ("Private / gates: 2 cells, 0 cameras put in (There is a view named “gates” in this folder already)".to_string(), false),
            ("Private / Yard: 2 cells, 1 camera put in".to_string(), true),
        ]);
        let saved = entries("XProtect view saved");
        assert_eq!(saved[..4], [
            ("Private / Gates: name: \"Gates\" -> \"Gates west\"".to_string(), true),
            ("Private / Gates west (This view was changed by somebody else meanwhile. It is shown as it is now; make the change again)".to_string(), false),
            ("Private / Gates west (There is a view named “yard” in this folder already)".to_string(), false),
            ("Private / Gates west: 2 cells, 1 camera put in, 1 kept; made anew".to_string(), true),
        ]);
        let saved = saved[2..].to_vec();
        assert!(saved[2].0.starts_with("Private / Gates west: 1 cell, 0 cameras put in, 1 kept; made anew as \"Gates west (saving ") && saved[2].0.ends_with("\", but the old view could not be deleted, both are there (Milestone did not accept this: the view is in use)") && !saved[2].1, "{saved:?}");
        assert!(entries("XProtect view deleted")[0].0.starts_with("Private / Gates west (saving "));
    }

    #[tokio::test]
    async fn a_view_of_xprotect_is_not_made_directly_in_a_top_group_or_another_users_private_group() {
        let (base, milestone) = views_milestone();
        let (app, at) = served("xviews-top", Some(&base), true).await;
        let tester = [("Cookie", "oxc_session=tok"), ("Content-Type", "application/json")];
        let grid = json!({ "cols": 1, "rows": 1, "cells": [{ "x": 0, "y": 0, "w": 1, "h": 1 }] });
        for group in [XV_TOP, XV_ANNA] {
            let path = format!("/api/viewing/xprotect/groups/{group}/views");
            assert_eq!(ask(at, "POST", &path, &tester, &json!({ "name": "Yard", "grid": grid, "cells": [XV_CAM] }).to_string()).await,
                (400, "Views are made in the private group or in a group inside a top group.".into()));
        }
        assert!(milestone.lock().unwrap().sent.is_empty());
        // Refused before anything was sent, and still written: somebody tried.
        let entries = || app.store.audit_page("XProtect view created", 0, 10).0.into_iter().rev().map(|e| (e.detail, e.success)).collect::<Vec<_>>();
        assert_eq!(entries(), [
            ("Guards / Yard: 1 cell, 1 camera put in (Views are made in the private group or in a group inside a top group)".to_string(), false),
            ("Private / Yard: 1 cell, 1 camera put in (Views are made in the private group or in a group inside a top group)".to_string(), false),
        ]);
        // The user's own private group, at the top too, takes it.
        let path = format!("/api/viewing/xprotect/groups/{XV_GROUP}/views");
        assert_eq!(ask(at, "POST", &path, &tester, &json!({ "name": "Yard", "grid": grid, "cells": [XV_CAM] }).to_string()).await.0, 200);
    }

    #[tokio::test]
    async fn a_view_milestone_made_without_saying_its_id_is_found_by_its_name_in_its_group() {
        let (base, milestone) = views_milestone();
        let (app, at) = served("xviews-silent", Some(&base), true).await;
        let tester = [("Cookie", "oxc_session=tok"), ("Content-Type", "application/json")];
        milestone.lock().unwrap().silent = true;
        let grid = json!({ "cols": 1, "rows": 1, "cells": [{ "x": 0, "y": 0, "w": 1, "h": 1 }] });
        let path = format!("/api/viewing/xprotect/groups/{XV_GROUP}/views");
        let (status, made, _) = ask_cookie(at, "POST", &path, &tester, &json!({ "name": "Yard", "grid": grid, "cells": [XV_CAM] }).to_string()).await;
        assert_eq!((status, &made["view"]["id"], &made["view"]["name"]), (200, &json!("dddddddd-0000-4000-8000-0000000000c1"), &json!("Yard")), "{made}");
        let entries = app.store.audit_page("XProtect view created", 0, 10).0.into_iter().map(|e| (e.detail, e.success)).collect::<Vec<_>>();
        assert_eq!(entries, [("Private / Yard: 1 cell, 1 camera put in".to_string(), true)]);
    }

    /// Folders of the stand-in below: a role's group at the top, the user's private group, and folders in both.
    const VF_NIGHT: &str = "dddddddd-0000-4000-8000-0000000000e1";
    const VF_DOORS: &str = "dddddddd-0000-4000-8000-0000000000e2";

    /// What the stand-in of folders holds and was sent.
    #[derive(Default)]
    struct Folders {
        /// (id, name, the group it is in; "" at the top)
        groups: Vec<(String, String, String)>,
        views: Vec<Value>,
        sent: Vec<String>,
        bodies: Vec<Value>,
        made: u32,
        /// Views whose deletion Milestone refuses.
        stuck: Vec<String>,
        /// Milestone answers a rename and keeps the old name.
        deaf: bool,
    }

    /// A Milestone with view groups inside others, as the views of 2026 R2 were measured and as making,
    /// renaming and deleting a folder is expected to be (not measured): `POST viewGroups/<id>/viewGroups`,
    /// `PATCH viewGroups/<id>`, `DELETE viewGroups/<id>`. Views directly in a group at the top are listed
    /// only by `viewGroups/<id>/views`, as measured.
    fn folders_milestone() -> (String, Arc<Mutex<Folders>>) {
        let view = |id: &str, name: &str, group: &str| json!({ "id": id, "name": name, "lastModified": "2026-12-01T10:00:00.0000000Z", "shortcut": "", "viewLayoutType": "VideoOS.RemoteClient.Application.Data.ViewLayouts.ViewLayout1x1, VideoOS.RemoteClient.Application", "layoutCustomId": "x", "layoutIcon": "icon",
            "layoutViewItems": "<ViewItems><ViewItem><Position><X>0</X><Y>0</Y></Position><Size><Width>1000</Width><Height>1000</Height></Size></ViewItem></ViewItems>",
            "viewItem": [{ "viewItemPosition": 0, "viewItemDefinitionXml": "<viewitem id=\"m1\" displayname=\"Map\" type=\"VideoOS.RemoteClient.Plugin.Map.MapViewItem, VideoOS.RemoteClient.Plugin.Map\"><iteminfo mapguid=\"m\" /></viewitem>" }],
            "relations": { "parent": { "type": "viewGroups", "id": group }, "self": { "type": "views", "id": id } } });
        let groups = vec![(XV_GROUP.to_string(), "[BASIC]\\shifter".to_string(), String::new()), (VF_NIGHT.into(), "Night".into(), XV_GROUP.into()), (XV_TOP.into(), "Guards".into(), String::new()), (VF_DOORS.into(), "Doors".into(), XV_TOP.into()), (XV_ANNA.into(), "[BASIC]\\anna".into(), String::new())];
        let state = Arc::new(Mutex::new(Folders { groups, views: vec![view(XV_GATES, "Gates", XV_GROUP), view("dddddddd-0000-4000-8000-0000000000b2", "Gates", VF_DOORS)], ..Default::default() }));
        let held = state.clone();
        let base = stand_in(move |head, body| {
            let line = head.lines().next().unwrap_or("").to_string();
            if line.contains("/API/IDP/connect/token") {
                return (200, json!({ "access_token": "h.e30.t", "expires_in": 3600 }).to_string());
            }
            let method = line.split(' ').next().unwrap_or("").to_string();
            let path = line.split(' ').nth(1).unwrap_or("").trim_start_matches("/api/rest/v1/").to_string();
            let asked: Value = serde_json::from_str(body).unwrap_or(Value::Null);
            let mut all = held.lock().unwrap();
            if method != "GET" {
                all.sent.push(format!("{method} {path}"));
                all.bodies.push(asked.clone());
            }
            let not_found = (404, json!({ "error": { "httpCode": 404, "details": [{ "errorText": "Path not found" }] } }).to_string());
            let group_of = |all: &Folders, id: &str| all.groups.iter().find(|g| g.0 == id).cloned();
            let parts: Vec<&str> = path.split(['/', '?']).collect();
            match (method.as_str(), parts.as_slice()) {
                ("GET", ["sites"]) => (200, "{\"array\":[{\"name\":\"stand-in\",\"version\":\"26.2\"}]}".into()),
                ("GET", ["roles"]) | ("GET", ["basicUsers"]) => (200, "{\"array\":[]}".into()),
                ("GET", ["viewGroups", id, "views"]) => match group_of(&all, id) {
                    Some(_) => (200, json!({ "array": all.views.iter().filter(|v| v["relations"]["parent"]["id"] == json!(id)).collect::<Vec<_>>() }).to_string()),
                    None => not_found,
                },
                ("GET", ["viewGroups", id, _]) => match group_of(&all, id) {
                    Some((id, name, parent)) => {
                        let mut data = json!({ "id": id, "name": name, "displayName": if name.contains('\\') { "Private" } else { name.as_str() }, "relations": { "self": { "type": "viewGroups", "id": id } },
                            "viewGroups": all.groups.iter().filter(|g| g.2 == id).map(|g| json!({ "id": g.0, "name": g.1 })).collect::<Vec<_>>() });
                        if !parent.is_empty() {
                            data["relations"]["parent"] = json!({ "type": "viewGroups", "id": parent });
                            data["views"] = json!(all.views.iter().filter(|v| v["relations"]["parent"]["id"] == json!(id)).collect::<Vec<_>>());
                        }
                        (200, json!({ "data": data }).to_string())
                    }
                    None => not_found,
                },
                ("POST", ["viewGroups", id, "viewGroups"]) => {
                    all.made += 1;
                    let new = format!("dddddddd-0000-4000-8000-0000000000f{}", all.made);
                    all.groups.push((new.clone(), asked["name"].as_str().unwrap_or("").to_string(), id.to_string()));
                    (201, json!({ "result": { "id": new, "state": "Success" } }).to_string())
                }
                ("PATCH", ["viewGroups", id]) => {
                    let deaf = all.deaf;
                    match all.groups.iter_mut().find(|g| g.0 == *id) {
                        Some(g) => { if !deaf { g.1 = asked["name"].as_str().unwrap_or("").to_string(); } (200, "{}".into()) }
                        None => not_found,
                    }
                }
                ("DELETE", ["viewGroups", id]) => { let id = id.to_string(); all.groups.retain(|g| g.0 != id); (200, "{\"state\":\"Success\"}".into()) }
                ("POST", ["viewGroups", id, "views"]) => {
                    if all.views.iter().any(|v| v["name"] == asked["name"] && v["relations"]["parent"]["id"] == json!(id)) {
                        return (400, json!({ "error": { "httpCode": 400, "details": [{ "errorText": "Bad request: Property: Name - View name already exists" }] } }).to_string());
                    }
                    all.made += 1;
                    let new = format!("dddddddd-0000-4000-8000-0000000000c{}", all.made);
                    let mut made = asked.clone();
                    made["id"] = json!(new);
                    for (at, item) in made["viewItem"].as_array_mut().into_iter().flatten().enumerate() {
                        item["viewItemPosition"] = json!(at);
                    }
                    made["relations"] = json!({ "parent": { "type": "viewGroups", "id": id }, "self": { "type": "views", "id": new } });
                    all.views.push(made.clone());
                    (201, json!({ "result": made }).to_string())
                }
                ("GET", ["views", id]) => match all.views.iter().find(|v| v["id"] == json!(id)) {
                    Some(v) => (200, json!({ "data": v }).to_string()),
                    None => not_found,
                },
                ("DELETE", ["views", id]) => {
                    if all.stuck.contains(&id.to_string()) {
                        return (400, json!({ "error": { "httpCode": 400, "details": [{ "errorText": "The view is in use" }] } }).to_string());
                    }
                    let id = id.to_string();
                    all.views.retain(|v| v["id"] != json!(id));
                    (200, "{\"state\":\"Success\"}".into())
                }
                _ => not_found,
            }
        });
        (base, state)
    }

    #[tokio::test]
    async fn a_folder_of_views_is_made_renamed_and_deleted_only_while_empty_and_activity_says_each() {
        let (base, milestone) = folders_milestone();
        let (app, at) = served("folders", Some(&base), true).await;
        // A user of its own: the limit of view changes a minute is kept per user, and other tests change views too.
        sign_in(&app, "shift", "shifter", true, &base);
        let tester = [("Cookie", "oxc_session=shift"), ("Content-Type", "application/json")];
        let new_in = |group: &str| format!("/api/viewing/xprotect/groups/{group}/groups");
        let one = |group: &str| format!("/api/viewing/xprotect/groups/{group}");
        let sent = || milestone.lock().unwrap().sent.clone();
        // Not for who is not signed in, nor from another page.
        assert_eq!(ask(at, "POST", &new_in(XV_GROUP), &[("Content-Type", "application/json")], "{}").await.0, 401);
        assert_eq!(ask(at, "DELETE", &one(VF_NIGHT), &[("Cookie", "oxc_session=tok"), ("Origin", "https://evil.example")], "").await.0, 403);
        // Checked before anything is sent: a name, not one the folder has, not in the private group of somebody else.
        assert_eq!(ask(at, "POST", &new_in(XV_GROUP), &tester, r#"{ "name": " " }"#).await, (400, "A folder needs a name of at most 80 characters.".into()));
        assert_eq!(ask(at, "POST", &new_in(XV_GROUP), &tester, r#"{ "name": "night" }"#).await, (409, "There is a folder named “night” here already.".into()));
        assert_eq!(ask(at, "POST", &new_in(XV_ANNA), &tester, r#"{ "name": "Yard" }"#).await, (400, "Folders are not made in the private group of somebody else.".into()));
        assert!(sent().is_empty());
        // In the private group, in a folder inside a group at the top, and directly in a group at the top (where the Smart Client keeps its views).
        let (status, made, _) = ask_cookie(at, "POST", &new_in(XV_GROUP), &tester, r#"{ "name": "Yard" }"#).await;
        assert_eq!((status, &made["group"]["name"], &made["parent"]), (200, &json!("Yard"), &json!(XV_GROUP)), "{made}");
        let yard = made["group"]["id"].as_str().unwrap().to_string();
        assert_eq!(ask(at, "POST", &new_in(VF_DOORS), &tester, r#"{ "name": "Back" }"#).await.0, 200);
        assert_eq!(ask(at, "POST", &new_in(XV_TOP), &tester, r#"{ "name": "Gate" }"#).await.0, 200);
        assert_eq!(sent(), [format!("POST viewGroups/{XV_GROUP}/viewGroups"), format!("POST viewGroups/{VF_DOORS}/viewGroups"), format!("POST viewGroups/{XV_TOP}/viewGroups")]);
        assert_eq!(milestone.lock().unwrap().bodies[0], json!({ "name": "Yard", "description": "" }));
        // Renamed in place and read back; not the private group or a group at the top, nor to the name of another folder beside it.
        let (status, renamed, _) = ask_cookie(at, "PUT", &one(&yard), &tester, r#"{ "name": "Yard west" }"#).await;
        assert_eq!((status, &renamed["group"]["name"]), (200, &json!("Yard west")), "{renamed}");
        assert_eq!(sent().last().unwrap(), &format!("PATCH viewGroups/{yard}"));
        assert_eq!(ask(at, "PUT", &one(XV_GROUP), &tester, r#"{ "name": "Mine" }"#).await, (409, "The private group and the groups at the top are not renamed here.".into()));
        assert_eq!(ask(at, "PUT", &one(&yard), &tester, r#"{ "name": "NIGHT" }"#).await, (409, "There is a folder named “NIGHT” here already.".into()));
        // Milestone answers and keeps the old name: said, not taken for done.
        milestone.lock().unwrap().deaf = true;
        assert_eq!(ask(at, "PUT", &one(&yard), &tester, r#"{ "name": "Yard east" }"#).await, (502, "Milestone took the change, but the folder is still called “Yard west”".into()));
        // Deleted only while empty: what is in it is said, and nothing is sent.
        let before = sent().len();
        assert_eq!(ask(at, "DELETE", &one(VF_NIGHT), &tester, "").await.0, 200, "an empty folder");
        assert_eq!(ask(at, "DELETE", &one(VF_DOORS), &tester, "").await, (409, "This folder is not empty: it holds 1 folder and 1 view. Move or delete them first.".into()));
        assert_eq!(ask(at, "DELETE", &one(XV_GROUP), &tester, "").await, (409, "The private group and the groups at the top are not deleted here.".into()));
        assert_eq!(sent()[before..], [format!("DELETE viewGroups/{VF_NIGHT}")]);
        let entries = |what: &str| app.store.audit_page(what, 0, 20).0.into_iter().rev().filter(|e| e.action == what).map(|e| (e.detail, e.success)).collect::<Vec<_>>();
        assert_eq!(entries("View group created"), [
            ("Private / night (There is a folder named “night” here already)".to_string(), false),
            ("[BASIC]\\anna / Yard (Folders are not made in the private group of somebody else)".to_string(), false),
            ("Private / Yard".to_string(), true),
            ("Doors / Back".to_string(), true),
            ("Guards / Gate".to_string(), true),
        ]);
        assert_eq!(entries("View group renamed"), [
            ("Private / Yard: name: \"Yard\" -> \"Yard west\"".to_string(), true),
            ("Private: name: \"Private\" -> \"Mine\" (The private group and the groups at the top are not renamed here)".to_string(), false),
            ("Private / Yard west: name: \"Yard west\" -> \"NIGHT\" (There is a folder named “NIGHT” here already)".to_string(), false),
            ("Private / Yard west: name: \"Yard west\" -> \"Yard east\" (Milestone took the change, but the folder is still called “Yard west”)".to_string(), false),
        ]);
        assert_eq!(entries("View group deleted"), [
            ("Private / Night".to_string(), true),
            ("Guards / Doors (This folder is not empty: it holds 1 folder and 1 view. Move or delete them first)".to_string(), false),
            ("Private (The private group and the groups at the top are not deleted here)".to_string(), false),
        ]);
    }

    #[tokio::test]
    async fn a_view_moves_to_another_folder_made_anew_there_whole_and_a_name_the_folder_has_is_refused_first() {
        let (base, milestone) = folders_milestone();
        let (app, at) = served("move-views", Some(&base), true).await;
        // A user of its own: the limit of view changes a minute is kept per user, and other tests change views too.
        sign_in(&app, "shift", "shifter", true, &base);
        let tester = [("Cookie", "oxc_session=shift"), ("Content-Type", "application/json")];
        let move_ = |id: &str| format!("/api/viewing/xprotect/views/{id}/move");
        let to = |group: &str| json!({ "group": group }).to_string();
        // A folder that has a view of that name already: refused before anything is sent; so is the folder it is in, and a role's group at the top.
        assert_eq!(ask(at, "POST", &move_(XV_GATES), &tester, &to(VF_DOORS)).await, (409, "There is a view named “Gates” in this folder already.".into()));
        assert_eq!(ask(at, "POST", &move_(XV_GATES), &tester, &to(XV_GROUP)).await, (400, "The view is in this folder already.".into()));
        assert_eq!(ask(at, "POST", &move_(XV_GATES), &tester, &to(XV_TOP)).await, (400, "Views are made in the private group or in a group inside a top group.".into()));
        assert!(milestone.lock().unwrap().sent.is_empty());
        // Made anew in the folder, every cell as it was (with an id of its own), then the old one deleted.
        let (status, moved, _) = ask_cookie(at, "POST", &move_(XV_GATES), &tester, &to(VF_NIGHT)).await;
        assert_eq!((status, &moved["view"]["name"], &moved["group"], &moved["replaced"], &moved["view"]["cells"][0]["other"]), (200, &json!("Gates"), &json!(VF_NIGHT), &json!(XV_GATES), &json!("Map")), "{moved}");
        let new_id = moved["view"]["id"].as_str().unwrap().to_string();
        let (sent, bodies) = { let m = milestone.lock().unwrap(); (m.sent.clone(), m.bodies.clone()) };
        assert_eq!(sent, [format!("POST viewGroups/{VF_NIGHT}/views"), format!("DELETE views/{XV_GATES}")]);
        let map = bodies[0]["viewItem"][0]["viewItemDefinitionXml"].as_str().unwrap();
        assert!(map.contains("mapguid=\"m\"") && !map.contains("id=\"m1\"") && bodies[0]["layoutViewItems"].as_str().unwrap().contains("<Width>1000</Width>") && bodies[0]["viewLayoutType"].as_str().unwrap().contains("ViewLayout1x1"), "{}", bodies[0]);
        // The old one cannot be deleted: both are there, and the answer and Activity say so.
        milestone.lock().unwrap().stuck.push(new_id.clone());
        let (status, both, _) = ask_cookie(at, "POST", &move_(&new_id), &tester, &to(XV_GROUP)).await;
        assert_eq!(status, 502, "{both}");
        assert!(both["error"].as_str().unwrap().starts_with("The view was made in “Private”, but the old one could not be deleted") && both["error"].as_str().unwrap().contains("Both are there now") && both["made"]["id"] != json!(new_id) && both["made"]["group"] == json!(XV_GROUP), "{both}");
        let entries = app.store.audit_page("XProtect view moved", 0, 20).0.into_iter().rev().map(|e| (e.detail, e.success)).collect::<Vec<_>>();
        assert_eq!(entries, [
            ("Private / Gates -> Doors (There is a view named “Gates” in this folder already)".to_string(), false),
            ("Private / Gates -> Private (The view is in this folder already)".to_string(), false),
            ("Private / Gates -> Guards (Views are made in the private group or in a group inside a top group)".to_string(), false),
            ("Private / Gates -> Night".to_string(), true),
            ("Night / Gates -> Private; made there, but the old view could not be deleted, both are there (Milestone did not accept this: the view is in use)".to_string(), false),
        ]);
    }

    #[tokio::test]
    async fn an_xvideo_wall_entry_that_shows_a_view_follows_it_when_the_view_is_moved() {
        let (base, _milestone) = folders_milestone();
        let (app, at) = served("move-views-wall", Some(&base), true).await;
        sign_in(&app, "shift", "shifter", true, &base);
        let tester = [("Cookie", "oxc_session=shift"), ("Content-Type", "application/json")];
        let shows = |name: &str, id: &str| crate::wall::Entry { name: name.into(), show: crate::wall::Show { kind: "xview".into(), id: id.into(), ..Default::default() }, ..Default::default() };
        let mut lobby = shows("Lobby", XV_GATES);
        let mut other = shows("Yard", VF_NIGHT);
        app.store.try_save_wall(&mut lobby).unwrap();
        app.store.try_save_wall(&mut other).unwrap();
        let (status, moved, _) = ask_cookie(at, "POST", &format!("/api/viewing/xprotect/views/{XV_GATES}/move"), &tester, &json!({ "group": VF_NIGHT }).to_string()).await;
        assert_eq!(status, 200, "{moved}");
        let new_id = moved["view"]["id"].as_str().unwrap().to_string();
        let walls = app.store.walls();
        let now = |name: &str| walls.iter().find(|w| w.name == name).unwrap().clone();
        assert_eq!(now("Lobby").show.id, new_id);
        assert!(now("Lobby").modified > lobby.modified);
        assert_eq!(now("Yard"), other, "an entry of another view stays as it was");
        let entries = app.store.audit_page("XProtect view moved", 0, 20).0.into_iter().map(|e| (e.detail, e.success)).collect::<Vec<_>>();
        assert_eq!(entries, [("Private / Gates -> Night; XVideo-Wall entry “Lobby” follows it".to_string(), true)]);
    }

    #[tokio::test]
    async fn the_own_views_of_an_earlier_version_have_no_route_any_more() {
        let (_app, at) = served("no-own-views", None, true).await;
        let tester = [("Cookie", "oxc_session=tok"), ("Content-Type", "application/json")];
        for (method, path) in [("GET", "/api/viewing/views"), ("POST", "/api/viewing/views"), ("PUT", "/api/viewing/views/dddddddd-0000-4000-8000-0000000000b1"), ("DELETE", "/api/viewing/views/dddddddd-0000-4000-8000-0000000000b1")] {
            assert_eq!(ask(at, method, path, &tester, "{}").await.0, 404, "{method} {path}");
        }
    }

    #[tokio::test]
    async fn a_deleted_user_leaves_no_record_of_a_task_at_milestone() {
        let (base, milestone) = tidy_milestone();
        let (app, at) = served("user-records", Some(&base), true).await;
        let tester = [("Cookie", "oxc_session=tok"), ("Content-Type", "application/json")];
        let ward = |sid: &str| UserRef { sid: sid.into(), display_name: "ward".into(), account: "ward".into(), kind: MemberKind::Basic };
        let day = crate::shifts::ShiftDay { users: vec![ward("FFFFFFFF-0000-4000-8000-000000000001"), ward("FFFFFFFF-0000-4000-8000-000000000002")], ..Default::default() };
        app.store.try_save_work_schedule(&mut crate::shifts::WorkSchedule { name: "Nights".into(), days: [("2026-12-07".to_string(), day)].into(), ..Default::default() }).unwrap();
        // The task Milestone names for the deletion is followed and its record cleaned up, as every other.
        assert_eq!(ask(at, "DELETE", "/api/basicusers/ffffffff-0000-4000-8000-000000000001", &tester, "").await.0, 200);
        assert_eq!(milestone.lock().unwrap().sent, ["DELETE basicUsers/ffffffff-0000-4000-8000-000000000001", "POST tasks/7?task=TaskCleanup"]);
        assert!(app.store.open_tasks().is_empty() && app.store.audit_page("Basic user deleted", 0, 10).0[0].success);
        // Off the work schedules too: nobody is on shift who no longer exists.
        assert_eq!(app.store.work_schedules()[0].days["2026-12-07"].users.iter().map(|u| u.sid.as_str()).collect::<Vec<_>>(), ["FFFFFFFF-0000-4000-8000-000000000002"]);
        // Activity names the user, not its id.
        assert_eq!(app.store.audit_page("Basic user deleted", 0, 10).0[0].detail, "ward-night");
        // The timer: the records Milestone leaves of users deleted elsewhere, and only those. Not
        // one that still runs, failed, is cleaned up already or is of another type.
        milestone.lock().unwrap().sent.clear();
        let service = app.conn.client().unwrap();
        assert_eq!(devadmin::clean_left_user_records(&app.store, &service, Duration::ZERO).await, 2);
        assert_eq!(milestone.lock().unwrap().sent, ["POST tasks/11?task=TaskCleanup", "POST tasks/16?task=TaskCleanup"]);
        let lines = crate::log::seen();
        assert!(lines.iter().any(|l| l.contains("cleaned up the record of task 16 (DeleteIdpUser) that a deleted user left")));
        // The current tasks: only the one still working, and of it only its name, type, state and progress.
        let (status, body) = ask(at, "GET", "/api/tasks", &tester, "").await;
        assert_eq!((status, serde_json::from_str::<Value>(&body).unwrap()), (200, json!({ "count": 1, "tasks": [{ "id": "12", "stop": false, "name": "Delete user in Identity Provider", "kind": "DeleteIdpUser", "state": "InProgress", "progress": 100.0 }] })));
        // One this service started for this user says what it is about; for anybody else, or of another server, nothing more.
        app.store.task_opened("12", "Retrieving the recordings", &base, "tester", "Gate: 2026-12-18T17:00:00+01:00 to 2026-12-18T17:01:00+01:00");
        let about = |body: String| serde_json::from_str::<Value>(&body).unwrap()["tasks"][0]["about"].clone();
        assert_eq!(about(ask(at, "GET", "/api/tasks", &tester, "").await.1), json!("Gate: 2026-12-18T17:00:00+01:00 to 2026-12-18T17:01:00+01:00"));
        for (user, server) in [("anna", base.as_str()), ("tester", "https://vms.example")] {
            app.store.task_closed("12");
            app.store.task_opened("12", "Retrieving the recordings", server, user, "Gate");
            assert_eq!(about(ask(at, "GET", "/api/tasks", &tester, "").await.1), Value::Null, "{user} {server}");
        }
        app.store.task_closed("12");
        // A list that cannot be read: nothing is cleaned up by guessing, and the page is told Milestone's refusal.
        milestone.lock().unwrap().sent.clear();
        milestone.lock().unwrap().tasks_hidden = true;
        assert_eq!(devadmin::clean_left_user_records(&app.store, &service, Duration::ZERO).await, 0);
        assert!(milestone.lock().unwrap().sent.is_empty());
        assert_eq!(ask(at, "GET", "/api/tasks", &tester, "").await.0, 403);
    }

    #[tokio::test]
    async fn only_a_task_known_to_stop_cleanly_is_stopped_and_once_while_it_runs() {
        let (base, milestone) = tidy_milestone();
        let (app, at) = served("task-stop", Some(&base), true).await;
        let tester = [("Cookie", "oxc_session=tok"), ("Content-Type", "application/json")];
        app.store.task_opened("19", "Retrieving the recordings", &base, "tester", "Gate");
        let stop = |id: &'static str| async move { ask(at, "POST", &format!("/api/tasks/{id}/stop"), &tester, "").await };
        assert_eq!(stop("18").await.0, 409);
        assert_eq!(stop("7").await, (409, "This task has ended already.".into()));
        assert_eq!((stop("99").await.0, stop("12_x").await.0), (404, 404));
        // A replacement of hardware, a deletion, a type nobody knows: not stopped from here, said, and written as refused.
        let not_here = "This kind of task is not stopped from here: what a stop would leave of it is not known. The Management Client can stop it.";
        for id in ["20", "12", "21"] {
            assert_eq!(stop(id).await, (409, not_here.into()), "{id}");
        }
        assert!(milestone.lock().unwrap().sent.is_empty(), "nothing was sent to Milestone");
        let refused: Vec<_> = app.store.audit_page("Task stopped", 0, 10).0.into_iter().filter(|e| !e.success && e.detail.contains("not stopped from here")).collect();
        assert_eq!(refused.len(), 3);
        // The type whose stop was measured.
        let (status, body) = stop("19").await;
        assert_eq!((status, serde_json::from_str::<Value>(&body).unwrap()), (200, json!({ "ok": true, "stopped": true })));
        assert_eq!(stop("19").await.0, 409);
        assert_eq!(milestone.lock().unwrap().sent, ["POST tasks/19?task=TaskStop"]);
        assert!(app.store.open_tasks()[0].told, "its end is not told a second time");
        let entries: Vec<_> = app.store.audit_page("Task stopped", 0, 10).0.into_iter().filter(|e| e.success).map(|e| e.detail).collect();
        assert_eq!(entries.len(), 1, "{entries:?}");
        assert!(entries[0].ends_with("(Gate)"), "{entries:?}");
    }

    #[tokio::test]
    async fn what_milestone_does_not_accept_is_the_fault_of_the_request_and_says_why() {
        let (base, _) = tidy_milestone();
        let (app, at) = served("refused-400", Some(&base), true).await;
        let tester = [("Cookie", "oxc_session=tok"), ("Content-Type", "application/json"), ("X-Request-Id", "rid0refused01")];
        // A password Milestone finds too simple: 400 with its reason, without its code; a WARN line, no ERROR.
        assert_eq!(ask(at, "POST", "/api/basicusers", &tester, "{\"name\":\"new\",\"password\":\"Simple-0-Unique-7731\"}").await, (400, "Milestone did not accept this: password not complex enough".into()));
        let lines = lines_of("rid0refused01");
        assert!(lines.iter().any(|l| l.0 == "WARN" && l.1 == "api" && l.2.contains("status=400")) && !lines.iter().any(|l| l.0 == "ERROR"), "{lines:?}");
        assert!(!crate::log::seen().iter().any(|l| l.contains("Simple-0-Unique-7731")));
        // What was refused is in Activity too, with the name and nothing of the password.
        assert_eq!(app.store.audit_page("Basic user created", 0, 10).0.iter().map(|a| (a.detail.as_str(), a.success)).collect::<Vec<_>>(), [("new (Milestone did not accept this: password not complex enough)", false)]);
        // Milestone cuts a longer name off without a word: refused before it is asked.
        let long = "n".repeat(257);
        for (path, what, body) in [("/api/basicusers", "A basic user", json!({ "name": long, "password": "x" })), ("/api/roleeditor/roles", "A role", json!({ "name": long }))] {
            assert_eq!(ask(at, "POST", path, &tester, &body.to_string()).await, (400, format!("{what} needs a name of up to 256 characters.")), "{path}");
        }
        let ms = |message: &str, status| MsError { message: message.into(), status, bad_login: false };
        let said = |e: ApiError| (e.0.as_u16(), e.1["error"].as_str().unwrap_or("").to_string());
        assert_eq!(said(ms("PATCH roles/1 failed (400): The Name property is not set. VMO60004", Some(400)).into()), (400, "Milestone did not accept this: the Name property is not set".into()));
        assert_eq!(said(ms("DELETE cameraGroups/1 failed (400): ", Some(400)).into()), (400, "Milestone did not accept this and gave no reason".into()));
        // What it does not allow stays a 403; a reading it does not take, a fault of its own and no answer stay a 502.
        assert_eq!(said(ms("POST roles failed (403): You do not have sufficient permissions to complete the operation.", Some(403)).into()).0, 403);
        assert_eq!((said(ms("GET cameras?x failed (400): SQL", Some(400)).into()).0, said(ms("POST roles failed (500): boom", Some(500)).into()).0, said(ms("https://vms.example did not answer", None).into()).0), (502, 502, 502));

        // No number of the operating system leaves the service: not in an answer, not in Activity. The log keeps it.
        let refused = "https://vms.example did not answer: No connection could be made because the target machine actively refused it. (os error 10061)";
        let answer = fail(StatusCode::BAD_GATEWAY, refused).into_response();
        assert_eq!(answer.extensions().get::<Said>().map(|s| s.0.as_str()), Some(refused));
        let answer = without_os_errors(answer).await;
        let body = axum::body::to_bytes(answer.into_body(), usize::MAX).await.unwrap();
        assert_eq!(serde_json::from_slice::<Value>(&body).unwrap(), json!({ "error": "https://vms.example did not answer: No connection could be made because the target machine actively refused it." }));
        crate::log::with("rid0oserror01".into(), async { app.store.audit("tester", "Stand-in of a failure", refused, false) }).await;
        assert_eq!(app.store.audit_page("Stand-in of a failure", 0, 1).0[0].detail, refused.trim_end_matches(" (os error 10061)"));
        assert!(lines_of("rid0oserror01").iter().any(|l| l.1 == "audit" && l.2.contains("os error 10061")));
    }

    #[tokio::test]
    async fn an_export_is_downloaded_by_its_owner_with_the_export_permission_and_deleted_with_the_whole_download() {
        let fake = fake_milestone();
        let (app, at) = served("export-download", Some(&fake.base), true).await;
        let (boss, sub) = (log_in(at, "boss", "pw", false).await.2, log_in(at, "sub", "pw", false).await.2);
        let bytes: Vec<u8> = (0..700_000u32).map(|i| (i % 249) as u8).collect();
        let job = app.exports.plant("boss", CAM1, "Gate", &bytes);
        let file = format!("/api/exports/{}/file", job.id);
        let length = app.exports.package(&job).await.unwrap().length;
        let entries = || app.store.audit_page("Export downloaded", 0, 10).0;
        let deleted = || app.store.audit_page("", 0, 100).0.iter().filter(|e| e.action == "Export deleted").count();
        // Not signed in, and somebody else: nothing, and the export stays.
        assert_eq!(ask(at, "GET", &file, &[], "").await.0, 401);
        assert_eq!(ask(at, "GET", &file, &[("Cookie", &sub)], "").await, (404, "This export no longer exists".into()));
        // The page asks first (HEAD): the length, no file, no entry, and nothing is deleted.
        let (status, head, body) = ask_whole(at, "HEAD", &file, &[("Cookie", &boss)], "").await;
        assert_eq!((status, header(&head, "content-length"), body.len()), (200, Some(length.to_string().as_str()), 0));
        // A part of the file is not handed out: whoever asks for a range gets the whole file, so no part ever counts as the download.
        // Here the reader goes away after the begin of a file that is far larger than what a connection holds on its way: the export stays.
        let large = app.exports.plant("boss", CAM1, "Gate", &vec![7u8; 48 * 1024 * 1024]);
        let large_length = app.exports.package(&large).await.unwrap().length.to_string();
        {
            let mut stream = tokio::net::TcpStream::connect(at).await.unwrap();
            stream.write_all(wire(at, "GET", &format!("/api/exports/{}/file", large.id), &[("Cookie", &boss), ("Range", "bytes=0-99")], "").as_bytes()).await.unwrap();
            let mut some = [0u8; 2000];
            stream.read_exact(&mut some).await.unwrap();
            assert!(String::from_utf8_lossy(&some).starts_with("HTTP/1.1 200") && header(&String::from_utf8_lossy(&some[..300]), "content-length") == Some(large_length.as_str()));
        }
        for _ in 0..300 {
            if !entries().is_empty() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let said = entries();
        assert!(said.len() == 1 && !said[0].success && said[0].detail.starts_with("Gate: the download stopped after ") && said[0].detail.ends_with("; the export is kept"), "{said:?}");
        assert_eq!(app.exports.list("boss").len(), 2);
        assert_eq!(ask(at, "DELETE", &format!("/api/exports/{}", large.id), &[("Cookie", &boss), ("Origin", &format!("http://{at}"))], "").await.0, 200);

        // The whole download: every byte, with one entry that says when the export goes; it stays in the list for that time and can be had again.
        let (status, head, body) = ask_whole(at, "GET", &file, &[("Cookie", &boss), ("X-Request-Id", "rid0export01")], "").await;
        assert!(status == 200 && body.len() as u64 == length && crate::export::tests::unzip(&body)[1].1 == bytes && header(&head, "content-disposition").is_some_and(|d| d.starts_with("attachment; filename=\"Gate ")), "{head}");
        for _ in 0..300 {
            if entries().len() == 2 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let said = entries();
        let whole: Vec<_> = said.iter().filter(|e| e.success).collect();
        assert!(said.len() == 2 && whole.len() == 1 && whole[0].user == "boss" && whole[0].rid == "rid0export01" && whole[0].detail == format!("Gate: {}; the export is deleted 10 minutes after its first download", crate::export::size_text(length)), "{said:?}");
        assert!(app.exports.list("boss").len() == 1 && app.exports.list("boss")[0]["downloaded"].is_i64() && app.exports.file("boss", &job.id.to_string()).is_some());
        assert_eq!(deleted(), 1);
        assert_eq!(ask(at, "HEAD", &file, &[("Cookie", &boss)], "").await.0, 200);

        // The Export permission is asked at the download: without it the file is not handed out, and the export stays to be deleted.
        let own = app.exports.plant("sub", CAM2, "Yard", b"no export permission here");
        let file = format!("/api/exports/{}/file", own.id);
        assert_eq!(ask(at, "GET", &file, &[("Cookie", &sub)], "").await, (403, viewing::EXPORT_NO_LONGER.into()));
        assert_eq!(ask(at, "HEAD", &file, &[("Cookie", &sub)], "").await.0, 403);
        assert_eq!((app.exports.list("sub").len(), entries().len()), (1, 2));
        assert_eq!(ask(at, "DELETE", &format!("/api/exports/{}", own.id), &[("Cookie", &sub), ("Origin", &format!("http://{at}"))], "").await.0, 200);
        assert_eq!((app.exports.list("sub").len(), deleted()), (0, 2));
        // The downloaded one can be deleted by hand before its ten minutes are over (and nothing of it is left for the next run of this test).
        assert_eq!(ask(at, "DELETE", &format!("/api/exports/{}", job.id), &[("Cookie", &boss), ("Origin", &format!("http://{at}"))], "").await.0, 200);
        assert!(app.exports.list("boss").is_empty() && deleted() == 3);
    }

    #[tokio::test]
    async fn the_sound_of_a_camera_needs_the_rights_to_the_camera_and_to_its_microphone() {
        use tokio_tungstenite::tungstenite::client::IntoClientRequest;
        use tokio_tungstenite::tungstenite::Error as WsError;
        const MIC: &str = "dddddddd-0000-4000-8000-000000000001";
        let mask = Arc::new(std::sync::atomic::AtomicU64::new(1));
        let says = mask.clone();
        let milestone = stand_in(move |head, _| {
            let path = head.split(' ').nth(1).unwrap_or("");
            let on = |id: &str, mask: u64| (200, json!({ "data": { "isAdministrator": false, "objectPermissions": [{ "id": id, "mask": mask }] } }).to_string());
            let rest = path.trim_start_matches("/api/rest/v1/");
            match rest {
                "/API/IDP/connect/token" => (200, TOKEN.into()),
                "sites" => (200, json!({ "array": [{ "name": "Site" }] }).to_string()),
                "securitynamespaces" => {
                    let of = |kind: &str, live: &str| json!({ "id": format!("ns-{kind}"), "resourceType": kind, "securityActions": [{ "name": "GENERIC_READ", "securityMask": 1 }, { "name": live, "securityMask": 2 }, { "name": "PLAYBACK", "securityMask": 16 }] });
                    (200, json!({ "array": [of("cameras", "VIEW_LIVE"), of("microphones", "LISTEN")] }).to_string())
                }
                "effectivePermissions/ns-cameras" => on(CAM1, 19),
                "effectivePermissions/ns-microphones" => on(MIC, says.load(std::sync::atomic::Ordering::SeqCst)),
                _ if rest.starts_with(&format!("cameras/{CAM1}/clientSettings")) => (200, json!({ "array": [{ "related": [{ "type": "microphones", "id": MIC }] }] }).to_string()),
                _ if rest.starts_with(&format!("microphones/{MIC}")) => (200, json!({ "data": { "id": MIC, "name": "Gate mic", "enabled": true } }).to_string()),
                _ => (404, String::new()),
            }
        });
        let (app, at) = served("sound-rights", Some(&milestone), true).await;
        sign_in(&app, "ann-tok", "ann", false, &milestone);
        let open = |camera: &'static str, query: &'static str, origin: String| async move {
            let mut request = format!("ws://{at}/api/sound/{camera}{query}").into_client_request().unwrap();
            request.headers_mut().insert("Origin", origin.parse().unwrap());
            request.headers_mut().insert("Cookie", "oxc_session=ann-tok".parse().unwrap());
            match tokio_tungstenite::connect_async(request).await {
                Ok(_) => 101,
                Err(WsError::Http(response)) => response.status().as_u16(),
                Err(e) => panic!("{e}"),
            }
        };
        let own = format!("http://{at}");
        // Read alone is not enough, live or recorded; then each right opens its own.
        assert_eq!((open(CAM1, "", own.clone()).await, open(CAM1, "?recorded=1", own.clone()).await), (403, 403));
        mask.store(1 | 2, std::sync::atomic::Ordering::SeqCst);
        assert_eq!((open(CAM1, "", own.clone()).await, open(CAM1, "?recorded=1", own.clone()).await), (101, 403));
        mask.store(1 | 16, std::sync::atomic::Ordering::SeqCst);
        assert_eq!((open(CAM1, "", own.clone()).await, open(CAM1, "?recorded=1", own.clone()).await), (403, 101));
        // Another site, and a camera the user may not see.
        assert_eq!(open(CAM1, "?recorded=1", "http://other.example".into()).await, 403);
        assert_eq!(open(CAM2, "?recorded=1", own).await, 403);
    }

    #[tokio::test]
    async fn a_metadata_search_says_which_cameras_cannot_be_searched_and_is_for_who_may_play_them() {
        use futures::StreamExt;
        use tokio_tungstenite::tungstenite::{client::IntoClientRequest, Error as WsError, Message};
        const DEVICE: &str = "dddddddd-0000-4000-8000-000000000002";
        // What Milestone relates to the camera, whether the device is enabled, and the rights on it.
        let state = Arc::new(Mutex::new((true, true, 17u64)));
        let says = state.clone();
        let milestone = stand_in(move |head, _| {
            let path = head.split(' ').nth(1).unwrap_or("");
            let on = |id: &str, mask: u64| (200, json!({ "data": { "isAdministrator": false, "objectPermissions": [{ "id": id, "mask": mask }] } }).to_string());
            let (related, enabled, mask) = *says.lock().unwrap();
            match path.trim_start_matches("/api/rest/v1/") {
                "/API/IDP/connect/token" => (200, TOKEN.into()),
                "sites" => (200, json!({ "array": [{ "name": "Site" }] }).to_string()),
                "securitynamespaces" => {
                    let of = |kind: &str| json!({ "id": format!("ns-{kind}"), "resourceType": kind, "securityActions": [{ "name": "GENERIC_READ", "securityMask": 1 }, { "name": "PLAYBACK", "securityMask": 16 }] });
                    (200, json!({ "array": [of("cameras"), of("metadata")] }).to_string())
                }
                "effectivePermissions/ns-cameras" => on(CAM1, 17),
                "effectivePermissions/ns-metadata" => on(DEVICE, mask),
                p if p.starts_with(&format!("cameras/{CAM1}/clientSettings")) => (200, json!({ "array": [{ "related": if related { json!([{ "type": "microphones", "id": CAM2 }, { "type": "metadata", "id": DEVICE }]) } else { json!([]) } }] }).to_string()),
                p if p.starts_with(&format!("metadata/{DEVICE}")) => (200, json!({ "data": { "id": DEVICE, "name": "Gate metadata", "enabled": enabled, "recordingEnabled": true } }).to_string()),
                _ => (404, String::new()),
            }
        });
        let (app, at) = served("metadata-search", Some(&milestone), true).await;
        sign_in(&app, "ann-tok", "ann", false, &milestone);
        let me = [("Cookie", "oxc_session=ann-tok")];
        let check = |cameras: String| async move { ask_json(at, "GET", &format!("/api/archive/search/check?cameras={cameras}&from=1000&to=2000"), &me, "").await };
        let not = |why: &str, said: &str, device: Value| json!({ "not": [{ "camera": CAM1, "why": why, "said": said, "device": device }] });
        // Where the device recorded is not known here (no recording server): the search may try.
        assert_eq!(check(CAM1.into()).await, (200, json!({ "not": [] })));
        for ((related, enabled, mask), answer) in [((true, true, 1), not("right", "You may not play its metadata", Value::Null)), ((true, false, 17), not("off", "Metadata device is disabled", json!(DEVICE))), ((false, true, 17), not("none", "No metadata device", Value::Null))] {
            *state.lock().unwrap() = (related, enabled, mask);
            app.conn.invalidate();
            assert_eq!(check(CAM1.into()).await, (200, answer));
        }
        let other = check(CAM2.into()).await.1;
        assert_eq!(other["not"][0]["why"], "right", "a camera the user may not play: {other}");
        // Not without cameras, for a time that is none, or for longer than a timeline.
        for bad in ["cameras=&from=1&to=2".to_string(), format!("cameras={CAM1}&from=2&to=1"), format!("cameras={CAM1}&from=1"), format!("cameras={CAM1}&from=1&to=604800002")] {
            assert_eq!(ask(at, "GET", &format!("/api/archive/search/check?{bad}"), &me, "").await.0, 400, "{bad}");
        }
        assert_eq!(ask(at, "GET", &format!("/api/archive/search/picture?camera={CAM2}&time=5"), &me, "").await, (403, NO_PLAYBACK.into()));
        // Boxes over the pictures: the same rights, a minute at most.
        let boxes = |query: String| async move { ask_json(at, "GET", &format!("/api/archive/boxes?cameras={query}"), &me, "").await };
        assert_eq!(boxes(format!("{CAM1},{CAM2}&from=1000&to=2000")).await, (200, json!({ "cameras": [{ "why": "none", "said": "No metadata device" }, { "why": "right", "said": "You may not play its metadata" }] })));
        assert_eq!(boxes(format!("{CAM1}&from=1000&to=61001")).await.0, 400);
        // The socket: only from the page itself; it says why a camera was not searched, and that it is done.
        let request = |origin: String| {
            let mut request = format!("ws://{at}/api/archive/search?cameras={CAM1}&from=1000&to=2000").into_client_request().unwrap();
            request.headers_mut().insert("Origin", origin.parse().unwrap());
            request.headers_mut().insert("Cookie", "oxc_session=ann-tok".parse().unwrap());
            request
        };
        assert!(matches!(tokio_tungstenite::connect_async(request("http://other.example".into())).await, Err(WsError::Http(r)) if r.status() == 403));
        let (mut ws, _) = tokio_tungstenite::connect_async(request(format!("http://{at}"))).await.unwrap();
        let mut words = vec![];
        while let Some(Ok(message)) = ws.next().await {
            if let Message::Text(text) = message {
                words.extend(serde_json::from_str::<Value>(text.as_str()).ok());
            }
        }
        assert_eq!(words, [json!({ "type": "done", "camera": 0, "time": 1000, "none": true, "said": "No metadata device", "found": 0, "unnamed": 0 }), json!({ "type": "session", "state": "end", "text": "" })]);
    }

    #[tokio::test]
    async fn an_export_is_played_whole_or_one_range_of_it_and_that_is_no_download() {
        let fake = fake_milestone();
        let (app, at) = served("export-video", Some(&fake.base), true).await;
        let (boss, sub) = (log_in(at, "boss", "pw", false).await.2, log_in(at, "sub", "pw", false).await.2);
        let bytes: Vec<u8> = (0..700_000u32).map(|i| (i % 249) as u8).collect();
        let job = app.exports.plant("boss", CAM1, "Gate", &bytes);
        let video = format!("/api/exports/{}/video", job.id);
        let (status, head, body) = ask_whole(at, "GET", &video, &[("Cookie", &boss)], "").await;
        assert!(status == 200 && body == bytes, "{head}");
        assert_eq!((header(&head, "content-type"), header(&head, "content-disposition"), header(&head, "accept-ranges"), header(&head, "content-length")), (Some("video/x-matroska"), Some("inline"), Some("bytes"), Some("700000")));
        for (asked, first, last) in [("bytes=300000-600000", 300_000, 600_000), ("bytes=-10", 699_990, 699_999), ("bytes=699000-", 699_000, 699_999)] {
            let (status, head, body) = ask_whole(at, "GET", &video, &[("Cookie", &boss), ("Range", asked)], "").await;
            assert!(status == 206 && body == bytes[first..=last], "{asked}: {head}");
            assert_eq!(header(&head, "content-range"), Some(format!("bytes {first}-{last}/700000").as_str()));
        }
        let (status, head, _) = ask_whole(at, "GET", &video, &[("Cookie", &boss), ("Range", "bytes=700000-")], "").await;
        assert_eq!((status, header(&head, "content-range")), (416, Some("bytes */700000")));
        // Somebody else, an export that is not finished, and one whose camera may not be exported: as for the download.
        assert_eq!(ask(at, "GET", &video, &[], "").await.0, 401);
        assert_eq!(ask(at, "GET", &video, &[("Cookie", &sub)], "").await, (404, "This export no longer exists".into()));
        let running = app.exports.plant("boss", CAM1, "Gate", b"half");
        running.status.lock().unwrap().state = "running";
        assert_eq!(ask(at, "GET", &format!("/api/exports/{}/video", running.id), &[("Cookie", &boss)], "").await, (404, "This export no longer exists".into()));
        let own = app.exports.plant("sub", CAM2, "Yard", b"no export permission here");
        let said = ask(at, "GET", &format!("/api/exports/{}/video", own.id), &[("Cookie", &sub)], "").await;
        assert_eq!(said, ask(at, "GET", &format!("/api/exports/{}/file", own.id), &[("Cookie", &sub)], "").await);
        assert_eq!(said.0, 403);
        // Played, it is not downloaded: nothing is written down and it waits for its download as before.
        assert!(app.store.audit_page("Export downloaded", 0, 10).0.is_empty());
        assert!(app.exports.list("boss").iter().all(|e| e["downloaded"].is_null()));
    }

    #[tokio::test]
    async fn an_export_with_sound_is_handed_out_only_while_the_microphone_may_be_exported_too() {
        const MIC: &str = "dddddddd-0000-4000-8000-000000000001";
        let mask = Arc::new(std::sync::atomic::AtomicU64::new(1));
        let says = mask.clone();
        let milestone = stand_in(move |head, _| {
            let path = head.split(' ').nth(1).unwrap_or("");
            match path.trim_start_matches("/api/rest/v1/") {
                "/API/IDP/connect/token" => (200, TOKEN.into()),
                "securitynamespaces" => {
                    let of = |kind: &str| json!({ "id": format!("ns-{kind}"), "resourceType": kind, "securityActions": [{ "name": "GENERIC_READ", "securityMask": 1 }, { "name": "EXPORT", "securityMask": 512 }] });
                    (200, json!({ "array": [of("cameras"), of("microphones")] }).to_string())
                }
                "effectivePermissions/ns-cameras" => (200, json!({ "data": { "isAdministrator": false, "objectPermissions": [{ "id": CAM1, "mask": 513 }] } }).to_string()),
                "effectivePermissions/ns-microphones" => (200, json!({ "data": { "isAdministrator": false, "objectPermissions": [{ "id": MIC.to_uppercase(), "mask": says.load(std::sync::atomic::Ordering::SeqCst) }] } }).to_string()),
                _ => (404, String::new()),
            }
        });
        let (app, at) = served("export-sound", None, true).await;
        let me = sign_in(&app, "ann-tok", "ann", false, &milestone);
        let cookie = [("Cookie", "oxc_session=ann-tok")];
        let loud = format!("/api/exports/{}/file", app.exports.plant_with_sound("ann", CAM1, "Gate", b"with sound", Some(MIC)).id);
        let silent = format!("/api/exports/{}/file", app.exports.plant("ann", CAM1, "Gate", b"without").id);
        assert_eq!(ask(at, "GET", &loud, &cookie, "").await, (403, "Milestone no longer allows you to export the sound of Gate, so this export cannot be downloaded".into()));
        assert_eq!((ask(at, "HEAD", &loud, &cookie, "").await.0, ask(at, "HEAD", &silent, &cookie, "").await.0), (403, 200));
        mask.store(513, std::sync::atomic::Ordering::SeqCst);
        assert_eq!(me.client.may_export_sound().await.unwrap(), Some([MIC.to_string()].into()));
        assert_eq!(ask(at, "HEAD", &loud, &cookie, "").await.0, 200);
    }

    #[tokio::test]
    async fn an_export_of_several_cameras_needs_the_export_permission_of_every_one_and_a_known_format() {
        let fake = fake_milestone();
        let (app, at) = served("export-start", Some(&fake.base), true).await;
        let (boss, sub) = (log_in(at, "boss", "pw", false).await.2, log_in(at, "sub", "pw", false).await.2);
        let now = chrono::Utc::now().timestamp_millis();
        let post = |who: String, body: Value| async move { ask(at, "POST", "/api/exports", &[("Cookie", &who), ("Content-Type", "application/json"), ("Origin", &format!("http://{at}"))], &body.to_string()).await };
        // Who may not export one of the cameras gets nothing started, and is told which camera it is.
        let (status, said) = post(sub.clone(), json!({ "cameras": [CAM1, CAM2], "from": now - 120_000, "to": now - 60_000, "format": "mp4" })).await;
        assert!(status == 403 && said.starts_with("Milestone does not allow you to export the recordings of "), "{status} {said}");
        assert_eq!(post(sub.clone(), json!({ "camera": CAM2, "from": now - 120_000, "to": now - 60_000 })).await, (403, viewing::NO_EXPORT.into()));
        // What is no export is refused before anything is asked of Milestone.
        assert_eq!(post(boss.clone(), json!({ "cameras": [], "from": now - 120_000, "to": now - 60_000 })).await, (400, "Choose at least one camera".into()));
        assert_eq!(post(boss.clone(), json!({ "cameras": [CAM1], "from": now - 120_000, "to": now - 60_000, "format": "avi" })).await, (400, "An export is written as MP4, as Matroska or as still images (JPEG)".into()));
        assert_eq!(post(boss.clone(), json!({ "cameras": [CAM1], "from": now - 120_000, "to": now - 60_000, "format": "jpeg", "every": 2 })).await, (400, "A still image can be taken every 1, 5, 10, 30 or 60 seconds".into()));
        let many: Vec<String> = (0..17).map(|i| format!("cccccccc-0000-4000-8000-{i:012}")).collect();
        assert_eq!(post(boss.clone(), json!({ "cameras": many, "from": now - 120_000, "to": now - 60_000 })).await, (400, "One export holds at most 16 cameras".into()));
        // Counted as asked, before they are looked at: the same camera seventeen times is no smaller export.
        let same = vec![CAM1; 16];
        assert_eq!(post(boss.clone(), json!({ "camera": CAM1, "cameras": same, "from": now - 120_000, "to": now - 60_000 })).await, (400, "One export holds at most 16 cameras".into()));
        assert!(app.exports.list("boss").is_empty() && app.exports.list("sub").is_empty());
        // The limits the page goes by.
        let (status, body) = ask(at, "GET", "/api/exports", &[("Cookie", &boss)], "").await;
        let limits = &serde_json::from_str::<Value>(&body).unwrap()["limits"];
        assert_eq!((status, &limits["minutes"], &limits["cameras"], &limits["every"]), (200, &json!(1440), &json!(16), &json!([1, 5, 10, 30, 60])));
    }

    #[tokio::test]
    async fn the_timeline_of_a_view_is_one_request_and_a_camera_that_may_not_be_looked_up_is_an_empty_row() {
        let fake = fake_milestone();
        let (_app, at) = served("timelines", Some(&fake.base), true).await;
        let sub = log_in(at, "sub", "pw", false).await.2;
        let sub = [("Cookie", sub.as_str())];
        let now = chrono::Utc::now().timestamp_millis();
        let span = format!("from={}&to={}&count=120", now - 3_600_000, now);
        // The first camera may be watched only, the second played back with its sequences (the stand-in has no recording server for it), the third is not the user's to see.
        let third = "cccccccc-0000-4000-8000-000000000003";
        let (status, body) = ask(at, "GET", &format!("/api/archive/timelines?cameras={CAM1},{},{third}&{span}", CAM2.to_uppercase()), &sub, "").await;
        let v: Value = serde_json::from_str(&body).unwrap();
        assert_eq!((status, v["begin"].as_i64(), v["interval"].as_i64(), v["lines"].as_array().map(Vec::len)), (200, Some(now - 3_600_000), Some(30_000), Some(3)));
        assert_eq!((&v["lines"][0], &v["lines"][2]), (&json!({ "camera": CAM1, "said": NO_PLAYBACK }), &json!({ "camera": third, "said": NO_PLAYBACK })));
        // The one that may be looked up was asked about, and what kept it from an answer is its own: the request stands.
        assert!(v["lines"][1]["camera"] == CAM2 && v["lines"][1]["said"].as_str().is_some_and(|s| s != NO_PLAYBACK && s != viewing::NO_SEQUENCES), "{}", v["lines"][1]);
        // What is no request for a timeline is refused as a whole: no camera, too many, no span.
        assert_eq!(ask(at, "GET", &format!("/api/archive/timelines?{span}"), &sub, "").await, (400, "A timeline needs the cameras it is of".into()));
        assert_eq!(ask(at, "GET", &format!("/api/archive/timelines?cameras={}&{span}", vec![CAM1; 65].join(",")), &sub, "").await, (400, "At most 64 cameras can be asked for at once".into()));
        assert_eq!(ask(at, "GET", &format!("/api/archive/timelines?cameras={CAM1}&from=5&to=4"), &sub, "").await, (400, "These are not the times of a timeline".into()));
        assert_eq!(ask(at, "GET", &format!("/api/archive/timelines?cameras=x&{span}"), &sub, "").await.0, 400);
        // A request counts once for the minute, however many cameras it names: 120 are answered (two were, before), the next is not.
        let many = format!("/api/archive/timelines?cameras={}&{span}", vec![CAM1; 16].join(","));
        for n in 0..118 {
            assert_eq!(ask(at, "GET", &many, &sub, "").await.0, 200, "request {n}");
        }
        assert_eq!(ask(at, "GET", &many, &sub, "").await, (429, "Too many requests of this kind. Wait a moment".into()));

        // The moments of a time-lapse follow the same rights; a camera left out is named.
        let lapse = format!("/api/archive/lapse?cameras={CAM1},{CAM2}&from={}&to={}&every=600&mode=continuous", now - 3_600_000, now);
        let (status, body) = ask(at, "GET", &lapse, &sub, "").await;
        let v: Value = serde_json::from_str(&body).unwrap();
        assert_eq!((status, &v["times"], &v["cut"], v["grain"].as_i64(), v["lines"].as_array().map(Vec::len)), (200, &json!([]), &json!(false), Some(1000), Some(2)), "{body}");
        assert_eq!(v["lines"][0], json!({ "camera": CAM1, "said": NO_PLAYBACK }));
        assert_eq!(ask(at, "GET", &lapse.replace("every=600", "every=7"), &sub, "").await.0, 400);
        assert_eq!(ask(at, "GET", &lapse.replace(&format!("to={now}"), "to=1"), &sub, "").await.0, 400);
        for n in 1..30 {
            assert_eq!(ask(at, "GET", &lapse, &sub, "").await.0, 200, "request {n}");
        }
        assert_eq!(ask(at, "GET", &lapse, &sub, "").await.0, 429);
    }

    #[tokio::test]
    async fn a_camera_milestone_does_not_have_is_gone_for_an_administrator_too() {
        let fake = fake_milestone();
        let (app, at) = served("unknown-camera", Some(&fake.base), true).await;
        sign_in(&app, "boss-tok", "boss", true, &fake.base);
        let boss = [("Cookie", "oxc_session=boss-tok"), ("Content-Type", "application/json")];
        let unknown = "cccccccc-0000-4000-8000-0000000000ee";
        let gone = (404, "This camera no longer exists".to_string());
        let now = chrono::Utc::now().timestamp_millis();
        assert_eq!(ask(at, "POST", "/api/exports", &boss, &json!({ "camera": unknown, "from": now - 120_000, "to": now - 60_000 }).to_string()).await, gone);
        assert_eq!(ask(at, "POST", "/api/viewing/snapshot", &boss, &json!({ "camera": unknown }).to_string()).await, gone);
        // On the timeline of a view a camera that is gone is one empty row, not a failed request.
        let lines = ask(at, "GET", &format!("/api/archive/timelines?cameras={unknown}&from={}&to={}", now - 120_000, now), &boss, "").await;
        assert_eq!((lines.0, &serde_json::from_str::<Value>(&lines.1).unwrap()["lines"]), (200, &json!([{ "camera": unknown, "said": "This camera no longer exists" }])));
        assert_eq!(ask(at, "GET", &format!("/api/ptz/{unknown}/capabilities"), &boss, "").await, gone);
        assert!(app.exports.list("boss").is_empty() && app.store.audit_page("Snapshot taken", 0, 10).1 == 0);
        // A camera Milestone has is taken as before.
        assert_eq!(ask(at, "POST", "/api/viewing/snapshot", &boss, &json!({ "camera": CAM1 }).to_string()).await.0, 200);
        assert_eq!(app.store.audit_page("Snapshot taken", 0, 10).1, 1);
    }

    #[tokio::test]
    async fn the_logs_of_milestone_are_read_as_the_user_and_its_refusal_is_no_fault() {
        let fake = fake_milestone();
        let (_app, at) = served("mslog-as-user", Some(&fake.base), true).await;
        let (_, signed_in, sub, _) = log_in(at, "sub", "pw", false).await;
        // (Signing in says what the user may edit, as the session does from then on.)
        assert_eq!(signed_in["may"], json!({ "cameras": null, "hardware": true, "recorders": false, "management": null, "addHardware": false, "rules": null, "alarmDefinitions": null, "userEvents": null, "trigger": null, "microphones": null, "speakers": null, "metadata": null, "inputs": null, "outputs": null, "switchOutputs": null }));
        let (status, said, _) = ask_cookie(at, "GET", "/api/milestone/logs/audit", &[("Cookie", &sub), ("X-Request-Id", "rid0mslogsub1")], "").await;
        assert!(status == 502 && said["reason"].is_string(), "{status} {said}");
        let lines: Vec<_> = lines_of("rid0mslogsub1").into_iter().filter(|l| l.1 == "mslogs").collect();
        assert!(!lines.is_empty() && lines.iter().all(|l| l.0 == "WARN" && l.2.contains("status=403") && l.2.contains(" as=sub") && !l.2.contains("as=service")), "{lines:?}");
        assert_eq!(fake.asked_by("service", "POST /API/logs/"), 0);
        // An administrator's reading is a plain line with their name.
        let boss = log_in(at, "boss", "pw", false).await.2;
        ask_whole(at, "GET", "/api/milestone/logs/audit", &[("Cookie", &boss), ("X-Request-Id", "rid0mslogbos1")], "").await;
        assert!(lines_of("rid0mslogbos1").iter().any(|l| l.0 == "INFO" && l.1 == "mslogs" && l.2.contains(" as=boss")));
    }

    /// The text of an answer that was sent piece by piece.
    fn unchunked(mut body: &[u8]) -> String {
        let mut whole = vec![];
        while let Some(at) = body.windows(2).position(|w| w == b"\r\n") {
            let length = usize::from_str_radix(std::str::from_utf8(&body[..at]).unwrap(), 16).unwrap();
            whole.extend_from_slice(&body[at + 2..at + 2 + length]);
            body = &body[at + 4 + length..];
        }
        String::from_utf8(whole).unwrap()
    }

    #[tokio::test]
    async fn activity_and_the_log_are_downloaded_as_csv_with_what_is_set_and_without_secrets() {
        let (app, at) = served("logs-csv", None, true).await;
        let me = [("Cookie", "oxc_session=tok")];
        for n in 0..1100 {
            app.store.audit("anna", "Csv test", &format!("=number {n}"), n != 1099);
        }
        app.store.audit("", "Csv other", "password=Csv-Secret-9901", true);
        let (status, head, body) = ask_whole(at, "GET", "/api/audit/csv?q=csv%20test", &me, "").await;
        let text = unchunked(&body);
        let lines: Vec<&str> = text.trim_start_matches('\u{feff}').lines().collect();
        assert!(status == 200 && header(&head, "content-type") == Some("text/csv; charset=utf-8") && header(&head, "x-left-out").is_none(), "{head}");
        assert!(header(&head, "content-disposition").is_some_and(|d| d.starts_with("attachment; filename=\"OpenXClient-activity-") && d.ends_with(".csv\"")), "{head}");
        // Every entry that matches, once, newest first; the entry of the download itself is none of them.
        assert!(text.starts_with('\u{feff}') && lines.len() == 1101 && lines[0] == "Time,By,What,Reference,Result,Detail,Through", "{}", lines.len());
        assert!(lines[1].ends_with(",anna,Csv test,,Failed,'=number 1099,") && lines[1100].ends_with(",Done,'=number 0,"), "{} {}", lines[1], lines[1100]); // the last column, Through, is empty for what a person did
        let time = lines[1].split(',').next().unwrap();
        assert!(chrono::DateTime::parse_from_rfc3339(time).is_ok() && time.ends_with(&Local::now().format("%:z").to_string()), "{time}");
        assert_eq!(app.store.audit_page("Activity downloaded", 0, 5).0[0].detail, "1,100 entries as CSV, search 'csv test'");
        let all = unchunked(&ask_whole(at, "GET", "/api/audit/csv", &me, "").await.2);
        assert!(all.contains("Csv other") && all.contains("password=***") && !all.contains("Csv-Secret-9901"));

        // The log, with the filters of its page (the log itself is not written to a file in a test).
        let q = HashMap::from([("level".to_string(), "warn".to_string()), ("user".to_string(), "anna".to_string())]);
        let keep = log_filter(&q);
        let line = |level: &str, user: &str| format!("2026-12-10T17:23:14.940+01:00 {level:5} api rid=1a2b3c4d5e6f GET /api/x user={user}");
        assert!(keep(&line("WARN", "anna")) && !keep(&line("INFO", "anna")) && !keep(&line("ERROR", "bert")));
        let (status, _, body) = ask_whole(at, "GET", "/api/log/csv?level=warn&user=anna&q=x%20y", &me, "").await;
        assert!(status == 200 && unchunked(&body).starts_with("\u{feff}Time,Level,Part,Reference,What\r\n"));
        assert!(app.store.audit_page("Log downloaded", 0, 5).0[0].detail.ends_with(" lines as CSV, level 'warn', user 'anna', search 'x y'"));

        // All of them together six times a minute.
        for _ in 0..3 {
            assert_eq!(ask(at, "GET", "/api/audit/csv?q=nothing-there", &me, "").await.0, 200);
        }
        assert_eq!(ask(at, "GET", "/api/log/csv", &me, "").await, (429, "Too many requests of this kind. Wait a moment".into()));
    }

    #[tokio::test]
    async fn a_log_of_milestone_is_downloaded_whole_as_the_user_and_a_refusal_is_written_down() {
        let fake = fake_milestone();
        let (app, at) = served("mslog-csv", Some(&fake.base), true).await;
        let boss = log_in(at, "boss", "pw", false).await.2;
        let (status, head, body) = ask_whole(at, "GET", "/api/milestone/logs/audit/csv?from=2026-12-10T00:00:00Z&to=2026-12-11T00:00:00Z&q=Many", &[("Cookie", &boss)], "").await;
        assert_eq!(status, 200, "{head}");
        let text = unchunked(&body);
        let lines: Vec<&str> = text.lines().collect();
        assert!(lines.len() == 1201 && lines[0] == "\u{feff}Time,Description" && lines[1].ends_with(",'=Many 0") && lines[1200].ends_with(",'=Many 1199"), "{} {}", lines.len(), lines[0]);
        let entry = &app.store.audit_page("Milestone log downloaded", 0, 5).0[0];
        // With one request for the records and one for their number (and one for the names of the fields to search in).
        assert_eq!(fake.asked_by("boss", "POST /API/logs/"), 3);
        assert!(entry.success && entry.detail.starts_with(&format!("Audit log, {} to {}", crate::models::moment(1_796_860_800_000), crate::models::moment(1_796_947_200_000))) && entry.detail.ends_with(", search 'Many'; 1,200 entries as CSV"), "{}", entry.detail);
        let sub = log_in(at, "sub", "pw", false).await.2;
        let (status, said, _) = ask_cookie(at, "GET", "/api/milestone/logs/audit/csv", &[("Cookie", &sub)], "").await;
        assert!(status == 502 && said["reason"] == "forbidden", "{status} {said}");
        let entry = &app.store.audit_page("Milestone log downloaded sub", 0, 5).0[0];
        assert!(!entry.success && entry.detail.ends_with("(Milestone does not allow you to read the audit log)"), "{}", entry.detail);
        assert_eq!(ask(at, "GET", "/api/milestone/logs/rules/csv", &[("Cookie", &boss)], "").await, (404, "There is no such log".into()));
    }

    #[tokio::test]
    async fn the_event_log_of_milestone_is_read_by_administrators_only_with_its_filters_and_as_csv() {
        let fake = fake_milestone();
        let (app, at) = served("eventlog", Some(&fake.base), true).await;
        let boss = log_in(at, "boss", "pw", false).await.2;
        let (status, page, _) = ask_cookie(at, "GET", &format!("/api/milestone/events?from=2026-12-10T00:00:00Z&to=2026-12-11T00:00:00Z&q=it%27s&event=6eb95dd6-7ccc-4bce-99f8-af0d0b582d77&source=cameras/{CAM1}&count=true"), &[("Cookie", &boss)], "").await;
        assert_eq!(status, 200, "{page}");
        assert!(page["rows"][0]["event"] == "Motion Started" && page["rows"][0]["device"] == "Gate" && page["rows"][0]["kind"] == "Camera" && page["rows"][2]["event"] == "Unknown event" && page["more"] == false, "{page}");
        // The search and the filters went to Milestone as values, read with the administrator's own login.
        let line = fake.asked.lock().unwrap().iter().find(|(who, l)| who == "boss" && l.contains("/events?")).unwrap().1.clone();
        assert!(line.contains("message=contains%3A%27it%27%27s%27") && line.contains("type=equals%3A%276eb95dd6") && line.contains(&format!("source.id=equals%3A%27cameras%2F{CAM1}%27")), "{line}");
        let entry = &app.store.audit_page("Milestone log read", 0, 5).0[0];
        assert!(entry.detail.starts_with(&format!("Event log, {} to {}", crate::models::moment(1_796_860_800_000), crate::models::moment(1_796_947_200_000))) && entry.detail.ends_with(", search 'it's', event: Motion Started, device: Gate"), "{}", entry.detail);
        let (_, values, _) = ask_cookie(at, "GET", "/api/milestone/events/values", &[("Cookie", &boss)], "").await;
        assert!(values["whole"] == true && values["devices"].as_array().unwrap().iter().any(|d| d["label"] == "Gate" && d["hits"] == 2), "{values}");
        let (status, _, body) = ask_whole(at, "GET", "/api/milestone/events/csv", &[("Cookie", &boss)], "").await;
        let text = unchunked(&body);
        assert!(status == 200 && text.starts_with("\u{feff}Time,Event,Device,Kind,Message,Number\r\n") && text.contains(",Gate,Camera,'=Motion Started,2") && text.lines().count() == 4, "{text}");
        assert!(app.store.audit_page("Milestone log downloaded", 0, 5).0[0].detail.ends_with("; 3 entries as CSV"));
        // Not for who is no administrator, whatever Milestone would let them read.
        let sub = log_in(at, "sub", "pw", false).await.2;
        for path in ["/api/milestone/events", "/api/milestone/events/values", "/api/milestone/events/csv"] {
            assert_eq!(ask(at, "GET", path, &[("Cookie", &sub)], "").await.0, 403, "{path}");
        }
        assert_eq!(fake.asked_by("sub", "GET /api/rest/v1/events"), 0);
        assert_eq!(ask(at, "GET", "/api/milestone/events?source=cameras/x%27", &[("Cookie", &boss)], "").await.0, 400);
    }

    // ---------- alarms

    const ALARM1: &str = "a1a1a1a1-0000-4000-8000-000000000001";
    const ALARM2: &str = "a1a1a1a1-0000-4000-8000-000000000002";
    const ALARM3: &str = "a1a1a1a1-0000-4000-8000-000000000003";
    const ALARM_DEF: &str = "dddddddd-0000-4000-8000-000000000001";

    /// A Milestone with three alarms: the first may be changed, the second is refused, the third's
    /// definition asks for a comment when it is closed. Every PATCH and its body are kept.
    fn alarm_milestone(listing: u16) -> (String, Calls) {
        let patched = Arc::new(Mutex::new(vec![]));
        let kept = patched.clone();
        let base = stand_in(move |head, body| {
            let line = head.lines().next().unwrap_or("").to_string();
            if line.contains("/connect/token") {
                return (200, TOKEN.into());
            }
            let path = line.split(' ').nth(1).unwrap_or("").trim_start_matches("/api/rest/v1/").to_string();
            let alarm = |id: &str, local: u64, def: &str| json!({ "id": id, "localId": local, "name": format!("Door {local}"), "message": "Opened", "sourceName": "Gate", "time": "2026-12-03T22:08:17.06Z", "lastUpdatedTime": format!("2026-12-03T22:08:{local}.063Z"),
                "assignedTo": null, "priority": { "id": "p-high", "level": 1, "name": "High" }, "state": { "id": "s-new", "level": 1, "name": "New" }, "data": { "rules": [{ "id": def }] }, "cameraId": "00000000-0000-0000-0000-000000000000" });
            let answer = |v: Value| (200, v.to_string());
            match path.as_str() {
                "sites" => answer(json!({ "array": [{ "name": "stand-in", "version": "26.2" }] })),
                "alarmStates" => answer(json!({ "array": [{ "id": "s-new", "level": 1, "name": "New" }, { "id": "s-ip", "level": 4, "name": "In progress" }, { "id": "s-hold", "level": 9, "name": "On hold" }, { "id": "s-closed", "level": 11, "name": "Closed" }] })),
                "alarmPriorities" => answer(json!({ "array": [{ "id": "p-low", "level": 3, "name": "Low" }, { "id": "p-high", "level": 1, "name": "High" }] })),
                "basicUsers" => answer(json!({ "array": [] })),
                "roles?includeChildren=users" => answer(json!({ "array": [
                    { "id": "r-admins", "name": "Administrators", "roleType": "Adminstrative", "users": [{ "sid": "S-1", "name": "[BASIC]\\root", "identityType": "BasicUser" }] },
                    { "id": "r-guards", "name": "Guards", "roleType": "UserDefined", "users": [{ "sid": "S-2", "name": "[BASIC]\\anna", "identityType": "BasicUser" }, { "sid": "S-3", "name": "[BASIC]\\ben", "identityType": "BasicUser" }] },
                    { "id": "r-office", "name": "Office", "roleType": "UserDefined", "users": [{ "sid": "S-4", "name": "[BASIC]\\carla", "identityType": "BasicUser" }, { "sid": "S-3", "name": "[BASIC]\\ben", "identityType": "BasicUser" }] }] })),
                p if p == format!("alarms/{ALARM1}/authorizedRoles") => answer(json!({ "data": { "canRead": ["roles/r-admins", "roles/r-guards"] } })),
                p if p == format!("alarms/{ALARM2}/authorizedRoles") => (403, String::new()),
                p if p == format!("alarms/{ALARM3}/authorizedRoles") => answer(json!({ "data": { "canRead": ["roles/r-admins", "roles/r-office"] } })),
                "alarmDefinitions?size=2000" => answer(json!({ "array": [{ "id": ALARM_DEF, "assignableToAdmins": true, "relatedCameraList": [{ "type": "cameras", "id": CAM1 }], "requireReasonOnClose": false, "requireCommentOnClose": true }] })),
                "alarmCloseReasons" => answer(json!({ "data": { "enabled": false, "reasons": [] } })),
                p if p.starts_with("alarms?state.level=lt:11&") => if listing == 200 { answer(json!({ "array": [alarm(ALARM1, 11, ALARM_DEF), alarm(ALARM2, 12, "other")], "_links": { "next": null } })) } else { (listing, String::new()) },
                p if p.starts_with("alarms?lastUpdatedTime=gt:") => answer(json!({ "array": [alarm(ALARM2, 13, "other")] })),
                p if p == format!("alarms/{ALARM1}?include=data") => answer(json!({ "data": alarm(ALARM1, 11, "other") })),
                p if p == format!("alarms/{ALARM2}?include=data") => answer(json!({ "data": alarm(ALARM2, 12, "other") })),
                p if p == format!("alarms/{ALARM3}?include=data") => answer(json!({ "data": alarm(ALARM3, 13, ALARM_DEF) })),
                p if p.ends_with("/history") => answer(json!({ "array": [{ "time": "2026-12-03T22:08:17.06Z", "modifiedBy": null, "modifiedFields": [{ "field": "state.level", "value": 1 }], "comment": null }] })),
                p if line.starts_with("PATCH ") => {
                    kept.lock().unwrap().push((p.to_string(), body.to_string()));
                    if p.ends_with(ALARM2) { (403, json!({ "error": { "httpCode": 403, "details": [{ "errorText": "You do not have sufficient permissions to complete the operation." }] } }).to_string()) } else { (202, String::new()) }
                }
                _ => (404, String::new()),
            }
        });
        (base, patched)
    }

    #[tokio::test]
    async fn alarms_are_read_and_changed_with_the_users_own_login_and_every_change_is_in_activity() {
        let (milestone, patched) = alarm_milestone(200);
        let (app, at) = served("alarms", Some(&milestone), true).await;
        let me = [("Cookie", "oxc_session=tok"), ("Content-Type", "application/json")];
        // Every key goes to Milestone (it refuses a body without one): what is not changed is the alarm's own, or null.
        let body = |changed: Value| {
            let mut all = json!({ "state": "s-new", "priority": "p-high", "comment": null, "assignedTo.displayName": null, "reasonForClosing": null });
            changed.as_object().unwrap().iter().for_each(|(k, v)| all[k] = v.clone());
            all
        };
        // The open alarms, with the cameras of their definition.
        let (status, list) = ask(at, "GET", "/api/alarms", &me, "").await;
        let list: Value = serde_json::from_str(&list).unwrap_or(Value::Null);
        assert_eq!(status, 200, "{list}");
        assert_eq!((list["alarms"][0]["id"].as_str(), &list["alarms"][0]["cameras"], &list["alarms"][1]["cameras"], list["cursor"].as_str()), (Some(ALARM1), &json!([CAM1]), &json!([]), Some("2026-12-03T22:08:12.063Z")));
        assert_eq!(ask(at, "GET", "/api/alarms?state=everything", &me, "").await.0, 400);
        // What changed since a moment, from a little before it.
        let (status, changed) = ask(at, "GET", "/api/alarms/changes?since=2026-12-03T22:08:12.063Z", &me, "").await;
        let changed: Value = serde_json::from_str(&changed).unwrap_or(Value::Null);
        assert_eq!((status, changed["alarms"][0]["localId"].as_u64(), changed["cursor"].as_str()), (200, Some(13), Some("2026-12-03T22:08:13.063Z")), "{changed}");
        assert_eq!(ask(at, "GET", "/api/alarms/changes?since=soon", &me, "").await, (400, "This is not a moment the changes of alarms can be read from".into()));
        // One alarm with its history in words.
        let (status, one) = ask(at, "GET", &format!("/api/alarms/{ALARM3}"), &me, "").await;
        let one: Value = serde_json::from_str(&one).unwrap_or(Value::Null);
        assert_eq!((status, &one["history"][0]["changes"], &one["commentRequired"]), (200, &json!(["State: New"]), &json!(true)), "{one}");

        // Two acknowledged at once: Milestone refuses the second; both are in Activity with their outcome.
        let (status, acted) = ask(at, "POST", "/api/alarms/act", &me, &json!({ "ids": [ALARM1, ALARM2], "action": "acknowledge" }).to_string()).await;
        let acted: Value = serde_json::from_str(&acted).unwrap_or(Value::Null);
        assert_eq!((status, &acted["done"], acted["errors"].as_array().map(Vec::len), &acted["errors"][0]["name"]), (200, &json!(1), Some(1), &json!("Door 12")), "{acted}");
        assert!(acted["errors"][0]["error"].as_str().unwrap_or("").starts_with("Milestone does not allow you to do this"), "{acted}");
        assert_eq!(patched.lock().unwrap().iter().map(|(p, b)| (p.as_str(), serde_json::from_str::<Value>(b).unwrap())).collect::<Vec<_>>(), [(format!("alarms/{ALARM1}").as_str(), body(json!({ "state": "s-ip" }))), (format!("alarms/{ALARM2}").as_str(), body(json!({ "state": "s-ip" })))]);
        let entries = |action: &str| app.store.audit_page(action, 0, 10).0.into_iter().map(|a| (a.user, a.detail, a.success)).collect::<Vec<_>>();
        let mut acked = entries("Alarm acknowledged");
        acked.sort_by(|a, b| a.1.cmp(&b.1));
        assert_eq!(acked.iter().map(|a| (a.0.as_str(), a.2)).collect::<Vec<_>>(), [("tester", true), ("tester", false)]);
        assert!(acked[0].1 == "11 Door 11" && acked[1].1.starts_with("12 Door 12 (Milestone does not allow you"), "{acked:?}");
        // One alarm that fails is the failure itself.
        let (status, said) = ask(at, "POST", "/api/alarms/act", &me, &json!({ "ids": [ALARM2], "action": "hold" }).to_string()).await;
        assert_eq!(status, 403, "{said}");
        // Closing an alarm whose definition asks for a comment: refused before anything is sent, and said in Activity.
        patched.lock().unwrap().clear();
        let (status, said) = ask(at, "POST", "/api/alarms/act", &me, &json!({ "ids": [ALARM3], "action": "close" }).to_string()).await;
        assert_eq!((status, said.as_str(), patched.lock().unwrap().len()), (400, "A comment is needed to close this alarm", 0));
        assert_eq!(entries("Alarm closed").iter().map(|a| a.2).collect::<Vec<_>>(), [false]);
        // With the comment it goes; assigning names the signed-in user and nobody else.
        assert_eq!(ask(at, "POST", "/api/alarms/act", &me, &json!({ "ids": [ALARM3], "action": "close", "comment": "Checked on site" }).to_string()).await.0, 200);
        assert_eq!(ask(at, "POST", "/api/alarms/act", &me, &json!({ "ids": [ALARM1], "action": "assign", "assignee": "somebody else" }).to_string()).await.0, 200);
        assert_eq!(ask(at, "POST", "/api/alarms/act", &me, &json!({ "ids": [ALARM1], "action": "comment", "comment": "Called the guard" }).to_string()).await.0, 200);
        let bodies: Vec<Value> = patched.lock().unwrap().iter().map(|(_, b)| serde_json::from_str(b).unwrap()).collect();
        assert_eq!(bodies, [body(json!({ "state": "s-closed", "comment": "Checked on site" })), body(json!({ "assignedTo.displayName": "tester ([basic]\\tester)" })), body(json!({ "comment": "Called the guard" }))]);
        assert_eq!(entries("Alarm assigned")[0].1, "11 Door 11 to tester ([basic]\\tester)");
        assert_eq!(entries("Alarm commented")[0].1, "11 Door 11: comment “Called the guard”");
        // Nothing else is done to an alarm, and nothing is sent for it.
        patched.lock().unwrap().clear();
        for wrong in [json!({ "ids": [ALARM1], "action": "delete" }), json!({ "ids": ["../alarms"], "action": "hold" }), json!({ "ids": [ALARM1], "action": "hold", "reason": "x" })] {
            assert_eq!(ask(at, "POST", "/api/alarms/act", &me, &wrong.to_string()).await.0, 400, "{wrong}");
        }
        assert!(patched.lock().unwrap().is_empty());
        // Who is no administrator gets the alarms too (Milestone decides which), without cameras the service cannot tell they may see.
        sign_in(&app, "plain", "plain user", false, &milestone);
        let (status, list) = ask(at, "GET", "/api/alarms", &[("Cookie", "oxc_session=plain")], "").await;
        assert!(status == 200 && serde_json::from_str::<Value>(&list).unwrap()["alarms"][0]["cameras"] == json!([]), "{status} {list}");
    }

    #[tokio::test]
    async fn an_alarm_goes_only_to_who_may_see_it_and_gets_only_a_priority_milestone_has() {
        let (milestone, patched) = alarm_milestone(200);
        let (app, at) = served("alarm-people", Some(&milestone), true).await;
        sign_in(&app, "plain", "plain user", false, &milestone);
        let me = [("Cookie", "oxc_session=plain"), ("Content-Type", "application/json")];
        let people = |ids: String| async move { let (status, said) = ask(at, "GET", &format!("/api/alarms/people?ids={ids}"), &me, "").await; (status, serde_json::from_str::<Value>(&said).map(|v| v["people"].clone()).unwrap_or(json!(said))) };
        let act = |asked: Value| async move { ask(at, "POST", "/api/alarms/act", &me, &asked.to_string()).await };
        // The roles that may see the alarm; administrators only where the definition says so, several alarms: who may see all.
        assert_eq!(people(ALARM1.into()).await, (200, json!(["anna ([basic]\\anna)", "ben ([basic]\\ben)"])));
        assert_eq!(people(ALARM3.into()).await, (200, json!(["ben ([basic]\\ben)", "carla ([basic]\\carla)", "root ([basic]\\root)"])));
        assert_eq!(people(format!("{ALARM1},{ALARM3}")).await, (200, json!(["ben ([basic]\\ben)"])));
        // An alarm the user may not see names nobody.
        assert_eq!(people(format!("{ALARM1},{ALARM2}")).await, (403, json!(alarms::NOT_THIS_ONE)));
        assert_eq!(people("x".into()).await.0, 400);

        assert_eq!(act(json!({ "ids": [ALARM1], "action": "assign", "to": "anna ([basic]\\anna)" })).await.0, 200);
        assert_eq!(act(json!({ "ids": [ALARM1], "action": "assign", "to": "" })).await.0, 200);
        for nobody in ["carla ([basic]\\carla)", "root ([basic]\\root)", "anna", "somebody else"] {
            assert_eq!(act(json!({ "ids": [ALARM1], "action": "assign", "to": nobody })).await, (400, "This alarm cannot be assigned to this person".into()), "{nobody}");
        }
        assert_eq!(act(json!({ "ids": [ALARM1], "action": "priority", "priority": "p-low", "comment": "Known" })).await.0, 200);
        assert_eq!(act(json!({ "ids": [ALARM2], "action": "priority", "priority": "p-low" })).await.0, 403);
        assert_eq!(act(json!({ "ids": [ALARM1], "action": "priority", "priority": "p-none" })).await, (400, "This is not one of the priorities Milestone has".into()));
        // The priority it has already: nothing is sent and nothing written down.
        assert_eq!(act(json!({ "ids": [ALARM1], "action": "priority", "priority": "p-high" })).await.0, 200);
        let sent: Vec<(Value, Value)> = patched.lock().unwrap().iter().map(|(_, b)| serde_json::from_str::<Value>(b).unwrap()).map(|b| (b["assignedTo.displayName"].clone(), b["priority"].clone())).collect();
        assert_eq!(sent, [(json!("anna ([basic]\\anna)"), json!("p-high")), (json!(""), json!("p-high")), (Value::Null, json!("p-low")), (Value::Null, json!("p-low"))]);
        let entries = |action: &str| app.store.audit_page(action, 0, 10).0.into_iter().map(|a| (a.detail, a.success)).collect::<Vec<_>>();
        let assigned = entries("Alarm assigned");
        assert!(assigned.len() == 6 && assigned.contains(&("11 Door 11 to anna ([basic]\\anna)".into(), true)) && assigned.contains(&("11 Door 11 to nobody".into(), true)), "{assigned:?}");
        assert!(assigned.contains(&("11 Door 11 to anna (This alarm cannot be assigned to this person)".into(), false)), "{assigned:?}");
        let changed = entries("Alarm priority changed");
        assert!(changed.len() == 2 && changed.contains(&("11 Door 11: High -> Low: comment “Known”".into(), true)) && changed.iter().any(|(d, ok)| !ok && d.starts_with("12 Door 12: High -> Low (Milestone does not allow")), "{changed:?}");
    }

    #[tokio::test]
    async fn the_cursor_of_the_alarm_changes_goes_on_when_a_whole_reading_lies_inside_the_overlap() {
        // 500 changes in the two seconds before the moment asked from (all a reading takes), and one after it.
        let later = Arc::new(Mutex::new(1usize));
        let after = later.clone();
        let milestone = stand_in(move |head, _| {
            let line = head.lines().next().unwrap_or("").to_string();
            if line.contains("/connect/token") {
                return (200, TOKEN.into());
            }
            let path = line.split(' ').nth(1).unwrap_or("").trim_start_matches("/api/rest/v1/").to_string();
            let alarm = |n: usize, at: &str| json!({ "id": format!("a1a1a1a1-0000-4000-8000-{n:012}"), "localId": n, "name": "Door", "time": at, "lastUpdatedTime": at, "priority": { "id": "p", "level": 1, "name": "High" }, "state": { "id": "s", "level": 1, "name": "New" } });
            let answer = |v: Value| (200, v.to_string());
            match path.as_str() {
                "sites" => answer(json!({ "array": [{ "name": "stand-in", "version": "26.2" }] })),
                p if p.starts_with("alarms?lastUpdatedTime=gt:") && p.contains("22:08:10.000Z") => answer(json!({ "array": (0..500).map(|n| alarm(n, "2026-12-03T22:08:11.500Z")).collect::<Vec<_>>() })),
                p if p.starts_with("alarms?lastUpdatedTime=gt:") && p.contains("22:08:12.000Z") => answer(json!({ "array": (0..*after.lock().unwrap()).map(|n| alarm(1000 + n, "2026-12-03T22:08:14.000Z")).collect::<Vec<_>>() })),
                p if p.starts_with("alarm") => answer(json!({ "array": [] })),
                _ => (404, String::new()),
            }
        });
        let (_app, at) = served("alarm-overlap", Some(&milestone), true).await;
        let me = [("Cookie", "oxc_session=tok")];
        let (status, changed) = ask(at, "GET", "/api/alarms/changes?since=2026-12-03T22:08:12.000Z", &me, "").await;
        let changed: Value = serde_json::from_str(&changed).unwrap_or(Value::Null);
        // The first reading was full: changes beyond it inside the overlap may have been passed over, so
        // the page is told (and reads the whole list) although the second reading is not full.
        assert_eq!((status, changed["alarms"].as_array().map(Vec::len), changed["cursor"].as_str(), &changed["more"]), (200, Some(501), Some("2026-12-03T22:08:14.000Z"), &json!(true)), "{changed}");
        // As many again after the moment: the page is told that it may have missed some, and reads the whole list.
        *later.lock().unwrap() = 500;
        let (status, changed) = ask(at, "GET", "/api/alarms/changes?since=2026-12-03T22:08:12.000Z", &me, "").await;
        let changed: Value = serde_json::from_str(&changed).unwrap_or(Value::Null);
        assert_eq!((status, changed["cursor"].as_str(), &changed["more"]), (200, Some("2026-12-03T22:08:14.000Z"), &json!(true)), "{changed}");
    }

    /// A Milestone with one alarm of `ALARM_DEF` that holds its state and who has it, and keeps every body sent.
    /// `deaf`: per PATCH in turn, what of it is not taken ("state" or "who").
    #[derive(Default)]
    struct Ticket {
        level: u64,
        who: String,
        deaf: Vec<&'static str>,
        sent: Vec<Value>,
        /// The next reading of the alarm says so and waits to be let go.
        hold: Option<std::sync::mpsc::Receiver<()>>,
        held: bool,
    }

    fn ticket_milestone() -> (String, Arc<Mutex<Ticket>>) {
        let state = Arc::new(Mutex::new(Ticket { level: 1, ..Default::default() }));
        let kept = state.clone();
        let states = [(1, "s-new", "New"), (4, "s-ip", "In progress"), (9, "s-hold", "On hold"), (11, "s-closed", "Closed")];
        let base = stand_in(move |head, body| {
            let line = head.lines().next().unwrap_or("").to_string();
            if line.contains("/connect/token") {
                return (200, TOKEN.into());
            }
            let path = line.split(' ').nth(1).unwrap_or("").trim_start_matches("/api/rest/v1/").to_string();
            let answer = |v: Value| (200, v.to_string());
            let alarm = |t: &Ticket| {
                let (_, id, name) = states.iter().find(|s| s.0 == t.level).copied().unwrap();
                json!({ "id": ALARM1, "localId": 11, "name": "Door 11", "time": "2026-12-03T22:08:17.06Z", "lastUpdatedTime": "2026-12-03T22:08:11.063Z", "data": { "rules": [{ "id": ALARM_DEF.to_uppercase() }] },
                    "priority": { "id": "p-high", "level": 1, "name": "High" }, "state": { "id": id, "level": t.level, "name": name }, "assignedTo": (!t.who.is_empty()).then(|| json!({ "displayName": t.who })) })
            };
            match path.as_str() {
                "sites" => answer(json!({ "array": [{ "name": "stand-in", "version": "26.2" }] })),
                "alarmStates" => answer(json!({ "array": states.iter().map(|(level, id, name)| json!({ "id": id, "level": level, "name": name })).collect::<Vec<_>>() })),
                "alarmPriorities" => answer(json!({ "array": [{ "id": "p-high", "level": 1, "name": "High" }] })),
                "alarmDefinitions?size=2000" => answer(json!({ "array": [] })),
                "alarmCloseReasons" => answer(json!({ "data": { "enabled": false, "reasons": [] } })),
                p if p.starts_with("alarms?state.level=lt:11&") => answer(json!({ "array": [alarm(&kept.lock().unwrap())], "_links": { "next": null } })),
                p if p == format!("alarms/{ALARM1}?include=data") => {
                    let hold = { let mut t = kept.lock().unwrap(); let hold = t.hold.take(); t.held |= hold.is_some(); hold };
                    if let Some(hold) = hold {
                        let _ = hold.recv_timeout(Duration::from_secs(10));
                    }
                    answer(json!({ "data": alarm(&kept.lock().unwrap()) }))
                }
                p if p == format!("alarms/{ALARM1}") && line.starts_with("PATCH ") => {
                    let sent: Value = serde_json::from_str(body).unwrap();
                    let mut t = kept.lock().unwrap();
                    let deaf = t.deaf.get(t.sent.len()).copied().unwrap_or("");
                    if deaf != "state" {
                        t.level = states.iter().find(|s| sent["state"] == s.1).map_or(t.level, |s| s.0);
                    }
                    if let Some(who) = sent["assignedTo.displayName"].as_str().filter(|_| deaf != "who") {
                        t.who = who.to_string();
                    }
                    t.sent.push(sent);
                    (202, String::new())
                }
                _ => (404, String::new()),
            }
        });
        (base, state)
    }

    const ANNA: &str = "anna ([basic]\\anna)";
    const BEN: &str = "ben ([basic]\\ben)";

    /// Sets where the alarm of the ticket stands and forgets what was sent.
    fn stands(t: &Arc<Mutex<Ticket>>, level: u64, who: &str, deaf: &[&'static str]) {
        let mut t = t.lock().unwrap();
        (t.level, t.who, t.deaf) = (level, who.into(), deaf.to_vec());
        t.sent.clear();
    }

    fn entries_of(app: &App, action: &str) -> Vec<(String, bool)> {
        app.store.audit_page(action, 0, 20).0.into_iter().map(|a| (a.detail, a.success)).rev().collect()
    }

    async fn ticket_act(at: std::net::SocketAddr, user: &str, asked: Value) -> (u16, Value) {
        let cookie = format!("oxc_session={user}");
        let mut asked = asked;
        asked["ids"] = json!([ALARM1]);
        ask_json(at, "POST", "/api/alarms/act", &[("Cookie", &cookie), ("Content-Type", "application/json")], &asked.to_string()).await
    }

    #[tokio::test]
    async fn an_alarm_accepted_is_in_progress_and_assigned_to_who_accepted_it() {
        let (milestone, t) = ticket_milestone();
        let (app, at) = served("alarm-accept", Some(&milestone), true).await;
        sign_in(&app, "anna", "anna", false, &milestone);
        assert_eq!(ticket_act(at, "anna", json!({ "action": "accept", "comment": "Mine" })).await.0, 200);
        assert_eq!(t.lock().unwrap().sent, [json!({ "state": "s-ip", "priority": "p-high", "comment": "Mine", "assignedTo.displayName": ANNA, "reasonForClosing": null })]);
        // Accepted again: it is so already, nothing is sent and nothing written down.
        assert_eq!(ticket_act(at, "anna", json!({ "action": "accept" })).await.0, 200);
        assert_eq!(t.lock().unwrap().sent.len(), 1);
        assert_eq!(entries_of(&app, "Alarm accepted"), [("11 Door 11: comment “Mine”".to_string(), true)]);
        // Held with a comment, and resumed from On hold.
        stands(&t, 4, ANNA, &[]);
        assert_eq!(ticket_act(at, "anna", json!({ "action": "hold", "comment": "Waiting" })).await.0, 200);
        assert_eq!(ticket_act(at, "anna", json!({ "action": "acknowledge" })).await.0, 200);
        let sent: Vec<(Value, Value)> = t.lock().unwrap().sent.iter().map(|b| (b["state"].clone(), b["comment"].clone())).collect();
        assert_eq!(sent, [(json!("s-hold"), json!("Waiting")), (json!("s-ip"), Value::Null)]);
    }

    #[tokio::test]
    async fn what_milestone_does_not_take_of_accepting_is_sent_once_more_and_said_as_it_is() {
        let (milestone, t) = ticket_milestone();
        let (app, at) = served("alarm-accept-half", Some(&milestone), true).await;
        sign_in(&app, "anna", "anna", false, &milestone);
        // Only the state took: the assignee goes once more, without the comment a second time.
        stands(&t, 1, "", &["who"]);
        assert_eq!(ticket_act(at, "anna", json!({ "action": "accept", "comment": "Mine" })).await.0, 200);
        assert_eq!(t.lock().unwrap().sent[1], json!({ "state": "s-ip", "priority": "p-high", "comment": null, "assignedTo.displayName": ANNA, "reasonForClosing": null }));
        // Only the assignee took: the state goes once more.
        stands(&t, 1, "", &["state"]);
        assert_eq!(ticket_act(at, "anna", json!({ "action": "accept" })).await.0, 200);
        assert_eq!(t.lock().unwrap().sent[1], json!({ "state": "s-ip", "priority": "p-high", "comment": null, "assignedTo.displayName": null, "reasonForClosing": null }));
        // Not taken the second time either: said, and not sent a third time.
        stands(&t, 1, "", &["who", "who"]);
        let (status, said) = ticket_act(at, "anna", json!({ "action": "accept" })).await;
        assert_eq!((status, said["error"].as_str()), (502, Some("The alarm is In progress, but Milestone did not assign it to you.")));
        assert_eq!(t.lock().unwrap().sent.len(), 2);
        assert_eq!(entries_of(&app, "Alarm accepted"), [("11 Door 11: comment “Mine”".to_string(), true), ("11 Door 11".to_string(), true), ("11 Door 11 (The alarm is In progress, but Milestone did not assign it to you)".to_string(), false)]);
    }

    #[tokio::test]
    async fn an_alarm_somebody_else_has_is_accepted_only_when_taking_it_over_is_said() {
        let (milestone, t) = ticket_milestone();
        let (app, at) = served("alarm-take-over", Some(&milestone), true).await;
        sign_in(&app, "anna", "anna", false, &milestone);
        stands(&t, 4, BEN, &[]);
        let (status, said) = ticket_act(at, "anna", json!({ "action": "accept" })).await;
        assert_eq!((status, said), (409, json!({ "error": "ben already has this alarm.", "takenBy": BEN })));
        assert!(t.lock().unwrap().sent.is_empty());
        assert_eq!(ticket_act(at, "anna", json!({ "action": "accept", "takeOver": true })).await.0, 200);
        assert_eq!(t.lock().unwrap().who, ANNA);
        // A New alarm is free to take, whoever it was once assigned to; a closed one stays closed.
        stands(&t, 1, BEN, &[]);
        assert_eq!(ticket_act(at, "anna", json!({ "action": "accept" })).await.0, 200);
        stands(&t, 11, "", &[]);
        assert_eq!(ticket_act(at, "anna", json!({ "action": "accept", "takeOver": true })).await, (409, json!({ "error": "This alarm is closed." })));
        assert!(t.lock().unwrap().sent.is_empty());
        let from = format!("11 Door 11 from {BEN}");
        assert_eq!(entries_of(&app, "Alarm accepted"), [(format!("{from} (ben already has this alarm)"), false), (from.clone(), true), (from, true), ("11 Door 11 (This alarm is closed)".to_string(), false)]);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn of_two_who_accept_one_alarm_at_the_same_moment_one_is_refused() {
        let (milestone, t) = ticket_milestone();
        let (app, at) = served("alarm-at-once", Some(&milestone), true).await;
        sign_in(&app, "anna", "anna", false, &milestone);
        sign_in(&app, "ben", "ben", false, &milestone);
        let (let_go, hold) = std::sync::mpsc::channel();
        t.lock().unwrap().hold = Some(hold);
        let first = tokio::spawn(async move { ticket_act(at, "anna", json!({ "action": "accept" })).await });
        for _ in 0..500 {
            if t.lock().unwrap().held {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(t.lock().unwrap().held, "the first request reads the alarm");
        let (status, said) = ticket_act(at, "ben", json!({ "action": "accept" })).await;
        assert_eq!((status, said["error"].as_str()), (409, Some("Somebody is changing this alarm right now. Look at it again in a moment.")));
        let_go.send(()).unwrap();
        assert_eq!(first.await.unwrap().0, 200);
        // Afterwards the second sees who has it.
        assert_eq!(ticket_act(at, "ben", json!({ "action": "accept" })).await.1["error"], "anna already has this alarm.");
        assert_eq!(t.lock().unwrap().sent.len(), 1);
    }

    #[tokio::test]
    async fn an_alarm_is_given_back_by_who_has_it_or_by_an_administrator_only() {
        let (milestone, t) = ticket_milestone();
        let (app, at) = served("alarm-give-back", Some(&milestone), true).await;
        sign_in(&app, "anna", "anna", false, &milestone);
        sign_in(&app, "ben", "ben", false, &milestone);
        stands(&t, 4, ANNA, &[]);
        assert_eq!(ticket_act(at, "ben", json!({ "action": "giveback" })).await, (403, json!({ "error": "Only anna or an administrator can give this alarm back." })));
        assert!(t.lock().unwrap().sent.is_empty());
        assert_eq!(ticket_act(at, "anna", json!({ "action": "giveback", "comment": "Not me" })).await.0, 200);
        assert_eq!(t.lock().unwrap().sent, [json!({ "state": "s-new", "priority": "p-high", "comment": "Not me", "assignedTo.displayName": "", "reasonForClosing": null })]);
        // An administrator gives back somebody else's, and without a comment none is made up.
        stands(&t, 9, BEN, &[]);
        assert_eq!(ticket_act(at, "tok", json!({ "action": "giveback" })).await.0, 200);
        assert_eq!(t.lock().unwrap().sent[0]["comment"], Value::Null);
        // Held by nobody: only an administrator.
        stands(&t, 9, "", &[]);
        assert_eq!(ticket_act(at, "anna", json!({ "action": "giveback" })).await.1["error"], "This alarm is assigned to nobody. Only an administrator can give it back.");
        // Milestone keeps the state: said, after the one further try.
        stands(&t, 4, ANNA, &["state", "state"]);
        assert_eq!(ticket_act(at, "anna", json!({ "action": "giveback" })).await.1["error"], "Nobody has the alarm any more, but Milestone did not set it back to New.");
        assert_eq!(t.lock().unwrap().sent.len(), 2);
        let ok: Vec<bool> = entries_of(&app, "Alarm given back").into_iter().map(|e| e.1).collect();
        assert_eq!(ok, [false, true, true, false, false]);
    }

    #[tokio::test]
    async fn the_alarm_list_names_the_definition_of_each_alarm_and_whether_it_is_mine() {
        let (milestone, t) = ticket_milestone();
        let (app, at) = served("alarm-mine", Some(&milestone), true).await;
        sign_in(&app, "anna", "anna", false, &milestone);
        sign_in(&app, "ben", "ben", false, &milestone);
        stands(&t, 4, "Anna ([basic]\\Anna)", &[]);
        for (user, mine) in [("anna", true), ("ben", false)] {
            let (status, list) = ask_json(at, "GET", "/api/alarms", &[("Cookie", &format!("oxc_session={user}"))], "").await;
            assert_eq!((status, &list["alarms"][0]["definition"], &list["alarms"][0]["mine"]), (200, &json!(ALARM_DEF), &json!(mine)), "{list}");
        }
    }

    #[tokio::test]
    async fn alarm_views_are_made_by_administrators_seen_by_their_roles_and_audited() {
        let (base, milestone) = views_milestone();
        let (app, at) = served("alarm-views", Some(&base), true).await;
        sign_in(&app, "anna", "anna", false, &base);
        let admin = [("Cookie", "oxc_session=tok"), ("Content-Type", "application/json")];
        let anna = [("Cookie", "oxc_session=anna"), ("Content-Type", "application/json")];
        let all = "/api/viewitems/alarmviews";
        let one = |id: &Value| format!("/api/viewitems/alarmviews/{}", id.as_str().unwrap());
        let gates = json!({ "name": "Gates", "roles": [XV_GUARDS.to_uppercase()], "order": "newest", "allDefinitions": false, "definitions": [ALARM_DEF] });
        // Not for who is no administrator, reading included.
        assert_eq!(ask(at, "GET", all, &anna, "").await, (403, ADMIN_ONLY.into()));
        assert_eq!(ask(at, "POST", all, &anna, &gates.to_string()).await, (403, ADMIN_ONLY.into()));
        let (status, made) = ask_json(at, "POST", all, &admin, &gates.to_string()).await;
        assert_eq!((status, &made["roles"], &made["order"], &made["placing"], &made["grid"]), (200, &json!([XV_GUARDS]), &json!("newest"), &json!("calm"), &json!(4)), "{made}");
        assert_eq!(ask(at, "POST", all, &admin, &json!({ "name": "gates" }).to_string()).await, (409, "An alarm view named “gates” exists already.".into()));
        let (_, night) = ask_json(at, "POST", all, &admin, &json!({ "name": "Night" }).to_string()).await;
        // A user sees the views of their roles with the settings of the wall, an administrator every one.
        let (_, seen) = ask_json(at, "GET", "/api/viewing/alarmviews", &anna, "").await;
        assert_eq!(seen, json!({ "items": [{ "id": made["id"], "name": "Gates", "order": "newest", "placing": "calm", "allDefinitions": false, "definitions": [ALARM_DEF], "grid": 4 }] }));
        let (_, seen) = ask_json(at, "GET", "/api/viewing/alarmviews", &admin, "").await;
        assert_eq!(seen["items"].as_array().unwrap().len(), 2);
        // Changed: by what the page read, never over somebody else's change.
        let (status, changed) = ask_json(at, "PUT", &one(&made["id"]), &admin, &json!({ "placing": "instant", "grid": 2, "allDefinitions": true, "modified": made["modified"] }).to_string()).await;
        assert_eq!((status, &changed["definitions"], &changed["order"]), (200, &json!([]), &json!("newest")), "{changed}");
        assert_eq!(ask(at, "PUT", &one(&made["id"]), &admin, &json!({ "name": "Back", "modified": made["modified"] }).to_string()).await.0, 409);
        assert_eq!(ask(at, "PUT", &one(&made["id"]), &admin, &json!({ "name": "NIGHT", "modified": changed["modified"] }).to_string()).await.0, 409);
        assert_eq!(ask_json(at, "GET", &one(&made["id"]), &admin, "").await.1["alarmView"], changed);
        assert_eq!(ask(at, "DELETE", &one(&night["id"]), &admin, "").await.0, 200);
        assert_eq!(ask(at, "DELETE", &one(&night["id"]), &admin, "").await.0, 404);
        assert!(milestone.lock().unwrap().sent.is_empty(), "nothing of an alarm view is written to Milestone");
        let audit: Vec<(String, String, bool)> = app.store.audit_page("Alarm view", 0, 20).0.into_iter().map(|a| (a.action, a.detail, a.success)).rev().collect();
        assert_eq!(audit.iter().map(|(a, _, ok)| (a.as_str(), *ok)).collect::<Vec<_>>(), [("Alarm view created", true), ("Alarm view created", false), ("Alarm view created", true), ("Alarm view changed", true), ("Alarm view changed", false), ("Alarm view changed", false), ("Alarm view deleted", true)], "{audit:?}");
        assert_eq!(audit[0].1, "Gates: seen by Guards; newest first, new alarms wait while I work, 1 alarm definition, grid up to 4×4");
        assert_eq!(audit[3].1, "Gates: new alarms: \"new alarms wait while I work\" -> \"new alarms come in at once\"; largest grid: \"4\" -> \"2\"; alarm definitions: \"1 alarm definition\" -> \"all alarm definitions\"");
    }

    #[tokio::test]
    async fn a_milestone_without_alarms_for_the_user_is_said_in_one_sentence() {
        for (status, said) in [(404, alarms::NO_ALARMS), (403, alarms::NOT_ALLOWED)] {
            let (milestone, _) = alarm_milestone(status);
            let (_app, at) = served(&format!("alarms-{status}"), Some(&milestone), true).await;
            assert_eq!(ask(at, "GET", "/api/alarms", &[("Cookie", "oxc_session=tok")], "").await, (status, said.to_string()));
        }
    }

    // ---------- rules and events

    const EV1: &str = "eeeeeeee-0000-4000-8000-000000000001";
    const EV2: &str = "eeeeeeee-0000-4000-8000-000000000002";
    const EV_BUILT_IN: &str = "eeeeeeee-0000-4000-8000-000000000003";
    const RULE1: &str = "bbbbbbbb-0000-4000-8000-000000000001";

    /// A Milestone with two user-defined events (the first named by a rule, the second too new for
    /// the event service) and a built-in one. Every write and its body are kept.
    fn event_milestone() -> (String, Calls) {
        let writes = Arc::new(Mutex::new(vec![]));
        let kept = writes.clone();
        let base = stand_in(move |head, body| {
            let line = head.lines().next().unwrap_or("").to_string();
            if line.contains("/connect/token") {
                return (200, TOKEN.into());
            }
            let method = line.split(' ').next().unwrap_or("").to_string();
            let path = line.split(' ').nth(1).unwrap_or("").trim_start_matches("/api/rest/v1/").to_string();
            if method != "GET" && !path.ends_with("?definitions") {
                kept.lock().unwrap().push((format!("{method} {path}"), body.to_string()));
            }
            let ev = |id: &str, name: &str, subtype: &str| json!({ "id": id, "name": name, "displayName": name, "subtype": subtype, "lastModified": "2026-12-03T22:08:17Z" });
            let defs = json!({ "id": { "canSet": false, "valueType": "string" }, "name": { "canSet": true, "valueType": "string" }, "lastModified": { "canSet": false, "valueType": "dateTime" }, "subtype": { "canSet": false, "valueType": "string" } });
            let answer = |v: Value| (200, v.to_string());
            match (method.as_str(), path.as_str()) {
                (_, "sites") => answer(json!({ "array": [{ "name": "stand-in", "version": "26.2" }] })),
                ("GET", "userDefinedEvents") => answer(json!({ "array": [ev(EV1, "Gate open", "UserDefined"), ev(EV2, "Fresh", "UserDefined"), ev(EV_BUILT_IN, "Request play audio", "RequestPlayAudioMessage")] })),
                ("GET", "rules?disabled") => answer(json!({ "array": [{ "id": RULE1, "name": "Log the gate", "startEventId": { "type": "userDefinedEvents", "id": EV1.to_uppercase() } }] })),
                ("GET", "alarmDefinitions?disabled") => answer(json!({ "array": [] })),
                ("POST", "userDefinedEvents?definitions") => (400, json!({ "error": { "httpCode": 400, "details": [{ "errorText": "Bad request: parameters missing" }] }, "params": { "name": "" }, "definitions": { "name": { "canSet": true, "valueType": "string" } } }).to_string()),
                ("POST", "userDefinedEvents") if body.contains("refused") => (403, json!({ "error": { "httpCode": 403, "details": [{ "errorText": "You do not have sufficient permissions to complete the operation." }] } }).to_string()),
                ("POST", "userDefinedEvents") => (201, json!({ "result": { "id": "eeeeeeee-0000-4000-8000-000000000009", "name": "Back door" } }).to_string()),
                ("POST", "events") if body.contains(EV2) => (400, json!({ "error": { "httpCode": 400, "details": [{ "errorText": "Unknown source with id" }] } }).to_string()),
                ("POST", "events") => (202, String::new()),
                ("GET", p) if p.starts_with("userDefinedEvents/") => {
                    let id = p.trim_start_matches("userDefinedEvents/").split('?').next().unwrap_or("");
                    let item = match id { EV1 => ev(EV1, "Gate open", "UserDefined"), EV2 => ev(EV2, "Fresh", "UserDefined"), EV_BUILT_IN => ev(EV_BUILT_IN, "Request play audio", "RequestPlayAudioMessage"), _ => return (404, String::new()) };
                    answer(json!({ "data": item, "definitions": defs }))
                }
                ("PATCH", _) | ("DELETE", _) => (200, json!({ "state": "Success" }).to_string()),
                _ => (404, String::new()),
            }
        });
        (base, writes)
    }

    #[tokio::test]
    async fn user_defined_events_are_made_changed_triggered_and_deleted_with_the_users_login_and_each_write_is_in_activity() {
        let (milestone, writes) = event_milestone();
        let (app, at) = served("userevents", Some(&milestone), true).await;
        let me = [("Cookie", "oxc_session=tok"), ("Content-Type", "application/json")];
        let json_of = |s: &str| serde_json::from_str::<Value>(s).unwrap_or(Value::Null);
        let entries = |action: &str| app.store.audit_page(action, 0, 10).0.into_iter().map(|a| (a.detail, a.success)).collect::<Vec<_>>();
        // The list says which rules name an event, whatever case Milestone writes its id in.
        let (status, list) = ask(at, "GET", "/api/events/userevents", &me, "").await;
        let list = json_of(&list);
        assert_eq!((status, &list["items"][0]["usedBy"][0]["name"], &list["items"][1]["usedBy"]), (200, &json!("Log the gate"), &json!([])), "{list}");
        assert_eq!(ask(at, "GET", "/api/events/nothing", &me, "").await.0, 404);
        // What a new one needs comes from Milestone's template, which makes nothing.
        let (status, template) = ask(at, "GET", "/api/events/userevents/template", &me, "").await;
        assert_eq!((status, &json_of(&template)["params"]), (200, &json!({ "name": "" })));
        // A key the template does not make settable is refused before anything is sent.
        assert_eq!(ask(at, "POST", "/api/events/userevents", &me, &json!({ "values": { "name": "x", "subtype": "Other" } }).to_string()).await, (400, "subtype cannot be changed here.".into()));
        assert_eq!(ask(at, "POST", "/api/events/userevents", &me, &json!({ "values": { "name": " " } }).to_string()).await.0, 400);
        assert!(writes.lock().unwrap().is_empty());
        let (status, made) = ask(at, "POST", "/api/events/userevents", &me, &json!({ "values": { "name": "Back door" } }).to_string()).await;
        assert_eq!((status, &json_of(&made)["id"]), (200, &json!("eeeeeeee-0000-4000-8000-000000000009")), "{made}");
        assert_eq!(ask(at, "POST", "/api/events/userevents", &me, &json!({ "values": { "name": "refused" } }).to_string()).await.0, 403);
        assert_eq!(entries("User-defined event created"), [("refused (Milestone does not allow you to do this: You do not have sufficient permissions to complete the operation)".to_string(), false), ("Back door".to_string(), true)]);
        // A change sends what changed; a key that cannot be set and a built-in event are refused.
        assert_eq!(ask(at, "PUT", &format!("/api/events/userevents/{EV1}"), &me, &json!({ "changes": { "lastModified": "2026-01-01" } }).to_string()).await.0, 400);
        assert_eq!(ask(at, "PUT", &format!("/api/events/userevents/{EV_BUILT_IN}"), &me, &json!({ "changes": { "name": "x" } }).to_string()).await.0, 400);
        assert_eq!(ask(at, "PUT", &format!("/api/events/userevents/{EV1}"), &me, &json!({ "changes": { "name": "Gate opened" } }).to_string()).await.0, 200);
        assert_eq!(entries("User-defined event renamed"), [("Gate open: name: \"Gate open\" -> \"Gate opened\"".to_string(), true)]);
        // Triggered: one entry per outcome; an event Milestone's event service does not know yet is said plainly.
        assert_eq!(ask(at, "POST", &format!("/api/events/userevents/{EV1}/trigger"), &me, "").await.0, 200);
        let (status, said) = ask(at, "POST", &format!("/api/events/userevents/{EV2}/trigger"), &me, "").await;
        assert!(status == 400 && said.starts_with("Milestone does not know this event yet"), "{status} {said}");
        assert_eq!(entries("User-defined event triggered").iter().map(|e| e.1).collect::<Vec<_>>(), [false, true]);
        assert_eq!(ask(at, "POST", "/api/events/userevents/../../rules/trigger", &me, "").await.0, 400);
        // Deleted: the entry names the rule that named it.
        assert_eq!(ask(at, "DELETE", &format!("/api/events/userevents/{EV1}"), &me, "").await.0, 200);
        assert_eq!(entries("User-defined event deleted"), [("Gate open; named by “Log the gate”".to_string(), true)]);
        assert_eq!(ask(at, "DELETE", &format!("/api/events/userevents/{EV_BUILT_IN}"), &me, "").await.0, 400);
        let sent: Vec<(String, Value)> = writes.lock().unwrap().iter().map(|(p, b)| (p.clone(), serde_json::from_str(b).unwrap_or(Value::Null))).collect();
        assert_eq!(sent, [
            ("POST userDefinedEvents".to_string(), json!({ "name": "Back door" })),
            ("POST userDefinedEvents".to_string(), json!({ "name": "refused" })),
            (format!("PATCH userDefinedEvents/{EV1}"), json!({ "name": "Gate opened" })),
            ("POST events".to_string(), json!({ "type": EV1 })),
            ("POST events".to_string(), json!({ "type": EV2 })),
            (format!("DELETE userDefinedEvents/{EV1}"), Value::Null),
        ]);
    }

    const TP_CAL: &str = "cccccccc-0000-4000-8000-0000000000c1";
    const TP_SUN: &str = "cccccccc-0000-4000-8000-0000000000c2";

    /// A Milestone with a calendar time profile, named by a rule, and a sunclock one, as measured on
    /// 2026 R2: the tasks answer at once, the remove tasks offer their selection only in their
    /// template, an appointment is "<ticks>-<place>" and a series gets a new id at every save.
    /// The template of the appointments offers them last first: nothing may count on its order.
    fn time_profile_milestone() -> (String, Calls) {
        let writes = Arc::new(Mutex::new(vec![]));
        let kept = writes.clone();
        let state = Arc::new(Mutex::new((vec![json!({ "displayName": "Gate", "allDayEvent": false, "originalStartDateTime": "2026-12-18T10:00:00", "startDateTime": "2026-12-18T10:00:00", "endDateTime": "2026-12-18T11:00:00", "subject": "Gate" })], Vec::<Value>::new(), 0u32)));
        let base = stand_in(move |head, body| {
            let line = head.lines().next().unwrap_or("").to_string();
            if line.contains("/connect/token") {
                return (200, TOKEN.into());
            }
            let method = line.split(' ').next().unwrap_or("").to_string();
            let path = line.split(' ').nth(1).unwrap_or("").trim_start_matches("/api/rest/v1/").to_string();
            if method != "GET" {
                kept.lock().unwrap().push((format!("{method} {path}"), body.to_string()));
            }
            let b: Value = serde_json::from_str(body).unwrap_or(Value::Null);
            let mut s = state.lock().unwrap();
            let done = (200, json!({ "result": { "id": TP_CAL, "state": "Success", "path": { "type": "timeProfiles", "id": TP_CAL } } }).to_string());
            let invalid = |options: Vec<Value>| (400, json!({ "error": { "httpCode": 400, "details": [{ "errorText": "Bad request: Invalid selection" }] }, "params": { "itemSelection": "" }, "definitions": { "itemSelection": { "canSet": true, "valueType": "enum", "options": options } } }).to_string());
            let ticks = |t: &str| chrono::NaiveDateTime::parse_from_str(t, "%Y-%m-%dT%H:%M:%S").map(|d| (d - chrono::NaiveDate::from_ymd_opt(1, 1, 1).unwrap().and_hms_opt(0, 0, 0).unwrap()).num_seconds() as i128 * 10_000_000).unwrap_or(0);
            match (method.as_str(), path.as_str()) {
                (_, "sites") => (200, json!({ "array": [{ "name": "stand-in", "version": "26.2" }] }).to_string()),
                ("GET", "rules?disabled") => (200, json!({ "array": [{ "id": RULE1, "name": "Record at night", "conditions": { "withinTimeProfile.TimeProfile": { "type": "timeProfiles", "id": TP_CAL } } }] }).to_string()),
                ("GET", "alarmDefinitions?disabled") => (200, json!({ "array": [] }).to_string()),
                ("GET", p) if p.starts_with(&format!("timeProfiles/{TP_SUN}")) => (200, json!({ "data": { "id": TP_SUN, "name": "Dusk", "timeProfileType": "Sunclock" } }).to_string()),
                ("GET", p) if p.starts_with(&format!("timeProfiles/{TP_CAL}")) => {
                    let mut data = json!({ "id": TP_CAL, "name": "Night", "timeProfileType": "Calendar" });
                    if !s.0.is_empty() { data["timeProfileAppointmentRoot"] = json!(s.0); }
                    if !s.1.is_empty() { data["timeProfileAppointmentRecur"] = json!(s.1); }
                    (200, json!({ "data": data }).to_string())
                }
                ("POST", p) if p == format!("timeProfiles/{TP_CAL}?task=AddAppointment") => {
                    s.0.push(json!({ "displayName": b["subject"], "allDayEvent": b["allDayEvent"], "originalStartDateTime": b["startDateTime"], "startDateTime": b["startDateTime"], "endDateTime": b["endDateTime"], "subject": b["subject"] }));
                    s.2 += 1;
                    let n = s.2;
                    for x in s.1.iter_mut() { x["appointmentRootId"] = json!(format!("aaaaaaaa-0000-4000-8000-{n:012}")); }
                    done
                }
                ("POST", p) if p == format!("timeProfiles/{TP_CAL}?task=AddRecurringAppointment") => {
                    if b["recurrenceRangeEndDate"].as_str() < b["recurrenceRangeStartDate"].as_str() {
                        return (400, json!({ "error": { "httpCode": 400, "details": [{ "errorText": "Bad request: RangeStartTime is after RangeEndTime\r\nParameter name: RecurrenceRangeStartDate" }] }, "params": b }).to_string());
                    }
                    let mut x = b.clone();
                    x["displayName"] = b["subject"].clone();
                    x["startDateTime"] = json!("2026-12-16T08:00:00");
                    x["endDateTime"] = json!("2026-12-16T09:00:00");
                    x["recurrenceDescription"] = json!("Occurs every 1 week(s) on weekdays");
                    s.1.push(x);
                    s.2 += 1;
                    let n = s.2;
                    for (i, x) in s.1.iter_mut().enumerate() { x["appointmentRootId"] = json!(format!("aaaaaaaa-{i:04}-4000-8000-{n:012}")); }
                    done
                }
                ("POST", p) if p == format!("timeProfiles/{TP_CAL}?task=RemoveAppointment&definitions") => invalid(s.0.iter().enumerate().rev().map(|(i, a)| json!({ "value": format!("{}-{}", ticks(a["startDateTime"].as_str().unwrap_or("")), i + 1), "displayName": a["subject"] })).collect()),
                ("POST", p) if p == format!("timeProfiles/{TP_CAL}?task=RemoveRecurringAppointment&definitions") => invalid(s.1.iter().map(|a| json!({ "value": a["appointmentRootId"], "displayName": a["subject"] })).collect()),
                ("POST", p) if p == format!("timeProfiles/{TP_CAL}?task=RemoveAppointment") => {
                    let at = b["itemSelection"].as_str().and_then(|v| v.rsplit('-').next()).and_then(|n| n.parse::<usize>().ok()).filter(|n| *n >= 1 && *n <= s.0.len());
                    match at {
                        Some(n) if s.0[n - 1]["subject"] == "Gate" => (400, json!({ "error": { "httpCode": 400, "details": [{ "errorText": "The appointment is in use." }] } }).to_string()),
                        Some(n) => { s.0.remove(n - 1); done }
                        None => invalid(vec![]),
                    }
                }
                ("POST", p) if p == format!("timeProfiles/{TP_CAL}?task=RemoveRecurringAppointment") => {
                    let before = s.1.len();
                    s.1.retain(|a| a["appointmentRootId"] != b["itemSelection"]);
                    if s.1.len() == before { invalid(vec![]) } else { done }
                }
                _ => (404, String::new()),
            }
        });
        (base, writes)
    }

    #[tokio::test]
    async fn the_calendar_of_a_time_profile_takes_whole_checked_appointments_and_series_and_removes_what_the_page_showed() {
        let (milestone, writes) = time_profile_milestone();
        let (app, at) = served("timeprofiles", Some(&milestone), true).await;
        let me = [("Cookie", "oxc_session=tok"), ("Content-Type", "application/json")];
        let entries = || app.store.audit_page("Time profile changed", 0, 20).0.into_iter().rev().map(|a| (a.detail, a.success)).collect::<Vec<_>>();
        let path = format!("/api/events/timeprofiles/{TP_CAL}/calendar");
        let post = |body: Value| { let path = path.clone(); async move { ask(at, "POST", &path, &me, &body.to_string()).await } };
        // Checked before anything is sent: an end before the start, a mask of no day, a key Milestone makes itself.
        assert_eq!(post(json!({ "add": { "one": { "subject": "x", "startDateTime": "2026-12-17T11:00:00", "endDateTime": "2026-12-17T10:00:00" } } })).await, (400, "The end must come after the start.".into()));
        assert_eq!(post(json!({ "add": { "series": { "subject": "x", "recurrenceOccurrenceStartTime": "08:00", "recurrenceOccurrenceDuration": "01:00", "recurrencePatternFrequency": "Weekly", "recurrencePatternInterval": 1, "recurrencePatternDaysOfWeek": 0, "recurrenceRangeStartDate": "2026-12-17T00:00:00", "recurrenceRangeLimit": "NoLimit" } } })).await.0, 400);
        assert_eq!(post(json!({})).await.0, 400);
        assert_eq!(post(json!({ "add": { "one": {}, "series": {} } })).await.0, 400);
        assert_eq!(ask(at, "POST", &format!("/api/events/timeprofiles/{TP_SUN}/calendar"), &me, &json!({ "add": { "one": { "subject": "x", "startDateTime": "2026-12-17T10:00:00", "endDateTime": "2026-12-17T11:00:00" } } }).to_string()).await, (400, "Only a time profile of the kind Calendar has appointments".into()));
        assert!(writes.lock().unwrap().is_empty());
        // Refused once the profile is read: written, with what was asked.
        assert_eq!(entries(), [("Dusk: not added the appointment “x”, 2026-12-17 10:00 to 2026-12-17 11:00 (Only a time profile of the kind Calendar has appointments)".to_string(), false)]);
        // Added: an appointment and a series, each one whole task.
        assert_eq!(post(json!({ "add": { "one": { "subject": "Service", "startDateTime": "2026-12-17T10:00:00", "endDateTime": "2026-12-17T11:00:00" } } })).await.0, 200);
        let office = json!({ "subject": "Office", "recurrenceOccurrenceStartTime": "08:00", "recurrenceOccurrenceDuration": "01:00", "recurrencePatternFrequency": "Weekly", "recurrencePatternInterval": 1, "recurrencePatternDaysOfWeek": 62, "recurrenceRangeStartDate": "2026-12-17T00:00:00", "recurrenceRangeLimit": "NoLimit" });
        assert_eq!(post(json!({ "add": { "series": office } })).await.0, 200);
        // What the page shows, read as the page reads it.
        let (_, one) = ask(at, "GET", &format!("/api/events/timeprofiles/{TP_CAL}"), &me, "").await;
        let one: Value = serde_json::from_str(&one).unwrap();
        assert_eq!(one["usedBy"][0]["name"], json!("Record at night"));
        let shown_series = one["item"][timeprofiles::SERIES][0].clone();
        let (shown_gate, shown_service) = (one["item"][timeprofiles::ONE][0].clone(), one["item"][timeprofiles::ONE][1].clone());
        // Another save makes the series a new id: the remove still finds it, by its values.
        assert_eq!(post(json!({ "add": { "one": { "subject": "Holiday", "allDayEvent": true, "startDateTime": "2026-12-24T00:00:00", "endDateTime": "2026-12-24T00:00:00" } } })).await.0, 200);
        assert_eq!(post(json!({ "remove": { "series": shown_series } })).await.0, 200);
        // A change: the new one is added first, then the old one removed by the place it has then.
        assert_eq!(post(json!({ "add": { "one": { "subject": "Service", "startDateTime": "2026-12-17T12:00:00", "endDateTime": "2026-12-17T13:00:00" } }, "remove": { "one": shown_service.clone() } })).await.0, 200);
        // What is gone by now is not removed blindly.
        assert_eq!(post(json!({ "remove": { "one": shown_service.clone() } })).await, (409, "This was changed meanwhile. The page shows the calendar as it is now.".into()));
        // A change whose old entry is gone adds nothing: only the new one would be there, and nobody asked for that.
        let lunch = json!({ "subject": "Lunch", "startDateTime": "2026-12-17T12:00:00", "endDateTime": "2026-12-17T13:00:00" });
        assert_eq!(post(json!({ "add": { "one": lunch }, "remove": { "one": shown_service } })).await, (409, "This was changed meanwhile. The page shows the calendar as it is now.".into()));
        // A change whose old entry Milestone does not remove after the new one was added: both are there, and that is said (502, `both`).
        let (status, both, _) = ask_cookie(at, "POST", &path, &me, &json!({ "add": { "one": lunch }, "remove": { "one": shown_gate } }).to_string()).await;
        assert_eq!(status, 502, "{both}");
        assert_eq!((both["error"].as_str().unwrap(), &both["both"]), ("The new one was added, but the old one could not be removed: Milestone did not accept this: the appointment is in use. Both are in the calendar now; remove the one that is not wanted.", &json!(true)));
        let sent: Vec<String> = writes.lock().unwrap().iter().map(|(p, _)| p.clone()).collect();
        assert_eq!(sent, [
            format!("POST timeProfiles/{TP_CAL}?task=AddAppointment"),
            format!("POST timeProfiles/{TP_CAL}?task=AddRecurringAppointment"),
            format!("POST timeProfiles/{TP_CAL}?task=AddAppointment"),
            format!("POST timeProfiles/{TP_CAL}?task=RemoveRecurringAppointment&definitions"),
            format!("POST timeProfiles/{TP_CAL}?task=RemoveRecurringAppointment"),
            format!("POST timeProfiles/{TP_CAL}?task=AddAppointment"),
            format!("POST timeProfiles/{TP_CAL}?task=RemoveAppointment&definitions"),
            format!("POST timeProfiles/{TP_CAL}?task=RemoveAppointment"),
            format!("POST timeProfiles/{TP_CAL}?task=AddAppointment"),
            format!("POST timeProfiles/{TP_CAL}?task=RemoveAppointment&definitions"),
            format!("POST timeProfiles/{TP_CAL}?task=RemoveAppointment"),
        ]);
        // Every body whole; the remove takes what the template offered: the second appointment, at its place.
        let bodies: Vec<Value> = writes.lock().unwrap().iter().map(|(_, b)| serde_json::from_str(b).unwrap_or(Value::Null)).collect();
        assert_eq!(bodies[1]["recurrenceRangeEndDate"], json!("2026-12-17T00:00:00"));
        assert_eq!(bodies[1].as_object().unwrap().len(), 14);
        assert_eq!(bodies[4]["itemSelection"], json!("aaaaaaaa-0000-4000-8000-000000000003"));
        assert!(bodies[7]["itemSelection"].as_str().unwrap().ends_with("-2"), "{}", bodies[7]);
        assert!(bodies.iter().all(|b| b != &json!({})), "never an empty body");
        assert_eq!(entries()[1..], [
            ("Night: added the appointment “Service”, 2026-12-17 10:00 to 2026-12-17 11:00".to_string(), true),
            ("Night: added the series “Office”, every week on Monday, Tuesday, Wednesday, Thursday and Friday, 08:00 for 01:00, from 2026-12-17, without end".to_string(), true),
            ("Night: added the appointment “Holiday”, all day 2026-12-24".to_string(), true),
            ("Night: removed the series “Office”, every week on Monday, Tuesday, Wednesday, Thursday and Friday, 08:00 for 01:00, from 2026-12-17, without end".to_string(), true),
            ("Night: added the appointment “Service”, 2026-12-17 12:00 to 2026-12-17 13:00; removed the appointment “Service”, 2026-12-17 10:00 to 2026-12-17 11:00".to_string(), true),
            ("Night: not removed the appointment “Service”, 2026-12-17 10:00 to 2026-12-17 11:00 (This was changed meanwhile. The page shows the calendar as it is now)".to_string(), false),
            ("Night: not added the appointment “Lunch”, 2026-12-17 12:00 to 2026-12-17 13:00; not removed the appointment “Service”, 2026-12-17 10:00 to 2026-12-17 11:00 (This was changed meanwhile. The page shows the calendar as it is now)".to_string(), false),
            ("Night: added the appointment “Lunch”, 2026-12-17 12:00 to 2026-12-17 13:00; not removed the appointment “Gate”, 2026-12-18 10:00 to 2026-12-18 11:00 (Milestone did not accept this: the appointment is in use)".to_string(), false),
        ]);
    }

    #[tokio::test]
    async fn of_two_appointments_of_one_subject_the_one_the_page_showed_is_removed_by_its_start() {
        let (milestone, writes) = time_profile_milestone();
        let (_app, at) = served("timeprofiles-two", Some(&milestone), true).await;
        let me = [("Cookie", "oxc_session=tok"), ("Content-Type", "application/json")];
        let path = format!("/api/events/timeprofiles/{TP_CAL}/calendar");
        for (from, to) in [("2026-12-17T10:00:00", "2026-12-17T11:00:00"), ("2026-12-19T10:00:00", "2026-12-19T11:00:00")] {
            let add = json!({ "add": { "one": { "subject": "Service", "startDateTime": from, "endDateTime": to } } });
            assert_eq!(ask(at, "POST", &path, &me, &add.to_string()).await.0, 200);
        }
        let read = || async { serde_json::from_str::<Value>(&ask(at, "GET", &format!("/api/events/timeprofiles/{TP_CAL}"), &me, "").await.1).unwrap() };
        let shown = read().await["item"][timeprofiles::ONE][2].clone();
        assert_eq!(shown["startDateTime"], json!("2026-12-19T10:00:00"));
        assert_eq!(ask(at, "POST", &path, &me, &json!({ "remove": { "one": shown } }).to_string()).await.0, 200);
        let left: Vec<Value> = read().await["item"][timeprofiles::ONE].as_array().unwrap().iter().map(|a| json!([a["subject"], a["startDateTime"]])).collect();
        assert_eq!(left, [json!(["Gate", "2026-12-18T10:00:00"]), json!(["Service", "2026-12-17T10:00:00"])]);
        let removed = writes.lock().unwrap().last().cloned().unwrap();
        assert_eq!(removed.0, format!("POST timeProfiles/{TP_CAL}?task=RemoveAppointment"));
        assert!(removed.1.contains("639332712000000000-3"), "{}", removed.1);
    }

    const DEF1: &str = "dddddddd-0000-4000-8000-0000000000a1";
    const GROUP_EXT: &str = "5946b6fa-44d9-4f4c-82bb-46a17b924265";
    const TYPE_EXT: &str = "0fcb1955-0e80-4fd4-a78a-db47ee89700c";
    const HIGH: &str = "8188ff24-b5da-4c19-9ebf-c1d8fc2caa75";
    const LOW: &str = "34f1f987-6854-44fb-88a5-daa0add1e38a";
    const GROUP_WHOLE: &str = "dddddddd-0000-4000-8000-0000000000f1";
    const DEF_LOOKED: &str = "dddddddd-0000-4000-8000-0000000000a5";
    const DEF_STAYS: &str = "dddddddd-0000-4000-8000-0000000000a4";
    const DEF_GOES: &str = "dddddddd-0000-4000-8000-0000000000a3";

    /// A Milestone with one alarm definition whose lists read back as `mipItems` (as 2026 R2 does)
    /// and that refuses a PATCH unless every list is sent with its real kind. Every write is kept,
    /// and every look-ahead body.
    fn alarmdef_milestone() -> (String, Calls, Arc<Mutex<Vec<String>>>) {
        let (writes, drafts) = (Arc::new(Mutex::new(vec![])), Arc::new(Mutex::new(vec![])));
        let (kept, looked) = (writes.clone(), drafts.clone());
        let base = stand_in(move |head, body| {
            let line = head.lines().next().unwrap_or("").to_string();
            if line.contains("/connect/token") {
                return (200, TOKEN.into());
            }
            let method = line.split(' ').next().unwrap_or("").to_string();
            let path = line.split(' ').nth(1).unwrap_or("").trim_start_matches("/api/rest/v1/").to_string();
            let mip = json!([{ "type": "mipItems", "id": EV1 }]);
            let item = json!({ "id": DEF1, "name": "Gate alarm", "enabled": true, "description": "", "eventTypeGroup": GROUP_EXT, "eventType": TYPE_EXT, "sourceList": mip, "enableRule": "0",
                "timeProfile": { "type": "timeProfiles", "id": "00000000-0000-0000-0000-000000000000" }, "enableEventList": [], "disableEventList": [], "managementTimeoutTime": "00:01:00", "managementTimeoutEventList": [],
                "relatedCameraList": [], "mapType": "0", "relatedMap": "", "owner": "", "priority": HIGH, "category": "00000000-0000-0000-0000-000000000000", "triggerEventlist": mip, "autoClose": false,
                "assignableToAdmins": true, "requireReasonOnClose": true, "requireCommentOnClose": false });
            let defs = json!({ "name": { "canSet": true, "valueType": "string" }, "description": { "canSet": true, "valueType": "string" }, "enabled": { "canSet": true, "valueType": "bool" },
                "eventTypeGroup": { "canSet": true, "valueType": "enum", "options": [{ "value": GROUP_EXT, "displayName": "External Events" }] }, "eventType": { "canSet": true, "valueType": "enum", "options": [] },
                "sourceList": { "canSet": true, "valueType": "pathList", "type": [], "allowAllItems": true }, "enableRule": { "canSet": true, "valueType": "enum", "options": [{ "value": "0" }, { "value": "1" }, { "value": "2" }] },
                "timeProfile": { "canSet": true, "valueType": "path", "type": "timeProfiles" }, "triggerEventlist": { "canSet": true, "valueType": "pathList", "type": ["userDefinedEvents", "outputs"] },
                "priority": { "canSet": true, "valueType": "enum", "options": [{ "value": HIGH, "displayName": "High" }, { "value": LOW, "displayName": "Low" }] },
                "relatedMap": { "canSet": true, "valueType": "enum", "options": [{ "value": "00000000-0000-0000-0000-000000000000" }] }, "requireReasonOnClose": { "canSet": true, "valueType": "bool" }, "requireCommentOnClose": { "canSet": true, "valueType": "bool" } });
            let answer = |v: Value| (200, v.to_string());
            if method != "GET" && path != "alarmDefinitions?definitions" {
                kept.lock().unwrap().push((format!("{method} {path}"), body.to_string()));
            }
            match (method.as_str(), path.as_str()) {
                (_, "sites") => answer(json!({ "array": [{ "name": "stand-in", "version": "26.2" }] })),
                ("GET", "alarmDefinitions?disabled") => answer(json!({ "array": [item] })),
                ("GET", "userDefinedEvents") => answer(json!({ "array": [{ "id": EV1, "name": "Gate open" }] })),
                ("GET", p) if p.ends_with("?disabled") || p == "analyticsEvents" => answer(json!({ "array": [] })),
                ("GET", p) if p.starts_with(&format!("alarmDefinitions/{DEF1}")) => answer(json!({ "data": item, "definitions": defs })),
                ("POST", "alarmDefinitions?definitions") => {
                    looked.lock().unwrap().push(body.to_string());
                    let asked: Value = serde_json::from_str(body).unwrap_or(Value::Null);
                    let mut d = defs.clone();
                    if asked["eventTypeGroup"] == GROUP_EXT && asked["eventType"].is_null() {
                        d["eventType"]["options"] = json!([{ "value": TYPE_EXT, "displayName": "External Event" }]);
                    }
                    if asked["eventType"] == TYPE_EXT {
                        d["sourceList"]["type"] = json!(["inputEvents", "userDefinedEvents", "genericEvents"]);
                    }
                    // A group that makes Milestone take the look-ahead as whole (it should never).
                    if asked["eventTypeGroup"] == GROUP_WHOLE {
                        return (201, json!({ "result": { "id": DEF_LOOKED, "name": "" } }).to_string());
                    }
                    (400, json!({ "error": { "httpCode": 400, "details": [{ "errorText": "Bad request: parameters missing" }] }, "params": { "name": "", "description": "", "eventTypeGroup": GROUP_EXT, "eventType": "", "sourceList": [], "enableRule": "0", "timeProfile": "", "enableEventList": [], "disableEventList": [], "managementTimeoutTime": "00:01:00", "managementTimeoutEventList": [], "relatedCameraList": [], "mapType": "0", "relatedMap": "", "owner": "", "priority": HIGH, "category": "00000000-0000-0000-0000-000000000000", "triggerEventlist": [], "assignableToAdmins": true }, "definitions": d }).to_string())
                }
                ("POST", "alarmDefinitions") if body.contains("Stays on") => (201, json!({ "result": { "id": DEF_STAYS, "name": "x" } }).to_string()),
                ("POST", "alarmDefinitions") if body.contains("Goes again") => (201, json!({ "result": { "id": DEF_GOES, "name": "x" } }).to_string()),
                ("PATCH", p) if p.ends_with(DEF_STAYS) || p.ends_with(DEF_GOES) => (400, json!({ "error": { "httpCode": 400, "details": [{ "errorText": "Enabled is out of range" }] } }).to_string()),
                ("DELETE", p) if p.ends_with(DEF_STAYS) => (500, json!({ "error": { "httpCode": 500, "details": [{ "errorText": "The server is busy" }] } }).to_string()),
                ("POST", "alarmDefinitions") => (201, json!({ "result": { "id": "dddddddd-0000-4000-8000-0000000000a2", "name": "x", "requireReasonOnClose": true, "requireCommentOnClose": false } }).to_string()),
                ("PATCH", _) if body.contains("mipItems") || !body.contains("sourceList") || !body.contains("triggerEventlist") => (400, json!({ "error": { "httpCode": 400, "details": [{ "property": "sourceList", "errorText": "Sources is out of range" }] } }).to_string()),
                ("PATCH", _) | ("DELETE", _) => answer(json!({ "state": "Success" })),
                _ => (404, String::new()),
            }
        });
        (base, writes, drafts)
    }

    #[tokio::test]
    async fn alarm_definitions_are_written_whole_with_real_kinds_their_look_ahead_never_has_a_name_and_each_write_is_in_activity() {
        let (milestone, writes, drafts) = alarmdef_milestone();
        let (app, at) = served("alarmdefs", Some(&milestone), true).await;
        let me = [("Cookie", "oxc_session=tok"), ("Content-Type", "application/json")];
        let json_of = |s: &str| serde_json::from_str::<Value>(s).unwrap_or(Value::Null);
        let entries = |action: &str| app.store.audit_page(action, 0, 50).0.into_iter().filter(|a| a.action == action).map(|a| (a.detail, a.success)).collect::<Vec<_>>();
        // Read: the lists in their real kinds, with names, and the choices of its trigger.
        let (status, one) = ask(at, "GET", &format!("/api/alarmdefs/{DEF1}"), &me, "").await;
        let one = json_of(&one);
        assert_eq!((status, &one["item"]["sourceList"], &one["names"][EV1], &one["choices"]["sourceTypes"]), (200, &json!([{ "type": "userDefinedEvents", "id": EV1 }]), &json!("Gate open"), &json!(["inputEvents", "userDefinedEvents", "genericEvents"])), "{one}");
        // A change carries every list in its real kind, else Milestone refuses it; what was kept of the configuration is read anew after it.
        assert_eq!(ask(at, "GET", "/api/alarmdefs", &me, "").await.0, 200);
        assert!(keeps_anything(&milestone));
        assert_eq!(ask(at, "PUT", &format!("/api/alarmdefs/{DEF1}"), &me, &json!({ "changes": { "priority": LOW } }).to_string()).await.0, 200);
        assert!(!keeps_anything(&milestone));
        let patch: Value = serde_json::from_str(&writes.lock().unwrap()[0].1).unwrap();
        assert_eq!((&patch["priority"], &patch["sourceList"], &patch["triggerEventlist"]), (&json!(LOW), &json!([{ "type": "userDefinedEvents", "id": EV1 }]), &json!([{ "type": "userDefinedEvents", "id": EV1 }])));
        assert_eq!(entries("Alarm definition changed"), [("Gate alarm: priority: \"High\" -> \"Low\"".to_string(), true)]);
        // Refused before anything is sent: a key not written here, a value not of its choices, a comment without a reason, a source of a kind the event does not take.
        writes.lock().unwrap().clear();
        for (wrong, said) in [(json!({ "autoClose": true }), "autoClose cannot be changed here."), (json!({ "priority": "nothing" }), "priority must be one of its choices."),
            (json!({ "requireReasonOnClose": false, "requireCommentOnClose": true }), "A comment on closing can be asked only together with a reason."),
            (json!({ "sourceList": [{ "type": "cameras", "id": CAM1 }] }), "sourceList cannot name cameras."), (json!({ "managementTimeoutTime": "00:07:00" }), "The time limit must be one of its choices.")] {
            assert_eq!(ask(at, "PUT", &format!("/api/alarmdefs/{DEF1}"), &me, &json!({ "changes": wrong }).to_string()).await, (400, said.to_string()), "{wrong}");
        }
        assert!(writes.lock().unwrap().is_empty());
        // New: the template's defaults under what was given; a switch the template has not is set right after.
        let values = json!({ "name": "Back door alarm", "eventTypeGroup": GROUP_EXT, "eventType": TYPE_EXT, "sourceList": [{ "type": "userDefinedEvents", "id": EV1 }], "enabled": false, "owner": { "kind": "basic", "name": "anna" } });
        let (status, made) = ask(at, "POST", "/api/alarmdefs", &me, &json!({ "values": values }).to_string()).await;
        assert_eq!((status, &json_of(&made)["id"]), (200, &json!("dddddddd-0000-4000-8000-0000000000a2")), "{made}");
        let sent: Vec<(String, Value)> = writes.lock().unwrap().iter().map(|(p, b)| (p.clone(), serde_json::from_str(b).unwrap())).collect();
        assert_eq!((sent[0].0.as_str(), &sent[0].1["owner"], sent[0].1.get("enabled"), &sent[0].1["relatedMap"]), ("POST alarmDefinitions", &json!("anna ([basic]\\anna)"), None, &json!("")));
        assert_eq!((sent[1].0.as_str(), &sent[1].1["enabled"], &sent[1].1["sourceList"]), ("PATCH alarmDefinitions/dddddddd-0000-4000-8000-0000000000a2", &json!(false), &json!([{ "type": "userDefinedEvents", "id": EV1 }])));
        assert_eq!(entries("Alarm definition created"), [("Back door alarm; enabled: true -> false".to_string(), true)]);
        assert!(entries("Alarm definition changed").len() == 1, "the switch is part of the entry of the creation");
        // A switch Milestone does not take: what it made is deleted again; when that fails too, the answer says it exists, switched on.
        writes.lock().unwrap().clear();
        let off = |name: &str| json!({ "values": { "name": name, "eventTypeGroup": GROUP_EXT, "eventType": TYPE_EXT, "sourceList": [{ "type": "userDefinedEvents", "id": EV1 }], "enabled": false } }).to_string();
        let (status, said) = ask_json(at, "POST", "/api/alarmdefs", &me, &off("Goes again")).await;
        assert_eq!((status, said.get("made")), (502, None), "{said}");
        assert!(said["error"].as_str().unwrap().ends_with("It was deleted again: nothing was made."), "{said}");
        assert!(writes.lock().unwrap().iter().any(|(w, _)| *w == format!("DELETE alarmDefinitions/{DEF_GOES}")));
        let (status, said) = ask_json(at, "POST", "/api/alarmdefs", &me, &off("Stays on")).await;
        assert_eq!((status, &said["made"]["id"], &said["made"]["now"]), (502, &json!(DEF_STAYS), &json!("switched on")), "{said}");
        let made = entries("Alarm definition created");
        assert_eq!(made.len(), 3, "one entry per outcome: {made:?}");
        assert!(made.iter().any(|(d, ok)| d.starts_with("Goes again: Milestone made it switched on and did not take enabled: true -> false") && d.ends_with("it was deleted again") && !ok), "{made:?}");
        assert!(made.iter().any(|(d, ok)| d.starts_with("Stays on: ") && d.ends_with(&format!("exists, switched on ({DEF_STAYS})")) && !ok), "{made:?}");
        // A name that is taken is said, and nothing is made; a copy needs a name of its own.
        assert_eq!(ask(at, "POST", "/api/alarmdefs", &me, &json!({ "values": { "name": "gate alarm", "eventTypeGroup": GROUP_EXT, "eventType": TYPE_EXT, "sourceList": [{ "type": "userDefinedEvents", "id": EV1 }] } }).to_string()).await.0, 409);
        assert_eq!(ask(at, "POST", &format!("/api/alarmdefs/{DEF1}/copy"), &me, &json!({ "name": "Gate alarm" }).to_string()).await.0, 409);
        assert_eq!(ask(at, "POST", &format!("/api/alarmdefs/{DEF1}/copy"), &me, &json!({ "name": "Gate alarm 2" }).to_string()).await.0, 200);
        assert_eq!(entries("Alarm definition copied"), [("Gate alarm → Gate alarm 2".to_string(), true)]);
        assert_eq!(ask(at, "DELETE", &format!("/api/alarmdefs/{DEF1}"), &me, "").await.0, 200);
        assert_eq!(entries("Alarm definition deleted"), [("Gate alarm".to_string(), true)]);
        // A look-ahead that Milestone takes as whole: what it made is deleted at once, in the log and in Activity.
        writes.lock().unwrap().clear();
        let (status, said) = ask(at, "GET", &format!("/api/alarmdefs/choices?group={GROUP_WHOLE}"), &me, "").await;
        assert_eq!((status, said.as_str()), (500, "Milestone made an alarm definition of a look-ahead; it was deleted again."));
        assert_eq!(writes.lock().unwrap().iter().map(|(w, _)| w.clone()).collect::<Vec<_>>(), [format!("DELETE alarmDefinitions/{DEF_LOOKED}")]);
        assert!(entries("Alarm definition deleted").contains(&(format!("{DEF_LOOKED}: Milestone made it of a look-ahead"), true)));
        assert!(crate::log::seen().iter().any(|l| l.contains("ERROR") && l.contains("a look-ahead of an alarm definition was taken as complete")));
        // No look-ahead ever had a name: Milestone cannot make anything of one.
        let looked = drafts.lock().unwrap().clone();
        assert!(!looked.is_empty() && looked.iter().all(|b| serde_json::from_str::<Value>(b).unwrap().get("name").is_none()), "{looked:?}");
    }

    /// As `ask`, with the whole JSON answer (for the fields beside the sentence of a refusal).
    async fn ask_json(address: std::net::SocketAddr, method: &str, path: &str, headers: &[(&str, &str)], body: &str) -> (u16, Value) {
        let mut stream = tokio::net::TcpStream::connect(address).await.unwrap();
        stream.write_all(wire(address, method, path, headers, body).as_bytes()).await.unwrap();
        let mut all = String::new();
        stream.read_to_string(&mut all).await.unwrap();
        let status = all.split(' ').nth(1).and_then(|s| s.parse().ok()).unwrap_or(0);
        (status, all.split_once("\r\n\r\n").and_then(|(_, body)| serde_json::from_str(body).ok()).unwrap_or(Value::Null))
    }

    const RULE_NEW: &str = "bbbbbbbb-0000-4000-8000-0000000000a1";
    const RULE_BAD: &str = "bbbbbbbb-0000-4000-8000-0000000000bd";
    const RULE_STUCK: &str = "bbbbbbbb-0000-4000-8000-0000000000c7";
    const PLUGIN: &str = "MIPAction:cccccccc-0000-4000-8000-000000000001";
    const PROFILE: &str = "dddddddd-0000-4000-8000-000000000001";
    const EXTERNAL: &str = "e8bd6cee-1119-4296-ba91-e3803e2c591e";
    const PLUGIN_ON_DEVICES: &str = "cccccccc-0000-4000-8000-0000000000e1";

    /// Milestone's rules as a stand-in: the look-ahead asks one more thing for each that is given, as measured on 2026 R2 (event group,
    /// event, sources, the conditions together, actions, their parameters, then the stop). An empty text counts as missing. Every
    /// look-ahead body is kept, and every write. A rule named "breaks" is stored so that no reading of the rules works any more.
    fn rule_milestone() -> (String, Calls, Arc<Mutex<Vec<String>>>) {
        rule_milestone_with(json!({}))
    }

    /// Cameras of the stand-in of rules: "Gate west" and "Yard".
    const CAM_WEST: &str = "cccccccc-0000-4000-8000-0000000000d1";
    const CAM_YARD: &str = "cccccccc-0000-4000-8000-0000000000d2";

    /// `rule_milestone` whose stored rule has the keys of `extra` too (a key given `null` is taken out).
    fn rule_milestone_with(extra: Value) -> (String, Calls, Arc<Mutex<Vec<String>>>) {
        let writes = Arc::new(Mutex::new(vec![]));
        let drafts = Arc::new(Mutex::new(vec![]));
        let broken = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (kept, looked) = (writes.clone(), drafts.clone());
        let base = stand_in(move |head, body| {
            let line = head.lines().next().unwrap_or("").to_string();
            if line.contains("/connect/token") {
                return (200, TOKEN.into());
            }
            let method = line.split(' ').next().unwrap_or("").to_string();
            let path = line.split(' ').nth(1).unwrap_or("").trim_start_matches("/api/rest/v1/").to_string();
            let given: Value = serde_json::from_str(body).unwrap_or(Value::Null);
            let has = |k: &str| match &given[k] { Value::Null => false, Value::String(s) => !s.trim().is_empty(), Value::Array(a) => !a.is_empty(), _ => true };
            let unreadable = (400, json!({ "error": { "httpCode": 400, "details": [{ "errorText": "Value cannot be null.\r\nParameter name: source" }] } }).to_string());
            let enums = |options: &[&str]| json!({ "canSet": true, "valueType": "enum", "options": options.iter().map(|o| json!({ "value": o, "displayName": o })).collect::<Vec<_>>() });
            let stored = json!({ "id": RULE1, "name": "Log the gate", "description": "", "enabled": true, "startRuleType": "Event", "startEventGroup": "UserDefinedEvents", "startEventType": EV1,
                "startEventSources": [{ "type": "externals", "id": EXTERNAL }], "always": true, "failoverActive": false, "failoverInactive": false, "startActions": "CreateLogEntry",
                "start.CreateLogEntry.Text": "gate", "stopRuleType": "None", "relations": { "self": { "type": "rules", "id": RULE1 } } });
            let mut stored = stored;
            for (k, v) in extra.as_object().into_iter().flatten() {
                if v.is_null() { stored.as_object_mut().unwrap().remove(k); } else { stored[k.as_str()] = v.clone(); }
            }
            if method != "GET" && path != "rules?definitions" {
                kept.lock().unwrap().push((format!("{method} {path}"), body.to_string()));
            }
            // The SOAP Configuration API: the folder of the rules, the form of RemoveRule, and the removal, which mends the reading.
            if path.ends_with("ConfigurationApiServiceOAuth.svc") {
                return if body.contains("<GetItem ") {
                    (200, "<GetItemResult><a:Path>/RuleFolder</a:Path></GetItemResult>".into())
                } else if body.contains(&format!("Rule[{RULE_BAD}]")) {
                    broken.store(false, std::sync::atomic::Ordering::SeqCst);
                    (200, "<InvokeMethodResult><a:Key>State</a:Key><a:Value>Success</a:Value></InvokeMethodResult>".into())
                } else {
                    (200, "<InvokeMethodResult><a:Key>RemoveRulePath</a:Key><a:Value/></InvokeMethodResult>".into())
                };
            }
            match (method.as_str(), path.as_str()) {
                (_, "sites") => (200, json!({ "array": [{ "name": "stand-in", "version": "26.2" }] }).to_string()),
                ("GET", p) if p.starts_with("rules") && broken.load(std::sync::atomic::Ordering::SeqCst) => unreadable,
                ("POST", "rules?definitions") => {
                    looked.lock().unwrap().push(body.to_string());
                    if given["name"] == "complete please" {
                        return (201, json!({ "result": { "id": RULE_NEW } }).to_string());
                    }
                    let mut params = json!({ "name": given["name"], "description": "" });
                    let mut defs = json!({ "name": { "canSet": true, "valueType": "string" }, "description": { "canSet": true, "valueType": "string" } });
                    let mut ask = |k: &str, def: Value| { params[k] = given.get(k).cloned().unwrap_or(if def["valueType"] == "int" { json!(0) } else { json!("") }); defs[k] = def; };
                    ask("startRuleType", enums(&["Event", "TimeInterval", "RecurringTime"]));
                    let mut on = given["startRuleType"] == "Event";
                    for (k, def) in [("startEventGroup", enums(&["UserDefinedEvents"])), ("startEventType", enums(&[EV1])), ("startEventSources", json!({ "canSet": true, "valueType": "pathList", "type": ["externals"], "allowAllItems": true }))] {
                        if on {
                            ask(k, def);
                            on = has(k);
                        }
                    }
                    if on {
                        for c in ["always", "failoverActive", "failoverInactive"] {
                            ask(c, json!({ "canSet": true, "valueType": "bool" }));
                        }
                        on = given.get("always").is_some();
                    }
                    if on {
                        ask("startActions", json!({ "canSet": true, "valueType": "separator", "options": [{ "value": "CreateLogEntry", "displayName": "Make new <log entry>" }, { "value": "StartRecording", "displayName": "Start recording" }, { "value": PLUGIN, "displayName": "Bell: Ring the bell" }, { "value": "StartPluginOnDevices", "displayName": "Start plug-in on <devices>" }] }));
                        on = has("startActions");
                    }
                    // An action of a plug-in asks a delay and the items of its plug-in.
                    if on && given["startActions"].as_str().unwrap_or("").contains(PLUGIN) {
                        ask(&format!("start.{PLUGIN}.Delay"), json!({ "canSet": true, "valueType": "int", "MinValue": "-2147482800", "MaxValue": "2147482800" }));
                        ask(&format!("start.{PLUGIN}.Items"), json!({ "canSet": true, "link": true, "valueType": "pathList", "type": ["mipItems", "mipKinds"] }));
                        on = has(&format!("start.{PLUGIN}.Items"));
                    }
                    if on && given["startActions"].as_str().unwrap_or("").contains("StartPluginOnDevices") {
                        ask("start.StartPluginOnDevices.PluginIds", json!({ "canSet": true, "valueType": "separator", "options": [{ "value": PLUGIN_ON_DEVICES, "displayName": "Counting" }] }));
                        ask("start.StartPluginOnDevices.DeviceIds", json!({ "canSet": true, "link": true, "valueType": "pathList", "type": ["cameras"] }));
                        on = has("start.StartPluginOnDevices.PluginIds") && has("start.StartPluginOnDevices.DeviceIds");
                    }
                    if on && given["startActions"].as_str().unwrap_or("").contains("CreateLogEntry") {
                        ask("start.CreateLogEntry.Text", json!({ "canSet": true, "valueType": "string" }));
                        on = has("start.CreateLogEntry.Text");
                    }
                    if on {
                        ask("stopRuleType", enums(&["None", "Event", "Timer"]));
                    }
                    (400, json!({ "error": { "httpCode": 400, "details": [{ "errorText": "Bad request: parameters missing" }] }, "params": params, "definitions": defs }).to_string())
                }
                ("GET", "rules?disabled") => (200, json!({ "array": [stored] }).to_string()),
                ("GET", "timeProfiles") => (200, json!({ "array": [{ "id": PROFILE, "name": "Office hours" }] }).to_string()),
                ("GET", "cameras?disabled") => (200, json!({ "array": [{ "id": CAM_WEST, "name": "Gate west" }, { "id": CAM_YARD, "name": "Yard" }] }).to_string()),
                ("POST", "rules") if given["name"] == "refused" => (403, json!({ "error": { "httpCode": 403, "details": [{ "errorText": "You do not have sufficient permissions to complete the operation." }] } }).to_string()),
                ("POST", "rules") if given["name"] == "breaks" => {
                    broken.store(true, std::sync::atomic::Ordering::SeqCst);
                    (201, json!({ "result": { "id": RULE_BAD } }).to_string())
                }
                ("POST", "rules") if given["name"] == "stuck" => (201, json!({ "result": { "id": RULE_STUCK } }).to_string()),
                ("POST", "rules") => (201, json!({ "result": { "id": RULE_NEW } }).to_string()),
                ("PATCH", p) if p == format!("rules/{RULE_NEW}") && given == json!({ "enabled": true }) => (403, json!({ "error": { "httpCode": 403, "details": [{ "errorText": "You do not have sufficient permissions to complete the operation." }] } }).to_string()),
                ("PATCH", p) if p == format!("rules/{RULE_STUCK}") => (403, json!({ "error": { "httpCode": 403, "details": [{ "errorText": "You do not have sufficient permissions to complete the operation." }] } }).to_string()),
                ("GET", p) if p.starts_with("rules/") => {
                    let mut item = stored.clone();
                    if p.starts_with(&format!("rules/{RULE_NEW}")) {
                        item["id"] = json!(RULE_NEW);
                    }
                    (200, json!({ "data": item, "definitions": {} }).to_string())
                }
                ("PATCH", _) if body.contains("StartRecording") => (404, json!({ "error": { "httpCode": 404, "details": [{ "errorText": "Element group not found" }] } }).to_string()),
                ("PATCH", _) | ("DELETE", _) => (200, json!({ "state": "Success" }).to_string()),
                _ => (404, String::new()),
            }
        });
        (base, writes, drafts)
    }

    #[tokio::test]
    async fn a_rule_is_checked_whole_made_held_back_when_off_read_back_after_each_write_and_its_look_ahead_never_has_a_stop() {
        let (milestone, writes, drafts) = rule_milestone();
        let (app, at) = served("rules", Some(&milestone), true).await;
        let me = [("Cookie", "oxc_session=tok"), ("Content-Type", "application/json")];
        let json_of = |s: &str| serde_json::from_str::<Value>(s).unwrap_or(Value::Null);
        let entries = |action: &str| app.store.audit_page(action, 0, 50).0.into_iter().filter(|a| a.action == action).map(|a| (a.detail, a.success)).collect::<Vec<_>>();
        let sources = json!([{ "type": "externals", "id": EXTERNAL }]);
        let start = json!({ "name": "Log it", "startRuleType": "Event", "startEventGroup": "UserDefinedEvents", "startEventType": EV1, "startEventSources": sources,
            "always": true, "failoverActive": false, "failoverInactive": false, "startActions": "CreateLogEntry", "start.CreateLogEntry.Text": "it ran" });
        let with = |more: Value| { let mut v = start.clone(); for (k, x) in more.as_object().unwrap() { v[k] = x.clone(); } json!({ "values": v }).to_string() };

        // The look-ahead says what Milestone asks next; a stop is never part of it, and one Milestone took as whole is an error.
        let (status, asked) = ask(at, "POST", "/api/rules/draft", &me, &json!({ "values": { "name": "x", "startRuleType": "Event" } }).to_string()).await;
        assert_eq!((status, &json_of(&asked)["asks"]), (200, &json!(["description", "startEventGroup"])), "{asked}");
        assert_eq!(ask(at, "POST", "/api/rules/draft", &me, &json!({ "values": { "name": "x", "stopRuleType": "None" } }).to_string()).await, (400, "stopRuleType cannot be asked about here.".into()));
        // What Milestone made of it is deleted at once, and said in the log and in Activity.
        assert_eq!(ask(at, "POST", "/api/rules/draft", &me, &json!({ "values": { "name": "complete please" } }).to_string()).await, (500, "Milestone made a rule of a look-ahead; it was deleted again.".into()));
        assert!(crate::log::seen().iter().any(|l| l.contains("ERROR") && l.contains("a look-ahead of a rule was taken as complete")));
        assert_eq!(writes.lock().unwrap().drain(..).map(|(w, _)| w).collect::<Vec<_>>(), [format!("DELETE rules/{RULE_NEW}")]);
        assert_eq!(entries("Rule deleted"), [(format!("complete please ({RULE_NEW}): Milestone made it of a look-ahead"), true)]);

        // A rule is refused before anything is written: a key of no part, an empty text, no stop, a stop that does not fit.
        assert_eq!(ask(at, "POST", "/api/rules", &me, &with(json!({ "enabled": true, "stopRuleType": "None" }))).await, (400, "enabled cannot be written to a rule here.".into()));
        assert_eq!(ask(at, "POST", "/api/rules", &me, &with(json!({ "start.CreateLogEntry.Text": " ", "stopRuleType": "None" }))).await.0, 400);
        assert_eq!(ask(at, "POST", "/api/rules", &me, &with(json!({}))).await, (400, "The rule cannot end this way: no way is chosen.".into()));
        assert_eq!(ask(at, "POST", "/api/rules", &me, &with(json!({ "stopRuleType": "Timer", "timerTime": 0, "stopActions": "StopRecording" }))).await.0, 400);
        assert_eq!(ask(at, "POST", "/api/rules", &me, &with(json!({ "stopRuleType": "Timer", "timerTime": 5, "stopActions": "FormatTheDisk" }))).await, (400, "FormatTheDisk cannot be done when a rule stops here.".into()));
        assert_eq!(ask(at, "POST", "/api/rules", &me, &with(json!({ "stopRuleType": "Timer", "timerTime": 5 }))).await, (400, "Choose what is done when the rule stops.".into()));
        assert_eq!(ask(at, "POST", "/api/rules", &me, &with(json!({ "stopRuleType": "None", "timerTime": 5 }))).await.0, 400);
        assert_eq!(ask(at, "POST", "/api/rules", &me, &with(json!({ "stopRuleType": "None", "start.Format.Disk": "C" }))).await, (400, "Milestone does not ask for disk of the action “Format” in this rule.".into()));
        assert!(writes.lock().unwrap().is_empty(), "{:?}", writes.lock().unwrap());

        // A rule that is to be off is made held back by conditions that are never true, switched off, then given its own; each write
        // is read back. It is one entry in Activity; its steps are log lines with the request id.
        let (status, made) = ask(at, "POST", "/api/rules", &me, &with(json!({ "stopRuleType": "Timer", "timerTime": 5, "stopActions": "StopRecording" }))).await;
        assert_eq!((status, &json_of(&made)["id"]), (200, &json!(RULE_NEW)), "{made}");
        let w = writes.lock().unwrap().clone();
        assert_eq!(w.iter().map(|(what, _)| what.as_str()).collect::<Vec<_>>(), ["POST rules", &format!("PATCH rules/{RULE_NEW}"), &format!("PATCH rules/{RULE_NEW}")]);
        let first = json_of(&w[0].1);
        assert_eq!((&first["always"], &first["failoverActive"], &first["failoverInactive"], &first["stop.StopRecording.Delay"], first.get("enabled")), (&json!(false), &json!(true), &json!(true), &json!(0), None), "{first}");
        assert_eq!((json_of(&w[1].1), json_of(&w[2].1)), (json!({ "enabled": false }), json!({ "always": true, "failoverActive": false, "failoverInactive": false })));
        assert_eq!(entries("Rule created"), [("Log it; created switched off".to_string(), true)]);
        assert!(entries("Rule changed").is_empty(), "{:?}", entries("Rule changed"));
        let seen = crate::log::seen();
        for step in ["rule created held back by conditions that are never true", "rule switched off", "rule given its own conditions"] {
            assert!(seen.iter().any(|l| l.contains(step) && l.contains(RULE_NEW) && !l.contains("rid=-")), "{step}");
        }
        // Switched on it is written once, as it is.
        writes.lock().unwrap().clear();
        let on = json!({ "values": json_of(&with(json!({ "stopRuleType": "None" })))["values"], "enabled": true }).to_string();
        assert_eq!(ask(at, "POST", "/api/rules", &me, &on).await.0, 200);
        assert_eq!(writes.lock().unwrap().len(), 1);
        // Milestone's refusal is said and in Activity.
        assert_eq!(ask(at, "POST", "/api/rules", &me, &with(json!({ "name": "refused", "stopRuleType": "None" }))).await.0, 403);
        assert!(entries("Rule created").iter().any(|(d, ok)| d.starts_with("refused; to be created switched off (") && !ok));
        // A step that fails is an entry of its own, and the entry of the creation says where the rule was left; so does the answer, with the rule to open.
        let (status, said) = ask_json(at, "POST", "/api/rules", &me, &with(json!({ "name": "stuck", "stopRuleType": "None" }))).await;
        assert_eq!((status, &said["made"]["id"], &said["made"]["now"]), (403, &json!(RULE_STUCK), &json!("created switched on, held back by conditions that are never true")), "{said}");
        assert!(said["error"].as_str().unwrap().ends_with("The rule “stuck” exists now: created switched on, held back by conditions that are never true."), "{said}");
        assert!(entries("Rule created").contains(&("stuck; created switched on, held back by conditions that are never true".to_string(), true)), "{:?}", entries("Rule created"));
        assert!(entries("Rule changed").iter().any(|(d, ok)| d.starts_with("stuck: switched off (") && !ok));

        // Name, description and the switch are written alone; any other key only with the whole rule.
        writes.lock().unwrap().clear();
        assert_eq!(ask(at, "PUT", &format!("/api/rules/{RULE1}"), &me, &json!({ "changes": { "startActions": "StartRecording" } }).to_string()).await, (400, "startActions is changed with the whole rule.".into()));
        assert_eq!(ask(at, "PUT", &format!("/api/rules/{RULE1}"), &me, &json!({ "changes": { "name": "Log the gate twice" } }).to_string()).await.0, 200);
        assert_eq!(writes.lock().unwrap().clone(), [(format!("PATCH rules/{RULE1}"), json!({ "name": "Log the gate twice" }).to_string())]);
        assert_eq!(entries("Rule renamed"), [("Log the gate: name: \"Log the gate\" -> \"Log the gate twice\"".to_string(), true)]);
        // A whole rule that Milestone cannot change in place is offered to be made anew.
        let mut recording = start.clone();
        recording["startActions"] = json!("StartRecording");
        recording["stopRuleType"] = json!("None");
        recording.as_object_mut().unwrap().remove("start.CreateLogEntry.Text");
        let (status, said) = ask_json(at, "PUT", &format!("/api/rules/{RULE1}"), &me, &json!({ "rule": recording }).to_string()).await;
        assert_eq!((status, &said["replace"]), (409, &json!(true)), "{said}");
        assert!(entries("Rule changed").iter().any(|(d, ok)| d.contains("startActions: \"CreateLogEntry\" -> \"StartRecording\"") && !ok));
        // Made anew, the old one deleted, and the new one is not switched on: the answer and Activity say what exists now.
        let (status, said) = ask_json(at, "POST", &format!("/api/rules/{RULE1}/replace"), &me, &json!({ "rule": recording }).to_string()).await;
        assert_eq!((status, &said["made"]["id"], &said["made"]["now"]), (403, &json!(RULE_NEW), &json!("switched off, and the old rule is deleted")), "{said}");
        assert_eq!(entries("Rule deleted").first(), Some(&("Log the gate: replaced by the rule made anew".to_string(), true)));
        assert!(entries("Rule changed").iter().any(|(d, ok)| d.starts_with("Log it: switched on, as the rule it replaced (") && d.ends_with("; it stays switched off, and the old rule is deleted") && !ok), "{:?}", entries("Rule changed"));

        // A copy is made switched off; a delete is in Activity.
        writes.lock().unwrap().clear();
        let (status, copied) = ask(at, "POST", &format!("/api/rules/{RULE1}/copy"), &me, "{}").await;
        assert_eq!((status, &json_of(&copied)["name"]), (200, &json!("Log the gate (copy)")), "{copied}");
        assert_eq!(json_of(&writes.lock().unwrap()[1].1), json!({ "enabled": false }));
        assert_eq!(entries("Rule copied"), [("Log the gate → Log the gate (copy); created switched off".to_string(), true)]);
        assert_eq!(ask(at, "DELETE", &format!("/api/rules/{RULE1}"), &me, "").await.0, 200);
        assert_eq!(entries("Rule deleted").first(), Some(&("Log the gate".to_string(), true)));

        // A rule Milestone cannot read back is said loudly, remembered, and named where the rules cannot be read.
        let (status, said) = ask_json(at, "POST", "/api/rules", &me, &with(json!({ "name": "breaks", "stopRuleType": "None" }))).await;
        assert_eq!((status, &said["unreadable"][0]["id"]), (502, &json!(RULE_BAD)), "{said}");
        assert_eq!(entries("Rule unreadable at Milestone").len(), 1);
        assert!(crate::log::seen().iter().any(|l| l.contains("ERROR") && l.contains("rule unreadable at Milestone") && l.contains(RULE_BAD)));
        let (status, list) = ask_json(at, "GET", "/api/rules", &me, "").await;
        assert_eq!((status, &list["unreadable"][0]["name"]), (200, &json!("breaks")), "{list}");
        // While no rule can be read, a rule that is opened or about to be changed is not blamed: no entry, nothing remembered, only the rule known to be the cause is named.
        writes.lock().unwrap().clear();
        for (method, path, body) in [("GET", format!("/api/rules/{RULE1}"), String::new()), ("PUT", format!("/api/rules/{RULE1}"), json!({ "changes": { "name": "x" } }).to_string()), ("DELETE", format!("/api/rules/{RULE1}"), String::new()), ("POST", "/api/rules".into(), with(json!({ "stopRuleType": "None" })))] {
            let (status, said) = ask_json(at, method, &path, &me, &body).await;
            assert_eq!((status, said["error"].as_str(), &said["unreadable"]), (502, Some("Milestone cannot read its rules: one of them is stored in a shape it cannot read back."), &json!([{ "id": RULE_BAD, "name": "breaks" }])), "{method} {path}: {said}");
        }
        assert!(writes.lock().unwrap().is_empty(), "{:?}", writes.lock().unwrap());
        assert_eq!(entries("Rule unreadable at Milestone").len(), 1);
        assert!(!crate::log::seen().iter().any(|l| l.contains("rule unreadable at Milestone after a write") && l.contains(RULE1)));
        // Only a rule the service knows to be unreadable is removed through SOAP; it is forgotten once the rules can be read again.
        assert_eq!(ask(at, "POST", &format!("/api/rules/{RULE1}/remove-unreadable"), &me, "").await.0, 409);
        assert!(writes.lock().unwrap().is_empty(), "{:?}", writes.lock().unwrap());
        assert_eq!(ask(at, "POST", &format!("/api/rules/{RULE_BAD}/remove-unreadable"), &me, "").await.0, 200);
        assert_eq!(writes.lock().unwrap().len(), 3, "GetItem, the form, the removal");
        assert_eq!(entries("Unreadable rule removed"), [(format!("breaks ({RULE_BAD}); Milestone can read its rules again"), true)]);
        let (status, list) = ask_json(at, "GET", "/api/rules", &me, "").await;
        assert_eq!((status, list.get("unreadable"), list["items"].as_array().map(Vec::len)), (200, None, Some(1)), "{list}");
        assert!(crate::log::seen().iter().any(|l| l.contains("SOAP ConfigurationApi InvokeMethod status=200") && l.contains("wait_ms=")));

        // No look-ahead ever carried a stop.
        let looked = drafts.lock().unwrap().clone();
        assert!(!looked.is_empty() && looked.iter().all(|b| !b.contains("stopRuleType") && !b.contains("timerTime") && !b.contains("stopActions")), "{looked:?}");
    }

    #[tokio::test]
    async fn rules_are_exported_as_one_file_and_imported_switched_off_through_the_paths_of_the_other_routes() {
        let (milestone, writes, drafts) = rule_milestone();
        let (app, at) = served("rules-files", Some(&milestone), true).await;
        // A user of its own: other tests write rules as "tester" in the same minute.
        sign_in(&app, "tok-files", "filer", true, &milestone);
        let me = [("Cookie", "oxc_session=tok-files"), ("Content-Type", "application/json")];
        let entries = |action: &str| app.store.audit_page(action, 0, 50).0.into_iter().filter(|a| a.action == action).map(|a| (a.detail, a.success)).collect::<Vec<_>>();
        let json_of = |s: &str| serde_json::from_str::<Value>(s).unwrap_or(Value::Null);

        // The export is the stored rules as the list has them, in one file, and an entry in Activity.
        let (status, head, body) = ask_whole(at, "GET", &format!("/api/rules/export?ids={RULE1}"), &me, "").await;
        assert_eq!(status, 200, "{head}");
        assert!(header(&head, "content-disposition").is_some_and(|d| d.starts_with("attachment; filename=\"rules ") && d.ends_with(".json\"")), "{head}");
        let file: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!((&file["openxclient"], &file["version"], file["rules"].as_array().map(Vec::len)), (&json!("rules"), &json!(2), Some(1)), "{file}");
        assert_eq!((&file["rules"][0]["id"], file["rules"][0].get("relations")), (&json!(RULE1), None));
        assert_eq!(entries("Rules exported"), [("1 rule as JSON".to_string(), true)]);
        assert_eq!(ask(at, "GET", "/api/rules/export?ids=gate", &me, "").await, (400, "This is not the id of a rule".into()));
        assert!(writes.lock().unwrap().is_empty());

        // A file of another shape, or of too many rules, is refused whole.
        let stored = file["rules"][0].clone();
        let file_of = |rules: Vec<Value>| json!({ "openxclient": "rules", "version": 1, "rules": rules }).to_string();
        assert_eq!(ask(at, "POST", "/api/rules/import?look", &me, &json!({ "rules": [stored] }).to_string()).await, (400, "This is not a file of rules that OpenXClient exported.".into()));
        assert_eq!(ask(at, "POST", "/api/rules/import?look", &me, &json!({ "openxclient": "rules", "version": 3, "rules": [stored] }).to_string()).await.0, 400);
        assert_eq!(ask(at, "POST", "/api/rules/import", &me, &file_of(vec![stored.clone(); 201])).await, (400, "This file holds 201 rules: at most 200 are imported at once.".into()));

        // The look says what would become of each rule and writes nothing: the stored one changed replaces it, one without an id is
        // new, one Milestone would not take and one that names a time profile it does not have are refused.
        let mut changed = stored.clone();
        changed["start.CreateLogEntry.Text"] = json!("gate again");
        let mut new = stored.clone();
        for k in ["id", "relations", "lastModified"] {
            new.as_object_mut().unwrap().remove(k);
        }
        new["name"] = json!("Log it");
        new["password"] = json!("imported-secret-417");
        let mut empty = new.clone();
        empty["name"] = json!("Empty text");
        empty["start.CreateLogEntry.Text"] = json!(" ");
        let mut gone = new.clone();
        gone["name"] = json!("Office");
        gone["withinTimeProfile"] = json!(true);
        gone["withinTimeProfile.TimeProfile"] = json!({ "type": "timeProfiles", "id": PROFILE.replace("01", "02") });
        let four = file_of(vec![changed, new, empty, gone]);
        let (status, looked) = ask_json(at, "POST", "/api/rules/import?look", &me, &four).await;
        assert_eq!(status, 200, "{looked}");
        let outcomes = |said: &Value| said["rules"].as_array().unwrap().iter().map(|r| (r["name"].as_str().unwrap().to_string(), r["outcome"].as_str().unwrap().to_string())).collect::<Vec<_>>();
        assert_eq!(outcomes(&looked), [("Log the gate".into(), "replaces".into()), ("Log it".into(), "new".into()), ("Empty text".into(), "refused".into()), ("Office".into(), "refused".into())]);
        assert_eq!(looked["rules"][0]["was"], "Log the gate");
        assert_eq!(looked["rules"][3]["said"], "Milestone does not ask for the condition “Within a time profile” in this rule.", "{looked}");
        assert!(writes.lock().unwrap().is_empty(), "{:?}", writes.lock().unwrap());

        // The import writes them one after the other: the replaced rule switched off first, then written whole; the new one made
        // switched off; the refused ones not at all. Each is in Activity with "; imported".
        let (status, done) = ask_json(at, "POST", "/api/rules/import", &me, &four).await;
        assert_eq!(status, 200, "{done}");
        assert_eq!(outcomes(&done), [("Log the gate".into(), "changed".into()), ("Log it".into(), "created".into()), ("Empty text".into(), "refused".into()), ("Office".into(), "refused".into())]);
        let w = writes.lock().unwrap().drain(..).collect::<Vec<_>>();
        assert_eq!(w.iter().map(|(what, _)| what.as_str()).collect::<Vec<_>>(), [&format!("PATCH rules/{RULE1}"), &format!("PATCH rules/{RULE1}"), "POST rules", &format!("PATCH rules/{RULE_NEW}"), &format!("PATCH rules/{RULE_NEW}")]);
        assert_eq!(json_of(&w[0].1), json!({ "enabled": false }));
        assert_eq!((&json_of(&w[1].1)["start.CreateLogEntry.Text"], json_of(&w[1].1).get("enabled"), json_of(&w[1].1).get("id")), (&json!("gate again"), None, None));
        assert_eq!((&json_of(&w[2].1)["failoverActive"], &json_of(&w[2].1)["failoverInactive"]), (&json!(true), &json!(true)));
        assert_eq!(json_of(&w[3].1), json!({ "enabled": false }));
        assert!(w.iter().all(|(_, b)| !b.contains("imported-secret-417")));
        assert_eq!(entries("Rule changed"), [
            ("Log the gate: start.CreateLogEntry.Text: \"gate\" -> \"gate again\"; imported".to_string(), true),
            ("Log the gate: enabled: true -> false; imported".to_string(), true),
        ]);
        let created = entries("Rule created");
        assert!(created.contains(&("Log it; created switched off; imported".to_string(), true)), "{created:?}");
        assert!(created.iter().any(|(d, ok)| d.starts_with("Empty text; imported (") && !ok), "{created:?}");
        assert!(created.iter().any(|(d, ok)| d.starts_with("Office; imported (Milestone does not ask for the condition") && !ok), "{created:?}");
        assert!(!app.store.audit_page("", 0, 200).0.iter().any(|a| a.detail.contains("imported-secret-417")));
        assert!(!crate::log::seen().iter().any(|l| l.contains("imported-secret-417")));

        // A rule Milestone does not change in place is made anew, switched off, and the old one deleted.
        let mut recording = stored.clone();
        recording["startActions"] = json!("StartRecording");
        recording.as_object_mut().unwrap().remove("start.CreateLogEntry.Text");
        let (status, done) = ask_json(at, "POST", "/api/rules/import", &me, &file_of(vec![recording])).await;
        assert_eq!((status, &done["rules"][0]["outcome"], &done["rules"][0]["id"]), (200, &json!("made anew"), &json!(RULE_NEW)), "{done}");
        let w = writes.lock().unwrap().drain(..).map(|(what, _)| what).collect::<Vec<_>>();
        assert_eq!(w, [format!("PATCH rules/{RULE1}"), format!("PATCH rules/{RULE1}"), "POST rules".into(), format!("PATCH rules/{RULE_NEW}"), format!("PATCH rules/{RULE_NEW}"), format!("DELETE rules/{RULE1}")]);
        assert_eq!(entries("Rule made anew"), [(format!("Log the gate (was {RULE1}); created switched off; imported"), true)]);
        assert_eq!(entries("Rule deleted"), [("Log the gate: replaced by the rule made anew; imported".to_string(), true)]);

        // No look-ahead ever carried a stop.
        assert!(drafts.lock().unwrap().iter().all(|b| !b.contains("stopRuleType") && !b.contains("stopActions")));
    }

    #[tokio::test]
    async fn rules_of_another_system_are_imported_with_what_takes_the_place_of_what_this_system_lacks() {
        const CAM_OLD: &str = "cccccccc-0000-4000-8000-0000000000e7"; // named by the stored rule, deleted since
        const CAM_GONE: &str = "cccccccc-0000-4000-8000-0000000000f1"; // "yard" of the other system
        const CAM_GATE: &str = "cccccccc-0000-4000-8000-0000000000f2"; // "Gate" of the other system
        let on_devices = |cams: &[&str]| json!({ "startActions": "StartPluginOnDevices", "start.StartPluginOnDevices.PluginIds": PLUGIN_ON_DEVICES,
            "start.StartPluginOnDevices.DeviceIds": cams.iter().map(|c| json!({ "type": "cameras", "id": c })).collect::<Vec<_>>(), "start.CreateLogEntry.Text": null });
        let (milestone, writes, _drafts) = rule_milestone_with(on_devices(&[CAM_OLD, CAM_WEST]));
        let (app, at) = served("rules-map", Some(&milestone), true).await;
        sign_in(&app, "tok-map", "mapper", true, &milestone);
        let me = [("Cookie", "oxc_session=tok-map"), ("Content-Type", "application/json")];
        let entries = |action: &str| app.store.audit_page(action, 0, 50).0.into_iter().filter(|a| a.action == action).map(|a| (a.detail, a.success)).collect::<Vec<_>>();
        let json_of = |s: &str| serde_json::from_str::<Value>(s).unwrap_or(Value::Null);

        // The export names what the rules link to, but not what is gone.
        let (status, _, body) = ask_whole(at, "GET", "/api/rules/export", &me, "").await;
        assert_eq!(status, 200);
        let file: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!((&file["version"], &file["names"][CAM_WEST], file["names"].get(CAM_OLD)), (&json!(2), &json!({ "kind": "cameras", "name": "Gate west" }), None), "{file}");

        // A file of another system: its cameras are not here.
        let rule_of = |name: &str, cams: &[&str]| {
            let mut r = file["rules"][0].clone();
            r.as_object_mut().unwrap().remove("id");
            r["name"] = json!(name);
            for (k, v) in on_devices(cams).as_object().unwrap() {
                if v.is_null() { r.as_object_mut().unwrap().remove(k); } else { r[k.as_str()] = v.clone(); }
            }
            r
        };
        let yard = rule_of("Plug-in on the yard", &[CAM_GONE]);
        let gate = rule_of("Plug-in at the gate", &[CAM_GATE, CAM_WEST]);
        let mut kept = file["rules"][0].clone();
        kept["description"] = json!("kept");
        let mut client = rule_of("From the Management Client", &[CAM_WEST]);
        client["startEventGroup"] = json!("");
        let mut door = rule_of("Door", &[CAM_WEST]);
        door["startEventType"] = json!(EV2);
        let other = |rules: Vec<Value>, map: Value| json!({ "openxclient": "rules", "version": 2, "rules": rules, "map": map, "events": { EV2: "Door forced" },
            "names": { CAM_GONE: { "kind": "cameras", "name": "yard" }, CAM_GATE: { "kind": "cameras", "name": "Gate" } } }).to_string();

        // The look says what this system lacks, with the one camera of the same name, and writes nothing. A rule that replaces a
        // stored one keeps what that one names already; a rule without an event group and one of an event this system lacks are refused.
        let (status, looked) = ask_json(at, "POST", "/api/rules/import?look", &me, &other(vec![yard.clone(), gate.clone(), kept.clone(), client, door], json!({}))).await;
        assert_eq!(status, 200, "{looked}");
        let outcomes: Vec<&str> = looked["rules"].as_array().unwrap().iter().map(|r| r["outcome"].as_str().unwrap()).collect();
        assert_eq!(outcomes, ["needs", "needs", "replaces", "refused", "refused"], "{looked}");
        assert_eq!((&looked["rules"][0]["missing"], &looked["rules"][1]["missing"]), (&json!([CAM_GONE]), &json!([CAM_GATE])));
        assert_eq!(looked["rules"][3]["said"], "Milestone stores this rule without an event group and does not take it back in that form.");
        assert_eq!(looked["rules"][4]["said"], "This system has no event “Door forced”.");
        assert_eq!(looked["missing"], json!([
            { "id": CAM_GONE, "kind": "cameras", "what": "camera", "name": "yard", "said": "Milestone has no camera of this id: it was deleted, or you may not see it.", "rules": [0], "places": ["start.StartPluginOnDevices.DeviceIds"], "suggested": CAM_YARD, "suggestedName": "Yard" },
            { "id": CAM_GATE, "kind": "cameras", "what": "camera", "name": "Gate", "said": "Milestone has no camera of this id: it was deleted, or you may not see it.", "rules": [1], "places": ["start.StartPluginOnDevices.DeviceIds"], "suggested": null, "suggestedName": null },
        ]));
        assert!(writes.lock().unwrap().is_empty(), "{:?}", writes.lock().unwrap());

        // What takes the place of a camera must be a camera of this system.
        for wrong in [PROFILE, "cccccccc-0000-4000-8000-0000000000ff"] {
            let said = ask(at, "POST", "/api/rules/import", &me, &other(vec![yard.clone()], json!({ CAM_GONE: wrong }))).await;
            assert_eq!(said, (400, "What takes the place of the camera “yard” is not a camera of this system.".into()));
        }
        assert!(writes.lock().unwrap().is_empty(), "{:?}", writes.lock().unwrap());

        // Only the rules sent are written (the replacing one was not chosen and is not touched), with the cameras chosen; a rule
        // whose camera has nothing in its place is refused. Activity says what took the place of what.
        let (status, done) = ask_json(at, "POST", "/api/rules/import", &me, &other(vec![yard, gate.clone()], json!({ CAM_GONE: CAM_YARD }))).await;
        assert_eq!(status, 200, "{done}");
        assert_eq!((&done["rules"][0]["outcome"], &done["rules"][1]["outcome"], &done["rules"][1]["said"]), (&json!("created"), &json!("refused"), &json!("Nothing of this system was chosen for the camera “Gate”.")), "{done}");
        let w = writes.lock().unwrap().drain(..).collect::<Vec<_>>();
        assert_eq!(w.iter().map(|(what, _)| what.as_str()).collect::<Vec<_>>(), ["POST rules", &format!("PATCH rules/{RULE_NEW}"), &format!("PATCH rules/{RULE_NEW}")]);
        assert_eq!(json_of(&w[0].1)["start.StartPluginOnDevices.DeviceIds"], json!([{ "type": "cameras", "id": CAM_YARD }]));
        let created = entries("Rule created");
        assert!(created.contains(&("Plug-in on the yard; created switched off; imported, yard → Yard".to_string(), true)), "{created:?}");
        assert!(created.contains(&("Plug-in at the gate; imported (Nothing of this system was chosen for the camera “Gate”)".to_string(), false)), "{created:?}");

        // A rule that replaces a stored one keeps the camera the stored one names, which Milestone no longer has.
        let (status, done) = ask_json(at, "POST", "/api/rules/import", &me, &other(vec![gate, kept], json!({ CAM_GATE: CAM_WEST }))).await;
        assert_eq!((status, &done["rules"][0]["outcome"], &done["rules"][1]["outcome"]), (200, &json!("created"), &json!("changed")), "{done}");
        let w = writes.lock().unwrap().drain(..).collect::<Vec<_>>();
        assert_eq!(json_of(&w[0].1)["start.StartPluginOnDevices.DeviceIds"], json!([{ "type": "cameras", "id": CAM_WEST }, { "type": "cameras", "id": CAM_WEST }]));
        let last = json_of(&w.last().unwrap().1);
        assert_eq!((&last["description"], &last["start.StartPluginOnDevices.DeviceIds"][0]["id"]), (&json!("kept"), &json!(CAM_OLD)), "{w:?}");
        assert!(entries("Rule created").iter().any(|(d, ok)| d == "Plug-in at the gate; created switched off; imported, Gate → Gate west" && *ok));
    }

    #[tokio::test]
    async fn exports_looks_and_imports_of_rules_are_limited_per_user_and_minute() {
        let (milestone, writes, _drafts) = rule_milestone();
        let (app, at) = served("rules-files-limits", Some(&milestone), true).await;
        sign_in(&app, "tok-file-limits", "filelimits", true, &milestone);
        let me = [("Cookie", "oxc_session=tok-file-limits"), ("Content-Type", "application/json")];
        let file = json!({ "openxclient": "rules", "version": 1, "rules": [{ "name": "Nothing to start" }] }).to_string();
        for _ in 0..3 {
            assert_eq!(ask(at, "GET", "/api/rules/export", &me, "").await.0, 200);
            assert_eq!(ask(at, "POST", "/api/rules/import?look", &me, &file).await.0, 200);
        }
        assert_eq!(ask(at, "POST", "/api/rules/import", &me, &file).await, (429, "Too many requests of this kind. Wait a moment".into()));
        assert_eq!(ask(at, "GET", "/api/rules/export", &me, "").await.0, 429);
        assert!(writes.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn the_lists_of_the_rule_pickers_are_limited_per_user_and_minute() {
        let (milestone, _writes, _drafts) = rule_milestone();
        let (_app, at) = served("rules-limits", Some(&milestone), true).await;
        let me = [("Cookie", "oxc_session=tok")];
        for _ in 0..120 {
            assert_eq!(ask(at, "GET", "/api/rules/things/externals", &me, "").await.0, 200);
        }
        assert_eq!(ask(at, "GET", "/api/rules/things/externals", &me, "").await, (429, "Too many requests of this kind. Wait a moment".into()));
    }

    #[tokio::test]
    async fn the_lists_of_rules_and_alarm_definitions_are_limited_per_user_and_minute() {
        let (milestone, _asked) = counting_milestone(|_, _, _| (200, json!({ "array": [] }).to_string()));
        let (app, at) = served("rules-list-limits", Some(&milestone), true).await;
        sign_in(&app, "tok-list-limits", "listlimits", true, &milestone);
        let me = [("Cookie", "oxc_session=tok-list-limits")];
        for path in ["/api/rules", "/api/alarmdefs"] {
            for _ in 0..60 {
                assert_eq!(ask(at, "GET", path, &me, "").await.0, 200, "{path}");
            }
            assert_eq!(ask(at, "GET", path, &me, "").await, (429, "Too many requests of this kind. Wait a moment".into()), "{path}");
        }
    }

    #[tokio::test]
    async fn rule_and_alarm_definition_writes_are_limited_per_user_and_minute() {
        let (milestone, _writes, _drafts) = rule_milestone();
        let (app, at) = served("rules-write-limits", Some(&milestone), true).await;
        // A user of its own: other tests write rules as "tester" in the same minute.
        sign_in(&app, "tok-limits", "limits", true, &milestone);
        let me = [("Cookie", "oxc_session=tok-limits"), ("Content-Type", "application/json")];
        for (path, kind) in [("/api/rules", "rule"), ("/api/alarmdefs", "alarm definition")] {
            for _ in 0..30 {
                assert_eq!(ask(at, "POST", path, &me, "{}").await, (400, "The values are missing".into()), "{kind}");
            }
            assert_eq!(ask(at, "POST", path, &me, "{}").await, (429, "Too many requests of this kind. Wait a moment".into()), "{kind}");
        }
        // Changes, copies and new ones of a kind share the count.
        assert_eq!(ask(at, "PUT", &format!("/api/rules/{RULE1}"), &me, "{}").await.0, 429);
        assert_eq!(ask(at, "POST", &format!("/api/alarmdefs/{RULE1}/copy"), &me, "{}").await.0, 429);
    }

    #[tokio::test]
    async fn a_rule_stored_with_an_event_milestone_does_not_offer_is_handed_over_whole_with_what_names_it() {
        const KNOWN: &str = "6eb95dd6-7ccc-4bce-99f8-af0d0b582d77";
        const LOST: &str = "7c36d32e-8313-434e-822a-f95f5f142d5b";
        const SOURCE: &str = "e8bd6cee-1119-4296-ba91-e3803e2c591e";
        let looked_up = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counted = looked_up.clone();
        let milestone = stand_in(move |head, _| {
            let line = head.lines().next().unwrap_or("").to_string();
            if line.contains("/eventTypes/") {
                counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            }
            if line.contains("/connect/token") {
                return (200, TOKEN.into());
            }
            let path = line.split(' ').nth(1).unwrap_or("").trim_start_matches("/api/rest/v1/").to_string();
            // As read on 2026 R2 of a rule made in the Management Client ("10 sec record"), with a stop event added.
            let rule = json!({ "id": RULE1, "name": "10 sec record", "enabled": true, "startRuleType": "Event", "startEventGroup": "", "startEventType": LOST,
                "startEventSources": [{ "type": "unknown", "id": SOURCE }], "stopRuleType": "Timer", "timerTime": 10, "stopEventGroup": "", "stopEventType": KNOWN,
                "startActions": "StartRecording;SetBookmark", "start.StartRecording.Delay": 0, "start.SetBookmark.Header": "This is a bookmark",
                "stopActions": "StopRecording", "stop.StopRecording.Delay": 0, "relations": { "self": { "type": "rules", "id": RULE1 } } });
            match path.as_str() {
                p if p.starts_with("rules/") => (200, json!({ "data": rule, "definitions": { "startEventType": { "canSet": true, "valueType": "enum", "options": [] } } }).to_string()),
                p if p == format!("eventTypes/{KNOWN}") => (200, json!({ "data": { "id": KNOWN, "displayName": "Motion Started", "name": "MotionStarted" } }).to_string()),
                p if p.starts_with("eventTypes/") => (404, json!({ "error": { "httpCode": 404, "details": [{ "errorText": "Path not found" }] } }).to_string()),
                "sites" => (200, json!({ "array": [{ "name": "stand-in", "version": "26.2" }] }).to_string()),
                _ => (200, json!({ "array": [] }).to_string()),
            }
        });
        let (_app, at) = served("rules-unknown", Some(&milestone), true).await;
        let (status, one) = ask_json(at, "GET", &format!("/api/rules/{RULE1}"), &[("Cookie", "oxc_session=tok")], "").await;
        assert_eq!(status, 200, "{one}");
        let item = &one["item"];
        assert_eq!((&item["stopRuleType"], &item["timerTime"], &item["stopActions"], &item["stop.StopRecording.Delay"], &item["startActions"]), (&json!("Timer"), &json!(10), &json!("StopRecording"), &json!(0), &json!("StartRecording;SetBookmark")), "{one}");
        assert!(item.get("relations").is_none(), "{one}");
        assert_eq!(one["events"], json!({ (LOST): "Unknown event", (KNOWN): "Motion Started" }));
        assert_eq!(one["names"][SOURCE], json!("Unknown source"));
        assert_eq!(looked_up.load(std::sync::atomic::Ordering::SeqCst), 2);
        // Opened again: the names (and that one is not known) are kept, Milestone is not asked again.
        let (_, again) = ask_json(at, "GET", &format!("/api/rules/{RULE1}"), &[("Cookie", "oxc_session=tok")], "").await;
        assert_eq!(again["events"], one["events"]);
        assert_eq!(looked_up.load(std::sync::atomic::Ordering::SeqCst), 2);
        // A 404 there means "not known": detail in the log, never a warning.
        assert!(!crate::log::seen().iter().any(|l| l.contains(&format!("eventTypes/{LOST}")) && (l.contains(" WARN ") || l.contains(" ERROR "))));
    }

    /// A stand-in that answers paths by `answer` and counts how often each method and path was asked.
    fn counting_milestone(answer: impl Fn(&str, &str, &str) -> (u16, String) + Send + Sync + 'static) -> (String, Arc<Mutex<HashMap<String, usize>>>) {
        let asked = Arc::new(Mutex::new(HashMap::new()));
        let counted = asked.clone();
        let base = stand_in(move |head, body| {
            let line = head.lines().next().unwrap_or("").to_string();
            if line.contains("/connect/token") {
                return (200, TOKEN.into());
            }
            let method = line.split(' ').next().unwrap_or("").to_string();
            let path = line.split(' ').nth(1).unwrap_or("").trim_start_matches("/api/rest/v1/").to_string();
            *counted.lock().unwrap().entry(format!("{method} {path}")).or_insert(0) += 1;
            if path == "sites" {
                return (200, json!({ "array": [{ "name": "stand-in", "version": "26.2" }] }).to_string());
            }
            answer(&method, &path, body)
        });
        (base, asked)
    }

    #[tokio::test]
    async fn a_picker_list_says_which_things_are_switched_off_in_milestone() {
        let (milestone, _asked) = counting_milestone(|_, path, _| match path {
            "cameras?disabled" => (200, json!({ "array": [{ "id": "cccccccc-0000-4000-8000-0000000000d1", "name": "Gate", "enabled": true }, { "id": "cccccccc-0000-4000-8000-0000000000d2", "name": "Yard", "enabled": false }] }).to_string()),
            _ => (404, json!({ "error": { "httpCode": 404, "details": [{ "errorText": "Path not found" }] } }).to_string()),
        });
        let (app, at) = served("rules-things-off", Some(&milestone), true).await;
        // A user of its own: the limit of the picker lists counts per user, and another test fills it for "tester".
        sign_in(&app, "tok-off", "tester-off", true, &milestone);
        let me = [("Cookie", "oxc_session=tok-off")];
        let (status, list) = ask_json(at, "GET", "/api/rules/things/cameras", &me, "").await;
        assert_eq!(status, 200, "{list}");
        let off: Vec<_> = list["items"].as_array().unwrap().iter().map(|x| (x["name"].as_str().unwrap().to_string(), x["off"].as_bool().unwrap())).collect();
        assert_eq!(off, vec![("Gate".to_string(), false), ("Yard".to_string(), true)]);
    }

    #[tokio::test]
    async fn layouts_archives_and_matrix_recipients_are_listed_for_the_picker_and_named_in_a_rule() {
        const SERVER: &str = "cccccccc-0000-4000-8000-0000000000a1";
        const LAYOUT: &str = "cccccccc-0000-4000-8000-0000000000a2";
        const ARCHIVE: &str = "cccccccc-0000-4000-8000-0000000000a3";
        const GONE: &str = "cccccccc-0000-4000-8000-0000000000a4";
        const MONITOR: &str = "cccccccc-0000-4000-8000-0000000000a5";
        const STORE1: &str = "cccccccc-0000-4000-8000-0000000000a6";
        const STORE2: &str = "cccccccc-0000-4000-8000-0000000000a7";
        let (milestone, _asked) = counting_milestone(|_, path, _| match path {
            p if p == format!("monitors/{MONITOR}") => (200, json!({ "data": { "id": MONITOR, "name": "Left screen" } }).to_string()),
            // As 2026 R2 answers: layouts and archives are listed only under their group, server and storage.
            "layoutGroups?includeChildren=layouts(id,name)" => (200, json!({ "array": [{ "id": "g1", "name": "16:9", "layouts": [{ "id": LAYOUT, "name": "2 x 2" }] }, { "id": "g2", "name": "4:3" }] }).to_string()),
            "recordingServers" => (200, json!({ "array": [{ "id": SERVER, "name": "Recorder A" }] }).to_string()),
            // The list of storages leaves their archives out, also with `includeChildren=archiveStorages`; each storage names its own.
            p if p.starts_with(&format!("recordingServers/{SERVER}/storages")) => (200, json!({ "array": [{ "id": STORE1, "name": "Local default" }, { "id": STORE2, "name": "Fast" }] }).to_string()),
            p if p == format!("storages/{STORE1}/archiveStorages") => (200, json!({ "array": [] }).to_string()),
            p if p == format!("storages/{STORE2}/archiveStorages") => (200, json!({ "array": [{ "id": ARCHIVE, "name": "Long term" }] }).to_string()),
            "matrix" => (200, json!({ "array": [{ "id": "m1", "name": "Front desk", "address": "192.0.2.7" }] }).to_string()),
            "rules?disabled" => (200, json!({ "array": [{ "id": "bbbbbbbb-0000-4000-8000-0000000000f1", "name": "Wall", "enabled": false, "startRuleType": "TimeInterval", "startActions": "VideoWallSetToCameras;ActivateArchiving",
                "start.VideoWallSetToCameras.LayoutId": { "type": "layouts", "id": LAYOUT }, "start.VideoWallSetToCameras.MonitorId": { "type": "monitors", "id": MONITOR }, "start.ActivateArchiving.ArchiveIds": [{ "type": "archiveStorages", "id": ARCHIVE }, { "type": "archiveStorages", "id": GONE }] }] }).to_string()),
            "eventTypes" => (200, json!({ "array": [] }).to_string()),
            _ => (404, json!({ "error": { "httpCode": 404, "details": [{ "errorText": "Path not found" }] } }).to_string()),
        });
        let (app, at) = served("rules-nested", Some(&milestone), true).await;
        sign_in(&app, "tok-nested", "tester-nested", true, &milestone);
        let me = [("Cookie", "oxc_session=tok-nested")];
        let items = |list: &Value| list["items"].as_array().unwrap().iter().map(|x| format!("{} | {} | {}", x["id"].as_str().unwrap(), x["name"].as_str().unwrap(), x["sub"].as_str().unwrap())).collect::<Vec<_>>();
        let (status, list) = ask_json(at, "GET", "/api/rules/things/layouts", &me, "").await;
        assert_eq!((status, items(&list)), (200, vec![format!("{LAYOUT} | 2 x 2 | 16:9")]), "{list}");
        let (status, list) = ask_json(at, "GET", "/api/rules/things/archiveStorages", &me, "").await;
        assert_eq!((status, items(&list)), (200, vec![format!("{ARCHIVE} | Long term | Recorder A › Fast")]), "{list}");
        let (status, list) = ask_json(at, "GET", "/api/rules/things/matrix", &me, "").await;
        assert_eq!((status, items(&list)), (200, vec!["m1 | Front desk | 192.0.2.7".to_string()]), "{list}");
        let (status, list) = ask_json(at, "GET", "/api/rules", &me, "").await;
        assert_eq!(status, 200, "{list}");
        assert_eq!((&list["names"][LAYOUT], &list["names"][ARCHIVE], &list["names"][GONE], &list["names"][MONITOR]), (&json!("2 x 2"), &json!("Long term"), &json!("Unknown archive"), &json!("Left screen")), "{list}");
        assert_eq!(list["why"][GONE], json!("Milestone has no archive of this id: it was deleted, or you may not see it."));
    }

    #[tokio::test]
    async fn the_list_of_rules_hands_over_every_rule_whole_with_names_read_once_for_all_rules() {
        const KNOWN: &str = "6eb95dd6-7ccc-4bce-99f8-af0d0b582d77";
        const LOST: &str = "7c36d32e-8313-434e-822a-f95f5f142d5b";
        const NOWHERE: &str = "d1c2e3f4-a5b6-4789-90ab-cdef01234568";
        const ALL_CAMERAS: &str = "0e1b0ad3-f67c-4d5f-b792-4bd6c3cf52f8";
        const CAM: &str = "cccccccc-0000-4000-8000-0000000000c1";
        const GROUP: &str = "cccccccc-0000-4000-8000-0000000000c2";
        const PROFILE: &str = "cccccccc-0000-4000-8000-0000000000c3";
        let (milestone, asked) = counting_milestone(|_, path, _| {
            // As read on 2026 R2: a rule of the Management Client with an event `eventTypes` does not list and its source as `unknown`,
            // one of them naming the id of "All cameras" so; the default rules name that id as a camera group.
            let rules = json!([
                { "id": RULE1, "name": "Cert 15 Days", "enabled": true, "startRuleType": "Event", "startEventGroup": "", "startEventType": LOST, "startEventSources": [{ "type": "unknown", "id": NOWHERE }],
                  "stopRuleType": "None", "always": false, "withinTimeProfile": true, "withinTimeProfile.TimeProfile": { "type": "timeProfiles", "id": PROFILE }, "startActions": "StartRecording",
                  "start.StartRecording.DeviceIds": [{ "type": "cameras", "id": CAM }], "relations": { "self": { "type": "rules", "id": RULE1 } } },
                { "id": "bbbbbbbb-0000-4000-8000-000000000002", "name": "Record on motion", "enabled": false, "startRuleType": "Event", "startEventGroup": "DevicePredefined", "startEventType": KNOWN,
                  "startEventSources": [{ "type": "cameraGroups", "id": ALL_CAMERAS }, { "type": "cameraGroups", "id": GROUP }], "stopRuleType": "Timer", "timerTime": 30, "startActions": "StartRecording;MIPAction:aaaaaaaa-0000-4000-8000-000000000001",
                  "start.MIPAction:aaaaaaaa-0000-4000-8000-000000000001.Password": "pw-of-a-rule-list-7Qx", "start.StartRecording.DeviceIds": [{ "type": "cameras", "id": CAM }], "stopActions": "StopRecording" },
                { "id": "bbbbbbbb-0000-4000-8000-000000000003", "name": "Device Cert all", "enabled": true, "startRuleType": "Event", "startEventGroup": "", "startEventType": LOST,
                  "startEventSources": [{ "type": "unknown", "id": ALL_CAMERAS }], "stopRuleType": "None", "startActions": "CreateLogEntry", "start.CreateLogEntry.Text": "x" },
                { "id": "bbbbbbbb-0000-4000-8000-000000000004", "name": "Every morning", "enabled": true, "startRuleType": "RecurringTime", "schedule.Frequency": "Daily", "startActions": "CreateLogEntry" },
            ]);
            match path {
                "rules?disabled" => (200, json!({ "array": rules }).to_string()),
                p if p.starts_with("rules/") => (200, json!({ "data": rules[1], "definitions": { "startEventType": { "canSet": true, "valueType": "enum", "options": [] } } }).to_string()),
                "eventTypes" => (200, json!({ "array": [{ "id": KNOWN.to_uppercase(), "displayName": "Motion Started", "name": "MotionStarted" }] }).to_string()),
                "cameras?disabled" => (200, json!({ "array": [{ "id": CAM, "name": "Gate camera" }] }).to_string()),
                "cameraGroups?includeChildren=cameraGroups" => (200, json!({ "array": [{ "id": GROUP, "name": "Gates", "cameraGroups": [] }] }).to_string()),
                "timeProfiles" => (200, json!({ "array": [{ "id": PROFILE, "name": "Office hours" }] }).to_string()),
                _ => (404, json!({ "error": { "httpCode": 404, "details": [{ "errorText": "Path not found" }] } }).to_string()),
            }
        });
        let (_app, at) = served("rules-list", Some(&milestone), true).await;
        let me = [("Cookie", "oxc_session=tok")];
        let (status, list) = ask_json(at, "GET", "/api/rules", &me, "").await;
        assert_eq!(status, 200, "{list}");
        // Each rule whole, as stored, without its relations and without a key named like a secret.
        let items = list["items"].as_array().unwrap();
        assert_eq!(items.len(), 4);
        assert_eq!((&items[0]["withinTimeProfile.TimeProfile"]["id"], &items[0]["start.StartRecording.DeviceIds"][0]["id"], &items[1]["timerTime"], &items[1]["stopActions"], &items[3]["schedule.Frequency"]),
            (&json!(PROFILE), &json!(CAM), &json!(30), &json!("StopRecording"), &json!("Daily")), "{list}");
        assert!(items.iter().all(|x| x.get("relations").is_none()), "{list}");
        assert!(!list.to_string().contains("pw-of-a-rule-list-7Qx") && !list.to_string().contains(".Password"), "{list}");
        // What the rules name, and their events; an event `eventTypes` does not list is "Unknown event", an `unknown` source "Unknown source",
        // unless the id is one of Milestone's own ("All cameras"), whichever type a rule names it with.
        assert_eq!((&list["names"][CAM], &list["names"][GROUP], &list["names"][PROFILE], &list["names"][NOWHERE]), (&json!("Gate camera"), &json!("Gates"), &json!("Office hours"), &json!("Unknown source")), "{list}");
        assert_eq!(list["names"][ALL_CAMERAS], json!("All cameras"), "{list}");
        assert_eq!(list["events"], json!({ (LOST): "Unknown event", (KNOWN): "Motion Started" }));
        // One reading of each kind for all rules, one of the event types, none per rule.
        let counts = asked.lock().unwrap().clone();
        for (path, n) in [("GET rules?disabled", 1), ("GET cameras?disabled", 1), ("GET cameraGroups?includeChildren=cameraGroups", 1), ("GET timeProfiles", 1), ("GET eventTypes", 1)] {
            assert_eq!(counts.get(path), Some(&n), "{path}: {counts:?}");
        }
        assert!(!counts.keys().any(|k| k.starts_with("GET eventTypes/") || k.starts_with("GET rules/")), "{counts:?}");
        // Read again: the event types are kept.
        let (_, again) = ask_json(at, "GET", "/api/rules", &me, "").await;
        assert_eq!(again["events"], list["events"]);
        let counts = asked.lock().unwrap().clone();
        assert_eq!((counts.get("GET rules?disabled"), counts.get("GET eventTypes")), (Some(&2), Some(&1)), "{counts:?}");
        // The kept reading names the event of a rule that is opened, too: no reading of that event by itself.
        let (status, one) = ask_json(at, "GET", "/api/rules/bbbbbbbb-0000-4000-8000-000000000002", &me, "").await;
        assert_eq!((status, &one["events"][KNOWN]), (200, &json!("Motion Started")), "{one}");
        assert!(!asked.lock().unwrap().keys().any(|k| k.starts_with("GET eventTypes/")));
    }

    #[tokio::test]
    async fn plug_in_items_and_kinds_are_named_and_what_milestone_cannot_name_says_why() {
        const LOST: &str = "d1c2e3f4-a5b6-4789-90ab-cdef01234570";
        const KIND: &str = "d1c2e3f4-a5b6-4789-90ab-cdef01234568";
        const ITEM: &str = "cccccccc-0000-4000-8000-0000000000e1";
        const GONE_ITEM: &str = "cccccccc-0000-4000-8000-0000000000e2";
        const GONE_CAM: &str = "cccccccc-0000-4000-8000-0000000000e3";
        const CAM: &str = "cccccccc-0000-4000-8000-0000000000e4";
        const COMMEND: &str = "cccccccc-0000-4000-8000-0000000000e5";
        let (milestone, asked) = counting_milestone(|_, path, _| {
            // As read on 2026 R2: a rule of a plug-in ("Certificate Watchdog") whose event `eventTypes` does not list and whose source
            // is the plug-in's kind as `unknown`; a plug-in action naming an item as `mipItems`, one of them gone; a camera gone.
            let rules = json!([
                { "id": RULE1, "name": "Cert 15 Days", "enabled": true, "startRuleType": "Event", "startEventGroup": "", "startEventType": LOST, "startEventSources": [{ "type": "unknown", "id": KIND }],
                  "stopRuleType": "None", "startActions": "CreateLogEntry", "start.CreateLogEntry.Text": "x" },
                { "id": "bbbbbbbb-0000-4000-8000-000000000012", "name": "New Rule 001", "enabled": true, "startRuleType": "Event", "startEventGroup": "UserDefinedEvents", "startEventType": "6eb95dd6-7ccc-4bce-99f8-af0d0b582d77",
                  "startEventSources": [{ "type": "mipKinds", "id": COMMEND }], "stopRuleType": "None", "startActions": "MIPAction:aaaaaaaa-0000-4000-8000-000000000001;StartRecording",
                  "start.MIPAction:aaaaaaaa-0000-4000-8000-000000000001.Items": [{ "type": "mipItems", "id": ITEM.to_uppercase() }, { "type": "mipItems", "id": GONE_ITEM }],
                  "start.StartRecording.DeviceIds": [{ "type": "cameras", "id": CAM }, { "type": "cameras", "id": GONE_CAM }, { "type": "cameras", "id": "00000000-0000-0000-0000-000000000000" }] },
            ]);
            match path {
                "rules?disabled" => (200, json!({ "array": rules }).to_string()),
                p if p.starts_with("rules/") => (200, json!({ "data": rules[0], "definitions": { "startEventType": { "canSet": true, "valueType": "enum", "options": [] } } }).to_string()),
                "eventTypes" => (200, json!({ "array": [{ "id": "6eb95dd6-7ccc-4bce-99f8-af0d0b582d77", "displayName": "Motion Started" }] }).to_string()),
                p if p.starts_with("eventTypes/") => (404, json!({ "error": { "httpCode": 404, "details": [{ "errorText": "Path not found" }] } }).to_string()),
                "cameras?disabled" => (200, json!({ "array": [{ "id": CAM, "name": "Gate camera" }] }).to_string()),
                "mipItems?disabled" => (200, json!({ "array": [{ "Id": ITEM, "Name": "Relay 1", "displayName": "Relay 1", "Payload": "secret-ish", "FQID": { "Kind": COMMEND.to_uppercase() } }] }).to_string()),
                "mipKinds" => (200, json!({ "array": [{ "id": KIND, "name": "Certificate Watchdog", "displayName": "Certificate Watchdog", "pluginName": "Certificate Watchdog" },
                    { "id": COMMEND, "name": "Subscriber", "displayName": "Subscriber", "pluginName": "Commend" }] }).to_string()),
                _ => (404, json!({ "error": { "httpCode": 404, "details": [{ "errorText": "Path not found" }] } }).to_string()),
            }
        });
        let (app, at) = served("rules-plugins", Some(&milestone), true).await;
        sign_in(&app, "tok-plugins", "plugins", true, &milestone);
        let me = [("Cookie", "oxc_session=tok-plugins")];
        let (status, list) = ask_json(at, "GET", "/api/rules", &me, "").await;
        assert_eq!(status, 200, "{list}");
        let names = &list["names"];
        assert_eq!((&names[KIND], &names[ITEM], &names[COMMEND], &names[CAM]), (&json!("Certificate Watchdog"), &json!("Relay 1"), &json!("Subscriber (Commend)"), &json!("Gate camera")), "{list}");
        assert_eq!((&names[GONE_ITEM], &names[GONE_CAM]), (&json!("Unknown item"), &json!("Unknown camera")), "{list}");
        // The built-in "device of the event" is the page's to name; nothing is said of it.
        assert!(names.get("00000000-0000-0000-0000-000000000000").is_none() && list["why"].get("00000000-0000-0000-0000-000000000000").is_none(), "{list}");
        assert_eq!(list["why"][GONE_ITEM], json!("Milestone has nothing of this id: it was deleted, or you may not see it."));
        assert_eq!(list["why"][GONE_CAM], json!("Milestone has no camera of this id: it was deleted, or you may not see it."));
        assert_eq!(list["events"][LOST], json!("Unknown event"));
        assert_eq!(list["why"][LOST], json!("Milestone does not list the events of the plug-in “Certificate Watchdog”, so it cannot name this one."));
        assert!(!list.to_string().contains("secret-ish"), "{list}");
        // One rule says the same.
        let (_, one) = ask_json(at, "GET", &format!("/api/rules/{RULE1}"), &me, "").await;
        assert_eq!((&one["names"][KIND], &one["events"][LOST], &one["why"][LOST]), (&names[KIND], &json!("Unknown event"), &list["why"][LOST]), "{one}");
        // The plug-in items and kinds are read once and kept; a configuration change Milestone announces forgets them at once.
        let reads = |p: &str| asked.lock().unwrap().get(p).copied().unwrap_or(0);
        assert_eq!((reads("GET mipItems?disabled"), reads("GET mipKinds"), reads("GET eventTypes")), (1, 1, 1));
        let base = app.conn.client().unwrap().base().to_string();
        assert!(crate::api::keeps_anything(&base));
        crate::changes::forget(&app.conn, &base);
        assert!(!crate::api::keeps_anything(&base));
        let _ = ask_json(at, "GET", "/api/rules", &me, "").await;
        assert_eq!((reads("GET mipItems?disabled"), reads("GET mipKinds"), reads("GET eventTypes")), (2, 2, 2));
        // The picker lists plug-in items under their plug-in and kind.
        let (status, things) = ask_json(at, "GET", "/api/rules/things/mipItems", &me, "").await;
        assert_eq!((status, &things["items"][0]["name"], &things["items"][0]["sub"]), (200, &json!("Relay 1"), &json!("Commend › Subscriber")), "{things}");
    }

    #[tokio::test]
    async fn the_list_of_alarm_definitions_hands_over_each_whole_in_real_kinds_with_names_read_once_for_all() {
        const GROUP_EXT: &str = "5946b6fa-44d9-4f4c-82bb-46a17b924265";
        const GROUP_DEV: &str = "1eacbcad-d566-4375-834b-cfbe3d937caa";
        const TYPE_EXT: &str = "0fcb1955-0e80-4fd4-a78a-db47ee89700c";
        const TYPE_DEV: &str = "6eb95dd6-7ccc-4bce-99f8-af0d0b582d77";
        const TYPE_GONE: &str = "6eb95dd6-7ccc-4bce-99f8-af0d0b5800ff";
        const EVENT: &str = "eeeeeeee-0000-4000-8000-0000000000e1";
        const CAM: &str = "cccccccc-0000-4000-8000-0000000000c1";
        const PROFILE: &str = "cccccccc-0000-4000-8000-0000000000c3";
        const HIGH: &str = "8188ff24-b5da-4c19-9ebf-c1d8fc2caa75";
        const MEDIUM: &str = "9ad9338b-22ba-4f2e-bf62-e6948ae99bbf";
        const ZERO: &str = "00000000-0000-0000-0000-000000000000";
        let looked = Arc::new(Mutex::new(vec![]));
        let drafts = looked.clone();
        let (milestone, asked) = counting_milestone(move |method, path, body| {
            let def = |id: &str, name: &str, group: &str, kind: &str, sources: Value, priority: &str, profile: &str| json!({ "id": id, "name": name, "enabled": true, "eventTypeGroup": group, "eventType": kind,
                "sourceList": sources, "enableRule": if profile == ZERO { "0" } else { "1" }, "timeProfile": { "type": "timeProfiles", "id": profile }, "enableEventList": [], "disableEventList": [],
                "managementTimeoutTime": "00:01:00", "managementTimeoutEventList": [], "relatedCameraList": [{ "type": "cameras", "id": CAM }], "mapType": "0", "relatedMap": "", "owner": "",
                "priority": priority, "category": ZERO, "triggerEventlist": [], "autoClose": false, "assignableToAdmins": true, "requireReasonOnClose": true, "requireCommentOnClose": false,
                "smtpPassword": "pw-of-an-alarm-definition-list-3Kd", "relations": { "self": { "type": "alarmDefinitions", "id": id } } });
            let missing = |defs: Value| (400, json!({ "error": { "httpCode": 400, "details": [{ "errorText": "Bad request: parameters missing" }] }, "params": {}, "definitions": defs }).to_string());
            match (method, path) {
                // As read on 2026 R2: the source of an external event comes back as `mipItems`.
                ("GET", "alarmDefinitions?disabled") => (200, json!({ "array": [
                    def("dddddddd-0000-4000-8000-0000000000d1", "Gate alarm", GROUP_EXT, TYPE_EXT, json!([{ "type": "mipItems", "id": EVENT }]), HIGH, ZERO),
                    def("dddddddd-0000-4000-8000-0000000000d2", "Motion alarm", GROUP_DEV, TYPE_DEV, json!([{ "type": "cameras", "id": CAM }]), MEDIUM, PROFILE),
                    def("dddddddd-0000-4000-8000-0000000000d3", "Old alarm", GROUP_DEV, TYPE_GONE, json!([{ "type": "cameras" }]), MEDIUM, ZERO),
                ] }).to_string()),
                ("GET", "userDefinedEvents") => (200, json!({ "array": [{ "id": EVENT, "name": "Gate open" }] }).to_string()),
                ("GET", "cameras?disabled") => (200, json!({ "array": [{ "id": CAM, "name": "Gate camera" }] }).to_string()),
                ("GET", "timeProfiles") => (200, json!({ "array": [{ "id": PROFILE, "name": "Office hours" }] }).to_string()),
                ("GET", "eventTypes") => (200, json!({ "array": [{ "id": TYPE_DEV, "displayName": "Motion Started" }] }).to_string()),
                ("GET", "alarmPriorities") => (200, json!({ "array": [{ "id": HIGH, "level": 1, "name": "High" }, { "id": MEDIUM, "level": 2, "name": "Medium" }] }).to_string()),
                ("POST", "alarmDefinitions?definitions") => {
                    drafts.lock().unwrap().push(body.to_string());
                    if body.contains(GROUP_EXT) {
                        missing(json!({ "eventType": { "canSet": true, "valueType": "enum", "options": [{ "value": TYPE_EXT, "displayName": "External Event" }] } }))
                    } else if body.contains(GROUP_DEV) {
                        missing(json!({ "eventType": { "canSet": true, "valueType": "enum", "options": [{ "value": TYPE_DEV, "displayName": "Motion Started" }] } }))
                    } else {
                        missing(json!({ "eventTypeGroup": { "canSet": true, "valueType": "enum", "options": [{ "value": ZERO, "displayName": "Undefined" }, { "value": GROUP_EXT, "displayName": "External Events" }, { "value": GROUP_DEV, "displayName": "Device Events" }] },
                            "priority": { "canSet": true, "valueType": "enum", "options": [{ "value": HIGH, "displayName": "High" }, { "value": MEDIUM, "displayName": "Medium" }] } }))
                    }
                }
                ("GET", _) => (200, json!({ "array": [] }).to_string()),
                _ => (404, String::new()),
            }
        });
        let (_app, at) = served("alarmdefs-list", Some(&milestone), true).await;
        let me = [("Cookie", "oxc_session=tok")];
        let (status, list) = ask_json(at, "GET", "/api/alarmdefs", &me, "").await;
        assert_eq!(status, 200, "{list}");
        let items = list["items"].as_array().unwrap();
        // Each whole, its lists in their real kinds, no time profile where none is, nothing named like a secret, no relations.
        assert_eq!((&items[0]["sourceList"], &items[0]["timeProfile"], &items[1]["timeProfile"]["id"], &items[0]["requireReasonOnClose"], &items[1]["enableRule"]),
            (&json!([{ "type": "userDefinedEvents", "id": EVENT }]), &json!(""), &json!(PROFILE), &json!(true), &json!("1")), "{list}");
        assert!(items.iter().all(|x| x.get("relations").is_none() && x.get("smtpPassword").is_none()), "{list}");
        assert!(!list.to_string().contains("pw-of-an-alarm-definition-list-3Kd"), "{list}");
        // Names of the sources, cameras, time profiles, priorities, event groups and events, by id.
        let names = &list["names"];
        for (id, name) in [(EVENT, "Gate open"), (CAM, "Gate camera"), (PROFILE, "Office hours"), (HIGH, "High"), (MEDIUM, "Medium"), (GROUP_EXT, "External Events"), (GROUP_DEV, "Device Events"),
            (TYPE_DEV, "Motion Started"), (TYPE_EXT, "External Event"), (TYPE_GONE, "Unknown event")] {
            assert_eq!(names[id], json!(name), "{id}: {list}");
        }
        // Shared readings only: each kind once (a user-defined event is not read again for its name), the template once, the group of the event
        // `eventTypes` does not list once, and no look-ahead with a name.
        let counts = asked.lock().unwrap().clone();
        for (path, n) in [("GET alarmDefinitions?disabled", 1), ("GET userDefinedEvents", 1), ("GET cameras?disabled", 1), ("GET timeProfiles", 1), ("GET eventTypes", 1)] {
            assert_eq!(counts.get(path), Some(&n), "{path}: {counts:?}");
        }
        assert!(!counts.keys().any(|k| k.starts_with("GET alarmDefinitions/") || k.starts_with("GET eventTypes/")), "{counts:?}");
        let first: Vec<String> = looked.lock().unwrap().clone();
        assert_eq!(first.len(), 3, "the template, and the two groups whose events `eventTypes` does not all list: {first:?}");
        assert!(first.iter().all(|b| !b.contains("\"name\"")), "{first:?}");
        // Read again: the event types, groups and events of groups are kept.
        let (_, again) = ask_json(at, "GET", "/api/alarmdefs", &me, "").await;
        assert_eq!(again["names"], list["names"]);
        assert_eq!((looked.lock().unwrap().len(), asked.lock().unwrap().get("GET eventTypes")), (3, Some(&1)));
    }

    #[tokio::test]
    async fn the_shared_lists_of_alarm_definitions_are_read_by_the_service_account_and_their_look_aheads_counted_and_failures_kept() {
        const GROUP_A: &str = "1eacbcad-d566-4375-834b-cfbe3d9300a1";
        const GROUP_B: &str = "1eacbcad-d566-4375-834b-cfbe3d9300b1";
        const TYPE_A: &str = "6eb95dd6-7ccc-4bce-99f8-af0d0b5800a1";
        const TYPE_B: &str = "6eb95dd6-7ccc-4bce-99f8-af0d0b5800b1";
        // Every request with the login it came with: each login gets a token of its own name.
        let seen: Arc<Mutex<Vec<(String, String, String)>>> = Arc::default();
        let noted = seen.clone();
        let milestone = stand_in(move |head, body| {
            let line = head.lines().next().unwrap_or("").to_string();
            if line.contains("/connect/token") {
                let who = body.split('&').find_map(|kv| kv.strip_prefix("username=")).unwrap_or("").to_string();
                return (200, json!({ "access_token": format!("tok-{who}"), "expires_in": 3600 }).to_string());
            }
            let method = line.split(' ').next().unwrap_or("").to_string();
            let path = line.split(' ').nth(1).unwrap_or("").trim_start_matches("/api/rest/v1/").to_string();
            let who = head.lines().find_map(|l| l.to_lowercase().strip_prefix("authorization: bearer tok-").map(str::to_string)).unwrap_or_default();
            noted.lock().unwrap().push((method.clone(), path.clone(), who));
            let def = |id: &str, group: &str, kind: &str| json!({ "id": id, "name": id, "enabled": true, "eventTypeGroup": group, "eventType": kind, "sourceList": [] });
            let missing = |defs: Value| (400, json!({ "error": { "httpCode": 400, "details": [{ "errorText": "Bad request: parameters missing" }] }, "params": {}, "definitions": defs }).to_string());
            match (method.as_str(), path.as_str()) {
                (_, "sites") => (200, json!({ "array": [{ "name": "stand-in", "version": "26.2" }] }).to_string()),
                ("GET", "alarmDefinitions?disabled") => (200, json!({ "array": [def("dddddddd-0000-4000-8000-0000000000e1", GROUP_A, TYPE_A), def("dddddddd-0000-4000-8000-0000000000e2", GROUP_B, TYPE_B)] }).to_string()),
                ("GET", "eventTypes") => (200, json!({ "array": [] }).to_string()),
                ("POST", "alarmDefinitions?definitions") if body.contains(GROUP_A) => (403, json!({ "error": { "httpCode": 403, "details": [{ "errorText": "You do not have sufficient permissions to complete the operation." }] } }).to_string()),
                ("POST", "alarmDefinitions?definitions") if body.contains(GROUP_B) => missing(json!({ "eventType": { "canSet": true, "valueType": "enum", "options": [{ "value": TYPE_B, "displayName": "B happened" }] } })),
                ("POST", "alarmDefinitions?definitions") => missing(json!({ "eventTypeGroup": { "canSet": true, "valueType": "enum", "options": [{ "value": GROUP_A, "displayName": "Group A" }, { "value": GROUP_B, "displayName": "Group B" }] } })),
                ("GET", _) => (200, json!({ "array": [] }).to_string()),
                _ => (404, String::new()),
            }
        });
        let (app, at) = served("alarmdefs-shared", Some(&milestone), true).await;
        for (token, user) in [("tok-sh0", "shared-zero"), ("tok-sh1", "shared-one"), ("tok-sh2", "shared-two")] {
            sign_in(&app, token, user, false, &milestone);
        }
        let looked = || seen.lock().unwrap().iter().filter(|(m, p, _)| m == "POST" && p == "alarmDefinitions?definitions").count();
        // Who has used up the look-aheads of the minute still gets the list, without the names those would have read.
        let zero = [("Cookie", "oxc_session=tok-sh0")];
        for _ in 0..120 {
            assert_eq!(ask(at, "GET", "/api/alarmdefs/choices", &zero, "").await.0, 200);
        }
        let (status, list) = ask_json(at, "GET", "/api/alarmdefs", &zero, "").await;
        assert_eq!(status, 200, "{list}");
        assert!(list["names"].get(TYPE_B).is_none() && list["names"][GROUP_B] == json!("Group B"), "{list}");
        assert_eq!(looked(), 1, "the template only, no look-ahead of a group");
        // Another user: the groups are asked, by the service account; the one Milestone refused is left out.
        let (status, one) = ask_json(at, "GET", "/api/alarmdefs", &[("Cookie", "oxc_session=tok-sh1")], "").await;
        assert_eq!((status, &one["names"][TYPE_B]), (200, &json!("B happened")), "{one}");
        assert!(one["names"].get(TYPE_A).is_none(), "{one}");
        assert_eq!(looked(), 3);
        // A third: everything from what was kept, the failed group too (for a minute).
        let (status, two) = ask_json(at, "GET", "/api/alarmdefs", &[("Cookie", "oxc_session=tok-sh2")], "").await;
        assert_eq!((status, &two["names"]), (200, &one["names"]));
        assert_eq!(looked(), 3);
        let all = seen.lock().unwrap().clone();
        let shared: Vec<_> = all.iter().filter(|(m, p, _)| p == "eventTypes" || (m == "POST" && p == "alarmDefinitions?definitions")).collect();
        assert_eq!(all.iter().filter(|(_, p, _)| p == "eventTypes").count(), 1);
        assert!(shared.iter().all(|(_, _, who)| who == "service"), "{shared:?}");
        // The list itself is each user's own reading.
        let own: Vec<&str> = all.iter().filter(|(_, p, _)| p == "alarmDefinitions?disabled").map(|(_, _, who)| who.as_str()).collect();
        assert_eq!(own, ["shared-zero", "shared-one", "shared-two"]);
    }

    #[tokio::test]
    async fn the_event_types_of_the_rules_are_read_by_the_service_account_once_for_all_users() {
        const KNOWN: &str = "6eb95dd6-7ccc-4bce-99f8-af0d0b5800c1";
        let seen: Calls = Arc::default();
        let noted = seen.clone();
        let milestone = stand_in(move |head, body| {
            let line = head.lines().next().unwrap_or("").to_string();
            if line.contains("/connect/token") {
                let who = body.split('&').find_map(|kv| kv.strip_prefix("username=")).unwrap_or("").to_string();
                return (200, json!({ "access_token": format!("tok-{who}"), "expires_in": 3600 }).to_string());
            }
            let path = line.split(' ').nth(1).unwrap_or("").trim_start_matches("/api/rest/v1/").to_string();
            let who = head.lines().find_map(|l| l.to_lowercase().strip_prefix("authorization: bearer tok-").map(str::to_string)).unwrap_or_default();
            noted.lock().unwrap().push((path.clone(), who));
            match path.as_str() {
                "sites" => (200, json!({ "array": [{ "name": "stand-in", "version": "26.2" }] }).to_string()),
                "rules?disabled" => (200, json!({ "array": [{ "id": RULE1, "name": "On motion", "startRuleType": "Event", "startEventType": KNOWN, "stopRuleType": "None" }] }).to_string()),
                "eventTypes" => (200, json!({ "array": [{ "id": KNOWN, "displayName": "Motion Started" }] }).to_string()),
                _ => (200, json!({ "array": [] }).to_string()),
            }
        });
        let (app, at) = served("rules-shared", Some(&milestone), true).await;
        for (token, user) in [("tok-r1", "rules-one"), ("tok-r2", "rules-two")] {
            sign_in(&app, token, user, false, &milestone);
            let (status, list) = ask_json(at, "GET", "/api/rules", &[("Cookie", &format!("oxc_session={token}"))], "").await;
            assert_eq!((status, &list["events"][KNOWN]), (200, &json!("Motion Started")), "{list}");
        }
        let all = seen.lock().unwrap().clone();
        assert_eq!(all.iter().filter(|(p, _)| p == "eventTypes").map(|(_, who)| who.as_str()).collect::<Vec<_>>(), ["service"]);
        assert_eq!(all.iter().filter(|(p, _)| p == "rules?disabled").map(|(_, who)| who.as_str()).collect::<Vec<_>>(), ["rules-one", "rules-two"]);
    }

    #[tokio::test]
    async fn a_stop_action_of_a_plugin_takes_only_the_keys_the_look_ahead_names_for_it_at_the_start() {
        let (milestone, writes, drafts) = rule_milestone();
        let (_app, at) = served("rules-plugin", Some(&milestone), true).await;
        let me = [("Cookie", "oxc_session=tok"), ("Content-Type", "application/json")];
        let json_of = |s: &str| serde_json::from_str::<Value>(s).unwrap_or(Value::Null);
        let start = json!({ "name": "Ring it", "startRuleType": "Event", "startEventGroup": "UserDefinedEvents", "startEventType": EV1, "startEventSources": [{ "type": "externals", "id": EXTERNAL }],
            "always": true, "failoverActive": false, "failoverInactive": false, "startActions": "CreateLogEntry", "start.CreateLogEntry.Text": "it ran" });
        let with = |more: Value| { let mut v = start.clone(); for (k, x) in more.as_object().unwrap() { v[k] = x.clone(); } json!({ "values": v, "enabled": true }).to_string() };
        let (items, delay) = (format!("stop.{PLUGIN}.Items"), format!("stop.{PLUGIN}.Delay"));
        let bell = json!([{ "type": "mipItems", "id": "cccccccc-0000-4000-8000-0000000000b1" }]);

        // The page learns the keys of the plug-in's stop action from the look-ahead of the start, written "stop.".
        let (status, said) = ask(at, "POST", "/api/rules/draft/stop", &me, &json!({ "values": start, "action": PLUGIN }).to_string()).await;
        let said = json_of(&said);
        assert_eq!(status, 200, "{said}");
        assert_eq!((&said["display"], &said["plugin"], &said["params"][&delay]["default"], &said["params"][&items]["def"]["type"]), (&json!("Bell: Ring the bell"), &json!(true), &json!(0), &json!(["mipItems", "mipKinds"])), "{said}");
        assert_eq!(said["params"].as_object().unwrap().len(), 2, "{said}");
        // An action the start does not offer, or that is no plug-in's, is refused.
        assert_eq!(ask(at, "POST", "/api/rules/draft/stop", &me, &json!({ "values": start, "action": "MIPAction:cccccccc-0000-4000-8000-0000000000ff" }).to_string()).await.0, 400);
        assert_eq!(ask(at, "POST", "/api/rules/draft/stop", &me, &json!({ "values": start, "action": "FormatTheDisk" }).to_string()).await.0, 400);

        // A rule with it is checked by those keys, values by their definitions, nothing beyond them.
        let stop = |more: Value| { let mut v = json!({ "stopRuleType": "Timer", "timerTime": 5, "stopActions": PLUGIN }); for (k, x) in more.as_object().unwrap() { v[k] = x.clone(); } v };
        assert_eq!(ask(at, "POST", "/api/rules", &me, &with(stop(json!({})))).await.0, 400, "the items of the plug-in are needed");
        assert_eq!(ask(at, "POST", "/api/rules", &me, &with(stop(json!({ items.clone(): [{ "type": "cameras", "id": "cccccccc-0000-4000-8000-0000000000b1" }] })))).await.0, 400);
        assert_eq!(ask(at, "POST", "/api/rules", &me, &with(stop(json!({ items.clone(): bell, format!("stop.{PLUGIN}.Bogus"): 1 })))).await.0, 400);
        assert_eq!(ask(at, "POST", "/api/rules", &me, &with(stop(json!({ items.clone(): bell, delay.clone(): "soon" })))).await.0, 400);
        assert!(writes.lock().unwrap().is_empty(), "{:?}", writes.lock().unwrap());
        let (status, made) = ask(at, "POST", "/api/rules", &me, &with(stop(json!({ items.clone(): bell })))).await;
        assert_eq!(status, 200, "{made}");
        let written = json_of(&writes.lock().unwrap()[0].1);
        assert_eq!((&written["stopActions"], &written[&items], &written[&delay]), (&json!(PLUGIN), &bell, &json!(0)), "{written}");
        // The plug-ins a stop starts on devices are those the look-ahead of the start offers for that action; any other text is refused.
        writes.lock().unwrap().clear();
        let on_devices = |plugins: &str| with(json!({ "stopRuleType": "Timer", "timerTime": 5, "stopActions": "StartPluginOnDevices", "stop.StartPluginOnDevices.PluginIds": plugins, "stop.StartPluginOnDevices.DeviceIds": [{ "type": "cameras", "id": CAM1 }] }));
        assert_eq!(ask(at, "POST", "/api/rules", &me, &on_devices("anything at all")).await, (400, "The list of plug-ins of the action “Start plug-in on devices” holds something that is not one of its choices.".into()));
        assert!(writes.lock().unwrap().is_empty(), "{:?}", writes.lock().unwrap());
        assert_eq!(ask(at, "POST", "/api/rules", &me, &on_devices(PLUGIN_ON_DEVICES)).await.0, 200);
        // No look-ahead carried a stop.
        assert!(drafts.lock().unwrap().iter().all(|b| !b.contains("stopRuleType") && !b.contains("timerTime") && !b.contains("stopActions") && !b.contains("stop.")));
    }

    #[tokio::test]
    async fn xvideo_wall_entries_are_for_administrators_checked_against_milestone_and_audited() {
        const MOTION: &str = "6eb95dd6-7ccc-4bce-99f8-af0d0b582d77";
        const CAM: &str = "cccccccc-1111-4000-8000-000000000001";
        let base = stand_in(|head, _| {
            let line = head.lines().next().unwrap_or("").to_string();
            let path = line.split(' ').nth(1).unwrap_or("").trim_start_matches("/api/rest/v1/").to_string();
            if line.contains("/API/IDP/connect/token") {
                return (200, TOKEN.into());
            }
            match path.as_str() {
                "sites" => (200, "{\"array\":[{\"name\":\"stand-in\",\"version\":\"26.2\"}]}".into()),
                "eventTypes" => (200, json!({ "array": [{ "id": MOTION.to_uppercase(), "displayName": "Motion started" }] }).to_string()),
                "basicUsers" => (200, json!({ "array": [{ "sid": "S-ANNA", "displayName": "anna", "name": "anna", "status": "Enabled" }] }).to_string()),
                "cameras?disabled" => (200, json!({ "array": [{ "id": CAM, "name": "Door" }] }).to_string()),
                p if p.starts_with("roles") => (200, "{\"array\":[]}".into()),
                _ => (404, String::new()),
            }
        });
        let (app, at) = served("walls", Some(&base), true).await;
        sign_in(&app, "plain", "plain user", false, &base);
        let (json_type, admin, plain) = (("Content-Type", "application/json"), ("Cookie", "oxc_session=tok"), ("Cookie", "oxc_session=plain"));
        let entry = |name: &str, event: &str, users: &[&str]| json!({ "name": name, "enabled": true, "when": { "group": "DevicePredefined", "event": event, "sources": [] }, "who": { "users": users, "groups": [] }, "show": { "kind": "cameras", "cameras": [CAM], "cell": 2 }, "for": 60 }).to_string();
        // Not for who is no administrator, reading included.
        assert_eq!(ask(at, "GET", "/api/walls", &[plain], "").await, (403, ADMIN_ONLY.into()));
        assert_eq!(ask(at, "POST", "/api/walls", &[plain, json_type], &entry("Door", MOTION, &["S-ANNA"])).await, (403, ADMIN_ONLY.into()));
        // What it names must be there: the event, the user.
        assert_eq!(ask(at, "POST", "/api/walls", &[admin, json_type], &entry("Door", "aaaaaaaa-0000-4000-8000-000000000009", &["S-ANNA"])).await, (400, "Milestone does not name this event. Choose it again.".into()));
        assert_eq!(ask(at, "POST", "/api/walls", &[admin, json_type], &entry("Door", MOTION, &["S-NOBODY"])).await, (400, "The user S-NOBODY is not known to Milestone.".into()));
        assert!(app.store.walls().is_empty());
        let (status, made) = ask(at, "POST", "/api/walls", &[admin, json_type], &entry("Door", MOTION, &["s-anna"])).await;
        assert_eq!(status, 200, "{made}");
        let id = app.store.walls()[0].id;
        assert_eq!(ask(at, "POST", "/api/walls", &[admin, json_type], &entry("door", MOTION, &["S-ANNA"])).await, (409, "An XVideo-Wall entry named “door” exists already.".into()));
        let (status, listed) = ask(at, "GET", "/api/walls", &[admin], "").await;
        let listed: Value = serde_json::from_str(&listed).unwrap();
        assert_eq!((status, listed["names"][MOTION].as_str(), listed["names"]["S-ANNA"].as_str(), listed["names"][CAM].as_str()), (200, Some("Motion started"), Some("anna"), Some("Door")));
        let seen = |name: &str| { let mut e: Value = serde_json::from_str(&entry(name, MOTION, &["S-ANNA"])).unwrap(); e["modified"] = listed["items"][0]["modified"].clone(); e.to_string() };
        assert_eq!(ask(at, "PUT", &format!("/api/walls/{id}"), &[admin, json_type], &seen("Front door")).await.0, 200);
        // Somebody else read it before that change: not written over.
        assert_eq!(ask(at, "PUT", &format!("/api/walls/{id}"), &[admin, json_type], &seen("Back door")).await.0, 409);
        assert_eq!(app.store.walls()[0].name, "Front door");
        // "Show now" tells nobody when nobody follows the wall, and says so.
        let (status, shown) = ask(at, "POST", &format!("/api/walls/{id}/show"), &[admin, json_type], "{}").await;
        assert_eq!((status, serde_json::from_str::<Value>(&shown).unwrap()["pages"].as_u64()), (200, Some(0)));
        assert_eq!(ask(at, "DELETE", &format!("/api/walls/{id}"), &[admin], "").await.0, 200);
        assert_eq!(ask(at, "DELETE", &format!("/api/walls/{id}"), &[admin], "").await.0, 404);
        let audit: Vec<(String, String)> = app.store.audit_page("XVideo-Wall", 0, 10).0.into_iter().map(|a| (a.action, a.detail)).collect();
        assert_eq!(audit.iter().map(|(a, _)| a.as_str()).rev().collect::<Vec<_>>(), ["XVideo-Wall entry created", "XVideo-Wall entry changed", "XVideo-Wall shown", "XVideo-Wall entry deleted"], "{audit:?}");
        assert!(audit.iter().any(|(_, d)| d == "Door: when Motion started; to anna; shows Door into cell 2; for 60 s"), "{audit:?}");
        assert!(audit.iter().any(|(_, d)| d.starts_with("Front door: name: \"Door\" -> \"Front door\"")), "{audit:?}");
        assert!(audit.iter().any(|(_, d)| d == "Front door: shown now on 0 open pages"), "{audit:?}");
    }

    #[tokio::test]
    async fn what_somebody_else_changed_since_the_page_read_it_is_not_written_over() {
        let (app, at) = served("two-administrators", None, true).await;
        let me = [("Cookie", "oxc_session=tok"), ("Content-Type", "application/json")];
        let changes = || async move { ask_json(at, "GET", "/api/status", &me, "").await.1["changes"].as_u64().unwrap() };
        // A user group: both read it, the second to save is told.
        let (_, read) = ask_json(at, "POST", "/api/groups", &me, &json!({ "name": "Night", "members": [] }).to_string()).await;
        let group = |name: &str, seen: &Value| json!({ "id": read["id"], "modified": seen, "name": name, "members": [] }).to_string();
        let before = changes().await;
        let (status, saved) = ask_json(at, "POST", "/api/groups", &me, &group("Night shift", &read["modified"])).await;
        assert_eq!(status, 200, "{saved}");
        assert_ne!(changes().await, before, "the pages of others read it again");
        let (status, said) = ask_json(at, "POST", "/api/groups", &me, &group("Nights", &read["modified"])).await;
        assert_eq!((status, said["error"].as_str()), (409, Some("This user group was changed by somebody else meanwhile. Open it again to see it as it is now, and make the change there.")));
        assert_eq!(app.store.groups()[0].name, "Night shift");
        // Who read it again saves; a request that does not say what it saw is taken.
        assert_eq!(ask(at, "POST", "/api/groups", &me, &group("Nights", &saved["modified"])).await.0, 200);
        assert_eq!(ask(at, "POST", "/api/groups", &me, &json!({ "id": read["id"], "name": "Late", "members": [] }).to_string()).await.0, 200);
        // A work schedule: each save answers the state the next one of the same page goes by.
        let (_, made) = ask_json(at, "POST", "/api/workschedules", &me, &json!({ "name": "Guards" }).to_string()).await;
        let work = |end: &str, seen: &Value| json!({ "id": made["id"], "modified": seen, "name": "Guards", "start": "07:00", "end": end }).to_string();
        let (status, first) = ask_json(at, "POST", "/api/workschedules", &me, &work("15:00", &made["modified"])).await;
        assert_eq!(status, 200, "{first}");
        assert_eq!(ask(at, "POST", "/api/workschedules", &me, &work("16:00", &first["modified"])).await.0, 200);
        assert_eq!(ask(at, "POST", "/api/workschedules", &me, &work("17:00", &made["modified"])).await, (409, "This work schedule was changed by somebody else meanwhile. It is shown as it is now; make the change again.".into()));
        assert_eq!(app.store.work_schedules()[0].end, "16:00");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 8)]
    async fn members_put_into_a_user_group_at_the_same_moment_are_all_in_it() {
        let (app, at) = served("same-moment", None, true).await;
        let mut group = UserGroup { name: "Night".into(), ..Default::default() };
        app.store.save_group(&mut group);
        let path = format!("/api/groups/{}/members", group.id);
        let adds = (0..40).map(|n| {
            let path = path.clone();
            tokio::spawn(async move { ask(at, "POST", &path, &[("Cookie", "oxc_session=tok"), ("Content-Type", "application/json")], &json!({ "members": [{ "sid": format!("S-{n}"), "displayName": format!("user {n}") }] }).to_string()).await.0 })
        });
        for status in futures::future::join_all(adds).await {
            assert_eq!(status.unwrap(), 200);
        }
        assert_eq!(app.store.group(group.id).unwrap().members.len(), 40);
    }

    #[tokio::test]
    async fn the_wall_socket_is_for_every_signed_in_user_from_the_own_page_and_tells_only_what_the_user_may_see() {
        use tokio_tungstenite::tungstenite::client::IntoClientRequest;
        use futures::{SinkExt, StreamExt};
        let (app, at) = served("wall-socket", None, true).await;
        let own = format!("http://{at}");
        // Another page: refused before the upgrade.
        let mut foreign = format!("ws://{at}/api/wall").into_client_request().unwrap();
        foreign.headers_mut().insert("cookie", "oxc_session=tok".parse().unwrap());
        foreign.headers_mut().insert("origin", "https://evil.example".parse().unwrap());
        assert!(tokio_tungstenite::connect_async(foreign).await.is_err());
        // The own page: the socket opens, the page says it views, and a firing of an entry for its user comes.
        let mut request = format!("ws://{at}/api/wall").into_client_request().unwrap();
        request.headers_mut().insert("cookie", "oxc_session=tok".parse().unwrap());
        request.headers_mut().insert("origin", own.parse().unwrap());
        let (mut ws, _) = tokio_tungstenite::connect_async(request).await.unwrap();
        ws.send(tokio_tungstenite::tungstenite::Message::Text(json!({ "type": "mode", "viewing": true }).to_string().into())).await.unwrap();
        let mut e = crate::wall::Entry { name: "Lobby".into(), who: crate::wall::Who { users: vec!["S-TESTER".into()], groups: vec![] }, show: crate::wall::Show { kind: "blank".into(), ..Default::default() }, for_s: Some(30), ..Default::default() };
        app.store.try_save_wall(&mut e).unwrap();
        let mut told = 0;
        for _ in 0..50 {
            told = app.wall.fire(&e, true);
            if told == 1 { break; }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(told, 1);
        let word = match tokio::time::timeout(Duration::from_secs(5), ws.next()).await.unwrap() {
            Some(Ok(tokio_tungstenite::tungstenite::Message::Text(t))) => serde_json::from_str::<Value>(t.as_str()).unwrap(),
            other => panic!("{other:?}"),
        };
        assert_eq!((word["type"].as_str(), word["name"].as_str(), word["why"].as_str(), word["show"]["kind"].as_str(), word["for"].as_u64()), (Some("wall"), Some("Lobby"), Some("now"), Some("blank"), Some(30)));
        // Somebody else's entry reaches nobody here.
        e.who.users = vec!["S-OTHER".into()];
        assert_eq!(app.wall.fire(&e, true), 0);
    }

    // ---------- PTZ presets

    /// A Milestone with a PTZ camera (CAM1) and its presets, kept as Milestone keeps them, and every write it got.
    /// "boss" is an administrator, "keeper" may change presets and not lock them, "guard" may only send the camera to one.
    #[allow(clippy::type_complexity)]
    fn milestone_with_presets(presets: Value) -> (String, Arc<Mutex<Vec<Value>>>, Arc<Mutex<Vec<(String, String, Value)>>>) {
        let kept = Arc::new(Mutex::new(presets.as_array().unwrap().clone()));
        let writes = Arc::new(Mutex::new(vec![]));
        let (all, sent) = (kept.clone(), writes.clone());
        let patrols: Mutex<Vec<Value>> = Mutex::new(vec![]);
        let base = stand_in(move |head, body| {
            let line = head.lines().next().unwrap_or("").to_string();
            if line.contains("/API/IDP/connect/token") {
                let user = body.split('&').find_map(|pair| pair.strip_prefix("username=")).unwrap_or("").to_string();
                return (200, json!({ "access_token": user, "expires_in": 3600 }).to_string());
            }
            let user = head.lines().find_map(|l| l.to_lowercase().starts_with("authorization:").then(|| l.rsplit(' ').next().unwrap_or("").trim().to_string())).unwrap_or_default();
            let (method, path) = (line.split(' ').next().unwrap_or("").to_string(), line.split(' ').nth(1).unwrap_or("").trim_start_matches("/api/rest/v1/").to_string());
            if method != "GET" {
                let sent_body: Value = serde_json::from_str(body).unwrap_or(Value::Null);
                sent.lock().unwrap().push((user, format!("{method} {path}"), sent_body.clone()));
                let mut all = all.lock().unwrap();
                let of = path.rsplit('/').next().unwrap_or("").to_string();
                return match method.as_str() {
                    _ if path.contains("atrollingProfiles") => patrolling(&mut patrols.lock().unwrap(), &method, &path, sent_body),
                    "DELETE" => { all.retain(|p| p["id"] != json!(of)); (200, json!({ "state": "Success" }).to_string()) }
                    // As Milestone's staff describe it: 0 fetches and gives an id, the id replaces what is there.
                    "POST" if path.ends_with("?task=GetDevicePresets") => match sent_body["sessionDataId"].as_u64() {
                        Some(0) if all.iter().any(|p| p["name"] == "Unreachable") => (200, json!({ "result": { "state": "Error", "errorText": "No connection" } }).to_string()),
                        Some(0) => (200, json!({ "result": { "state": "Success", "sessionDataId": 7 } }).to_string()),
                        Some(7) => {
                            *all = vec![json!({ "id": "aaaaaaaa-0000-4000-8000-000000000007", "name": "From the camera", "description": "", "pan": 0, "tilt": 0, "zoom": 0, "locked": false, "defaultPreset": false, "devicePreset": true })];
                            (200, json!({ "result": { "state": "Success", "sessionDataId": 7 } }).to_string())
                        }
                        _ => (400, "{}".into()),
                    },
                    "POST" if path.contains("?task=") => (200, json!({ "result": { "state": "Success" } }).to_string()),
                    "POST" => { all.push(sent_body); (200, json!({ "result": { "id": "aaaaaaaa-0000-4000-8000-000000000009", "state": "Success" } }).to_string()) }
                    _ => (200, json!({ "data": sent_body }).to_string()),
                };
            }
            let admin = user == "service" || user == "boss";
            let mask = match user.as_str() { "keeper" => 1 + 4 + 32, "guard" => 1 + 4 + 16, _ => 0 };
            let answer = match path.as_str() {
                "sites" => json!({ "array": [{ "name": "stand-in", "version": "26.2" }] }),
                "securitynamespaces" => json!({ "array": [{ "id": CAMERA_NS, "resourceType": "cameras", "securityActions": [{ "name": "GENERIC_READ", "securityMask": 1 }, { "name": "VIEW_LIVE", "securityMask": 4 }, { "name": "ACTIVATE_PTZ_PRESET", "securityMask": 16 }, { "name": "MANAGE_PTZ_PRESET", "securityMask": 32 }, { "name": "MANAGE_LOCK_PTZ_PRESET", "securityMask": 64, "visible": false }] }, { "id": "ns-hardware", "resourceType": "hardware", "securityActions": [{ "name": "GENERIC_READ", "securityMask": 1 }] }, { "id": "ns-recorders", "resourceType": "recordingServers", "securityActions": [{ "name": "GENERIC_READ", "securityMask": 1 }] }] }),
                p if p == format!("effectivePermissions/{CAMERA_NS}") => json!({ "data": { "isAdministrator": admin, "objectPermissions": if admin { vec![] } else { vec![json!({ "id": CAM1, "mask": mask })] } } }),
                p if p.starts_with("effectivePermissions/") => json!({ "data": { "isAdministrator": admin, "objectPermissions": [] } }),
                p if p == format!("cameras/{CAM1}") => json!({ "data": { "id": CAM1, "name": "Yard" } }),
                p if p == format!("cameras/{CAM1}/ptzPresets") => json!({ "array": *all.lock().unwrap() }),
                p if p == format!("cameras/{CAM1}/patrollingProfiles") => json!({ "array": *patrols.lock().unwrap() }),
                "rules?disabled" => json!({ "array": [{ "id": "r-1", "name": "Night round", "start.PtzMoveToPreset.PresetId": [{ "type": "ptzPresets", "id": "AAAAAAAA-0000-4000-8000-000000000002" }] }, { "id": "r-2", "name": "Patrol at night", "start.StartPatrolling.PatrollingSchemaId": { "type": "patrollingProfiles", "id": ROUND } }] }),
                _ => json!({ "array": [] }),
            };
            (200, answer.to_string())
        });
        (base, kept, writes)
    }

    #[tokio::test]
    async fn the_site_hands_over_only_what_it_shows_and_changes_only_its_name() {
        const SITE_ID: &str = "aaaaaaaa-0000-4000-8000-0000000000a1";
        let sent: Arc<Mutex<Vec<(String, Value)>>> = Arc::new(Mutex::new(vec![]));
        let log = sent.clone();
        let base = stand_in(move |head, body| {
            let line = head.lines().next().unwrap_or("").to_string();
            if line.contains("/IDP/connect/token") {
                return (200, json!({ "access_token": "boss", "expires_in": 3600 }).to_string());
            }
            let path = line.split(' ').nth(1).unwrap_or("").trim_start_matches("/api/rest/v1/").to_string();
            let site = json!({ "id": SITE_ID, "name": "North", "description": "", "version": "26.2.0.1", "computerName": "vms", "timeZone": "W. Europe Standard Time", "serviceAccount": "S-1-5-20", "platform": "[Not Available]", "physicalMemory": 0, "masterSiteAddress": "" });
            if line.starts_with("PATCH ") {
                log.lock().unwrap().push((path, serde_json::from_str(body).unwrap_or(Value::Null)));
                return (200, json!({ "data": site }).to_string());
            }
            match path.as_str() {
                "sites" => (200, json!({ "array": [site] }).to_string()),
                p if p.starts_with(&format!("sites/{SITE_ID}")) => (200, json!({ "data": site, "definitions": { "name": { "canSet": true, "valueType": "string" }, "description": { "canSet": true, "valueType": "string" }, "version": { "canSet": false } } }).to_string()),
                _ => (200, json!({ "array": [] }).to_string()),
            }
        });
        let (app, at) = served("site", Some(&base), true).await;
        sign_in(&app, "boss", "boss", true, &base);
        let me = [("Cookie", "oxc_session=boss"), ("Content-Type", "application/json")];
        let (status, body) = ask(at, "GET", "/api/site", &me, "").await;
        let read: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(status, 200, "{body}");
        assert_eq!((&read["site"]["name"], &read["site"]["timeZone"]), (&json!("North"), &json!("W. Europe Standard Time")));
        assert!(["platform", "description", "account", "parent", "handshake"].iter().all(|k| read["site"].get(*k).is_none()) && read["definitions"]["site"].get("version").is_none());
        // What Milestone does not let be changed is refused before anything is sent.
        assert_eq!(ask(at, "PUT", "/api/site", &me, "{\"version\":\"27\"}").await.0, 400);
        assert_eq!(ask(at, "PUT", "/api/site", &me, "{\"description\":\"HQ\"}").await.0, 400);
        assert!(sent.lock().unwrap().is_empty());
        assert_eq!(ask(at, "PUT", "/api/site", &me, "{\"name\":\"South\"}").await.0, 200);
        assert_eq!(*sent.lock().unwrap(), vec![(format!("sites/{SITE_ID}"), json!({ "name": "South" }))]);
        let entries = app.store.audit_page("Site changed", 0, 10).0;
        assert!(entries.len() == 1 && entries[0].success && entries[0].detail.contains("name: \"North\" -> \"South\""), "{:?}", entries.iter().map(|e| &e.detail).collect::<Vec<_>>());
    }

    const BOOKMARK: &str = "bbbbbbbb-0000-4000-8000-0000000000b1";

    /// Milestone's `ServerCommandService` for bookmarks, with one bookmark on CAM1 as 2026 R2 writes it, and the rights of
    /// the cameras: "viewer" sees bookmarks, "keeper" may do everything with them, "nobody" nothing. Answers what was sent (user, method).
    /// What a stand-in was sent: (user, method).
    type Sent = Arc<Mutex<Vec<(String, String)>>>;

    fn milestone_with_bookmarks() -> (String, Sent) {
        let sent = Arc::new(Mutex::new(vec![]));
        let log = sent.clone();
        let one = |header: &str| format!("<Description>Gate &lt;b&gt;open&lt;/b&gt;</Description><DeviceId>{CAM1}</DeviceId><Header>{header}</Header><Id>{BOOKMARK}</Id><Reference>no.000181</Reference><TimeBegin>2026-12-17T19:36:48.3289052Z</TimeBegin><TimeEnd>2026-12-17T19:37:28.3289052Z</TimeEnd><TimeTrigged>2026-12-17T19:36:58.3289052Z</TimeTrigged><User>NT AUTHORITY\\NETWORK SERVICE</User>");
        let base = stand_in(move |head, body| {
            let line = head.lines().next().unwrap_or("").to_string();
            if line.contains("/IDP/connect/token") {
                let user = body.split('&').find_map(|pair| pair.strip_prefix("username=")).unwrap_or("").to_string();
                return (200, json!({ "access_token": user, "expires_in": 3600 }).to_string());
            }
            let user = head.lines().find_map(|l| l.to_lowercase().starts_with("authorization:").then(|| l.rsplit(' ').next().unwrap_or("").trim().to_string())).unwrap_or_default();
            if line.contains("ServerCommandServiceOAuth.svc") {
                let method = head.lines().find_map(|l| l.to_lowercase().starts_with("soapaction:").then(|| l.rsplit('/').next().unwrap_or("").trim().trim_matches('"').to_string())).unwrap_or_default();
                let envelope = |inner: String| format!("<s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\"><s:Body>{inner}</s:Body></s:Envelope>");
                if method != "Login" {
                    log.lock().unwrap().push((user.clone(), method.clone()));
                }
                return match method.as_str() {
                    "Login" => (200, crate::recorders::tests::LOGIN_REPLY.into()),
                    "BookmarkSearchTime2" => (200, envelope(format!("<BookmarkSearchTime2Response xmlns=\"http://videoos.net/2/XProtectCSServerCommand\"><BookmarkSearchTime2Result><Bookmark>{}</Bookmark></BookmarkSearchTime2Result></BookmarkSearchTime2Response>", one("Night shift")))),
                    "BookmarkGet" => (200, envelope(format!("<BookmarkGetResponse xmlns=\"http://videoos.net/2/XProtectCSServerCommand\"><BookmarkGetResult>{}</BookmarkGetResult></BookmarkGetResponse>", one("Night shift")))),
                    "BookmarkGetNewReference" => (200, envelope("<BookmarkGetNewReferenceResponse xmlns=\"http://videoos.net/2/XProtectCSServerCommand\"><BookmarkGetNewReferenceResult><Reference>no.000184</Reference></BookmarkGetNewReferenceResult></BookmarkGetNewReferenceResponse>".into())),
                    "BookmarkCreate" | "BookmarkUpdate" => (200, envelope(format!("<{method}Response xmlns=\"http://videoos.net/2/XProtectCSServerCommand\"><{method}Result>{}</{method}Result></{method}Response>", one("Gate")))),
                    "BookmarkDelete" => (200, envelope("<BookmarkDeleteResponse xmlns=\"http://videoos.net/2/XProtectCSServerCommand\"/>".into())),
                    _ => (500, envelope("<s:Fault><faultstring>Unknown</faultstring></s:Fault>".into())),
                };
            }
            let path = line.split(' ').nth(1).unwrap_or("").trim_start_matches("/api/rest/v1/").to_string();
            let admin = user == "service" || user == "boss";
            let mask = match user.as_str() { "viewer" => 1 + 2048, "keeper" => 1 + 1024 + 2048 + 4096 + 8192, _ => 0 };
            let answer = match path.as_str() {
                "sites" => json!({ "array": [{ "name": "stand-in", "version": "26.2" }] }),
                "securitynamespaces" => json!({ "array": [{ "id": CAMERA_NS, "resourceType": "cameras", "securityActions": [{ "name": "GENERIC_READ", "securityMask": 1 }, { "name": "CREATE_BOOKMARKS", "securityMask": 1024 }, { "name": "READ_BOOKMARKS", "securityMask": 2048 }, { "name": "EDIT_BOOKMARKS", "securityMask": 4096 }, { "name": "DELETE_BOOKMARKS", "securityMask": 8192 }] }] }),
                p if p == format!("effectivePermissions/{CAMERA_NS}") => json!({ "data": { "isAdministrator": admin, "objectPermissions": if admin { vec![] } else { vec![json!({ "id": CAM1, "mask": mask })] } } }),
                p if p.starts_with("effectivePermissions/") => json!({ "data": { "isAdministrator": admin, "objectPermissions": [] } }),
                p if p == format!("cameras/{CAM1}") => json!({ "data": { "id": CAM1, "name": "Yard" } }),
                _ => json!({ "array": [] }),
            };
            (200, answer.to_string())
        });
        (base, sent)
    }

    #[tokio::test]
    async fn bookmarks_are_read_added_changed_and_deleted_with_the_users_own_login_only_by_who_may() {
        let (base, sent) = milestone_with_bookmarks();
        let (app, at) = served("bookmarks", Some(&base), true).await;
        for (user, admin) in [("boss", true), ("keeper", false), ("viewer", false), ("nobody", false)] {
            sign_in(&app, user, user, admin, &base);
        }
        let headers = |user: &str| [("Cookie".to_string(), format!("oxc_session={user}")), ("Content-Type".to_string(), "application/json".to_string())];
        let go = |user: &'static str, method: &'static str, path: String, body: String| async move {
            let h = headers(user);
            let h: Vec<(&str, &str)> = h.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
            ask(at, method, &path, &h, &body).await
        };
        let list = format!("/api/bookmarks?cameras={CAM1}&from=1797535000000&to=1797537000000");
        let (status, body) = go("viewer", "GET", list.clone(), String::new()).await;
        let read: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(status, 200, "{body}");
        assert_eq!((&read["bookmarks"][0]["header"], &read["bookmarks"][0]["description"], &read["may"][CAM1]), (&json!("Night shift"), &json!("Gate <b>open</b>"), &json!({ "add": false, "edit": false, "delete": false })));
        // Who may not see the bookmarks of the camera gets none, and Milestone is not asked.
        assert_eq!(serde_json::from_str::<Value>(&go("nobody", "GET", list.clone(), String::new()).await.1).unwrap()["bookmarks"], json!([]));
        assert_eq!(*sent.lock().unwrap(), vec![("viewer".to_string(), "BookmarkSearchTime2".to_string())]);

        let at_ = 1797535707536i64;
        let new = json!({ "camera": CAM1, "header": "Gate", "description": "", "begin": at_ - 10000, "at": at_, "end": at_ + 30000 }).to_string();
        let change = json!({ "header": "Gate", "begin": at_ - 10000, "at": at_, "end": at_ + 30000 }).to_string();
        let one = format!("/api/bookmarks/{BOOKMARK}");
        assert_eq!(go("viewer", "POST", "/api/bookmarks".into(), new.clone()).await, (403, "You may not add bookmarks to this camera.".into()));
        assert_eq!(go("viewer", "PUT", one.clone(), change.clone()).await, (403, "You may not change the bookmarks of this camera.".into()));
        assert_eq!(go("viewer", "DELETE", one.clone(), String::new()).await, (403, "You may not delete the bookmarks of this camera.".into()));
        assert!(!sent.lock().unwrap().iter().any(|(_, m)| ["BookmarkCreate", "BookmarkUpdate", "BookmarkDelete", "BookmarkGetNewReference"].contains(&m.as_str())));
        // A header that is only spaces, and a moment outside its span, are refused before anything is sent.
        assert_eq!(go("keeper", "POST", "/api/bookmarks".into(), new.replace("\"Gate\"", "\"  \"")).await.0, 400);
        assert_eq!(go("keeper", "POST", "/api/bookmarks".into(), new.replace(&format!("\"at\":{at_}"), &format!("\"at\":{}", at_ + 60000))).await.0, 400);

        assert_eq!(go("keeper", "POST", "/api/bookmarks".into(), new).await.0, 200);
        assert_eq!(go("keeper", "PUT", one.clone(), change).await.0, 200);
        assert_eq!(go("keeper", "DELETE", one, String::new()).await.0, 200);
        let theirs: Vec<String> = sent.lock().unwrap().iter().filter(|(u, _)| u == "keeper").map(|(_, m)| m.clone()).collect();
        assert_eq!(theirs, ["BookmarkGetNewReference", "BookmarkCreate", "BookmarkGet", "BookmarkUpdate", "BookmarkGet", "BookmarkDelete"]);
        for (action, detail) in [("Bookmark added", "Yard: “Gate”, "), ("Bookmark changed", "Yard: “Night shift”; header: \"Night shift\" -> \"Gate\", description: \"Gate <b>open</b>\" -> \"\""), ("Bookmark deleted", "Yard: “Night shift”, ")] {
            let entries = app.store.audit_page(action, 0, 10).0;
            assert!(entries.len() == 1 && entries[0].success && entries[0].detail.starts_with(detail), "{action}: {:?}", entries.iter().map(|e| &e.detail).collect::<Vec<_>>());
        }
    }

    #[tokio::test]
    async fn the_viewing_mode_lists_no_camera_of_switched_off_hardware() {
        const ON: &str = "cccccccc-0000-4000-8000-0000000000e1";
        const OFF: &str = "cccccccc-0000-4000-8000-0000000000e2";
        let base = stand_in(|head, _| {
            let line = head.lines().next().unwrap_or("").to_string();
            if line.contains("/connect/token") {
                return (200, TOKEN.into());
            }
            let path = line.split(' ').nth(1).unwrap_or("").trim_start_matches("/api/rest/v1/").to_string();
            match path.as_str() {
                "cameras?disabled" => (200, json!({ "array": [
                    { "id": ON, "name": "Gate", "enabled": true, "relations": { "parent": { "type": "hardware", "id": "AAAAAAAA-0000-4000-8000-0000000000E1" } } },
                    { "id": OFF, "name": "Yard", "enabled": true, "relations": { "parent": { "type": "hardware", "id": "AAAAAAAA-0000-4000-8000-0000000000E2" } } }] }).to_string()),
                "hardware?disabled" => (200, json!({ "array": [{ "id": "aaaaaaaa-0000-4000-8000-0000000000e1", "enabled": true }, { "id": "aaaaaaaa-0000-4000-8000-0000000000e2", "enabled": false }] }).to_string()),
                _ => (200, json!({ "array": [] }).to_string()),
            }
        });
        let (app, at) = served("viewing-hardware-off", Some(&base), true).await;
        sign_in(&app, "boss", "boss", true, &base);
        let (status, body) = ask(at, "GET", "/api/viewing/cameras", &[("Cookie", "oxc_session=boss")], "").await;
        assert_eq!(status, 200, "{body}");
        let names: Vec<Value> = serde_json::from_str::<Value>(&body).unwrap()["cameras"].as_array().unwrap().iter().map(|c| c["name"].clone()).collect();
        assert_eq!(names, [json!("Gate")]);
    }

    const LOCK: &str = "bbbbbbbb-0000-4000-8000-0000000000c1";

    /// Milestone's `ServerCommandService` for evidence locks, with one lock on CAM1, and the rights of the camera:
    /// A lift of a privacy mask approved by another user: "lea" may lift masks on CAM1, "ben" may not,
    /// "anna" asks; "boss" is an administrator. Every login of an approver is answered as a sign-in is.
    #[tokio::test]
    async fn a_lift_is_approved_only_by_another_user_who_may_lift_and_the_approvers_login_is_counted_and_never_kept() {
        let base = stand_in(move |head, body| {
            let line = head.lines().next().unwrap_or("").to_string();
            if line.contains("/IDP/connect/token") {
                let field = |name: &str| body.split('&').find_map(|pair| pair.strip_prefix(&format!("{name}="))).unwrap_or("").to_string();
                if field("password") == "wrong" {
                    return (400, "{\"error\":\"invalid_grant\"}".into());
                }
                let user = field("username").replace("%40", "@");
                let claims = base64::Engine::encode(&base64::engine::general_purpose::URL_SAFE_NO_PAD, json!({ "sub": format!("S-{user}"), "name": user }).to_string());
                return (200, json!({ "access_token": format!("h.{claims}.{user}"), "expires_in": 3600 }).to_string());
            }
            let user = head.lines().find_map(|l| l.to_lowercase().starts_with("authorization:").then(|| l.rsplit('.').next().unwrap_or("").trim().to_string())).unwrap_or_default();
            let path = line.split(' ').nth(1).unwrap_or("").trim_start_matches("/api/rest/v1/").to_string();
            let admin = user == "service" || user == "boss";
            let mask = if user == "lea" || user == "anna@corp" { 1 + 1_073_741_824 } else { 1 };
            let answer = match path.as_str() {
                "sites" => json!({ "array": [{ "name": "stand-in", "version": "26.2" }] }),
                // Another user whose name begins as that of "anna": a basic user "anna@corp".
                "basicUsers" => json!({ "array": [{ "name": "anna@corp", "sid": "S-anna@corp", "status": "Enabled" }] }),
                "securitynamespaces" => json!({ "array": [{ "id": CAMERA_NS, "resourceType": "cameras", "securityActions": [{ "name": "GENERIC_READ", "securityMask": 1 }, { "name": "LIFT_PRIVACY_MASKING", "securityMask": 1_073_741_824 }] }] }),
                p if p == format!("effectivePermissions/{CAMERA_NS}") => json!({ "data": { "isAdministrator": admin, "objectPermissions": if admin { vec![] } else { vec![json!({ "id": CAM1.to_uppercase(), "mask": mask })] } } }),
                p if p.starts_with("effectivePermissions/") => json!({ "data": { "isAdministrator": admin, "objectPermissions": [] } }),
                _ => json!({ "array": [] }),
            };
            (200, answer.to_string())
        });
        let (app, at) = served("approve", Some(&base), true).await;
        let anna = sign_in(&app, "anna", "anna", false, &base);
        sign_in(&app, "lea", "lea", false, &base);
        let go = |user: &'static str, approver: &str, password: &str| {
            let body = json!({ "camera": CAM1, "username": approver, "password": password }).to_string();
            async move {
                let cookie = format!("oxc_session={user}");
                ask(at, "POST", "/api/privacy/approve", &[("Cookie", cookie.as_str()), ("Content-Type", "application/json")], &body).await
            }
        };
        // Nobody approves their own lift, however the name is written, and who may lift needs nobody.
        assert_eq!(go("anna", "ANNA", "Approve-Secret-8830").await, (403, NOT_YOURSELF.into()));
        assert_eq!(go("anna", "[BASIC]\\anna", "Approve-Secret-8830").await, (403, NOT_YOURSELF.into()));
        assert_eq!(go("lea", "boss", "Approve-Secret-8830").await.0, 409);
        // Who may not lift masks there approves nothing.
        assert_eq!(go("anna", "ben", "Approve-Secret-8830").await, (403, APPROVER_MAY_NOT.into()));
        assert!(!app.live.approvals.holds("anna", CAM1));
        // A wrong password is a wrong sign-in: counted, and the sixth in a minute is not even asked; a 403, so the page stays signed in.
        for _ in 0..5 {
            assert_eq!(go("anna", "ben", "wrong").await.0, 403);
        }
        assert_eq!(go("anna", "ben", "Approve-Secret-8830").await.0, 429);
        // Who may: the lift holds for this session and this camera only.
        let (status, said) = go("anna", "lea", "Approve-Secret-8830").await;
        assert_eq!((status, serde_json::from_str::<Value>(&said).unwrap()), (200, json!({ "approver": "lea" })));
        assert!(app.live.approvals.holds("anna", CAM1) && !app.live.approvals.holds("other-session", CAM1) && !app.live.approvals.holds("anna", "cccccccc-0000-4000-8000-000000000002"));
        assert_eq!(app.live.approvals.approver("anna", CAM1).as_deref(), Some("lea"));
        assert!((may_lift(&app, &anna, Some("anna".into())))(CAM1.into()).await);
        assert!(!(may_lift(&app, &anna, Some("other-session".into())))(CAM1.into()).await);
        // An administrator approves as well.
        assert_eq!(go("anna", "boss", "Approve-Secret-8830").await.0, 200);
        // Who it is is what the approver's token says, not the name as typed: "anna@corp" is another user than "anna".
        let (status, said) = go("anna", "anna@corp", "Approve-Secret-8830").await;
        assert_eq!((status, serde_json::from_str::<Value>(&said).unwrap_or_default()), (200, json!({ "approver": "anna@corp" })), "{said}");
        // Every outcome is an Activity entry under who asked, a refusal with why and without the name typed.
        let entries = app.store.audit_page("Privacy mask lift approved", 0, 100).0;
        assert!(entries.iter().any(|e| e.success && e.user == "anna" && e.detail.ends_with("; approved by lea")), "{:?}", entries.iter().map(|e| &e.detail).collect::<Vec<_>>());
        assert!(entries.iter().any(|e| !e.success && e.detail.ends_with(&format!("({})", NOT_YOURSELF.trim_end_matches('.')))));
        assert!(entries.iter().any(|e| !e.success && e.detail.ends_with(&format!("({})", APPROVER_MAY_NOT.trim_end_matches('.')))));
        assert!(entries.iter().filter(|e| !e.success).all(|e| !e.detail.contains("ben")));
        assert!(!crate::log::seen().join("").contains("Approve-Secret-8830"));
        assert!(app.store.audit_page("", 0, 100).0.iter().all(|e| !e.detail.contains("Approve-Secret-8830")));
    }

    /// "viewer" sees evidence locks, "keeper" may set and lift them, "nobody" nothing.
    fn milestone_with_locks() -> (String, Sent) {
        let sent = Arc::new(Mutex::new(vec![]));
        let log = sent.clone();
        let one = format!("<MarkedData><Created>2026-12-17T20:00:00Z</Created><Description>Gate</Description><DeviceIds xmlns:a=\"http://schemas.microsoft.com/2003/10/Serialization/Arrays\"><a:guid>{CAM1}</a:guid></DeviceIds><EndTime>2026-12-17T19:40:00Z</EndTime><Header>Case 12</Header><Id>{LOCK}</Id><Reference>no.000012</Reference><RetentionExpire>9999-12-31T23:59:59.9999999</RetentionExpire><RetentionOption><RetentionOptionType>Indefinite</RetentionOptionType><RetentionUnits>-1</RetentionUnits></RetentionOption><StartTime>2026-12-17T19:30:00Z</StartTime><UseRetention>true</UseRetention><User>[BASIC]\\anna</User></MarkedData>");
        let base = stand_in(move |head, body| {
            let line = head.lines().next().unwrap_or("").to_string();
            if line.contains("/IDP/connect/token") {
                let user = body.split('&').find_map(|pair| pair.strip_prefix("username=")).unwrap_or("").to_string();
                return (200, json!({ "access_token": user, "expires_in": 3600 }).to_string());
            }
            let user = head.lines().find_map(|l| l.to_lowercase().starts_with("authorization:").then(|| l.rsplit(' ').next().unwrap_or("").trim().to_string())).unwrap_or_default();
            if line.contains("ServerCommandServiceOAuth.svc") {
                let method = head.lines().find_map(|l| l.to_lowercase().starts_with("soapaction:").then(|| l.rsplit('/').next().unwrap_or("").trim().trim_matches('"').to_string())).unwrap_or_default();
                let envelope = |inner: String| format!("<s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\"><s:Body><{method}Response xmlns=\"http://videoos.net/2/XProtectCSServerCommand\">{inner}</{method}Response></s:Body></s:Envelope>");
                if method != "Login" {
                    log.lock().unwrap().push((user.clone(), method.clone()));
                }
                // What a lock is made with is taken as Milestone's clients send it, or refused.
                if method == "MarkedDataCreate" && !(body.contains("<markedDataType>2</markedDataType>") && body.contains("<useRetention>true</useRetention>") && body.contains("<reference>no.000013</reference>") && body.contains("<header>Gate &lt;1&gt;</header>")) {
                    return (200, envelope("<MarkedDataCreateResult><Status>Failed</Status></MarkedDataCreateResult>".into()));
                }
                return match method.as_str() {
                    "Login" => (200, crate::recorders::tests::LOGIN_REPLY.into()),
                    // "boss" has a full first page of newer locks: the one in the range is on the second page.
                    "MarkedDataSearch" if user == "boss" && body.contains("<pageIndex>0</pageIndex>") => {
                        let newer = one.replace("Case 12", "Later").replace("2026-12-17T19:30:00Z", "2026-12-18T10:00:00Z").replace("2026-12-17T19:40:00Z", "2026-12-18T10:10:00Z");
                        (200, envelope(format!("<MarkedDataSearchResult>{}</MarkedDataSearchResult>", newer.repeat(500))))
                    }
                    "MarkedDataSearch" => (200, envelope(format!("<MarkedDataSearchResult>{one}</MarkedDataSearchResult>"))),
                    "MarkedDataGet" => (200, envelope(format!("<MarkedDataGetResult>{}</MarkedDataGetResult>", one.trim_start_matches("<MarkedData>").trim_end_matches("</MarkedData>")))),
                    "MarkedDataGetNewReference" => (200, envelope("<MarkedDataGetNewReferenceResult><Reference>no.000013</Reference></MarkedDataGetNewReferenceResult>".into())),
                    "MarkedDataCreate" => (200, envelope(format!("<MarkedDataCreateResult><FaultDevices/>{one}<Status>Success</Status></MarkedDataCreateResult>"))),
                    "MarkedDataDelete" => (200, envelope("<MarkedDataDeleteResult><MarkedDataResult><FaultDevices/><Status>Success</Status></MarkedDataResult></MarkedDataDeleteResult>".into())),
                    _ => (500, envelope("<s:Fault><faultstring>Unknown</faultstring></s:Fault>".into())),
                };
            }
            let path = line.split(' ').nth(1).unwrap_or("").trim_start_matches("/api/rest/v1/").to_string();
            let admin = user == "service" || user == "boss";
            let mask = match user.as_str() { "viewer" => 1 + 32768, "keeper" => 1 + 16384 + 32768 + 65536, _ => 0 };
            let answer = match path.as_str() {
                "sites" => json!({ "array": [{ "name": "stand-in", "version": "26.2" }] }),
                "securitynamespaces" => json!({ "array": [{ "id": CAMERA_NS, "resourceType": "cameras", "securityActions": [{ "name": "GENERIC_READ", "securityMask": 1 }, { "name": "CREATE_EVIDENCE_LOCK", "securityMask": 16384 }, { "name": "READ_EVIDENCE_LOCK", "securityMask": 32768 }, { "name": "DELETE_EVIDENCE_LOCK", "securityMask": 65536 }] }] }),
                p if p == format!("effectivePermissions/{CAMERA_NS}") => json!({ "data": { "isAdministrator": admin, "objectPermissions": if admin { vec![] } else { vec![json!({ "id": CAM1, "mask": mask })] } } }),
                p if p.starts_with("effectivePermissions/") => json!({ "data": { "isAdministrator": admin, "objectPermissions": [] } }),
                p if p == format!("cameras/{CAM1}") => json!({ "data": { "id": CAM1, "name": "Yard" } }),
                _ => json!({ "array": [] }),
            };
            (200, answer.to_string())
        });
        (base, sent)
    }

    #[tokio::test]
    async fn evidence_locks_are_read_set_and_lifted_with_the_users_own_login_only_by_who_may() {
        let (base, sent) = milestone_with_locks();
        let (app, at) = served("locks", Some(&base), true).await;
        for (user, admin) in [("boss", true), ("keeper", false), ("viewer", false), ("nobody", false)] {
            sign_in(&app, user, user, admin, &base);
        }
        let headers = |user: &str| [("Cookie".to_string(), format!("oxc_session={user}")), ("Content-Type".to_string(), "application/json".to_string())];
        let go = |user: &'static str, method: &'static str, path: String, body: String| async move {
            let h = headers(user);
            let h: Vec<(&str, &str)> = h.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
            ask(at, method, &path, &h, &body).await
        };
        let list = format!("/api/locks?cameras={CAM1}&from=1797535000000&to=1797537000000");
        let (status, body) = go("viewer", "GET", list.clone(), String::new()).await;
        let read: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(status, 200, "{body}");
        assert_eq!((&read["locks"][0]["header"], &read["locks"][0]["until"], &read["may"][CAM1]), (&json!("Case 12"), &Value::Null, &json!({ "add": false, "delete": false })));
        // Who may not see the evidence locks of the camera gets none, and Milestone is not asked.
        assert_eq!(serde_json::from_str::<Value>(&go("nobody", "GET", list.clone(), String::new()).await.1).unwrap()["locks"], json!([]));
        // A lock that does not touch the range is not handed out.
        assert_eq!(serde_json::from_str::<Value>(&go("viewer", "GET", format!("/api/locks?cameras={CAM1}&from=1797537000000&to=1797538000000"), String::new()).await.1).unwrap()["locks"], json!([]));
        assert_eq!(*sent.lock().unwrap(), vec![("viewer".to_string(), "MarkedDataSearch".to_string()), ("viewer".to_string(), "MarkedDataSearch".to_string())]);
        // More locks than a page: the search goes on to the next page for an older range, and says the list is whole.
        let (_, body) = go("boss", "GET", list.clone(), String::new()).await;
        let read: Value = serde_json::from_str(&body).unwrap();
        assert_eq!((read["locks"].as_array().map(Vec::len), &read["locks"][0]["header"], &read["cut"]), (Some(1), &json!("Case 12"), &json!(false)));
        assert_eq!(sent.lock().unwrap().iter().filter(|(u, _)| u == "boss").count(), 2);
        // All of them, whenever they are: the lock outside the range above too; times are then not asked for.
        let all: Value = serde_json::from_str(&go("viewer", "GET", format!("/api/locks?cameras={CAM1}&all"), String::new()).await.1).unwrap();
        assert_eq!((&all["locks"][0]["header"], &all["cut"]), (&json!("Case 12"), &json!(false)));
        assert_eq!(go("viewer", "GET", format!("/api/locks?cameras={CAM1}"), String::new()).await.0, 400);
        sent.lock().unwrap().clear();

        let now = chrono::Utc::now().timestamp_millis();
        let new = json!({ "cameras": [CAM1], "header": "Gate <1>", "description": "", "begin": now - 600_000, "end": now - 540_000, "until": null }).to_string();
        let one = format!("/api/locks/{LOCK}");
        assert_eq!(go("viewer", "POST", "/api/locks".into(), new.clone()).await, (403, "You may not lock evidence of this camera.".into()));
        assert_eq!(go("viewer", "DELETE", one.clone(), String::new()).await, (403, "You may not lift the evidence locks of this camera.".into()));
        assert!(!sent.lock().unwrap().iter().any(|(_, m)| ["MarkedDataCreate", "MarkedDataDelete", "MarkedDataGetNewReference"].contains(&m.as_str())));
        // A header of spaces, a span to come and a key Milestone does not get are refused before anything is sent.
        assert_eq!(go("keeper", "POST", "/api/locks".into(), new.replace("\"Gate <1>\"", "\"  \"")).await.0, 400);
        assert_eq!(go("keeper", "POST", "/api/locks".into(), new.replace(&format!("\"begin\":{}", now - 600_000), &format!("\"begin\":{}", now + 600_000))).await.0, 400);
        assert_eq!(go("keeper", "POST", "/api/locks".into(), new.replace("\"until\":null", "\"until\":null,\"type\":1")).await.0, 422);

        assert_eq!(go("keeper", "POST", "/api/locks".into(), new).await.0, 200);
        assert_eq!(go("keeper", "DELETE", one, String::new()).await.0, 200);
        let theirs: Vec<String> = sent.lock().unwrap().iter().filter(|(u, _)| u == "keeper").map(|(_, m)| m.clone()).collect();
        assert_eq!(theirs, ["MarkedDataGetNewReference", "MarkedDataCreate", "MarkedDataGet", "MarkedDataDelete"]);
        for (action, detail) in [("Evidence lock set", "Yard: “Gate <1>”, "), ("Evidence lock lifted", "Yard: “Case 12”, 2026-12-17T")] {
            let entries: Vec<_> = app.store.audit_page(action, 0, 10).0.into_iter().filter(|e| e.action == action).collect();
            assert!(entries.len() == 1 && entries[0].success && entries[0].detail.starts_with(detail), "{action}: {:?}", entries.iter().map(|e| &e.detail).collect::<Vec<_>>());
        }
        assert!(app.store.audit_page("kept until it is lifted", 0, 10).0.iter().any(|e| e.action == "Evidence lock set"));
    }

    /// A write of a patrolling profile as 2026 R2 takes it: presets only through the two tasks and by their place in a `PATCH`,
    /// a time that is not written as a whole number stored as 0, an end only with its movement.
    fn patrolling(all: &mut Vec<Value>, method: &str, path: &str, body: Value) -> (u16, String) {
        let whole = |v: &Value| if v.is_u64() { v.clone() } else { json!(0) };
        let refused = |said: &str| (400, json!({ "error": { "details": [{ "errorText": said }] } }).to_string());
        if method == "DELETE" {
            all.retain(|p| !path.ends_with(p["id"].as_str().unwrap()));
        } else if path.starts_with("cameras/") {
            if body.get("patrollingEntry").is_some() {
                return (404, json!({ "error": { "details": [{ "errorText": "Element group not found" }] } }).to_string());
            }
            let made = json!({ "id": ROUND, "name": body["name"], "description": body["description"], "customizeTransitions": false, "initSpeed": 1, "initTransitionTime": 3, "endPresetId": "", "endSpeed": null, "endTransitionTime": 0 });
            all.push(made.clone());
            return (201, json!({ "result": made }).to_string());
        } else {
            let profile = &mut all[0];
            let mut entries = profile["patrollingEntry"].as_array().cloned().unwrap_or_default();
            if path.ends_with("?task=AddPatrollingEntry") {
                if body["presetId"] == json!(DOOR) {
                    return refused("No more of these");
                }
                entries.push(json!({ "order": body["order"], "presetId": body["presetId"], "waitTime": whole(&body["waitTime"]), "speed": 1, "transitionTime": 3 }));
            } else if path.ends_with("?task=RemovePatrollingEntry") {
                entries.remove(body["itemSelection"].as_str().unwrap().trim_start_matches("PatrollingEntry[").trim_end_matches(']').parse().unwrap());
            } else {
                for (key, v) in body.as_object().unwrap() {
                    match key.as_str() {
                        "patrollingEntry" => for (entry, change) in entries.iter_mut().zip(v.as_array().unwrap()) {
                            for (key, v) in change.as_object().unwrap() {
                                entry[key.as_str()] = if key.ends_with("Time") { whole(v) } else { v.clone() };
                            }
                        },
                        "endPresetId" if *v != json!("") && !body["endTransitionTime"].is_u64() => return refused("End position: Transition time - Not an valid transition value"),
                        _ => profile[key.as_str()] = v.clone(),
                    }
                }
            }
            profile["patrollingEntry"] = json!(entries);
        }
        (200, json!({ "result": { "state": "Success" } }).to_string())
    }

    const ROUND: &str = "bbbbbbbb-0000-4000-8000-000000000001";
    const GATE: &str = "aaaaaaaa-0000-4000-8000-000000000001";
    const RAMP: &str = "aaaaaaaa-0000-4000-8000-000000000002";
    const DOOR: &str = "aaaaaaaa-0000-4000-8000-000000000003";

    fn three_presets() -> Value {
        let preset = |id: &str, name: &str, locked: bool, default: bool| json!({ "id": id, "name": name, "description": "", "pan": 0.5, "tilt": 0.25, "zoom": 0.0, "locked": locked, "defaultPreset": default });
        json!([preset(GATE, "Gate 10", false, true), preset(RAMP, "Gate 2", false, false), preset(DOOR, "Door", true, false)])
    }

    #[tokio::test]
    async fn presets_are_listed_by_name_with_what_the_user_may_do_and_changed_only_by_who_may() {
        let (base, _, writes) = milestone_with_presets(three_presets());
        let (app, at) = served("presets-rights", Some(&base), true).await;
        for (user, admin) in [("boss", true), ("keeper", false), ("guard", false), ("nobody", false)] {
            sign_in(&app, user, user, admin, &base);
        }
        let list = |user: &'static str| async move { ask_cookie(at, "GET", &format!("/api/presets/{CAM1}"), &[("Cookie", &format!("oxc_session={user}"))], "").await };
        let (status, all, _) = list("boss").await;
        assert_eq!((status, all["items"].as_array().unwrap().iter().map(|p| p["name"].as_str().unwrap()).collect::<Vec<_>>()), (200, vec!["Door", "Gate 2", "Gate 10"]));
        assert_eq!((&all["items"][0]["locked"], &all["items"][2]["default"], &all["may"]), (&json!(true), &json!(true), &json!({ "go": true, "edit": true, "lock": true })));
        assert_eq!(list("keeper").await.1["may"], json!({ "go": false, "edit": true, "lock": false }));
        assert_eq!(list("guard").await.1["may"], json!({ "go": true, "edit": false, "lock": false }));
        assert_eq!(list("nobody").await.0, 404);

        // Who may only send the camera there changes nothing, and who may only change them does not send it.
        let whole = json!({ "name": "New", "position": { "pan": 0, "tilt": 0, "zoom": 0 } }).to_string();
        let of = |path: &str| format!("/api/presets/{CAM1}{path}");
        for (method, path, body) in [("POST", of(""), whole.as_str()), ("PUT", of(&format!("/{GATE}")), "{\"name\":\"X\"}"), ("DELETE", of(&format!("/{GATE}")), ""), ("POST", of(&format!("/{GATE}/default")), ""), ("POST", of("/import"), ""), ("GET", of("/position"), "")] {
            assert_eq!(ask(at, method, &path, &[("Cookie", "oxc_session=guard"), ("Content-Type", "application/json")], body).await, (403, "Milestone does not allow you to change the presets of this camera".into()), "{method} {path}");
        }
        assert_eq!(ask(at, "POST", &of("/go"), &[("Cookie", "oxc_session=keeper"), ("Content-Type", "application/json")], "{\"name\":\"Gate 2\"}").await, (403, crate::ptz::NO_PRESET.into()));
        // A locked one, and the lock itself, are for who may lock; the refusal is in Activity with its reason.
        for (method, path, body) in [("PUT", of(&format!("/{DOOR}")), "{\"name\":\"X\"}"), ("DELETE", of(&format!("/{DOOR}")), ""), ("POST", of(&format!("/{DOOR}/default")), ""), ("POST", of("/import"), ""), ("PUT", of(&format!("/{GATE}")), "{\"locked\":true}")] {
            assert_eq!(ask(at, method, &path, &[("Cookie", "oxc_session=keeper"), ("Content-Type", "application/json")], body).await.0, 403, "{method} {path}");
        }
        assert!(writes.lock().unwrap().is_empty(), "{:?}", writes.lock().unwrap());
        let deleted = app.store.audit_page("PTZ preset deleted", 0, 10).0;
        assert_eq!((deleted.len(), deleted[0].success, deleted[0].detail.as_str()), (1, false, &*format!("Yard: {DOOR} (This preset is locked, and Milestone does not allow you to change locked presets)")));
    }

    #[tokio::test]
    async fn a_preset_is_made_changed_made_the_default_and_deleted_with_one_entry_each() {
        let (base, kept, writes) = milestone_with_presets(three_presets());
        let (app, at) = served("presets-writes", Some(&base), true).await;
        sign_in(&app, "keeper", "keeper", false, &base);
        let send = |method: &'static str, path: String, body: Value| async move {
            ask(at, method, &format!("/api/presets/{CAM1}{path}"), &[("Cookie", "oxc_session=keeper"), ("Content-Type", "application/json")], &if body.is_null() { String::new() } else { body.to_string() }).await
        };
        let entry = |what: &str| { let e = app.store.audit_page(what, 0, 10).0; (e.len(), e[0].success, e[0].detail.clone()) };
        let last = || writes.lock().unwrap().last().cloned().unwrap();
        let at_gate = json!({ "pan": -0.5, "tilt": 0.1, "zoom": 1 });

        // Nothing but what is listed, in its bounds, and no name twice on a camera.
        for (body, said) in [
            (json!({ "name": "A" }), "A preset needs a position"),
            (json!({ "name": " ", "position": at_gate }), "A preset needs a name of up to 256 characters."),
            (json!({ "name": "A", "position": { "pan": 1.5, "tilt": 0, "zoom": 0 } }), "This is not a position of a camera"),
            (json!({ "name": "A", "position": { "pan": 0, "tilt": 0, "zoom": -0.1 } }), "This is not a position of a camera"),
            (json!({ "name": "A", "description": "x".repeat(1025), "position": at_gate }), "A description has at most 1024 characters."),
        ] {
            assert_eq!(send("POST", String::new(), body).await, (400, said.into()));
        }
        assert_eq!(send("PUT", format!("/{GATE}"), json!({ "defaultPreset": true })).await.0, 422);
        assert!(app.store.audit_page("PTZ preset", 0, 10).0.is_empty());
        assert_eq!(send("POST", String::new(), json!({ "name": "gate 2", "position": at_gate })).await, (409, "This camera has a preset named “gate 2” already.".into()));
        assert_eq!(entry("PTZ preset created"), (1, false, "Yard: gate 2 (This camera has a preset named “gate 2” already)".into()));
        assert!(writes.lock().unwrap().is_empty());

        // Every key goes along, with the user's own login.
        assert_eq!(send("POST", String::new(), json!({ "name": " Car park ", "position": at_gate })).await.0, 200);
        assert_eq!(last(), ("keeper".into(), format!("POST cameras/{CAM1}/ptzPresets"), json!({ "name": "Car park", "description": "", "locked": false, "pan": -0.5, "tilt": 0.1, "zoom": 1.0 })));
        assert_eq!(entry("PTZ preset created"), (2, true, "Yard: Car park".into()));

        // A change sends what is another than before, and says both.
        assert_eq!(send("PUT", format!("/{GATE}"), json!({ "name": "Main gate", "description": "" })).await.0, 200);
        assert_eq!(last().1 + &last().2.to_string(), format!("PATCH cameras/{CAM1}/ptzPresets/{GATE}{{\"name\":\"Main gate\"}}"));
        assert_eq!(entry("PTZ preset changed"), (1, true, "Yard: Gate 10; name: \"Gate 10\" -> \"Main gate\"".into()));
        assert_eq!(send("PUT", format!("/{GATE}"), json!({ "name": "Gate 10" })).await.0, 200);
        assert_eq!(entry("PTZ preset changed").0, 1, "nothing was changed");
        assert_eq!(send("PUT", format!("/{GATE}"), json!({ "name": "GATE 2" })).await.0, 409);
        assert_eq!(send("PUT", format!("/{GATE}"), json!({ "position": { "pan": 0.5, "tilt": 0.5, "zoom": 0 } })).await.0, 200);
        assert_eq!((last().2, entry("PTZ preset changed").2), (json!({ "tilt": 0.5 }), "Yard: Gate 10; tilt: 0.25 -> 0.5".into()));

        // The task carries the preset it is about, never an empty body.
        assert_eq!(send("POST", format!("/{RAMP}/default"), Value::Null).await.0, 200);
        assert_eq!(last(), ("keeper".into(), format!("POST cameras/{CAM1}/ptzPresets?task=DefaultPtzPreset"), json!({ "itemSelection": { "type": "ptzPresets", "id": RAMP } })));
        assert_eq!(entry("PTZ preset made the default"), (1, true, "Yard: Gate 2".into()));

        // The rules that name a preset are said before and written down after.
        let (_, used, _) = ask_cookie(at, "GET", &format!("/api/presets/{CAM1}/{RAMP}/usedby"), &[("Cookie", "oxc_session=keeper")], "").await;
        assert_eq!(used["users"], json!([{ "kind": "rule", "id": "r-1", "name": "Night round" }]));
        assert_eq!(send("DELETE", format!("/{RAMP}"), Value::Null).await.0, 200);
        assert_eq!(entry("PTZ preset deleted"), (1, true, "Yard: Gate 2; named by “Night round”".into()));
        assert!(!kept.lock().unwrap().iter().any(|p| p["id"] == json!(RAMP)));
        assert_eq!(send("DELETE", format!("/{RAMP}"), Value::Null).await, (404, "This preset no longer exists".into()));
        assert_eq!(entry("PTZ preset deleted").0, 2);
    }

    #[tokio::test]
    async fn the_presets_of_the_camera_replace_those_there_only_once_they_were_fetched() {
        let (base, kept, writes) = milestone_with_presets(three_presets());
        let (app, at) = served("presets-import", Some(&base), true).await;
        sign_in(&app, "boss", "boss", true, &base);
        let me = [("Cookie", "oxc_session=boss"), ("Content-Type", "application/json")];
        let of = |path: &str| format!("/api/presets/{CAM1}{path}");
        let entry = || { let e = app.store.audit_page("PTZ presets taken over from the camera", 0, 10).0; (e.len(), e[0].success, e[0].detail.clone()) };
        let sent = || writes.lock().unwrap().iter().map(|(user, what, body)| format!("{user} {what} {body}")).collect::<Vec<_>>();
        let call = |session: u32| format!("boss POST cameras/{CAM1}/ptzPresets?task=GetDevicePresets {{\"sessionDataId\":{session}}}");

        // What is lost is said before: how many, and who names one.
        let (_, used, _) = ask_cookie(at, "GET", &of("/usedby"), &me[..1], "").await;
        assert_eq!(used, json!({ "presets": 3, "users": [{ "kind": "rule", "id": "r-1", "name": "Night round" }] }));

        // A fetch that failed replaces nothing.
        kept.lock().unwrap()[0]["name"] = json!("Unreachable");
        assert_eq!(ask(at, "POST", &of("/import"), &me, "").await.0, 400);
        assert_eq!((sent(), kept.lock().unwrap().len(), entry().1), (vec![call(0)], 3, false));

        kept.lock().unwrap()[0]["name"] = json!("Gate 10");
        writes.lock().unwrap().clear();
        assert_eq!(ask(at, "POST", &of("/import"), &me, "").await.0, 200);
        assert_eq!(sent(), [call(0), call(7)]);
        assert_eq!(entry(), (2, true, "Yard: 1 taken over, 3 replaced; named by “Night round”".into()));

        // One stored in the camera keeps its position here, and may be renamed.
        let (_, list, _) = ask_cookie(at, "GET", &of(""), &me[..1], "").await;
        assert_eq!((&list["items"][0]["name"], &list["items"][0]["device"]), (&json!("From the camera"), &json!(true)));
        let one = of("/aaaaaaaa-0000-4000-8000-000000000007");
        assert_eq!(ask(at, "PUT", &one, &me, &json!({ "position": { "pan": 1, "tilt": 0, "zoom": 0 } }).to_string()).await.0, 409);
        assert_eq!(ask(at, "PUT", &one, &me, "{\"name\":\"Yard door\"}").await.0, 200);
    }

    #[tokio::test]
    async fn a_patrolling_profile_is_written_in_the_steps_milestone_takes_and_read_back() {
        let (base, _, writes) = milestone_with_presets(three_presets());
        let (app, at) = served("patrols-writes", Some(&base), true).await;
        sign_in(&app, "keeper", "keeper", false, &base);
        sign_in(&app, "guard", "guard", false, &base);
        let send = |method: &'static str, path: String, body: Value| async move {
            ask(at, method, &format!("/api/{path}"), &[("Cookie", "oxc_session=keeper"), ("Content-Type", "application/json")], &if body.is_null() { String::new() } else { body.to_string() }).await
        };
        let list = || async move { ask_cookie(at, "GET", &format!("/api/patrols/{CAM1}"), &[("Cookie", "oxc_session=keeper")], "").await.1 };
        let entry = |what: &str| { let e = app.store.audit_page(what, 0, 20).0; (e.len(), e[0].success, e[0].detail.clone()) };
        let sent = |from: usize| writes.lock().unwrap()[from..].iter().map(|(_, what, body)| format!("{} {body}", what.replace(CAM1, "cam").replace(ROUND, "round"))).collect::<Vec<_>>();
        let (all, one) = (format!("patrols/{CAM1}"), format!("patrols/{CAM1}/{ROUND}"));
        let short = |stops: Value| json!({ "name": "Round", "stops": stops });

        // Nothing but what is listed, in its bounds; half a second would be stored as none at all.
        for (body, status) in [
            (short(json!([])), 400), (short(json!([{ "preset": GATE, "wait": 86_401 }])), 400), (short(json!([{ "preset": GATE, "wait": 7.5 }])), 422), (short(json!([{ "preset": "gate", "wait": 7 }])), 400),
            (short(json!(vec![json!({ "preset": GATE, "wait": 1 }); 51])), 400), (json!({ "name": " ", "stops": [{ "preset": GATE, "wait": 1 }] }), 400), (json!({ "name": "Round", "stops": [{ "preset": GATE, "wait": 1 }], "initSpeed": 1 }), 422),
            (json!({ "name": "Round", "stops": [{ "preset": GATE, "wait": 1 }], "end": { "preset": GATE, "speed": 1, "time": 0 } }), 400), (json!({ "name": "Round", "transitions": true, "first": { "speed": 1.1, "time": 3 }, "stops": [{ "preset": GATE, "wait": 1 }] }), 400),
        ] {
            assert_eq!(send("POST", all.clone(), body.clone()).await.0, status, "{body}");
        }
        assert!(app.store.audit_page("Patrolling profile", 0, 10).0.is_empty());
        // A preset of another camera.
        assert_eq!(send("POST", all.clone(), short(json!([{ "preset": ROUND, "wait": 1 }]))).await, (409, "A preset of this patrolling profile no longer exists on this camera.".into()));
        assert!(writes.lock().unwrap().is_empty());

        // New: without presets, then one by one, then what Milestone sets otherwise.
        let whole = json!({ "name": " Round ", "description": "", "stops": [{ "preset": GATE, "wait": 5 }, { "preset": RAMP, "wait": 10 }], "end": { "preset": GATE, "speed": 0.5, "time": 2 } });
        assert_eq!(send("POST", all.clone(), whole).await.0, 200);
        assert_eq!(sent(0), [
            "POST cameras/cam/patrollingProfiles {\"name\":\"Round\",\"description\":\"\"}".to_string(),
            format!("POST patrollingProfiles/round?task=AddPatrollingEntry {{\"order\":0,\"presetId\":\"{GATE}\",\"waitTime\":5}}"),
            format!("POST patrollingProfiles/round?task=AddPatrollingEntry {{\"order\":1,\"presetId\":\"{RAMP}\",\"waitTime\":10}}"),
            format!("PATCH patrollingProfiles/round {{\"endPresetId\":\"{GATE}\",\"endSpeed\":0.5,\"endTransitionTime\":2}}"),
        ]);
        assert_eq!(entry("Patrolling profile created"), (2, true, "Yard: Round; presets: “Gate 10” for 5 s, “Gate 2” for 10 s; at the end: “Gate 10”, speed 0.5, 2 s".into()));
        let kept = list().await;
        assert_eq!(kept["items"][0], json!({ "id": ROUND, "name": "Round", "description": "", "transitions": false, "first": null, "stops": [{ "preset": GATE, "wait": 5, "next": null }, { "preset": RAMP, "wait": 10, "next": null }], "end": { "preset": GATE, "speed": 0.5, "time": 2 } }));
        assert_eq!((&kept["may"], kept["presets"][0]["name"].as_str()), (&json!({ "go": false, "edit": true }), Some("Door")));
        assert_eq!(send("POST", all.clone(), short(json!([{ "preset": GATE, "wait": 1 }]))).await, (409, "This camera has a patrolling profile named “Round” already.".into()));

        // The same again is no write and no entry.
        let before = writes.lock().unwrap().len();
        assert_eq!(send("PUT", one.clone(), json!({ "name": "Round", "stops": [{ "preset": GATE, "wait": 5 }, { "preset": RAMP, "wait": 10 }], "end": { "preset": GATE, "speed": 0.5, "time": 2 } })).await.0, 200);
        assert!(writes.lock().unwrap().len() == before && app.store.audit_page("Patrolling profile changed", 0, 10).0.is_empty());
        // Another order and one less: what differs by its place, then the last is taken away.
        assert_eq!(send("PUT", one.clone(), json!({ "name": "Round", "transitions": true, "first": { "speed": 0.5, "time": 4 }, "stops": [{ "preset": RAMP, "wait": 5, "next": { "speed": 1, "time": 9 } }] })).await.0, 200);
        assert_eq!(sent(before), [
            format!("PATCH patrollingProfiles/round {{\"customizeTransitions\":true,\"initSpeed\":0.5,\"initTransitionTime\":4,\"endPresetId\":\"\",\"patrollingEntry\":[{{\"presetId\":\"{RAMP}\",\"transitionTime\":9}}]}}"),
            "POST patrollingProfiles/round?task=RemovePatrollingEntry {\"itemSelection\":\"PatrollingEntry[1]\"}".to_string(),
        ]);
        assert_eq!(entry("Patrolling profile changed"), (1, true, "Yard: Round; presets: “Gate 10” for 5 s, “Gate 2” for 10 s -> “Gate 2” for 5 s, then speed 1, 9 s; first movement: plain -> speed 0.5, 4 s; at the end: “Gate 10”, speed 0.5, 2 s -> nothing".into()));

        // A preset it goes to is not deleted, and the question before says who uses it.
        let used = |path: String| async move { ask_cookie(at, "GET", &format!("/api/{path}/usedby"), &[("Cookie", "oxc_session=keeper")], "").await.1["users"].clone() };
        assert_eq!(used(format!("presets/{CAM1}/{RAMP}")).await, json!([{ "kind": "patrol", "id": ROUND, "name": "Round" }, { "kind": "rule", "id": "r-1", "name": "Night round" }]));
        assert_eq!(send("DELETE", format!("presets/{CAM1}/{RAMP}"), Value::Null).await, (409, "This preset is used by the patrolling profile “Round”. Take it out there first.".into()));
        assert_eq!(used(one.clone()).await, json!([{ "kind": "rule", "id": "r-2", "name": "Patrol at night" }]));

        // Who may only send the camera somewhere changes none; who may only change them starts none.
        for (who, method, path, said) in [("guard", "DELETE", one.clone(), "Milestone does not allow you to change the patrolling profiles of this camera"), ("keeper", "POST", format!("{one}/start"), "Milestone does not allow you to start or stop patrolling with this camera"), ("keeper", "POST", format!("{one}/stop"), "Milestone does not allow you to start or stop patrolling with this camera")] {
            assert_eq!(ask(at, method, &format!("/api/{path}"), &[("Cookie", &format!("oxc_session={who}")), ("Content-Type", "application/json")], "").await, (403, said.into()), "{who} {path}");
        }
        assert_eq!(send("DELETE", one.clone(), Value::Null).await.0, 200);
        assert_eq!(entry("Patrolling profile deleted"), (2, true, "Yard: Round; named by “Patrol at night”".into()));
        assert_eq!(list().await["items"], json!([]));

        // One that Milestone does not take whole is not left half made.
        assert_eq!(send("POST", all, short(json!([{ "preset": GATE, "wait": 1 }, { "preset": DOOR, "wait": 1 }]))).await.0, 400);
        let (_, ok, detail) = entry("Patrolling profile created");
        assert!(!ok && detail.contains("; it was deleted again (") && detail.contains("no more of these"), "{detail}");
        assert_eq!(list().await["items"], json!([]));
    }

    #[tokio::test]
    async fn maps_are_made_by_administrators_seen_by_their_roles_and_audited() {
        let (base, milestone) = views_milestone();
        let (app, at) = served("maps", Some(&base), true).await;
        sign_in(&app, "anna", "anna", false, &base);
        let admin = [("Cookie", "oxc_session=tok"), ("Content-Type", "application/json")];
        let anna = [("Cookie", "oxc_session=anna"), ("Content-Type", "application/json")];
        let all = "/api/viewitems/maps";
        let one = |id: &Value| format!("/api/viewitems/maps/{}", id.as_str().unwrap());
        let plan = json!({ "name": "Ground floor", "kind": "floorplan", "roles": [XV_GUARDS.to_uppercase()], "items": { "cameras": [{ "camera": XV_CAM, "kind": "dome", "x": 0.2, "y": 0.4, "cone": { "dir": 90, "angle": 120, "range": 0.3 } }] } });
        // Not for who is no administrator, reading included.
        assert_eq!(ask(at, "GET", all, &anna, "").await, (403, ADMIN_ONLY.into()));
        assert_eq!(ask(at, "POST", all, &anna, &plan.to_string()).await, (403, ADMIN_ONLY.into()));
        // Checked: the kind, the cone, a role Milestone has.
        assert_eq!(ask(at, "POST", all, &admin, &json!({ "name": "No kind" }).to_string()).await, (400, "A map is a floor plan or a geographic map.".into()));
        let wide = json!({ "name": "Wide", "kind": "floorplan", "items": { "cameras": [{ "camera": XV_CAM, "x": 0.2, "y": 0.4, "cone": { "angle": 400, "range": 0.3 } }] } });
        assert_eq!(ask(at, "POST", all, &admin, &wide.to_string()).await.0, 400);
        assert_eq!(ask(at, "POST", all, &admin, &json!({ "name": "Ghost", "kind": "geo", "roles": ["eeeeeeee-0000-4000-8000-000000000009"] }).to_string()).await, (400, "A role of this map is not known to Milestone. Choose it again.".into()));
        assert!(app.store.map_heads().is_empty());
        let (status, made) = ask_json(at, "POST", all, &admin, &plan.to_string()).await;
        assert_eq!((status, &made["roles"], &made["items"]["cameras"][0]["cone"]["angle"]), (200, &json!([XV_GUARDS]), &json!(120.0)), "{made}");
        assert_eq!(ask(at, "POST", all, &admin, &json!({ "name": "ground FLOOR", "kind": "geo" }).to_string()).await.0, 409);
        let link = json!({ "name": "Upstairs", "icon": "stairs", "target": made["id"], "x": 0.5, "y": 0.5 });
        let (_, night) = ask_json(at, "POST", all, &admin, &json!({ "name": "Night plan", "kind": "floorplan", "roles": [XV_NIGHT], "items": { "links": [link] } }).to_string()).await;
        let (_, geo) = ask_json(at, "POST", all, &admin, &json!({ "name": "Campus", "kind": "geo", "roles": [XV_GUARDS], "items": { "links": [
            { "name": "Night building", "target": night["id"], "x": 16.37, "y": 48.21 }, { "name": "Main", "target": made["id"], "x": 16.38, "y": 48.22, "start": { "x": 0.5, "y": 0.5, "zoom": 1 } }, { "name": "Gone", "target": Uuid::new_v4().to_string(), "x": 16.39, "y": 48.23 }] } }).to_string()).await;
        // A user sees the maps of their roles, an administrator every one; the list holds no items.
        let (_, seen) = ask_json(at, "GET", "/api/viewing/maps", &anna, "").await;
        assert_eq!(seen["items"].as_array().unwrap().iter().map(|d| d["name"].as_str().unwrap()).collect::<Vec<_>>(), ["Campus", "Ground floor"]);
        assert!(seen["items"][0].get("items").is_none());
        assert_eq!(ask_json(at, "GET", "/api/viewing/maps", &admin, "").await.1["items"].as_array().unwrap().len(), 3);
        let shown = |id: &Value| format!("/api/viewing/maps/{}", id.as_str().unwrap());
        assert_eq!(ask(at, "GET", &shown(&night["id"]), &anna, "").await, (403, "This map is not shared with you.".into()));
        assert_eq!(ask(at, "GET", &shown(&json!(Uuid::new_v4().to_string())), &anna, "").await.0, 404);
        // The cameras Milestone does not let her read are not drawn; a link to a map she does not see does not open and names nothing.
        let (_, floor) = ask_json(at, "GET", &shown(&made["id"]), &anna, "").await;
        assert_eq!(floor["items"]["cameras"], json!([]), "{floor}");
        assert_eq!(ask_json(at, "GET", &shown(&made["id"]), &admin, "").await.1["items"]["cameras"].as_array().unwrap().len(), 1);
        let (_, campus) = ask_json(at, "GET", &shown(&geo["id"]), &anna, "").await;
        let links = campus["items"]["links"].as_array().unwrap();
        assert_eq!((links[0]["open"].clone(), links[0].get("target"), links[1]["open"].clone(), links[1]["target"].clone(), links[2]["gone"].clone()), (json!(false), None, json!(true), made["id"].clone(), json!(true)), "{campus}");
        assert!(!campus.to_string().contains(night["id"].as_str().unwrap()), "{campus}");
        // Changed: by what the page read, never over somebody else's change, and the kind stays.
        let (status, changed) = ask_json(at, "PUT", &one(&made["id"]), &admin, &json!({ "name": "Entrance floor", "roles": [XV_GUARDS, XV_NIGHT], "modified": made["modified"] }).to_string()).await;
        assert_eq!(status, 200, "{changed}");
        assert_eq!(ask(at, "PUT", &one(&made["id"]), &admin, &json!({ "name": "Back", "modified": made["modified"] }).to_string()).await.0, 409);
        assert_eq!(ask(at, "PUT", &one(&made["id"]), &admin, &json!({ "name": "night PLAN", "modified": changed["modified"] }).to_string()).await.0, 409);
        assert_eq!(ask(at, "PUT", &one(&made["id"]), &admin, &json!({ "kind": "geo", "modified": changed["modified"] }).to_string()).await, (400, "The kind of a map cannot be changed.".into()));
        assert_eq!(app.store.map(Uuid::parse_str(made["id"].as_str().unwrap()).unwrap()).unwrap().name, "Entrance floor");
        let (status, copied) = ask_json(at, "POST", &format!("{}/copy", one(&made["id"])), &admin, r#"{ "name": "Entrance floor 2" }"#).await;
        assert_eq!((status, &copied["roles"], copied["items"]["cameras"].as_array().map(Vec::len)), (200, &changed["roles"], Some(1)), "{copied}");
        assert_eq!(ask(at, "DELETE", &one(&copied["id"]), &admin, "").await.0, 200);
        assert_eq!(ask(at, "DELETE", &one(&copied["id"]), &admin, "").await.0, 404);
        assert!(milestone.lock().unwrap().sent.is_empty(), "nothing of a map is written to Milestone");
        let audit: Vec<(String, String, bool)> = app.store.audit_page("Map", 0, 30).0.into_iter().map(|a| (a.action, a.detail, a.success)).rev().collect();
        assert!(audit.iter().any(|(a, d, ok)| *ok && a == "Map created" && d == "Ground floor: floor plan, seen by Guards; 1 camera, 0 links, 0 areas"), "{audit:?}");
        assert!(audit.iter().any(|(a, d, ok)| !ok && a == "Map created" && d.ends_with("(A role of this map is not known to Milestone. Choose it again)")), "{audit:?}");
        assert!(audit.iter().any(|(a, d, ok)| *ok && a == "Map changed" && d == "Ground floor: name: \"Ground floor\" -> \"Entrance floor\"; seen by: \"Guards\" -> \"Guards, Night\""), "{audit:?}");
        assert!(audit.iter().any(|(a, d, ok)| !ok && a == "Map changed" && d.starts_with("Entrance floor (This map was changed by somebody else meanwhile")), "{audit:?}");
        assert!(audit.iter().any(|(a, d, ok)| *ok && a == "Map copied" && d == "Entrance floor → Entrance floor 2"), "{audit:?}");
        assert!(audit.iter().any(|(a, _, ok)| *ok && a == "Map deleted"), "{audit:?}");
    }

    /// One request with a body of bytes; answers the status, the head of the answer and its body.
    async fn ask_bytes(address: std::net::SocketAddr, method: &str, path: &str, headers: &[(&str, &str)], body: &[u8]) -> (u16, String, Vec<u8>) {
        let mut stream = tokio::net::TcpStream::connect(address).await.unwrap();
        let mut head = format!("{method} {path} HTTP/1.1\r\nConnection: close\r\nContent-Length: {}\r\nHost: {address}\r\n", body.len());
        headers.iter().for_each(|(name, value)| head += &format!("{name}: {value}\r\n"));
        stream.write_all(format!("{head}\r\n").as_bytes()).await.unwrap();
        // The service may answer and close before a body it refuses is all sent: that is not a failure of the test.
        let _ = stream.write_all(body).await;
        let mut all = vec![];
        let _ = stream.read_to_end(&mut all).await;
        let cut = all.windows(4).position(|w| w == b"\r\n\r\n").map_or(all.len(), |p| p + 4);
        let head = String::from_utf8_lossy(&all[..cut]).to_string();
        (head.split(' ').nth(1).and_then(|s| s.parse().ok()).unwrap_or(0), head, all[cut..].to_vec())
    }

    /// The first bytes of a PNG of this size: all that is read of it.
    fn png_of(w: u32, h: u32, size: usize) -> Vec<u8> {
        let mut b = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 13, b'I', b'H', b'D', b'R'];
        b.extend(w.to_be_bytes());
        b.extend(h.to_be_bytes());
        b.extend([8, 2, 0, 0, 0]);
        b.resize(size.max(b.len()), 0);
        b
    }

    #[tokio::test]
    async fn the_picture_of_a_floor_plan_is_taken_by_its_content_kept_within_limits_and_shown_only_to_who_sees_the_plan() {
        let (base, milestone) = views_milestone();
        let (app, at) = served("map-pictures", Some(&base), true).await;
        sign_in(&app, "anna", "anna", false, &base);
        let json = ("Content-Type", "application/json");
        let (admin, anna) = (("Cookie", "oxc_session=tok"), ("Cookie", "oxc_session=anna"));
        let raw = ("Content-Type", "application/octet-stream");
        let (_, plan) = ask_json(at, "POST", "/api/viewitems/maps", &[admin, json], &json!({ "name": "Hall <b>\"1\"</b>", "kind": "floorplan", "roles": [XV_GUARDS] }).to_string()).await;
        let (_, geo) = ask_json(at, "POST", "/api/viewitems/maps", &[admin, json], &json!({ "name": "Campus", "kind": "geo" }).to_string()).await;
        let (_, night) = ask_json(at, "POST", "/api/viewitems/maps", &[admin, json], &json!({ "name": "Night", "kind": "floorplan", "roles": [XV_NIGHT] }).to_string()).await;
        let path = |m: &Value| format!("/api/viewitems/maps/{}/picture?modified={}", m["id"].as_str().unwrap(), m["modified"].as_str().unwrap().replace(':', "%3A"));
        let seen = |m: &Value| format!("/api/viewing/maps/{}/picture", m["id"].as_str().unwrap());
        let png = png_of(800, 600, 3000);
        // Not for who is no administrator.
        assert_eq!(ask_bytes(at, "PUT", &path(&plan), &[anna, raw], &png).await.0, 403);
        assert_eq!(ask_bytes(at, "DELETE", &path(&plan), &[anna], b"").await.0, 403);
        // What the content says counts, not the name or the type the browser gives: a page called a picture, a drawing with script, a GIF, nothing, a picture cut off.
        for (what, bytes) in [("html", b"<html><script>alert(1)</script>".to_vec()), ("svg", b"<svg xmlns=\"http://www.w3.org/2000/svg\"><script>alert(1)</script></svg>".to_vec()), ("gif", b"GIF89a\x01\x00\x01\x00".to_vec()), ("cut", png[..14].to_vec()), ("jpeg without a frame", vec![0xFF, 0xD8, 0xFF, 0xDA, 0, 2]), ("zip", b"PK\x03\x04".to_vec())] {
            let (status, _, said) = ask_bytes(at, "PUT", &path(&plan), &[admin, ("Content-Type", "image/png")], &bytes).await;
            assert_eq!(status, 415, "{what}: the content type of a picture upload is the one of bytes");
            let (status, _, said2) = ask_bytes(at, "PUT", &path(&plan), &[admin, raw], &bytes).await;
            assert_eq!(status, 400, "{what}: {}", String::from_utf8_lossy(&said2));
            assert!(String::from_utf8_lossy(&said2).contains("PNG or a JPEG") && !said.is_empty(), "{what}");
        }
        assert_eq!(ask_bytes(at, "PUT", &path(&plan), &[admin, raw], b"").await.0, 400);
        // Sides and pixels have limits; the size of the file too (the request is refused before the work).
        assert_eq!(ask_bytes(at, "PUT", &path(&plan), &[admin, raw], &png_of(12_001, 10, 100)).await.0, 400);
        assert_eq!(ask_bytes(at, "PUT", &path(&plan), &[admin, raw], &png_of(9_000, 9_000, 100)).await.0, 400);
        assert_eq!(ask_bytes(at, "PUT", &path(&plan), &[admin, raw], &png_of(10, 10, maps::PICTURE_AT_MOST + 1)).await.0, 413);
        assert_eq!(ask_bytes(at, "PUT", &path(&plan), &[admin, raw], &png_of(0, 10, 100)).await.0, 400);
        // A geographic map has none; a map that is not there, an id that is none, a path that climbs.
        assert_eq!(ask_bytes(at, "PUT", &path(&geo), &[admin, raw], &png).await.0, 400);
        assert_eq!(ask_bytes(at, "PUT", &format!("/api/viewitems/maps/{}/picture", Uuid::new_v4()), &[admin, raw], &png).await.0, 404);
        assert_eq!(ask_bytes(at, "PUT", "/api/viewitems/maps/not-an-id/picture", &[admin, raw], &png).await.0, 400);
        assert_eq!(ask_bytes(at, "PUT", "/api/viewitems/maps/../settings/picture", &[admin, raw], &png).await.0, 400);
        assert!(app.store.map_picture(Uuid::parse_str(plan["id"].as_str().unwrap()).unwrap()).is_none(), "nothing refused was kept");
        // Set: the answer is the map with a token, the picture is kept as it came.
        let (status, _, body) = ask_bytes(at, "PUT", &path(&plan), &[admin, raw], &png).await;
        let set: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!((status, set["picture"].as_str().map(str::len)), (200, Some(32)), "{set}");
        assert_ne!(set["modified"], plan["modified"]);
        // The viewer of the map learns the token, so that the page asks for the new picture.
        assert_eq!(ask_json(at, "GET", &format!("/api/viewing/maps/{}", plan["id"].as_str().unwrap()), &[anna], "").await.1["picture"], set["picture"]);
        // Set or removed only from the map as it is: neither what was read before, nor without saying what was read.
        for method in ["PUT", "DELETE"] {
            let (status, _, said) = ask_bytes(at, method, &path(&plan), &[admin, raw], &png_of(10, 10, 100)).await;
            assert_eq!((status, String::from_utf8_lossy(&said).contains("This map was changed by somebody else meanwhile. Open it again")), (409, true), "{method}");
            for none in ["", "?modified=", "?modified=yesterday", "?other=1"] {
                let (status, _, said) = ask_bytes(at, method, &format!("/api/viewitems/maps/{}/picture{none}", plan["id"].as_str().unwrap()), &[admin, raw], &png_of(10, 10, 100)).await;
                assert_eq!((status, String::from_utf8_lossy(&said).contains("A change names what it was made from (modified)")), (400, true), "{method} {none}");
            }
        }
        assert_eq!(ask_json(at, "GET", &format!("/api/viewitems/maps/{}", plan["id"].as_str().unwrap()), &[admin], "").await.1["map"], set, "nothing refused was kept");
        // A viewer of the plan gets it, with the type of its content and what keeps a browser from taking it for more.
        let (status, head, body) = ask_bytes(at, "GET", &seen(&plan), &[anna], b"").await;
        let head = head.to_lowercase();
        assert_eq!((status, body == png), (200, true), "{head}");
        for line in ["content-type: image/png", "x-content-type-options: nosniff", "content-security-policy: default-src 'none'; sandbox", "cache-control: private, no-cache", &format!("etag: \"{}\"", set["picture"].as_str().unwrap())] {
            assert!(head.contains(line), "{line} in {head}");
        }
        let tag = format!("\"{}\"", set["picture"].as_str().unwrap());
        let (status, _, body) = ask_bytes(at, "GET", &seen(&plan), &[anna, ("If-None-Match", &tag)], b"").await;
        assert_eq!((status, body.len()), (304, 0));
        // Not one a user may not see, not one that is gone, and the picture of nobody else's plan by this id.
        let (_, _, _) = ask_bytes(at, "PUT", &path(&night), &[admin, raw], &png_of(10, 10, 100)).await;
        assert_eq!(ask_bytes(at, "GET", &seen(&night), &[anna], b"").await.0, 403);
        assert_eq!(ask_bytes(at, "GET", &seen(&geo), &[admin], b"").await.0, 404);
        assert_eq!(ask_bytes(at, "GET", &format!("/api/viewing/maps/{}/picture", Uuid::new_v4()), &[anna], b"").await.0, 404);
        assert_eq!(ask_bytes(at, "GET", &seen(&night), &[admin], b"").await.0, 200, "an administrator sees every plan");
        // A JPEG, found by its frame header after another segment.
        let mut jpeg = vec![0xFF, 0xD8, 0xFF, 0xE0, 0, 4, 0, 0, 0xFF, 0xC0, 0, 17, 8, 0x02, 0x58, 0x03, 0x20];
        jpeg.resize(200, 0);
        let (status, _, body) = ask_bytes(at, "PUT", &path(&set), &[admin, raw], &jpeg).await;
        let plan: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(status, 200, "{plan}");
        let (_, head, body) = ask_bytes(at, "GET", &seen(&plan), &[anna], b"").await;
        assert!(head.to_lowercase().contains("content-type: image/jpeg") && body == jpeg);
        // The copy carries the picture; the plan's removal takes it away.
        let (_, copied) = ask_json(at, "POST", &format!("/api/viewitems/maps/{}/copy", plan["id"].as_str().unwrap()), &[admin, json], r#"{ "name": "Hall 2" }"#).await;
        assert_eq!(ask_bytes(at, "GET", &seen(&copied), &[admin], b"").await.2, jpeg);
        let id = |m: &Value| Uuid::parse_str(m["id"].as_str().unwrap()).unwrap();
        assert_eq!(ask(at, "DELETE", &format!("/api/viewitems/maps/{}", copied["id"].as_str().unwrap()), &[admin], "").await.0, 200);
        assert!(app.store.map_picture(id(&copied)).is_none() && app.store.map_picture(id(&plan)).is_some());
        // Removed: the plan keeps its cameras, the picture is gone for everybody.
        let (status, _, body) = ask_bytes(at, "DELETE", &path(&plan), &[admin], b"").await;
        assert_eq!((status, serde_json::from_slice::<Value>(&body).unwrap()["picture"].clone()), (200, json!("")));
        assert_eq!(ask_bytes(at, "GET", &seen(&plan), &[anna], b"").await.0, 404);
        assert!(milestone.lock().unwrap().sent.is_empty(), "nothing of a picture is written to Milestone");
        // Activity: every outcome, refusals too, with the name as text and never the bytes.
        let audit: Vec<(String, String, bool)> = app.store.audit_page("Map picture", 0, 50).0.into_iter().map(|a| (a.action, a.detail, a.success)).collect();
        assert!(audit.iter().any(|(a, d, ok)| *ok && a == "Map picture set" && d == "Hall <b>\"1\"</b>: PNG, 800 × 600 pixels, 3 KB"), "{audit:?}");
        assert!(audit.iter().any(|(a, d, ok)| !ok && a == "Map picture set" && d.starts_with("Hall <b>\"1\"</b> (A floor plan picture is a PNG or a JPEG file")), "{audit:?}");
        for action in ["Map picture set", "Map picture removed"] {
            assert!(audit.iter().any(|(a, d, ok)| !ok && a == action && d.contains("changed by somebody else")) && audit.iter().any(|(a, d, ok)| !ok && a == action && d.contains("(A change names what it was made from")), "{audit:?}");
        }
        assert!(audit.iter().any(|(a, d, ok)| *ok && a == "Map picture removed" && d == "Hall <b>\"1\"</b>"), "{audit:?}");
    }

    #[tokio::test]
    async fn a_dxf_drawing_is_shown_before_it_is_set_and_kept_as_what_is_drawn_of_the_part() {
        use std::io::Read;
        let (base, _milestone) = views_milestone();
        let (app, at) = served("map-drawing", Some(&base), true).await;
        sign_in(&app, "anna", "anna", false, &base);
        let (admin, anna) = (("Cookie", "oxc_session=tok"), ("Cookie", "oxc_session=anna"));
        let (json, raw) = (("Content-Type", "application/json"), ("Content-Type", "application/octet-stream"));
        let unpacked = |body: &[u8]| -> Value {
            let mut text = String::new();
            flate2::read::GzDecoder::new(body).read_to_string(&mut text).unwrap();
            serde_json::from_str(&text).unwrap()
        };
        let house = crate::dxf::tests::file("0 LAYER|2 <b>Walls</b>|62 7", "", "0 LWPOLYLINE|8 0|70 1|10 0|20 0|10 100|20 0|10 100|20 50|10 0|20 50|0 LINE|8 <b>Walls</b>|10 10|20 10|11 20|21 10|0 HATCH|8 0");
        let read = "/api/viewitems/maps/drawing";
        assert_eq!(ask_bytes(at, "POST", read, &[anna, raw], &house).await.0, 403);
        assert_eq!(ask_bytes(at, "POST", read, &[admin, json], &house).await.0, 415);
        let (status, _, said) = ask_bytes(at, "POST", read, &[admin, raw], b"AC1032 a DWG").await;
        assert_eq!((status, String::from_utf8_lossy(&said).contains("Save it as DXF")), (400, true));
        assert_eq!(ask_bytes(at, "POST", read, &[admin, raw], &vec![b'0'; maps::DRAWING_AT_MOST + 1]).await.0, 413);
        let (status, head, body) = ask_bytes(at, "POST", read, &[admin, raw], &house).await;
        assert!(status == 200 && head.to_lowercase().contains("content-encoding: gzip"), "{head}");
        let whole = unpacked(&body);
        assert_eq!((whole["layers"][0][0].as_str(), whole["lines"].as_array().unwrap().len(), &whole["leftOut"]), (Some("<b>Walls</b>"), 2, &json!({ "HATCH": 1 })));
        // Set: the lower left quarter, and refusals that are written down.
        let (_, plan) = ask_json(at, "POST", "/api/viewitems/maps", &[admin, json], &json!({ "name": "Hall", "kind": "floorplan", "roles": [XV_GUARDS] }).to_string()).await;
        assert_eq!(plan["drawing"], json!(false));
        let id = plan["id"].as_str().unwrap();
        let path = |m: &Value, part: &str| format!("/api/viewitems/maps/{id}/picture?modified={}{part}", m["modified"].as_str().unwrap().replace(':', "%3A"));
        for bad in ["&part=1", "&part=0,0,0,0", "&part=a,b,c,d", "&part=0,0,2,1", "&part=0.4,0.4,0.6,0.6"] {
            assert_eq!(ask_bytes(at, "PUT", &path(&plan, bad), &[admin, raw], &house).await.0, 400, "{bad}");
        }
        let (status, _, body) = ask_bytes(at, "PUT", &path(&plan, "&part=0,0.5,0.5,1"), &[admin, raw], &house).await;
        let set: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!((status, &set["drawing"]), (200, &json!(true)), "{set}");
        // Who sees the plan gets it with the headers of a picture; a copy has it too.
        assert_eq!(ask_json(at, "GET", &format!("/api/viewing/maps/{id}"), &[anna], "").await.1["drawing"], json!(true));
        let (status, head, body) = ask_bytes(at, "GET", &format!("/api/viewing/maps/{id}/picture"), &[anna], b"").await;
        let head = head.to_lowercase();
        assert!(status == 200 && ["content-type: application/json", "content-encoding: gzip", "x-content-type-options: nosniff", "default-src 'none'; sandbox"].iter().all(|l| head.contains(l)), "{head}");
        let part = unpacked(&body);
        assert!((part["width"].as_f64().unwrap() - whole["width"].as_f64().unwrap() / 2.0).abs() < 1e-9 && part["lines"].as_array().unwrap().len() == 2, "{part}");
        let (_, copied) = ask_json(at, "POST", &format!("/api/viewitems/maps/{id}/copy"), &[admin, json], r#"{ "name": "Hall 2" }"#).await;
        assert_eq!(copied["drawing"], json!(true));
        // A save of the map keeps it, a picture in its place ends it, and so does its removal.
        let (_, saved) = ask_json(at, "PUT", &format!("/api/viewitems/maps/{id}"), &[admin, json], &json!({ "name": "Hall A", "modified": set["modified"] }).to_string()).await;
        assert_eq!(saved["drawing"], json!(true), "{saved}");
        let (_, _, body) = ask_bytes(at, "PUT", &path(&saved, ""), &[admin, raw], &png_of(10, 10, 100)).await;
        let png: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(png["drawing"], json!(false));
        let (_, _, body) = ask_bytes(at, "PUT", &path(&png, ""), &[admin, raw], &house).await;
        let (_, _, body) = ask_bytes(at, "DELETE", &path(&serde_json::from_slice(&body).unwrap(), ""), &[admin], b"").await;
        let none: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!((&none["picture"], &none["drawing"]), (&json!(""), &json!(false)));
        let audit: Vec<(String, bool)> = app.store.audit_page("Map picture set", 0, 50).0.into_iter().map(|a| (a.detail, a.success)).collect();
        assert!(audit.iter().any(|(d, ok)| *ok && d == "Hall: DXF drawing, 2 layers, 2 lines, 1 KB") && audit.iter().any(|(d, ok)| !ok && d.contains("too small")), "{audit:?}");
    }

    /// A tile server on this computer for a test:
    /// `answer` gets the path of a request and gives the status, the headers, the body and how long to wait first.
    /// Gives its port and the heads of the requests it got.
    async fn tile_stand_in(answer: impl Fn(&str) -> (u16, Vec<(&'static str, String)>, Vec<u8>, u64) + Send + Sync + 'static) -> (u16, Arc<Mutex<Vec<String>>>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let heads = Arc::new(Mutex::new(vec![]));
        let (kept, answer) = (heads.clone(), Arc::new(answer));
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let (kept, answer) = (kept.clone(), answer.clone());
                tokio::spawn(async move {
                    let (mut buffer, mut got) = (vec![0u8; 8192], 0);
                    while !buffer[..got].windows(4).any(|w| w == b"\r\n\r\n") {
                        match stream.read(&mut buffer[got..]).await {
                            Ok(n) if n > 0 => got += n,
                            _ => break,
                        }
                    }
                    let head = String::from_utf8_lossy(&buffer[..got]).to_string();
                    let path = head.lines().next().unwrap_or("").split(' ').nth(1).unwrap_or("").to_string();
                    kept.lock().unwrap().push(head);
                    let (status, headers, body, wait) = answer(&path);
                    tokio::time::sleep(Duration::from_millis(wait)).await;
                    let mut out = format!("HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n", body.len());
                    headers.iter().for_each(|(k, v)| out += &format!("{k}: {v}\r\n"));
                    let _ = stream.write_all(format!("{out}\r\n").as_bytes()).await;
                    let _ = stream.write_all(&body).await;
                    let _ = stream.shutdown().await;
                });
            }
        });
        (port, heads)
    }

    const TILE_KEY: &str = "Tile-Key-7731-Secret";

    #[tokio::test]
    async fn a_tile_server_has_its_key_sealed_and_no_answer_activity_or_log_line_has_it() {
        let (app, at) = served("tileservers", None, true).await;
        sign_in(&app, "anna", "anna", false, "http://127.0.0.1:9");
        let admin = [("Cookie", "oxc_session=tok"), ("Content-Type", "application/json")];
        let anna = [("Cookie", "oxc_session=anna"), ("Content-Type", "application/json")];
        let all = "/api/viewitems/tileservers";
        let mut answers: Vec<String> = vec![];
        let (port, heads) = tile_stand_in(|path| if path.starts_with("/none/") { (404, vec![], vec![], 0) } else if path.starts_with("/page/") { (200, vec![("Content-Type", "text/html".into())], b"hello".to_vec(), 0) } else if path.starts_with("/v/") { (200, vec![("Content-Type", "application/x-protobuf".into())], b"tile".to_vec(), 0) } else if path.ends_with(".json") { (200, vec![("Content-Type", "application/json".into())], if path == "/style.json" { b"{\"layers\":[]}".to_vec() } else { b"{}".to_vec() }, 0) } else { (200, vec![("Content-Type", "image/png".into())], b"tile".to_vec(), 0) }).await;
        let site = format!("http://localhost:{port}");
        let good = json!({ "name": "Streets", "url": format!("{site}/{{z}}/{{x}}/{{y}}.png?subscription-key={{key}}"), "attribution": "© Example <b>contributors</b>", "key": TILE_KEY, "active": true });
        assert_eq!(ask(at, "GET", all, &anna, "").await, (403, ADMIN_ONLY.into()));
        assert_eq!(ask(at, "POST", all, &anna, &good.to_string()).await, (403, ADMIN_ONLY.into()));
        // Every address that leads to the computer or the service itself is refused, before anything is kept.
        for url in ["ftp://tiles.example.org/{z}/{x}/{y}", &format!("http://localhost:{}/{{z}}/{{x}}/{{y}}", at.port()), "https://u:p@tiles.example.org/{z}/{x}/{y}", &format!("https://[::1]:{}/{{z}}/{{x}}/{{y}}", at.port()), "https://169.254.169.254/{z}/{x}/{y}", &format!("https://{at}/{{z}}/{{x}}/{{y}}"), "https://tiles.example.org/{z}/{x}/{y}?key=Pasted-Key-1"] {
            let (status, said) = ask(at, "POST", all, &admin, &json!({ "name": "Bad", "url": url }).to_string()).await;
            assert_eq!(status, 400, "{url}: {said}");
            assert!(!said.contains("Pasted-Key-1"), "{said}");
        }
        assert_eq!(heads.lock().unwrap().len(), 0);
        // What gives no tile is not kept: no such tile, a page instead of a picture, nobody there.
        for (url, why) in [(format!("{site}/none/{{z}}/{{x}}/{{y}}"), "(404)"), (format!("{site}/page/{{z}}/{{x}}/{{y}}"), "did not answer with a tile"), ("http://localhost:9/{z}/{x}/{y}".to_string(), "test of the tile address failed")] {
            let (status, said) = ask(at, "POST", all, &admin, &json!({ "name": "Bad", "url": url }).to_string()).await;
            assert!(status == 400 && said.starts_with("Not saved") && said.contains(why), "{url}: {status} {said}");
        }
        let vector = |style: &str, search: &str| json!({ "name": "Vector", "kind": "vector", "url": format!("{site}/v/{{z}}/{{x}}/{{y}}"), "styleUrl": format!("{site}/{style}"), "geocoder": search }).to_string();
        let (status, said) = ask(at, "POST", all, &admin, &vector("other.json", "")).await;
        assert!(status == 400 && said.contains("not a map style"), "{status} {said}");
        let (status, said) = ask(at, "POST", all, &admin, &vector("style.json", &format!("{site}/find.json?q={{q}}"))).await;
        assert!(status == 400 && said.contains("search address failed"), "{status} {said}");
        assert!(app.store.tile_servers().is_empty());
        let (status, report) = ask_json(at, "POST", "/api/viewitems/tileservers/test", &admin, &good.to_string()).await;
        assert_eq!((status, &report["ok"]), (200, &json!(true)), "{report}");
        assert!(heads.lock().unwrap().last().unwrap().starts_with(&format!("GET /0/0/0.png?subscription-key={TILE_KEY} ")), "the wizard's test has the key too");
        answers.push(report.to_string());
        let (status, made) = ask_json(at, "POST", all, &admin, &good.to_string()).await;
        assert_eq!((status, &made["keySet"], &made["active"], made.get("key")), (200, &json!(true), &json!(true), None), "{made}");
        answers.push(made.to_string());
        assert!(heads.lock().unwrap().last().unwrap().starts_with(&format!("GET /0/0/0.png?subscription-key={TILE_KEY} ")), "tested with its key");
        let calls = heads.lock().unwrap().len();
        // The key is in the database sealed, and nowhere in the entry.
        let stored = app.store.setting(&format!("tilekey:{}", made["id"].as_str().unwrap())).unwrap();
        assert!(stored.starts_with("u1:") && !stored.contains(TILE_KEY), "{stored}");
        assert_eq!(app.store.tile_key(Uuid::parse_str(made["id"].as_str().unwrap()).unwrap()).as_deref(), Some(TILE_KEY));
        answers.push(serde_json::to_string(&app.store.tile_servers()).unwrap());
        let (_, listed) = ask_json(at, "GET", all, &admin, "").await;
        answers.push(listed.to_string());
        // Changed without the key: it stays. A stale page is refused. A second entry that becomes active takes it from the first.
        let one = |id: &Value| format!("{all}/{}", id.as_str().unwrap());
        let (status, renamed) = ask_json(at, "PUT", &one(&made["id"]), &admin, &json!({ "name": "Streets 2", "modified": made["modified"] }).to_string()).await;
        assert_eq!((status, &renamed["keySet"]), (200, &json!(true)), "{renamed}");
        answers.push(renamed.to_string());
        assert_eq!(heads.lock().unwrap().len(), calls, "a new name asks nobody");
        assert_eq!(ask(at, "PUT", &one(&made["id"]), &admin, &json!({ "url": format!("{site}/none/{{z}}/{{x}}/{{y}}?k={{key}}"), "modified": renamed["modified"] }).to_string()).await.0, 400, "a change that gives no tile is not kept");
        assert_eq!(ask(at, "PUT", &one(&made["id"]), &admin, &json!({ "name": "Streets 3", "modified": made["modified"] }).to_string()).await.0, 409);
        let modified_of = |id: &Value| app.store.tile_server(Uuid::parse_str(id.as_str().unwrap()).unwrap()).unwrap().modified;
        assert_eq!(ask(at, "PUT", &one(&made["id"]), &admin, &json!({ "name": "Streets 4" }).to_string()).await.0, 400, "a change without `modified` skips the check of a stale page");
        assert_eq!(ask(at, "PUT", &one(&made["id"]), &admin, &json!({ "key": "Another Key", "modified": modified_of(&made["id"]) }).to_string()).await.0, 400, "a key has no space");
        let (status, dark) = ask_json(at, "POST", all, &admin, &json!({ "name": "Dark", "url": format!("{site}/dark/{{z}}/{{x}}/{{y}}.png"), "active": true }).to_string()).await;
        assert_eq!(status, 200, "{dark}");
        let active: Vec<String> = app.store.tile_servers().into_iter().filter(|t| t.active).map(|t| t.name).collect();
        assert_eq!(active, ["Dark"]);
        assert_eq!(ask(at, "POST", all, &admin, &json!({ "name": "streets 2", "url": "https://x.example.org/{z}/{x}/{y}" }).to_string()).await.0, 409);
        let (status, offered) = ask_json(at, "PUT", &one(&made["id"]), &admin, &json!({ "offered": true, "modified": modified_of(&made["id"]) }).to_string()).await;
        assert_eq!((status, &offered["offered"]), (200, &json!(true)), "{offered}");
        assert_eq!(ask(at, "DELETE", &one(&dark["id"]), &admin, "").await.0, 200);
        assert_eq!(ask(at, "PUT", &one(&made["id"]), &admin, &json!({ "clearKey": true, "url": format!("{site}/{{z}}/{{x}}/{{y}}.png"), "modified": modified_of(&made["id"]) }).to_string()).await.0, 200);
        assert_eq!(app.store.tile_key(Uuid::parse_str(made["id"].as_str().unwrap()).unwrap()), None);
        assert_eq!(app.store.setting(&format!("tilekey:{}", made["id"].as_str().unwrap())), None);
        assert_eq!(ask(at, "DELETE", &one(&made["id"]), &admin, "").await.0, 200);
        assert_eq!(ask(at, "DELETE", &one(&made["id"]), &admin, "").await.0, 404);
        // Nowhere: not in an answer, not in Activity, not in the log, not in the database as it is written.
        let audit: Vec<(String, String, bool)> = app.store.audit_page("Tile server", 0, 30).0.into_iter().map(|a| (a.action, a.detail, a.success)).rev().collect();
        assert!(answers.iter().all(|a| !a.contains(TILE_KEY)), "{answers:?}");
        assert!(audit.iter().all(|(_, d, _)| !d.contains(TILE_KEY) && !d.contains("subscription-key")), "{audit:?}");
        assert!(audit.iter().any(|(a, d, ok)| *ok && a == "Tile server created" && d.starts_with("Streets: raster, localhost") && d.ends_with(", key set, active")), "{audit:?}");
        assert!(audit.iter().any(|(a, d, ok)| *ok && a == "Tile server changed" && d == "Streets 2: address changed; key: (removed)"), "{audit:?}");
        assert!(audit.iter().any(|(a, d, ok)| !ok && a == "Tile server created" && d.starts_with("Bad (")), "{audit:?}");
        assert!(!crate::log::seen().iter().any(|l| l.contains(TILE_KEY)), "the log has the key");
        assert!(!std::fs::read(app.place.data.join("openxclient.db")).map(|b| b.windows(TILE_KEY.len()).any(|w| w == TILE_KEY.as_bytes())).unwrap_or(false));
    }

    #[tokio::test]
    async fn the_test_of_a_tile_server_says_what_each_part_gave_and_keeps_nothing() {
        let (app, at) = served("tiletest", None, true).await;
        sign_in(&app, "anna", "anna", false, "http://127.0.0.1:9");
        // A user of its own: the limits of a minute are counted by name, and the other tests share theirs (none may hold "tester", which the server report looks for).
        sign_in(&app, "mapper", "mapper", true, "http://127.0.0.1:9");
        let admin = [("Cookie", "oxc_session=mapper"), ("Content-Type", "application/json")];
        let test = "/api/viewitems/tileservers/test";
        let (port, heads) = tile_stand_in(|path| {
            let of = |kind: &str, body: &[u8]| (200, vec![("Content-Type", kind.to_string())], body.to_vec(), 0);
            match path {
                "/style.json" => of("application/json", b"{\"layers\":[]}"),
                "/not.json" => of("application/json", b"{\"error\":\"Provider-Text\"}"),
                "/sprite.json" => of("application/json", b"{}"),
                p if p.starts_with("/v/") => of("application/x-protobuf", b"tile"),
                p if p.starts_with("/svg/") => of("image/svg+xml", b"<svg/>"),
                p if p.starts_with("/big/") => of("image/png", &vec![b'a'; 3 * 1024 * 1024]),
                p if p.starts_with("/moved/") => (302, vec![("Location", "/0/0/0.png".into())], vec![], 0),
                "/empty/0/0/0" => (204, vec![], vec![], 0),
                "/0/0/0.png" | "/afar/6/34/22" | "/region/12/2234/1420" => of("image/png", b"tile"),
                _ => (404, vec![], vec![], 0),
            }
        }).await;
        let site = format!("http://localhost:{port}");
        let raster = |path: &str| json!({ "url": format!("{site}/{path}") });
        let of = |body: Value| async move { ask_json(at, "POST", test, &admin, &body.to_string()).await };
        assert_eq!(ask(at, "POST", test, &[("Cookie", "oxc_session=anna"), ("Content-Type", "application/json")], &raster("{z}/{x}/{y}.png").to_string()).await, (403, ADMIN_ONLY.into()));
        // The rules for an address are those of the save, and nobody is called for one that breaks them.
        for (body, why) in [
            (json!({ "url": format!("http://localhost:{}/{{z}}/{{x}}/{{y}}", at.port()) }), "OpenXClient itself"),
            (json!({ "url": "http://169.254.169.254/{z}/{x}/{y}" }), "cannot be one of a tile server"),
            (json!({ "url": format!("{site}/{{z}}/{{x}}") }), "needs {y}"),
            (json!({ "url": format!("{site}/{{z}}/{{x}}/{{y}}?k={{key}}") }), "Give the key first"),
            (json!({ "kind": "vector", "url": format!("{site}/v/{{z}}/{{x}}/{{y}}") }), "address of its style"),
        ] {
            let (status, said) = of(body).await;
            assert!(status == 400 && said["error"].as_str().unwrap().contains(why), "{status} {said}");
        }
        assert!(heads.lock().unwrap().is_empty());
        // A raster tile comes with its picture.
        assert_eq!(of(raster("{z}/{x}/{y}.png")).await, (200, json!({ "ok": true, "parts": [{ "part": "tile", "ok": true, "text": "The server gave a tile.", "picture": "data:image/png;base64,dGlsZQ==" }] })));
        assert_eq!(of(raster("empty/{z}/{x}/{y}")).await.1["parts"][0], json!({ "part": "tile", "ok": true, "text": "The server gave an empty tile.", "picture": null }));
        // What is no picture, too large or elsewhere is not passed on.
        for (path, why) in [("svg/{z}/{x}/{y}", "did not answer with a tile"), ("big/{z}/{x}/{y}", "larger than 2 MiB"), ("moved/{z}/{x}/{y}", "not followed")] {
            let (status, said) = of(raster(path)).await;
            let part = &said["parts"][0];
            assert!(status == 200 && said["ok"] == false && part["ok"] == false && part["picture"].is_null() && part["text"].as_str().unwrap().contains(why), "{path}: {status} {said}");
        }
        // Each part of a vector style has its own answer, and none has the provider's text.
        let vector = |style: &str, sprite: &str| json!({ "kind": "vector", "url": format!("{site}/v/{{z}}/{{x}}/{{y}}"), "styleUrl": format!("{site}/{style}"), "spriteUrl": format!("{site}/{sprite}") });
        let parts = |said: &Value| -> Vec<(String, bool)> { said["parts"].as_array().unwrap().iter().map(|p| (p["part"].as_str().unwrap().to_string(), p["ok"].as_bool().unwrap())).collect() };
        let (_, said) = of(vector("style.json", "sprite")).await;
        assert_eq!((&said["ok"], parts(&said)), (&json!(true), vec![("tile".into(), true), ("style".into(), true), ("sprite".into(), true)]), "{said}");
        assert!(said["parts"][0]["picture"].is_null(), "{said}");
        let (_, said) = of(vector("not.json", "none")).await;
        assert_eq!((&said["ok"], parts(&said)), (&json!(false), vec![("tile".into(), true), ("style".into(), false), ("sprite".into(), false)]), "{said}");
        assert!(!said.to_string().contains("Provider-Text"), "{said}");
        // A server without a tile of the whole world is asked for Austria, from afar and from near; it is tested, kept and changed.
        assert_eq!(of(raster("afar/{z}/{x}/{y}")).await.1["ok"], true);
        let (_, said) = of(raster("none/{z}/{x}/{y}")).await;
        assert!(said["ok"] == false && said["parts"][0]["text"].as_str().unwrap().contains("no tile of the world or of Austria"), "{said}");
        let mut region = raster("region/{z}/{x}/{y}");
        assert_eq!(of(region.clone()).await.1["ok"], true);
        // Only a missing tile asks for the next one.
        let asked = heads.lock().unwrap().len();
        of(raster("svg/{z}/{x}/{y}")).await;
        assert_eq!(heads.lock().unwrap().len(), asked + 1);
        assert!(app.store.tile_servers().is_empty() && app.store.audit_page("Tile server", 0, 30).0.is_empty(), "a test keeps nothing");
        assert!(!crate::log::seen().iter().any(|l| l.contains("a tile server gave no tile") && l.contains("New tile server")), "the log has the failure of an entry that is not kept");
        let all = "/api/viewitems/tileservers";
        region["name"] = json!("Region");
        let (status, made) = ask_json(at, "POST", all, &admin, &region.to_string()).await;
        assert_eq!(status, 200, "{made}");
        let one = format!("{all}/{}", made["id"].as_str().unwrap());
        assert_eq!(ask(at, "PUT", &one, &admin, &json!({ "allowUntrusted": true, "modified": made["modified"] }).to_string()).await.0, 200);
        // Tests have a limit of their own.
        let mut last = 200;
        for _ in 0..30 {
            last = of(json!({ "url": "ftp://tiles.example.org/{z}/{x}/{y}" })).await.0;
        }
        assert_eq!(last, 429);
    }

    #[tokio::test]
    async fn a_tile_is_fetched_for_every_request_with_the_key_the_page_never_has_and_nothing_is_kept_or_followed() {
        let png = b"tile-bytes-0123".to_vec();
        let big = vec![b'a'; 3 * 1024 * 1024];
        let (port, heads) = tile_stand_in(move |path| {
            let z: u32 = path.trim_start_matches('/').split('/').next().and_then(|z| z.parse().ok()).unwrap_or(99);
            let image = |extra: Vec<(&'static str, String)>| { let mut h = vec![("Content-Type", "image/png".to_string())]; h.extend(extra); h };
            match z {
                1 => (200, image(vec![("Cache-Control", "public, max-age=3600".into()), ("ETag", "\"abc\"".into()), ("Set-Cookie", "tracker=1".into())]), png.clone(), 0),
                2 => (200, image(vec![]), big.clone(), 0),
                3 => (302, vec![("Location", "/leak".into())], vec![], 0),
                4 => (200, vec![("Content-Type", "text/html".into())], b"<script>alert(1)</script>".to_vec(), 0),
                5 => (404, vec![], vec![], 0),
                6 => (403, vec![("Content-Type", "text/plain".into())], format!("bad key {TILE_KEY}").into_bytes(), 0),
                7 => (304, vec![("ETag", "\"abc\"".into())], vec![], 0),
                8 => (200, image(vec![]), png.clone(), 800),
                _ => (500, vec![], vec![], 0),
            }
        }).await;
        let (app, at) = served("tiles", None, true).await;
        sign_in(&app, "anna", "anna", false, "http://127.0.0.1:9");
        let anna = [("Cookie", "oxc_session=anna")];
        let mut entry = TileServer { name: "Local".into(), url: format!("http://127.0.0.1:{port}/{{z}}/{{x}}/{{y}}.png?k={{key}}"), active: true, ..Default::default() };
        app.store.try_save_tile_server(&mut entry, crate::store::KeyChange::Set(TILE_KEY.into())).unwrap();
        let path = |z: u32| format!("/api/viewing/maptiles/{}/{z}/0/0", entry.id);
        let sent = || heads.lock().unwrap().len();
        // A signed-in user who is no administrator gets the picture, as the provider allows it kept, and not a thing more of it.
        let (status, head, body) = ask_whole(at, "GET", &path(1), &anna, "").await;
        assert_eq!((status, body.as_slice()), (200, b"tile-bytes-0123".as_slice()), "{head}");
        assert_eq!((header(&head, "content-type"), header(&head, "cache-control"), header(&head, "etag")), (Some("image/png"), Some("private, max-age=3600"), Some("\"abc\"")), "{head}");
        assert!(header(&head, "set-cookie").is_none() && !head.contains(TILE_KEY), "{head}");
        assert!(heads.lock().unwrap()[0].contains(&format!("k={TILE_KEY}")), "the key is sent to the provider");
        // No cache: the same tile again is a second call, and no neighbour or other zoom level is fetched ahead.
        let (status, _, _) = ask_whole(at, "GET", &path(1), &anna, "").await;
        assert_eq!((status, sent()), (200, 2));
        assert!(heads.lock().unwrap().iter().all(|h| h.starts_with("GET /1/0/0.png?")), "{:?}", heads.lock().unwrap());
        // A browser that holds the tile asks with its ETag, and gets the provider's 304.
        let (status, head, body) = ask_whole(at, "GET", &path(7), &[anna[0], ("If-None-Match", "\"abc\"")], "").await;
        assert_eq!((status, body.len(), header(&head, "etag")), (304, 0, Some("\"abc\"")), "{head}");
        assert!(heads.lock().unwrap().last().unwrap().to_lowercase().contains("if-none-match: \"abc\""));
        // A provider that sends on is not followed; one that sends no picture, or too much, is not passed on.
        let before = sent();
        fn said(status: u16, text: &str) -> impl Fn((u16, String)) + '_ {
            move |got| assert_eq!(got, (status, text.to_string()))
        }
        said(502, "The tile server sends the request on to another address, which is not followed.")(ask(at, "GET", &path(3), &anna, "").await);
        assert_eq!(sent(), before + 1, "the redirect was not followed");
        said(502, "The tile server did not answer with a tile.")(ask(at, "GET", &path(4), &anna, "").await);
        said(502, "An answer of the tile server is larger than 2 MiB, which is not passed on.")(ask(at, "GET", &path(2), &anna, "").await);
        said(404, "There is no tile here.")(ask(at, "GET", &path(5), &anna, "").await);
        said(502, "The tile server refused the request. Check its key.")(ask(at, "GET", &path(6), &anna, "").await);
        said(502, "The tile server answered with an error (500).")(ask(at, "GET", &path(9), &anna, "").await);
        assert!(!heads.lock().unwrap().iter().any(|h| h.contains("/leak")));
        // What is not a tile of the map is refused before anything is called.
        let before = sent();
        for bad in ["/23/0/0", "/3/8/0", "/3/0/8", "/-1/0/0", "/a/0/0", "/1/0/0.5", "/1/%30/0", "/1/../0"] {
            let (status, said) = ask(at, "GET", &format!("/api/viewing/maptiles/{}{bad}", entry.id), &anna, "").await;
            assert!(status == 400 || status == 404, "{bad}: {status} {said}");
        }
        assert_eq!(ask(at, "GET", "/api/viewing/maptiles/not-an-id/1/0/0", &anna, "").await.0, 404);
        assert_eq!(ask(at, "GET", &format!("/api/viewing/maptiles/{}/1/0/0", Uuid::new_v4()), &anna, "").await, (404, "This tile server is not in use.".into()));
        assert_eq!(sent(), before);
        // An entry that is neither the active one nor one to choose gives nothing; and calls beyond the places of a user wait for one.
        let mut other = TileServer { name: "Other".into(), url: entry.url.clone(), ..Default::default() };
        app.store.try_save_tile_server(&mut other, crate::store::KeyChange::Keep).unwrap();
        assert_eq!(ask(at, "GET", &format!("/api/viewing/maptiles/{}/1/0/0", other.id), &anna, "").await, (404, "This tile server is not in use.".into()));
        let slow_path = path(8);
        let slow = futures::future::join_all((0..12).map(|_| ask(at, "GET", &slow_path, &anna, ""))).await;
        let count = |status: u16| slow.iter().filter(|a| a.0 == status).count();
        // More than a few at once wait for a place and are served; they are refused only after 5 s without one (`tiles` unit test).
        assert_eq!((count(200), count(429)), (12, 0), "{:?}", slow.iter().map(|a| a.0).collect::<Vec<_>>());
        // An address that was changed in the database to one that may not be called is not called either.
        let mut tampered = TileServer { url: "https://169.254.169.254/{z}/{x}/{y}.png".into(), ..entry.clone() };
        app.store.try_save_tile_server(&mut tampered, crate::store::KeyChange::Keep).unwrap();
        let before = sent();
        let (status, said) = ask(at, "GET", &path(1), &anna, "").await;
        assert!(status == 502 && said.starts_with("The address of this tile server cannot be used"), "{status} {said}");
        assert_eq!(sent(), before);
        assert!(!crate::log::seen().iter().any(|l| l.contains(TILE_KEY)), "the log has the key");
    }

    fn gzipped(body: &[u8]) -> Vec<u8> {
        let mut packer = flate2::write::GzEncoder::new(vec![], flate2::Compression::default());
        std::io::Write::write_all(&mut packer, body).unwrap();
        packer.finish().unwrap()
    }

    #[tokio::test]
    async fn a_packed_answer_of_a_provider_is_passed_on_unpacked_and_not_past_the_limit() {
        let bomb = gzipped(&vec![b'a'; 64 * 1024 * 1024]);
        assert!(bomb.len() < 200_000);
        let (port, _) = tile_stand_in(move |path| {
            let of = |kind: &str, encoding: &str, body: Vec<u8>| (200, vec![("Content-Type", kind.to_string()), ("Content-Encoding", encoding.to_string())], body, 0);
            match path.trim_start_matches('/').split('/').next().unwrap_or("") {
                "0" | "1" => of("application/x-protobuf", "GZIP", gzipped(b"tile-bytes")),
                "2" => of("application/x-protobuf", "gzip", bomb.clone()),
                "3" => of("application/x-protobuf", "br", b"packed".to_vec()),
                "4" => of("application/x-protobuf", "gzip, br", b"packed".to_vec()),
                "5" => of("application/x-protobuf", "gzip", b"not packed".to_vec()),
                "6" => of("application/x-protobuf", "identity", b"tile-bytes".to_vec()),
                "style" => of("application/json", "gzip", gzipped(b"{\"version\":8,\"layers\":[]}")),
                _ => (404, vec![], vec![], 0),
            }
        }).await;
        let (app, at) = served("packed-tiles", None, true).await;
        sign_in(&app, "packer", "packer", true, "http://127.0.0.1:9");
        let user = [("Cookie", "oxc_session=packer"), ("Content-Type", "application/json")];
        let site = format!("http://127.0.0.1:{port}");
        let mut entry = TileServer { name: "Packed".into(), kind: "vector".into(), url: format!("{site}/{{z}}/{{x}}/{{y}}"), style_url: format!("{site}/style"), active: true, ..Default::default() };
        app.store.try_save_tile_server(&mut entry, crate::store::KeyChange::Keep).unwrap();
        let tile = |z: u32| format!("/api/viewing/maptiles/{}/{z}/0/0", entry.id);
        for z in [1, 6] {
            let (status, head, body) = ask_whole(at, "GET", &tile(z), &user, "").await;
            assert_eq!((status, body.as_slice(), header(&head, "content-encoding")), (200, b"tile-bytes".as_slice(), None), "{z}: {head}");
        }
        assert_eq!(ask_json(at, "GET", &format!("/api/viewing/mapassets/{}/style", entry.id), &user, "").await, (200, json!({ "version": 8, "layers": [] })));
        let not_read = "The tile server packs its answers in a way that is not read here. Only gzip is.";
        for (z, said) in [(2, "An answer of the tile server is larger than 2 MiB, which is not passed on."), (3, not_read), (4, not_read), (5, "The tile server did not answer with a tile.")] {
            assert_eq!(ask(at, "GET", &tile(z), &user, "").await, (502, said.to_string()), "{z}");
        }
        // The test of a save reads them the same way.
        let ask_for = json!({ "name": "Saved", "kind": "vector", "url": entry.url, "styleUrl": entry.style_url }).to_string();
        let (status, said) = ask(at, "POST", "/api/viewitems/tileservers", &user, &ask_for).await;
        assert_eq!(status, 200, "{said}");
    }

    #[tokio::test]
    async fn a_tile_and_a_place_without_one_are_no_line_of_the_log_at_the_usual_level() {
        let (port, _) = tile_stand_in(|path| match path {
            "/1/0/0" => (200, vec![("Content-Type", "image/png".to_string())], b"tile".to_vec(), 0),
            "/2/0/0" => (500, vec![], vec![], 0),
            _ => (404, vec![], vec![], 0),
        }).await;
        let (app, at) = served("tile-lines", None, true).await;
        sign_in(&app, "liner", "liner", true, "http://127.0.0.1:9");
        let mut entry = TileServer { name: "Lines".into(), url: format!("http://127.0.0.1:{port}/{{z}}/{{x}}/{{y}}"), active: true, ..Default::default() };
        app.store.try_save_tile_server(&mut entry, crate::store::KeyChange::Keep).unwrap();
        let root = format!("/api/viewing/maptiles/{}", entry.id);
        for (path, rid, status, level) in [(format!("{root}/1/0/0"), "rid0tile0001", 200, None), (format!("{root}/3/0/0"), "rid0tile0002", 404, None), (format!("/api/viewing/mapassets/{}/style", entry.id), "rid0tile0003", 404, None),
            (format!("{root}/99/0/0"), "rid0tile0004", 400, Some("WARN")), (format!("{root}/2/0/0"), "rid0tile0005", 502, Some("ERROR"))] {
            assert_eq!(ask_whole(at, "GET", &path, &[("Cookie", "oxc_session=liner"), ("X-Request-Id", rid)], "").await.0, status, "{path}");
            assert_eq!(lines_of(rid).iter().find(|l| l.1 == "api").map(|l| l.0.clone()), level.map(str::to_string), "{path}");
        }
        // An entry that is removed leaves nothing behind of its trouble.
        let key = format!("tiles {}", entry.id);
        assert!(crate::log::in_trouble("maps", &key));
        assert_eq!(ask(at, "DELETE", &format!("/api/viewitems/tileservers/{}", entry.id), &[("Cookie", "oxc_session=liner")], "").await.0, 200);
        assert!(!crate::log::in_trouble("maps", &key));
    }

    /// A self-signed certificate: refused with a sentence that says what to do, and taken only for the entry that allows it.
    #[tokio::test]
    async fn a_self_signed_tile_server_is_called_only_when_its_entry_allows_an_untrusted_certificate() {
        let (cert, key, _) = crate::tls::tests::made(&["tiles.vms.example"], -1, 30);
        let config = axum_server::tls_rustls::RustlsConfig::from_pem(cert.into_bytes(), key.into_bytes()).await.unwrap();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let port = listener.local_addr().unwrap().port();
        let site = Router::new().fallback(|| async { ([(header::CONTENT_TYPE, "image/png")], "tile") });
        tokio::spawn(axum_server::from_tcp_rustls(listener, config).unwrap().serve(site.into_make_service()));
        let (app, at) = served("untrustedtiles", None, true).await;
        let admin = [("Cookie", "oxc_session=tok"), ("Content-Type", "application/json")];
        let url = format!("https://127.0.0.1:{port}/{{z}}/{{x}}/{{y}}.png");
        // Not kept while its certificate is refused; with the box it is.
        let (status, said) = ask(at, "POST", "/api/viewitems/tileservers", &admin, &json!({ "name": "Own", "url": url }).to_string()).await;
        assert!(status == 400 && said.contains("The certificate of the tile server is not trusted"), "{status} {said}");
        let (status, boxed) = ask_json(at, "POST", "/api/viewitems/tileservers", &admin, &json!({ "name": "Boxed", "url": url, "allowUntrusted": true }).to_string()).await;
        assert_eq!((status, &boxed["allowUntrusted"]), (200, &json!(true)), "{boxed}");
        // One whose certificate was good when it was saved.
        let mut kept = TileServer { name: "Own".into(), url, active: true, ..Default::default() };
        app.store.try_save_tile_server(&mut kept, crate::store::KeyChange::Keep).unwrap();
        let made = json!(app.store.tile_server(kept.id).unwrap());
        let tile = format!("/api/viewing/maptiles/{}/0/0/0", made["id"].as_str().unwrap());
        assert_eq!(ask(at, "GET", &tile, &admin, "").await, (502, "The certificate of the tile server is not trusted. An administrator can allow it under Tile Servers.".into()));
        let one = format!("/api/viewitems/tileservers/{}", made["id"].as_str().unwrap());
        let (status, changed) = ask_json(at, "PUT", &one, &admin, &json!({ "allowUntrusted": true, "modified": made["modified"] }).to_string()).await;
        assert_eq!((status, &changed["allowUntrusted"]), (200, &json!(true)), "{changed}");
        let (status, _, body) = ask_whole(at, "GET", &tile, &admin, "").await;
        assert_eq!((status, body.as_slice()), (200, b"tile".as_slice()));
        // A change that does not speak of it leaves it, and Activity has it.
        let (_, renamed) = ask_json(at, "PUT", &one, &admin, &json!({ "name": "Own 2", "modified": changed["modified"] }).to_string()).await;
        assert_eq!(renamed["allowUntrusted"], json!(true), "{renamed}");
        assert!(app.store.audit_page("Tile server", 0, 30).0.iter().any(|a| a.action == "Tile server changed" && a.detail == "Own: untrusted certificate: allowed"));
    }

    #[tokio::test]
    async fn the_parts_of_a_vector_style_are_fetched_by_name_and_never_by_an_address_of_the_request() {
        let (port, heads) = tile_stand_in(move |path| {
            let json = |text: String| (200, vec![("Content-Type", "application/json".to_string())], text.into_bytes(), 0);
            if path.starts_with("/style") {
                return json(format!("{{\"version\":8,\"sprite\":\"https://p.example/s?key={TILE_KEY}\",\"name\":\"x\",\"sources\":{{\"s\":{{\"type\":\"vector\",\"url\":\"https://p.example/t.json\",\"maxzoom\":14}}}},\"glyphs\":\"https://p.example/f\"}}"));
            }
            if path.starts_with("/sprite") && path.contains(".json") {
                return json("{}".into());
            }
            if path.starts_with("/glyphs/") {
                return (200, vec![("Content-Type", "application/x-protobuf".to_string())], b"glyph-bytes".to_vec(), 0);
            }
            (404, vec![], vec![], 0)
        }).await;
        let (app, at) = served("style-assets", None, true).await;
        sign_in(&app, "anna", "anna", false, "http://127.0.0.1:9");
        let anna = [("Cookie", "oxc_session=anna")];
        let site = format!("http://127.0.0.1:{port}");
        let mut entry = TileServer { name: "Vector".into(), kind: "vector".into(), url: format!("{site}/{{z}}/{{x}}/{{y}}.pbf"), style_url: format!("{site}/style?k={{key}}"), glyphs_url: format!("{site}/glyphs/{{fontstack}}/{{range}}.pbf?k={{key}}"), sprite_url: format!("{site}/sprite?k={{key}}"), active: true, ..Default::default() };
        app.store.try_save_tile_server(&mut entry, crate::store::KeyChange::Set(TILE_KEY.into())).unwrap();
        let asset = |name: &str| format!("/api/viewing/mapassets/{}/{name}", entry.id);
        let (status, head, body) = ask_whole(at, "GET", &asset("style"), &anna, "").await;
        let style = String::from_utf8(body).unwrap();
        assert_eq!((status, header(&head, "content-type")), (200, Some("application/json")), "{head}");
        assert!(!style.contains(TILE_KEY) && style.contains("\"version\":8"), "a style that repeats the key is passed on without it: {style}");
        assert_eq!(serde_json::from_str::<Value>(&style).unwrap(), json!({ "version": 8, "name": "x", "sources": { "s": { "type": "vector", "maxzoom": 14 } }, "glyphs": "given", "sprite": "given" }), "no address of the provider");
        assert_eq!(ask(at, "GET", &asset("sprite@2x.json"), &anna, "").await, (200, "{}".into()));
        assert!(heads.lock().unwrap().last().unwrap().starts_with("GET /sprite@2x.json?k="), "{:?}", heads.lock().unwrap());
        let (status, _, body) = ask_whole(at, "GET", &asset("glyphs/Noto+Sans+Regular/0-255.pbf"), &anna, "").await;
        assert_eq!((status, body.as_slice()), (200, b"glyph-bytes".as_slice()));
        assert!(heads.lock().unwrap().last().unwrap().starts_with("GET /glyphs/Noto%20Sans%20Regular/0-255.pbf?k="), "{:?}", heads.lock().unwrap());
        let before = heads.lock().unwrap().len();
        for name in ["http://evil.example/x", "style/../x", "sprite", "sprite.gif", "glyphs/x/0-255", "glyphs/x/a-b.pbf", "glyphs//0-255.pbf", "glyphs/x/0-255.pbf/more", "glyphs/x y/0-255.pbf", "glyphs/x%2fy/0-255.pbf", "tiles"] {
            let (status, said) = ask(at, "GET", &asset(name), &anna, "").await;
            assert!(matches!(status, 400 | 404), "{name}: {status} {said}");
        }
        assert_eq!(heads.lock().unwrap().len(), before, "nothing was called for them");
        // A raster entry has no style.
        let mut raster = TileServer { name: "Raster".into(), url: entry.url.clone(), active: true, ..Default::default() };
        app.store.try_save_tile_server(&mut raster, crate::store::KeyChange::Keep).unwrap();
        assert_eq!(ask(at, "GET", &format!("/api/viewing/mapassets/{}/style", raster.id), &anna, "").await.0, 404);
    }

    #[tokio::test]
    async fn the_page_learns_which_entries_a_map_draws_from_and_never_an_address_or_a_key() {
        let (app, at) = served("map-base", None, true).await;
        sign_in(&app, "anna", "anna", false, "http://127.0.0.1:9");
        let anna = [("Cookie", "oxc_session=anna")];
        assert_eq!(ask_json(at, "GET", "/api/viewing/mapbase", &anna, "").await, (200, json!({ "items": [], "search": false, "off": false })));
        let mut dark = TileServer { name: "Night".into(), offered: true, url: "https://night.example.org/{z}/{x}/{y}.png".into(), attribution: "© Night".into(), ..Default::default() };
        app.store.try_save_tile_server(&mut dark, crate::store::KeyChange::Keep).unwrap();
        let mut day = TileServer { name: "Day".into(), url: "https://day.example.org/{z}/{x}/{y}.png?k={key}".into(), geocoder: "https://find.example.org/s?q={q}".into(), attribution: "© Day".into(), active: true, ..Default::default() };
        app.store.try_save_tile_server(&mut day, crate::store::KeyChange::Set(TILE_KEY.into())).unwrap();
        let mut hidden = TileServer { name: "Hidden".into(), url: "https://hidden.example.org/{z}/{x}/{y}.png".into(), ..Default::default() };
        app.store.try_save_tile_server(&mut hidden, crate::store::KeyChange::Keep).unwrap();
        let (status, said) = ask_json(at, "GET", "/api/viewing/mapbase", &anna, "").await;
        assert_eq!(status, 200);
        assert_eq!(said, json!({ "items": [{ "id": day.id, "name": "Day", "kind": "raster", "attribution": "© Day" }, { "id": dark.id, "name": "Night", "kind": "raster", "attribution": "© Night" }], "search": true, "off": false }));
        let text = said.to_string();
        assert!(!text.contains(TILE_KEY) && !text.contains("example.org") && !text.contains("keySet"), "{text}");
        assert_eq!(ask(at, "GET", "/api/viewing/mapbase", &[], "").await.0, 401, "behind the sign-in");
        let style = |id: Uuid| format!("/api/viewing/mapassets/{id}/style");
        assert_eq!((ask(at, "GET", &style(dark.id), &anna, "").await.1, ask(at, "GET", &style(hidden.id), &anna, "").await.1), ("This tile server has no style.".into(), "This tile server is not in use.".into()), "one to choose is in use, another is not");
        // Without an active entry there is no map, whatever may be chosen.
        day.active = false;
        app.store.try_save_tile_server(&mut day, crate::store::KeyChange::Keep).unwrap();
        assert_eq!(ask_json(at, "GET", "/api/viewing/mapbase", &anna, "").await.1, json!({ "items": [], "search": false, "off": true }));
    }

    #[tokio::test]
    async fn a_search_for_a_place_goes_to_the_address_of_the_entry_with_the_text_encoded_and_nothing_of_the_user() {
        let (port, heads) = tile_stand_in(move |path| {
            let json = |v: serde_json::Value| (200, vec![("Content-Type", "application/json; charset=utf-8".to_string())], v.to_string().into_bytes(), 0);
            if path.contains("q=Redirect") {
                return (302, vec![("Location", "/leak".into())], vec![], 0);
            }
            if path.contains("q=Html") {
                return (200, vec![("Content-Type", "text/html".into())], b"<script>1</script>".to_vec(), 0);
            }
            if path.contains("q=Empty") {
                return json(json!([]));
            }
            let mut found: Vec<serde_json::Value> = (0..12).map(|i| json!({ "display_name": format!("Place {i}\u{7}, Land"), "lat": format!("{}", 40 + i), "lon": "16.5", "boundingbox": ["39.0", "41.0", "16.0", "17.0"] })).collect();
            found.insert(0, json!({ "display_name": "Nowhere", "lat": "91", "lon": "0" }));
            found.insert(1, json!({ "display_name": "No number", "lat": "x", "lon": "0" }));
            found.insert(2, json!({ "display_name": "", "lat": "1", "lon": "1" }));
            found.insert(3, json!({ "display_name": "Wrong box", "lat": 5.5, "lon": 6.5, "boundingbox": ["9", "1", "1", "2"] }));
            json(json!(found))
        }).await;
        let (app, at) = served("map-search", None, true).await;
        sign_in(&app, "anna", "anna", false, "http://127.0.0.1:9");
        let anna = [("Cookie", "oxc_session=anna")];
        // No entry, or one without a search address: nothing is called, and the page is told.
        assert_eq!(ask_json(at, "GET", "/api/viewing/mapsearch?q=Vienna", &anna, "").await, (200, json!({ "available": false, "results": [] })));
        let mut plain = TileServer { name: "Plain".into(), url: format!("http://127.0.0.1:{port}/{{z}}/{{x}}/{{y}}.png"), active: true, ..Default::default() };
        app.store.try_save_tile_server(&mut plain, crate::store::KeyChange::Keep).unwrap();
        assert_eq!(ask_json(at, "GET", "/api/viewing/mapsearch?q=Vienna", &anna, "").await, (200, json!({ "available": false, "results": [] })));
        assert!(heads.lock().unwrap().is_empty());
        let mut entry = TileServer { geocoder: format!("http://127.0.0.1:{port}/search?format=jsonv2&k={{key}}&q={{q}}"), ..plain.clone() };
        app.store.try_save_tile_server(&mut entry, crate::store::KeyChange::Set(TILE_KEY.into())).unwrap();
        let (status, said) = ask_json(at, "GET", "/api/viewing/mapsearch?q=Wien%20%26%20Co%3Fx%23y", &anna, "").await;
        assert_eq!(status, 200, "{said}");
        let head = heads.lock().unwrap()[0].clone();
        assert!(head.starts_with(&format!("GET /search?format=jsonv2&k={TILE_KEY}&q=Wien%20%26%20Co%3Fx%23y ")), "{head}");
        let lower = head.to_lowercase();
        assert!(!lower.contains("anna") && !lower.contains("cookie") && !lower.contains("authorization") && lower.contains("user-agent: openxclient"), "{head}");
        // Only the places that are well formed, at most eight, a name of one line, a box only when it is a box.
        let results = said["results"].as_array().unwrap();
        assert_eq!(said["available"], json!(true));
        assert_eq!(results.len(), 8, "{said}");
        assert_eq!(results[0], json!({ "name": "Wrong box", "lat": 5.5, "lon": 6.5, "box": null }));
        assert_eq!(results[1], json!({ "name": "Place 0, Land", "lat": 40.0, "lon": 16.5, "box": [16.0, 39.0, 17.0, 41.0] }));
        assert!(!said.to_string().contains("Nowhere") && !said.to_string().contains(TILE_KEY));
        // What is not a search, or not answered as one, is not passed on; a redirect is not followed.
        let before = heads.lock().unwrap().len();
        for bad in ["", "?q=", "?q=%20%20", "?q=a%0Ab", "?x=1", &format!("?q={}", "a".repeat(201))] {
            assert_eq!(ask(at, "GET", &format!("/api/viewing/mapsearch{bad}"), &anna, "").await.0, 400, "{bad}");
        }
        assert_eq!(heads.lock().unwrap().len(), before, "nothing was called for them");
        assert_eq!(ask(at, "GET", "/api/viewing/mapsearch?q=Redirect", &anna, "").await.0, 502);
        assert!(!heads.lock().unwrap().iter().any(|h| h.contains("/leak")));
        assert_eq!(ask(at, "GET", "/api/viewing/mapsearch?q=Html", &anna, "").await, (502, "The tile server did not answer with a tile.".into()));
        assert_eq!(ask_json(at, "GET", "/api/viewing/mapsearch?q=Empty", &anna, "").await, (200, json!({ "available": true, "results": [] })));
        // An address that may not be called is not called, even when the settings were changed under the service.
        let mut tampered = TileServer { geocoder: "https://169.254.169.254/search?q={q}".into(), ..entry.clone() };
        app.store.try_save_tile_server(&mut tampered, crate::store::KeyChange::Keep).unwrap();
        let before = heads.lock().unwrap().len();
        let (status, said) = ask(at, "GET", "/api/viewing/mapsearch?q=Vienna", &anna, "").await;
        assert!(status == 502 && said.starts_with("The address of this tile server cannot be used"), "{status} {said}");
        assert_eq!(heads.lock().unwrap().len(), before);
        // A few searches a minute for one user.
        let all = futures::future::join_all((0..40).map(|_| ask(at, "GET", "/api/viewing/mapsearch?q=Empty", &anna, ""))).await;
        assert!(all.iter().any(|a| a.0 == 429), "{:?}", all.iter().map(|a| a.0).collect::<Vec<_>>());
        assert!(!crate::log::seen().iter().any(|l| l.contains(TILE_KEY) || l.contains("Wien")), "the log has the key or the text");
    }
}

//! The connection to Milestone with its short-lived copy of users and roles, and the loop that
//! applies the work schedules in time: users are deactivated and activated as their shifts end and start.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use chrono::{Local, NaiveDateTime};
use futures::future::join_all;
use tokio::sync::{Mutex, Notify};

use crate::milestone::{Milestone, MsError};
use crate::models::*;
use crate::store::Store;

const CACHE_FOR: Duration = Duration::from_secs(300);

fn not_connected() -> MsError {
    MsError { message: "Not connected to Milestone.".into(), status: None, bad_login: false }
}

// ---------- the connection

#[derive(Default)]
struct Cache {
    roles: Vec<MilestoneRole>,
    users: Vec<UserRef>,
    members: Vec<(MilestoneRole, Vec<RoleMember>)>,
    at: Option<Instant>,
    /// The count of `Conn::changes` it was read at: a higher count means something was changed since.
    of: u64,
}

/// Roles, users and role members as one login may read them, kept for five minutes or until
/// something is changed through the service. The service has one for its own login, and every
/// signed-in user has one: what a user is shown was read with that user's token.
#[derive(Default)]
pub struct Directory {
    cache: Mutex<Cache>,
}

impl Directory {
    async fn fresh(&self, client: &Milestone, changes: u64) -> Result<tokio::sync::MutexGuard<'_, Cache>, MsError> {
        let mut cache = self.cache.lock().await;
        // Who waited for the lock may have an older number than the reading that was made meanwhile.
        if cache.at.is_some_and(|at| at.elapsed() <= CACHE_FOR) && cache.of >= changes {
            return Ok(cache);
        }
        cache.at = None; // if reading fails half way, the next one reads again
        let started = Instant::now();
        let mut users: HashMap<String, UserRef> = client.basic_users().await?.into_iter().map(|u| (u.sid.clone(), u)).collect();
        // The roles with their members in one request. A Milestone that does not answer that way
        // is asked role by role, as before (six at a time).
        let read = match client.roles_with_members().await {
            Ok(read) => read,
            Err(e) if e.retry_in().is_some() => return Err(e),
            Err(e) => {
                crate::log::trouble("sync", "roles with members", &format!("the roles could not be read with their members in one request, reading role by role {}", crate::log::kv("said", &e.message)));
                let roles = client.roles().await?;
                let lists = join_all(roles.iter().map(|r| client.role_members(&r.id))).await;
                roles.into_iter().zip(lists).map(|(role, list)| list.map(|list| (role, list))).collect::<Result<Vec<_>, _>>()?
            }
        };
        let mut roles: Vec<MilestoneRole> = read.iter().map(|(role, _)| role.clone()).collect();
        let mut members = vec![];
        for (role, list) in read.iter().map(|(role, list)| (role, list.clone())) {
            for m in list.iter().filter(|m| m.identity_type != "BasicUser" && !m.sid.is_empty()) {
                let sid = m.sid.to_uppercase();
                users.entry(sid.clone()).or_insert_with(|| UserRef { sid, display_name: m.display_name.clone(), account: m.account.clone(), kind: MemberKind::Windows });
            }
            members.push((role.clone(), list));
        }
        roles.sort_by_key(|r| r.name.to_lowercase());
        crate::debug!("roles, users and role members read roles={} users={} ms={}", roles.len(), users.len(), started.elapsed().as_millis());
        *cache = Cache { roles, users: users.into_values().collect(), members, at: Some(Instant::now()), of: changes };
        Ok(cache)
    }

    pub async fn roles(&self, client: &Milestone, changes: u64) -> Result<Vec<MilestoneRole>, MsError> {
        Ok(self.fresh(client, changes).await?.roles.clone())
    }

    /// Basic users, plus every Windows account known from a role and, with the own database, from a user group.
    pub async fn users(&self, client: &Milestone, changes: u64, groups_of: Option<&Store>) -> Result<Vec<UserRef>, MsError> {
        let mut known: HashMap<String, UserRef> = self.fresh(client, changes).await?.users.iter().map(|u| (u.sid.to_uppercase(), u.clone())).collect();
        for m in groups_of.map(Store::groups).unwrap_or_default().into_iter().flat_map(|g| g.members) {
            known.entry(m.sid.to_uppercase()).or_insert(m);
        }
        let mut all: Vec<UserRef> = known.into_values().collect();
        all.sort_by_key(|u| u.display_name.to_lowercase());
        Ok(all)
    }

    /// The roles with their members, as Milestone gave them.
    pub async fn roles_with_members(&self, client: &Milestone, changes: u64) -> Result<Vec<(MilestoneRole, Vec<RoleMember>)>, MsError> {
        Ok(self.fresh(client, changes).await?.members.clone())
    }

    /// Every live role membership.
    pub async fn memberships(&self, client: &Milestone, changes: u64) -> Result<Vec<RoleMembership>, MsError> {
        let cache = self.fresh(client, changes).await?;
        Ok(cache
            .members
            .iter()
            .flat_map(|(role, list)| list.iter().filter(|m| !m.sid.is_empty()).map(move |m| RoleMembership { sid: m.sid.to_uppercase(), role_id: role.id.clone(), role_name: role.name.clone() }))
            .collect())
    }
}

#[derive(Default, Clone)]
pub struct ConnState {
    pub server: Option<String>,
    pub version: Option<String>,
    pub last_error: Option<String>,
}

/// The Milestone client of the service (its own login, for what runs in the background and for
/// what all users share) and what was read through it a moment ago.
pub struct Conn {
    store: Arc<Store>,
    client: RwLock<Option<Arc<Milestone>>>,
    /// The settings in use: the login of the service.
    settings: RwLock<Option<ConnectionSettings>>,
    state: RwLock<ConnState>,
    /// A login Milestone refused is not sent again for a while, whichever client of the service asks.
    login_hold: Arc<crate::milestone::LoginHold>,
    directory: Directory,
    /// The recording servers with their addresses. Not part of `cache`: that is read again on
    /// every reload of the page, and these only when something asks for them.
    recorders: Mutex<Option<(Vec<crate::recorders::Recorder>, Instant)>>,
    recorders_stale: AtomicBool,
    /// Counts every `invalidate`, for what keeps a copy of its own (the system status).
    changes: std::sync::atomic::AtomicU64,
    /// The locks and unlocks of work schedules Milestone refused and Activity was told of (`shifts::apply`).
    pub(crate) refused_shifts: Mutex<HashMap<String, crate::shifts::Refused>>,
}

impl Conn {
    pub fn new(store: Arc<Store>) -> Conn {
        Conn { store, client: RwLock::new(None), settings: RwLock::new(None), state: RwLock::new(ConnState::default()), login_hold: Default::default(), directory: Directory::default(), recorders: Mutex::new(None), recorders_stale: AtomicBool::new(true), changes: std::sync::atomic::AtomicU64::new(0), refused_shifts: Default::default() }
    }

    pub fn client(&self) -> Option<Arc<Milestone>> {
        self.client.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn need(&self) -> Result<Arc<Milestone>, MsError> {
        self.client().ok_or_else(not_connected)
    }

    pub fn settings(&self) -> Option<ConnectionSettings> {
        self.settings.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn state(&self) -> ConnState {
        self.state.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn connected(&self) -> bool {
        self.client().is_some() && self.state().last_error.is_none()
    }

    pub fn report_error(&self, error: Option<String>) {
        self.state.write().unwrap_or_else(|e| e.into_inner()).last_error = error;
    }

    /// The recording servers are read again at the next asking; nothing else is.
    pub fn recorders_again(&self) {
        self.recorders_stale.store(true, Ordering::Relaxed);
    }

    pub fn invalidate(&self) {
        self.recorders_stale.store(true, Ordering::Relaxed);
        self.changes.fetch_add(1, Ordering::Relaxed);
    }

    /// Goes up with every `invalidate`: a copy read at another number is stale.
    pub fn changes(&self) -> u64 {
        self.changes.load(Ordering::Relaxed)
    }

    /// Connects with the stored settings, if there are any.
    pub async fn connect_stored(&self) -> bool {
        match self.store.connection() {
            Some(settings) => self.try_connect(settings).await.is_ok(),
            None => {
                if self.settings().is_none() {
                    self.report_error(Some("No connection configured.".into()));
                }
                false
            }
        }
    }

    /// Tries these settings and, when the server answers, uses them from now on. Somebody set
    /// them just now: a login that was refused before is no reason to wait.
    pub async fn connect(&self, settings: ConnectionSettings) -> Result<(), MsError> {
        self.login_hold.clear(settings.server_url.trim().trim_end_matches('/'));
        self.try_connect(settings).await
    }

    async fn try_connect(&self, settings: ConnectionSettings) -> Result<(), MsError> {
        let attempt = async {
            let client = Milestone::new(&settings)?.held_by(self.login_hold.clone());
            let (name, version) = client.site().await?;
            Ok::<_, MsError>((client, name, version))
        };
        match attempt.await {
            Ok((client, name, version)) => {
                let (settings_url, account) = (settings.server_url.clone(), settings.username.clone());
                *self.client.write().unwrap_or_else(|e| e.into_inner()) = Some(Arc::new(client));
                *self.settings.write().unwrap_or_else(|e| e.into_inner()) = Some(settings);
                *self.state.write().unwrap_or_else(|e| e.into_inner()) = ConnState { server: Some(name.clone()), version: Some(version.clone()), last_error: None };
                self.invalidate();
                crate::log::recovered("sync", "connect", "the connection to Milestone");
                crate::info!("connected to Milestone {} {} {} {}", crate::log::kv("site", &name), crate::log::kv("version", &version), crate::log::kv("server", &settings_url), crate::log::kv("account", &account));
                Ok(())
            }
            Err(e) => {
                // A connection that works is kept; only without one do the failed settings count,
                // so the login keeps pointing at the configured server while it is down.
                if self.client().is_none() {
                    if self.settings().is_none() {
                        *self.settings.write().unwrap_or_else(|e| e.into_inner()) = Some(settings);
                    }
                    self.report_error(Some(e.message.clone()));
                }
                crate::log::trouble("sync", "connect", &format!("connecting to Milestone failed {}", crate::log::kv("said", &e.message)));
                Err(e)
            }
        }
    }

    fn own(&self) -> Result<Arc<Milestone>, MsError> {
        self.client().ok_or_else(|| MsError { message: self.state().last_error.unwrap_or_else(|| "Not connected to Milestone.".into()), status: None, bad_login: false })
    }

    /// The recording servers, read with one request when asked for and kept as long as the
    /// users and roles are: until `invalidate`, a new connection, or five minutes.
    pub async fn recorders(&self) -> Result<Vec<crate::recorders::Recorder>, MsError> {
        let mut kept = self.recorders.lock().await;
        let stale = self.recorders_stale.swap(false, Ordering::Relaxed);
        if let Some((list, at)) = kept.as_ref() {
            if !stale && at.elapsed() <= CACHE_FOR {
                return Ok(list.clone());
            }
        }
        *kept = None; // if reading fails, the next one reads again
        let list = crate::recorders::directory(&self.need()?.recording_servers().await?);
        *kept = Some((list.clone(), Instant::now()));
        Ok(list)
    }

    pub async fn roles_with_members(&self) -> Result<Vec<(MilestoneRole, Vec<RoleMember>)>, MsError> {
        let changes = self.changes();
        self.directory.roles_with_members(&*self.own()?, changes).await
    }

    pub async fn roles(&self) -> Result<Vec<MilestoneRole>, MsError> {
        let changes = self.changes(); // before the client: what the server before answers never counts for the new one
        self.directory.roles(&*self.own()?, changes).await
    }

    /// Whether `name` is the account of a user the service read lately. Asks nothing.
    pub async fn knows_account(&self, name: &str) -> bool {
        // Not waited for: while the users are being read again the answer is no.
        self.directory.cache.try_lock().is_ok_and(|cache| cache.users.iter().any(|u| u.account.eq_ignore_ascii_case(name.trim())))
    }

    /// `Milestone::asks_second_person`, with the login of the service: who signs in may often not read the roles.
    pub async fn asks_second_person(&self, sid: &str) -> Result<bool, MsError> {
        self.own()?.asks_second_person(sid).await
    }

    pub async fn memberships(&self) -> Result<Vec<RoleMembership>, MsError> {
        let changes = self.changes();
        self.directory.memberships(&*self.own()?, changes).await
    }
}

// ---------- the loop

#[derive(Default)]
pub struct Worker {
    signal: Notify,
    pub last_run: RwLock<Option<chrono::DateTime<Local>>>,
    pub next_change: RwLock<Option<NaiveDateTime>>,
}

impl Worker {
    /// Asks for a run soon: called after every edit.
    pub fn trigger(&self) {
        self.signal.notify_one();
    }

    /// Runs on an interval, exactly at the next start or end of a shift, and shortly after an edit.
    pub async fn run(self: Arc<Self>, store: Arc<Store>, conn: Arc<Conn>) {
        loop {
            if conn.client().is_none() {
                conn.connect_stored().await;
            }
            // A user that could not be activated must not wait a whole interval for the next try.
            let mut retry = false;
            // The moment the round is for: what it does and the next edge are told from the same one.
            let now = Local::now().naive_local();
            if let Some(client) = conn.client() {
                // Asking for the site first tells whether Milestone answers, also when no work schedule needs it.
                let applied = match client.site().await {
                    Ok(_) => crate::shifts::apply(&store, &conn, now).await,
                    Err(e) => Err(e),
                };
                match applied {
                    Ok((changed, failed)) => {
                        crate::log::recovered("sync", "tick", "the worker");
                        *self.last_run.write().unwrap_or_else(|e| e.into_inner()) = Some(Local::now());
                        if changed > 0 {
                            CHANGES.fetch_add(1, Ordering::Relaxed);
                        }
                        retry = failed > 0;
                        conn.report_error(retry.then(|| format!("{} could not be activated or deactivated. See Activity; it is tried again shortly.", crate::models::counted(failed, "user"))));
                    }
                    Err(e) => {
                        // Every tick fails the same way while Milestone is away: said once.
                        crate::log::trouble("sync", "tick", &format!("the worker could not do its round {}", crate::log::kv("said", &e.message)));
                        conn.report_error(Some(e.message));
                    }
                }
            }

            // Measuring the activity reads all of it: not in a thread that requests run on.
            let activity = store.clone();
            if let Err(e) = tokio::task::spawn_blocking(move || activity.trim_audit()).await {
                crate::error!("the activity was not measured {}", crate::log::kv("said", &e.to_string()));
            }

            let next = crate::shifts::duty(&store.work_schedules(), &store.groups(), now).next_change;
            *self.next_change.write().unwrap_or_else(|e| e.into_inner()) = next;
            let seconds = conn.settings().or_else(|| store.connection()).map_or(60, |c| c.reconcile_interval_seconds).clamp(10, 3600);
            let usual = Duration::from_secs(if conn.client().is_none() { 30 } else if retry { 30.min(seconds as u64) } else { seconds as u64 });
            let wait = wait_for(next, Local::now().naive_local(), usual);
            tokio::select! {
                _ = self.signal.notified() => tokio::time::sleep(Duration::from_millis(1500)).await, // edits come in bursts
                _ = tokio::time::sleep(wait) => {}
            }
        }
    }
}

/// How long to wait for the next round: the usual time, or less when a shift starts or ends
/// before that. `next` is the first edge after the moment the round was for and `clock` the time
/// now, which is later: an edge that passed while a slow round ran is due at once, not after a
/// whole interval.
fn wait_for(next: Option<NaiveDateTime>, clock: NaiveDateTime, usual: Duration) -> Duration {
    next.map_or(usual, |next| usual.min((next - clock + chrono::Duration::seconds(1)).to_std().unwrap_or(Duration::ZERO)))
}

/// Counts the times the service changed something in Milestone by itself, so pages know when to read again.
pub static CHANGES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn who_waited_with_an_older_count_takes_the_newer_reading_and_does_not_read_again() {
        let reads = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counted = reads.clone();
        let base = crate::recorders::tests::stand_in(move |head, _| {
            if head.contains("/IDP/connect/token") {
                return (200, "{\"access_token\":\"t\",\"expires_in\":3600}".into());
            }
            counted.fetch_add(usize::from(head.contains("basicUsers")), Ordering::SeqCst);
            (200, "{\"array\":[]}".into())
        });
        let client = Milestone::new(&ConnectionSettings { server_url: base, username: "service".into(), password: Some("x".into()), ..Default::default() }).unwrap();
        let directory = Directory::default();
        directory.roles(&client, 2).await.unwrap();
        directory.roles(&client, 1).await.unwrap();
        directory.roles(&client, 2).await.unwrap();
        assert_eq!(reads.load(Ordering::SeqCst), 1);
        directory.roles(&client, 3).await.unwrap();
        assert_eq!(reads.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn the_stored_login_milestone_refused_is_not_sent_at_every_try_to_connect_but_new_settings_are() {
        let logins = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counted = logins.clone();
        let base = crate::recorders::tests::stand_in(move |_, _| {
            counted.fetch_add(1, Ordering::SeqCst);
            (400, "{\"error\":\"invalid_grant\"}".into())
        });
        let settings = ConnectionSettings { server_url: base, username: "service".into(), password: Some("old".into()), ..Default::default() };
        let store = crate::recorders::tests::temp_store("loginhold");
        store.save_connection(&settings).unwrap();
        let conn = Conn::new(store);
        for _ in 0..3 {
            assert!(!conn.connect_stored().await);
        }
        assert_eq!((logins.load(Ordering::SeqCst), conn.state().last_error.as_deref()), (1, Some("Wrong user name or password")));
        // Somebody set the connection: that goes out at once.
        assert!(conn.connect(settings).await.is_err());
        assert_eq!(logins.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn an_edge_that_passed_during_a_slow_round_is_due_at_once() {
        let at = |h, m, s| chrono::NaiveDate::from_ymd_opt(2026, 12, 7).unwrap().and_hms_opt(h, m, s).unwrap();
        let usual = Duration::from_secs(60);
        // The round was for 06:59:58 and took five seconds: the shift that started at 07:00 does not wait a minute.
        let mut ws = crate::shifts::WorkSchedule { name: "Guards".into(), ..Default::default() };
        ws.days.insert("2026-12-07".into(), crate::shifts::ShiftDay { users: vec![UserRef { sid: "A".into(), ..Default::default() }], ..Default::default() });
        let next = crate::shifts::duty(&[ws], &[], at(6, 59, 58)).next_change;
        assert_eq!(next, Some(at(7, 0, 0)));
        assert_eq!(wait_for(next, at(7, 0, 3), usual), Duration::ZERO);
        // Told from the clock after the round, the edge would not be seen at all.
        assert_eq!(wait_for(next, at(6, 59, 59), usual), Duration::from_secs(2));
        assert_eq!(wait_for(next, at(6, 0, 0), usual), usual);
        assert_eq!(wait_for(None, at(7, 0, 3), usual), usual);
    }
}

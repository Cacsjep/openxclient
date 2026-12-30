//! XRules while the service runs: the rules in memory with what each remembers (xrules.rs, which
//! holds the model and its logic), the events that come from Milestone's events socket (wall.rs
//! listens), the clock, the actions and the run log.
//!
//! What a rule does at Milestone it does with the service's own connection, and writes it in
//! Activity as "XRules: <rule>". What waits in a "Wait" or "Quiet for" node is in memory only: a restart drops it.
//! A "Data point changes" node is started by the changes of the data points (points.rs).

use std::collections::hash_map::Entry;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use chrono::{DateTime, Datelike, Local, Timelike, Utc};
use futures::stream::{FuturesUnordered, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::sync::broadcast::error::RecvError;
use tokio::sync::{broadcast, mpsc, oneshot, Notify, Semaphore};
use uuid::Uuid;

use crate::api::Why;
use crate::connectors::{Connector, Connectors, Doing, Miss, FAILED_TIMES};
use crate::events::Event;
use crate::imageserver::{self, Client};
use crate::milestone::Milestone;
use crate::points::{Change, Now, Point, PointKind, Points, Reads, Refused as PointRefused, State, What};
use crate::ptz::UserToken;
use crate::recorders::{OwnToken, Recorders};
use crate::store::Store;
use crate::sync::Conn;
use crate::wall::{Link, Show, Shown, Wall, When, Who};
use crate::xhttp::{self, Picked};
use crate::xmail;
use crate::xmeta;
use crate::xmodbus::{self, Fault, Register};
use crate::xmqtt::{self, REFUSED_TOPIC};
use crate::xrules::{applied, as_number, is_action, new_event, point_of, set_from, title, words, Kind, Memory, Moment, Node, NodeStatus, Op, Rule, Run, Stop, Storm, Wire, ACTS_AT_MOST, NAME_AT_MOST};

pub const RULES_AT_MOST: usize = 200;
/// The newest rows of each rule that the run log keeps, and of all of them together, for those of deleted rules.
pub const LOG_KEPT_OF_A_RULE: i64 = 200;
pub const LOG_KEPT: i64 = LOG_KEPT_OF_A_RULE * RULES_AT_MOST as i64;
/// Time is told to the rules this often, and whenever a wait is over.
const TICK: Duration = Duration::from_secs(10);
/// What the write of one action may take.
const ACTION_WITHIN: Duration = Duration::from_millis(if cfg!(test) { 3000 } else { 15_000 });
/// What the reading of the name of what an action acts on may take, before the write and apart from it.
const NAME_WITHIN: Duration = Duration::from_millis(if cfg!(test) { 500 } else { 3000 });
/// A rule says at most once in this time that it stopped at a node; the rest is counted.
const STOPPED_EVERY_MS: i64 = 10_000;
/// Runs whose actions are carried out at once.
const RUNS_AT_ONCE: usize = 32;
/// Runs of one rule that wait to be carried out, and how long one may wait.
const RUNS_WAITING_AT_MOST: usize = 64;
const RUN_WAITS_AT_MOST: Duration = Duration::from_secs(60);
/// The setting that holds the minute since 1970 a "Time" node last struck in.
const STRUCK: &str = "xrulesStruck";
/// Rows of the run log that wait to be written.
const QUEUE_AT_MOST: usize = 500;
/// Events passed on to the feed in a second, and pages that may want it at once.
const FEED_A_SECOND: u32 = 50;
const FEEDS_AT_MOST: usize = 32;
/// Live sockets of the page of the rules one user may hold.
pub const PAGES_PER_USER: usize = 4;
/// "MQTT message arrives" nodes of rules that are on that are listened for, service-wide.
pub const LISTENED_AT_MOST: usize = 200;
/// Messages that wait to be handed to a held connection of a broker.
const OUTBOX: usize = 64;
/// PINGREQ after this long without sending, and without a byte this long after it the connection is broken.
const PING_AFTER: Duration = Duration::from_millis(if cfg!(test) { 300 } else { 20_000 });
const PONG_WITHIN: Duration = Duration::from_millis(if cfg!(test) { 1000 } else { 10_000 });
/// A broker that refused the sign-in is not asked again sooner.
const REFUSED_AT_LEAST: Duration = Duration::from_millis(if cfg!(test) { 500 } else { 60_000 });
/// What an "MQTT message arrives" node says while its topic is subscribed.
const LISTENING: &str = "Listening";
/// Different metadata devices the rules that are on follow, each over one connection.
pub const FOLLOWED_AT_MOST: usize = 32;
/// A metadata device that says nothing at all for this long, neither packet nor status, has lost its connection
/// ([M] 2026 R2: a status comes every 4 s also when there is no metadata).
const SILENT_FOR: Duration = Duration::from_millis(if cfg!(test) { 2000 } else { 30_000 });
/// What is waited before a metadata device is asked again after this many failures in a row.
const RETRY: [Duration; 5] = if cfg!(test) { [Duration::from_millis(50); 5] } else { [Duration::from_secs(1), Duration::from_secs(2), Duration::from_secs(5), Duration::from_secs(10), Duration::from_secs(30)] };
/// What a "Metadata arrives" node says while its device is followed.
const FOLLOWING: &str = "Following";
/// A second as `every` of a data point that reads a value of a device counts it.
const SECOND: Duration = Duration::from_millis(if cfg!(test) { 20 } else { 1000 });
/// After a reading that failed the next try comes after this long at most, until `FAILED_TIMES` in a row failed.
const RETRY_EVERY: u32 = 5;
/// After `FAILED_TIMES` readings in a row that failed, this many seconds lie between tries: of a unit
/// that gives no answer for all its points together, of a point the device says no to for that one.
const FAILING_EVERY: u32 = 30;
/// A device nothing is read from is tried after this many seconds, so that its connectors say how it is.
const KNOCK_EVERY: u32 = 30;
/// Values a device did not give in one request are asked for one by one for this many seconds.
const APART_FOR: u32 = 600;
/// What an action did at Milestone or wrote to a device, ending as the one before of its node, is entered in
/// Activity again only after this long.
const ENTERED_ANEW: Duration = Duration::from_millis(if cfg!(test) { 2000 } else { 3_600_000 });
/// The reading of a device looks at least this often at what it is to read.
const LOOK: Duration = Duration::from_millis(if cfg!(test) { 20 } else { 1000 });

/// Of the picked values of a run its row in the log keeps so many characters of each, and in all.
const SHOWN_AT_MOST: usize = 60;
const SHOWN_IN_ALL: usize = 400;
/// Of each word of what started a run its row keeps so many characters.
const CAUSE_AT_MOST: usize = 100;

const NOTHING_CHOSEN: &str = "Nothing is chosen for this action";
const NOT_CONNECTED: &str = "Not connected to Milestone";
const NOT_IN_TIME: &str = "Milestone did not answer in time. It may have been done all the same";
const NOTHING_SENT: &str = "Milestone did not answer in time. Nothing was sent";
const NO_CONNECTOR: &str = "The connector no longer exists";
/// The camera of an email whose event came from none.
const NO_CAMERA: &str = "The event came from no camera";
const CHANGED_MEANWHILE: &str = "Not carried out: the rule was changed meanwhile";
const OFF_MEANWHILE: &str = "Not carried out: the rule was switched off meanwhile";
const BY_HAND: &str = "A manual recording was on already: it goes on and is not stopped";
const TEST_ONLY: &str = "Not carried out (test)";
const OFF_TO_PRESS: &str = "This rule is switched off. Switch it on to press its button.";

/// Why something was not made, changed or started.
#[derive(Debug, PartialEq)]
pub enum Refused {
    /// There is no such rule, or no such node of the kind asked for.
    Gone,
    Full,
    /// What the check of the core says of the rule.
    Invalid(String),
    /// The database did not take it: its sentence.
    Store(String),
}

/// One row of the run log. `detail` is `{passed: [node], stops: [{node, said}], actions: [Done],
/// cause}` (`cause` below), and of a run that carried picked values `values: ["name = value"]`.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct LogRow {
    pub id: i64,
    /// Milliseconds since 1970.
    pub time: i64,
    pub rule: Uuid,
    /// The rule's name at that time.
    pub name: String,
    pub test: bool,
    pub outcome: String,
    pub detail: Value,
}

/// How one action of a run ended.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Done {
    pub node: String,
    pub ok: bool,
    pub said: String,
}

/// The last time an action node was carried out.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Last {
    pub time: i64,
    pub ok: bool,
    pub said: String,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct RuleStatus {
    pub nodes: Vec<NodeStatus>,
    /// By action node; only those carried out since the rule was saved or the service started.
    pub actions: BTreeMap<String, Last>,
    /// Until when the rule carries nothing out, as it ran too often (`Memory::may_act`).
    pub paused: Option<i64>,
    /// The service's time when this was said, in ms since 1970 as the `until` of the nodes: what counts down goes by it.
    pub now: i64,
}

/// What `subscribe` hears.
#[derive(Clone, Debug)]
pub enum Told {
    Row(Arc<LogRow>),
    /// The live status of this rule changed.
    Status(Uuid),
    /// A rule was saved or removed: who shows the list reads it again.
    Rules,
    /// The run log was emptied.
    Cleared,
}

/// One incoming event as the feed passes it on.
#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Seen {
    /// The event's id, which the row of a run it started names too; empty when it has none.
    pub id: String,
    pub time: String,
    /// The id of the event type.
    pub event: String,
    pub source_kind: String,
    pub source_id: String,
    /// How many were left out since the one passed on before.
    pub left_out: u64,
}

/// Held by a page that wants every event; while one is held the service listens for all types.
pub struct Feed {
    pub events: broadcast::Receiver<Seen>,
    hub: Arc<XRules>,
}

impl Drop for Feed {
    fn drop(&mut self) {
        self.hub.feeds.fetch_sub(1, Ordering::SeqCst);
        self.hub.wall.listen_anew();
    }
}

/// A page's place among its user's live sockets, held as long as the socket.
pub struct Seat {
    hub: Arc<XRules>,
    sid: String,
}

impl Drop for Seat {
    fn drop(&mut self) {
        let mut pages = self.hub.pages.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(open) = pages.get_mut(&self.sid) {
            *open = open.saturating_sub(1);
            if *open == 0 {
                pages.remove(&self.sid);
            }
        }
    }
}

/// What the events socket is to be listened for.
#[derive(Debug, PartialEq)]
pub struct Wanted {
    /// Ids of event types, sorted, or "*" for all.
    pub types: Vec<String>,
    /// The device groups the rules name as sources, sorted.
    pub groups: Vec<Link>,
    /// The enabled rules with an "Event" node.
    pub rules: usize,
    pub feed: bool,
}

/// How a run is carried out: the moment of what started it, whether it is a test, and what
/// started it where something came in (none: the clock or a hand).
#[derive(Clone)]
struct How {
    at: i64,
    test: bool,
    act: bool,
    came: Option<Arc<Came>>,
}

/// What started a run, for the places in braces of an HTTP request and for its row in the log.
/// `said`: what the event and its source are called where Milestone has no item for them. `kind`:
/// "event", "hook", "button", "point", "mqtt" or "metadata". `id`: the event's, as the feed has it; empty where none.
struct Came {
    kind: &'static str,
    id: String,
    event: String,
    source: String,
    said: Option<(String, String)>,
}

/// An "HTTP request arrives" node of a rule that is on.
pub struct HookAt {
    pub rule: Uuid,
    /// The rule as it was when its address was looked up.
    pub modified: DateTime<Utc>,
    pub node: String,
    pub hook: xhttp::Hook,
}

struct Live {
    rule: Arc<Rule>,
    memory: Memory,
    /// How each wait of `memory` was started, by the id of the wait. At most as many as the core
    /// lets wait.
    waiting: HashMap<u64, How>,
    /// By action node, what was last done; by "MQTT message arrives" node, whether it listens; by "Metadata
    /// arrives" node, whether its device is followed.
    last: HashMap<String, Last>,
    /// By "Metadata arrives" node, what it remembers from one packet to the next.
    metas: HashMap<String, xmeta::Memory>,
    /// By the node a run stopped at: when a row last said so, and how many more were left out
    /// since. At most one entry a node of the rule.
    quiet: HashMap<String, (i64, u64)>,
    /// By action node that writes to Milestone or to a device, what Activity last said of it.
    written: HashMap<String, Entered>,
}

/// The last Activity entry of a node, and the writes since that ended the same and got none.
struct Entered {
    failed: Option<String>,
    at: tokio::time::Instant,
    /// The same moment on the clock.
    time: i64,
    more: u64,
}

/// What the reading of a device keeps of a point from one reading to the next.
#[derive(Default)]
struct Polled {
    /// The point and its connector as they were: what was changed is read anew.
    stamp: (DateTime<Utc>, DateTime<Utc>),
    /// Readings of this value in a row that the device answered with no, or did not answer.
    fails: u32,
    /// When it is read next; none: at once.
    due: Option<tokio::time::Instant>,
    /// Until when it is read by itself: the device did not take one request for it and its neighbours.
    alone: Option<tokio::time::Instant>,
}

impl Polled {
    /// What is kept of the point of `job`, begun anew when it or its connector was changed.
    fn of<'a>(polled: &'a mut HashMap<Uuid, Polled>, job: &Job) -> &'a mut Polled {
        let stamp = (job.modified, job.connector_modified);
        let state = polled.entry(job.point).or_default();
        if state.stamp != stamp {
            *state = Polled { stamp, ..Polled::default() };
        }
        state
    }
}

/// One reading that is due.
struct Job {
    point: Uuid,
    /// Of the point as it was when the reading began.
    modified: DateTime<Utc>,
    register: Register,
    /// What the point is called.
    of: String,
    /// The point's connector, as it was when the reading began.
    connector: Uuid,
    connector_modified: DateTime<Utc>,
    target: xmodbus::Target,
}

/// What following a broker keeps of its data points, over its connections.
#[derive(Default)]
struct Following {
    /// When each last got a value, for those that get old without one.
    heard: HashMap<Uuid, tokio::time::Instant>,
    /// Those that got one since their topic was asked for on this connection: a kept message that comes again, because
    /// another one was asked for, may be older than what they have.
    filled: HashSet<Uuid>,
}

/// What the reading of a device keeps of one of its units: readings in a row that got no answer,
/// and until when none of its points is read.
#[derive(Default)]
struct Unit {
    fails: u32,
    until: Option<tokio::time::Instant>,
}

/// The addresses the readings take together: the first, and the one after the last.
fn span_of(jobs: &[Job]) -> (u32, u32) {
    let spans = || jobs.iter().map(|job| job.register.span());
    (spans().map(|(from, _)| from).min().unwrap_or(0), spans().map(|(_, to)| to).max().unwrap_or(0))
}

/// `jobs`, one reading, with those of `others` that one request reads along with it: of the same connector, unit and
/// table, and without an address in between that nobody asked for, which the device may not have.
fn with_neighbours(mut jobs: Vec<Job>, mut others: Vec<Job>) -> Vec<Job> {
    let Some(first) = jobs.first() else { return jobs };
    let (connector, unit, table, most) = (first.connector, first.register.unit, first.register.table, first.register.at_once());
    others.retain(|job| (job.connector, job.register.unit, job.register.table) == (connector, unit, table));
    others.sort_by_key(|job| job.register.address);
    let (mut from, mut to) = span_of(&jobs);
    for (start, end) in others.iter().map(|job| job.register.span()) {
        if start >= from && start <= to && end.saturating_sub(from) <= most {
            to = to.max(end);
        }
    }
    for (start, end) in others.iter().rev().map(|job| job.register.span()) {
        if start < from && end >= from && to.saturating_sub(start) <= most {
            (from, to) = (start, to.max(end));
        }
    }
    jobs.extend(others.into_iter().filter(|job| { let (start, end) = job.register.span(); start >= from && end <= to }));
    jobs
}

/// What is kept of trying a device nothing is read from.
#[derive(Default)]
struct Knocked {
    /// The connectors to it as they were: after a change it is tried anew.
    stamp: Vec<(Uuid, DateTime<Utc>)>,
    fails: u32,
    due: Option<tokio::time::Instant>,
}

/// The connector an MQTT or email node names.
fn connector_of(node: &Node) -> Option<Uuid> {
    let connector = match &node.kind {
        Kind::Mqtt(waiting) => &waiting.connector,
        Kind::MqttSend(sending) => &sending.connector,
        Kind::Email(sending) => &sending.connector,
        _ => return None,
    };
    Uuid::parse_str(connector).ok()
}

fn uses(node: &Node, connector: Uuid) -> bool {
    connector_of(node) == Some(connector)
}

/// What an "MQTT message arrives" node waits for, when it is complete.
fn waiting_of(node: &Node) -> Option<&xmqtt::Waiting> {
    match &node.kind {
        Kind::Mqtt(waiting) if waiting.lacks().is_none() => Some(waiting),
        _ => None,
    }
}

/// How many "MQTT message arrives" nodes a rule has.
fn listens_of(rule: &Rule) -> usize {
    rule.nodes.iter().filter(|n| matches!(n.kind, Kind::Mqtt(_))).count()
}

/// A message on its way to a held connection, with where the answer goes.
struct Outgoing {
    message: xmqtt::Message,
    answer: oneshot::Sender<Result<String, String>>,
}

impl Outgoing {
    fn not_sent(self, why: &str) {
        // Whoever gave up hears nothing any more.
        let _ = self.answer.send(Err(format!("Not connected to the broker: {why}")));
    }
}

const UNFIT: &str = "This action does not fit the kind of its data point";
const READ_ONLY: &str = "This data point belongs to a connector and is only read";

/// The picked value `from` for a point of `kind` of a device, as it arrived: not held to what a data point of our own
/// takes, which would write another number.
fn picked_value(kind: PointKind, from: &str, picks: &[Picked]) -> Result<Now, String> {
    let picked = picks.iter().find(|(name, _)| name == from).and_then(|(_, v)| v.as_deref()).ok_or_else(|| missing(from))?;
    match kind {
        PointKind::Number => as_number(picked).map(Now::Number).ok_or_else(|| format!("“{from}” is not a number")),
        PointKind::Switch => set_from(&Now::Switch(false), picked).map_err(|why| format!("“{from}” {why}")),
        PointKind::Text => Ok(Now::Text(picked.to_string())),
    }
}

/// What a held connection of a broker keeps of its subscriptions and of what it sent.
#[derive(Default)]
struct Line {
    /// Topics asked for and not answered yet, by packet id.
    asked: HashMap<u16, String>,
    /// What is subscribed, with its quality of service; then those the broker took and refused.
    subscribed: BTreeMap<String, u8>,
    granted: HashSet<String>,
    refused: HashSet<String>,
    /// Messages the broker has not confirmed yet, by packet id. At most one for each run.
    waiting: HashMap<u16, oneshot::Sender<Result<String, String>>>,
    /// The data points that hear a topic, with what made the value of each when it was last looked at.
    points: HashMap<Uuid, (xmqtt::Topic, PointKind)>,
    /// What was wanted then, when the connector was last changed and how often it was switched or
    /// changed in more than its name.
    wanted: BTreeSet<(String, u8)>,
    modified: Option<DateTime<Utc>>,
    restarts: u64,
}

impl Line {
    fn free_id(&self, open: &mut xmqtt::Open) -> u16 {
        loop {
            let id = open.id();
            if !self.asked.contains_key(&id) && !self.waiting.contains_key(&id) {
                return id;
            }
        }
    }

    /// What a node that waits for `topic` says; none: the broker did not answer yet.
    fn of(&self, topic: &str) -> Option<(bool, &'static str)> {
        let holds = |all: &HashSet<String>| all.iter().any(|filter| filter == topic || xmqtt::covers(filter, topic));
        // What one the broker took brings is heard, also where a wider one was refused.
        if holds(&self.granted) {
            return Some((true, LISTENING));
        }
        holds(&self.refused).then_some((false, REFUSED_TOPIC))
    }
}

fn off(name: &str) -> String {
    format!("The connector “{name}” is off")
}

/// What a "Metadata arrives" node watches for.
fn watch_of(node: &Node) -> Option<&xmeta::Watch> {
    match &node.kind {
        Kind::Metadata(watch) => Some(watch),
        _ => None,
    }
}

/// Whether `node` is a complete "Metadata arrives" node of `device`.
fn watches(node: &Node, device: &str) -> bool {
    watch_of(node).is_some_and(|w| w.lacks().is_none() && w.device.eq_ignore_ascii_case(device))
}

/// The metadata devices the nodes of a rule name, in small letters.
fn sensors_of(rule: &Rule) -> impl Iterator<Item = String> + '_ {
    rule.nodes.iter().filter_map(watch_of).filter(|w| !w.device.is_empty()).map(|w| w.device.to_ascii_lowercase())
}

/// The login the service follows metadata with.
pub(crate) fn service_token(recorders: Arc<Recorders>) -> UserToken {
    Arc::new(move |fresh| {
        let recorders = recorders.clone();
        Box::pin(async move {
            let token = recorders.token.get().await.map_err(|e| e.message)?;
            if fresh { recorders.token.refused(&token).await.map_err(|e| e.message) } else { Ok(token) }
        })
    })
}

/// A run with actions that waits for its turn.
struct Queued {
    rule: Arc<Rule>,
    run: Run,
    how: How,
    /// Not carried out when its turn comes later than this.
    latest: Instant,
    /// The request that started it, for its lines in the log and in Activity.
    rid: String,
    assistant: bool,
}

/// Lets the queue of a rule go when what works it panics: the next run begins another.
struct Worker(Arc<XRules>, Uuid);

impl Drop for Worker {
    fn drop(&mut self) {
        if std::thread::panicking() {
            self.0.runs().remove(&self.1);
        }
    }
}

/// A node that fired: of which rule, what it picked of what arrived, and what came.
struct Fired {
    rule: Uuid,
    node: String,
    picks: Vec<Picked>,
    came: Arc<Came>,
}

/// A run that came out of the memory, with what was decided about it under the lock.
struct Due {
    rule: Arc<Rule>,
    run: Run,
    how: How,
    storm: Storm,
    /// Of the row of a run that stopped: how many like it were left out before it; none: this
    /// one is left out too.
    more: Option<u64>,
}

impl Live {
    fn new(rule: Rule) -> Live {
        Live { rule: Arc::new(rule), memory: Memory::default(), waiting: HashMap::new(), last: HashMap::new(), metas: HashMap::new(), quiet: HashMap::new(), written: HashMap::new() }
    }

    fn settle(&mut self, mut run: Run, how: How, now: i64) -> Due {
        for gone in &run.replaced {
            self.waiting.remove(gone);
        }
        // What a "Wait" holds back acts later, once for each event, so leaving something there counts as acting
        // does. A "Quiet for" holds one at a time and is free.
        let waits = |rule: &Rule, wait: &crate::xrules::Waits| rule.node(&wait.node).is_some_and(|n| matches!(n.kind, Kind::Wait { .. }));
        let delays = run.waiting.iter().any(|w| waits(&self.rule, w));
        // A test by hand is neither counted nor stopped. Nor is what comes out of a "Wait" or "Quiet for": it was
        // counted when it was left there, and dropping it would leave on what the run before it switched on.
        let storm = if how.act && !how.test && run.wait.is_none() && (delays || !run.actions.is_empty()) { self.memory.may_act(now) } else { Storm::Act };
        if storm != Storm::Act {
            let back: Vec<u64> = run.waiting.iter().filter(|w| waits(&self.rule, w)).map(|w| w.id).collect();
            self.memory.not_waiting(&back);
            run.waiting.retain(|w| !back.contains(&w.id));
        }
        for wait in &run.waiting {
            self.waiting.insert(wait.id, how.clone());
        }
        let more = match stopped(&run) {
            Some(stop) if !how.test && run.actions.is_empty() => self.say_stopped(&stop.node, now),
            _ => Some(0),
        };
        Due { rule: self.rule.clone(), run, how, storm, more }
    }

    /// Whether a row is to say that a run stopped at `node`, and how many like it it stands for.
    fn say_stopped(&mut self, node: &str, now: i64) -> Option<u64> {
        if let Some((said, left_out)) = self.quiet.get_mut(node) {
            if (0..STOPPED_EVERY_MS).contains(&now.saturating_sub(*said)) {
                *left_out = left_out.saturating_add(1);
                return None;
            }
        }
        Some(self.quiet.insert(node.to_string(), (now, 0)).map_or(0, |(_, left_out)| left_out))
    }
}

/// Where a run was stopped, not only left waiting for more.
fn stopped(run: &Run) -> Option<&Stop> {
    run.stops.iter().find(|s| s.said.starts_with("Stopped"))
}

/// `at` with the local weekday and minute of the day of this computer.
fn now_at(at: i64, points: &HashMap<Uuid, Now>) -> Moment<'_> {
    let local = DateTime::from_timestamp_millis(at).unwrap_or_default().with_timezone(&Local);
    let weekday = u8::try_from(local.weekday().number_from_monday()).unwrap_or(1);
    let minute = u16::try_from(local.hour() * 60 + local.minute()).unwrap_or(0);
    Moment { at, weekday, minute, points, picks: &[], event: 0 }
}

fn missing(name: &str) -> String {
    format!("“{name}” is missing in what arrived")
}

/// A text of a node names no picked value this run lacks, and no data point that was never read;
/// else why it is not carried out.
fn all_there(values: &xhttp::Values, uses: impl Fn(&str) -> bool) -> Result<(), String> {
    values.missing(&uses).map_or(Ok(()), |name| Err(missing(name)))?;
    values.unread(&uses).map_or(Ok(()), |name| Err(format!("The data point “{name}” has no value yet")))
}

/// A data point's value as a place and a picked value have it: a text without quotes.
pub(crate) fn text_of(now: &Now) -> String {
    match now {
        Now::Text(text) => text.clone(),
        now => now.to_string(),
    }
}

/// A picked value as the run log has it.
fn short(value: &str) -> String {
    if value.chars().count() > SHOWN_AT_MOST { crate::models::cut(value, SHOWN_AT_MOST - 1) } else { value.to_string() }
}

/// The picked values of a run, as its row says them.
pub(crate) fn shown(picks: &[Picked]) -> Vec<String> {
    let mut left = SHOWN_IN_ALL;
    picks
        .iter()
        .map_while(|(name, value)| {
            let line: String = format!("{name} = {}", value.as_deref().map_or_else(|| "missing".to_string(), short)).chars().take(left).collect();
            left -= line.chars().count();
            (!line.is_empty()).then_some(line)
        })
        .collect()
}

/// What started a run, as its row keeps it: `{kind, at}`, of an event also `id`, `event` (the id
/// of its type), `sourceKind` and `source` (the id of its source), of a node that is no event of
/// Milestone `source` (its label). `kind`: "event", "hook", "button", "point", "mqtt", "metadata", and without
/// anything that came "time" (the clock) or "test" (by hand). Never anything of a request.
fn cause(how: &How) -> Value {
    let Some(came) = &how.came else { return json!({ "kind": if how.test { "test" } else { "time" }, "at": how.at }) };
    let cut = |word: &str| crate::models::cut(word, CAUSE_AT_MOST);
    let mut cause = json!({ "kind": came.kind, "at": how.at });
    match &came.said {
        Some((_, label)) => cause["source"] = json!(cut(label)),
        None => {
            let (kind, id) = came.source.split_once('/').unwrap_or((came.source.as_str(), ""));
            cause["event"] = json!(cut(&came.event));
            cause["sourceKind"] = json!(cut(kind));
            cause["source"] = json!(cut(id));
        }
    }
    if !came.id.is_empty() {
        cause["id"] = json!(cut(&came.id));
    }
    cause
}

/// "Ran: 3 actions ok", or how many failed and why the first of them did.
fn outcome(done: &[Done]) -> String {
    let failed = done.iter().filter(|d| !d.ok).count();
    match done.iter().find(|d| !d.ok) {
        Some(first) => format!("Ran, {failed} of {} failed: {}", done.len(), first.said),
        None => format!("Ran: {} {} ok", done.len(), if done.len() == 1 { "action" } else { "actions" }),
    }
}

/// The actions of a run in their order, the emails after the others: an output does not wait for a mail server that hangs.
fn emails_last(mut actions: Vec<&Node>) -> Vec<&Node> {
    actions.sort_by_key(|node| matches!(node.kind, Kind::Email(_)));
    actions
}

/// The same end for every action of a run that is not carried out.
fn each(run: &Run, ok: bool, said: &str) -> Vec<Done> {
    run.actions.iter().map(|node| Done { node: node.clone(), ok, said: said.to_string() }).collect()
}

/// `work` until `deadline`; `late` is what to say when it is not done by then.
async fn within<T>(deadline: tokio::time::Instant, late: &str, work: impl std::future::Future<Output = Result<T, String>>) -> Result<T, String> {
    tokio::time::timeout_at(deadline, work).await.unwrap_or_else(|_| Err(late.to_string()))
}

/// An item of Milestone, for its name, read before anything is sent; an error is its sentence.
async fn read(client: Option<&Arc<Milestone>>, resource: &str, id: &str) -> Result<Value, String> {
    let client = client.ok_or(NOT_CONNECTED)?;
    within(tokio::time::Instant::now() + NAME_WITHIN, NOTHING_SENT, async { client.item(resource, id).await.map_err(|e| e.why()) }).await
}

fn name_of(found: &Result<Value, String>, id: &str) -> String {
    found.as_ref().ok().and_then(|item| item["name"].as_str()).unwrap_or(id).to_string()
}

/// After how many seconds a camera ends a manual recording by itself ("Stop a manual recording after"), if it does.
fn own_end(camera: &Value) -> Option<u32> {
    let minutes = camera["manualRecordingTimeoutMinutes"].as_u64().filter(|_| camera["manualRecordingTimeoutEnabled"] == true)?;
    u32::try_from(minutes.saturating_mul(60)).ok()
}

/// An id chosen for an action; a draft may have none, and it goes into an address.
fn chosen(id: &str) -> Result<(), String> {
    Uuid::parse_str(id).map(|_| ()).map_err(|_| NOTHING_CHOSEN.to_string())
}

/// What earlier versions kept of XVideo-Wall: read once, to become a rule.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct WallEntry {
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

impl Default for WallEntry {
    fn default() -> Self {
        WallEntry { id: Uuid::new_v4(), name: String::new(), enabled: true, when: When::default(), who: Who::default(), show: Show::default(), for_s: None, modified: Utc::now() }
    }
}

/// Once, at the start: every XVideo-Wall entry of earlier versions becomes a rule with its id, one
/// "Event" node wired to one "XVideo-Wall" action, and the entry is removed. A rule the core's
/// check does not take as complete is kept switched off.
fn carry_over(store: &Store) {
    let _editing = store.editing();
    let entries = store.walls();
    if entries.is_empty() {
        return;
    }
    // An entry whose rule was kept while its own removal failed is only removed now.
    let kept: HashSet<Uuid> = store.xrules().into_iter().map(|r| r.id).collect();
    let mut names = vec![];
    for entry in entries {
        if !kept.contains(&entry.id) {
            // The own views of an earlier version are gone: to be chosen again.
            let show = if entry.show.kind == "view" { Show::default() } else { entry.show };
            let node = |id: &str, x: i32, kind: Kind| Node { id: id.into(), x, y: 80, label: String::new(), kind };
            let mut rule = Rule {
                id: entry.id,
                name: entry.name.trim().chars().take(NAME_AT_MOST).collect(),
                enabled: entry.enabled,
                modified: entry.modified,
                nodes: vec![node("e", 40, Kind::Event(entry.when)), node("w", 420, Kind::Wall { who: entry.who, show, for_s: entry.for_s })],
                wires: vec![Wire { from: "e".into(), to: "w".into(), slot: 0 }],
            };
            let mut checked = rule.clone();
            checked.enabled = true;
            match checked.tidy_and_check() {
                Ok(()) => {
                    checked.enabled = rule.enabled;
                    rule = checked;
                }
                Err(_) => {
                    rule.enabled = false;
                    // Tidied all the same where only its completeness was wanting.
                    let mut off = rule.clone();
                    if off.tidy_and_check().is_ok() {
                        rule = off;
                    }
                }
            }
            // The store said why in the log; the entry stays for the next start.
            if store.try_save_xrule(&rule).is_err() {
                continue;
            }
            names.push(format!("“{}”{}", rule.name, if rule.enabled { "" } else { " (off)" }));
        }
        let _ = store.try_delete_wall(entry.id);
    }
    if !names.is_empty() {
        let text = format!("XVideo-Wall entries are rules of XRules now: {}", names.join(", "));
        store.audit("", "XVideo-Wall entries moved to XRules", &crate::models::cut(&text, 2000), true);
    }
}

/// The hub. `save`, `remove` and `follow_view` are called with `store.editing()` held; it is
/// always taken before the hub's own lock. Nothing is waited for while that lock is held.
pub struct XRules {
    store: Arc<Store>,
    conn: Arc<Conn>,
    recorders: Arc<Recorders>,
    /// Where the metadata devices are, and how long things are waited for.
    live: Arc<crate::live::Live>,
    wall: Arc<Wall>,
    points: Arc<Points>,
    connectors: Arc<Connectors>,
    /// The changes of data points from the start on, until `run` takes it.
    changes: Mutex<Option<broadcast::Receiver<Change>>>,
    held: Mutex<HashMap<Uuid, Live>>,
    /// Rows of the run log that are not written yet.
    queue: Mutex<VecDeque<LogRow>>,
    queued: Notify,
    /// A wait began or a rule changed: the clock looks again when it is due.
    clock: Notify,
    told: broadcast::Sender<Told>,
    feed: broadcast::Sender<Seen>,
    feeds: AtomicUsize,
    /// The second the feed is in, what it passed on in it, and what it left out since.
    passed: Mutex<(Instant, u32, u64)>,
    running: Arc<Semaphore>,
    /// By rule, the runs that wait, oldest first. A rule is here exactly while a task works its queue.
    runs: Mutex<HashMap<Uuid, VecDeque<Queued>>>,
    /// Open live sockets of the pages of the rules, by the SID of their user.
    pages: Mutex<HashMap<String, usize>>,
    sockets: crate::live::Sockets,
    /// The connections to Modbus devices.
    modbus: xmodbus::Devices,
    /// The points that were written and are to be read at once.
    again: Mutex<HashSet<Uuid>>,
    /// Who sends: by connector the way to the connection that is held to its broker.
    links: Mutex<HashMap<Uuid, mpsc::Sender<Outgoing>>>,
    /// The cameras that record for a while.
    recordings: crate::xrecord::Recordings,
    /// A rule, a connector or a point of one changed: the reading of Modbus devices and the following of metadata
    /// devices look which there are.
    poll: Notify,
}

impl XRules {
    pub fn new(store: Arc<Store>, conn: Arc<Conn>, recorders: Arc<Recorders>, wall: Arc<Wall>, points: Arc<Points>, connectors: Arc<Connectors>, live: Arc<crate::live::Live>) -> Arc<XRules> {
        carry_over(&store);
        let mut held: HashMap<Uuid, Live> = store.xrules().into_iter().map(|r| (r.id, Live::new(r))).collect();
        // A start within the minute a "Time" node struck does not strike it again.
        let now = Utc::now().timestamp_millis();
        if store.setting(STRUCK).and_then(|m| m.parse::<i64>().ok()) == Some(now.div_euclid(60_000)) {
            for live in held.values_mut() {
                let rule = live.rule.clone();
                live.memory.take_over(None, &rule, now);
            }
        }
        let recordings = crate::xrecord::Recordings::new(store.clone(), live.clone(), service_token(recorders.clone()));
        let changes = Mutex::new(Some(points.changes()));
        Arc::new(XRules {
            store,
            conn,
            recorders,
            live,
            wall,
            points,
            connectors,
            changes,
            held: Mutex::new(held),
            queue: Mutex::new(VecDeque::new()),
            queued: Notify::new(),
            clock: Notify::new(),
            // Room for a burst: an event that every rule waits for says some hundred things at once.
            told: broadcast::Sender::new(1024),
            feed: broadcast::Sender::new(256),
            feeds: AtomicUsize::new(0),
            passed: Mutex::new((Instant::now(), 0, 0)),
            running: Arc::new(Semaphore::new(RUNS_AT_ONCE)),
            runs: Mutex::new(HashMap::new()),
            pages: Mutex::new(HashMap::new()),
            sockets: crate::live::Sockets::default(),
            modbus: xmodbus::Devices::default(),
            again: Mutex::new(HashSet::new()),
            links: Mutex::new(HashMap::new()),
            recordings,
            poll: Notify::new(),
        })
    }

    fn held(&self) -> MutexGuard<'_, HashMap<Uuid, Live>> {
        self.held.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn runs(&self) -> MutexGuard<'_, HashMap<Uuid, VecDeque<Queued>>> {
        self.runs.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn links(&self) -> MutexGuard<'_, HashMap<Uuid, mpsc::Sender<Outgoing>>> {
        self.links.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn again(&self) -> MutexGuard<'_, HashSet<Uuid>> {
        self.again.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn queue(&self) -> MutexGuard<'_, VecDeque<LogRow>> {
        self.queue.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn tell(&self, told: Told) {
        // Nobody listening is no failure.
        let _ = self.told.send(told);
    }

    /// What is listened for and when the clock is due are worked out again.
    fn changed(&self, id: Uuid) {
        self.wall.listen_anew();
        self.clock.notify_one();
        self.poll.notify_one();
        self.tell(Told::Status(id));
    }

    // ---------- the rules

    /// Every rule, by name.
    pub fn list(&self) -> Vec<Rule> {
        let mut all: Vec<Rule> = self.held().values().map(|l| (*l.rule).clone()).collect();
        all.sort_by(|a, b| crate::report::natural(&a.name, &b.name));
        all
    }

    pub fn get(&self, id: Uuid) -> Option<Rule> {
        self.held().get(&id).map(|l| (*l.rule).clone())
    }

    /// A new rule or a changed one; what it remembered is forgotten, but for when its "Time"
    /// nodes last struck.
    pub fn save(&self, mut rule: Rule) -> Result<Rule, Refused> {
        let old = self.get(rule.id);
        rule.keep_secrets(old.as_ref()).map_err(Refused::Invalid)?;
        rule.tidy_and_check().map_err(Refused::Invalid)?;
        let kinds = self.points.kinds();
        rule.fits(&kinds).map_err(Refused::Invalid)?;
        let topics = self.points.topics();
        rule.check_heard(&topics).map_err(Refused::Invalid)?;
        rule.seal_secrets().map_err(Refused::Store)?;
        {
            let held = self.held();
            if !held.contains_key(&rule.id) && held.len() >= RULES_AT_MOST {
                return Err(Refused::Full);
            }
            if rule.enabled {
                let others_listened: usize = held.values().filter(|l| l.rule.enabled && l.rule.id != rule.id).map(|l| listens_of(&l.rule)).sum();
                if listens_of(&rule) > 0 && others_listened + listens_of(&rule) > LISTENED_AT_MOST {
                    return Err(Refused::Invalid(format!("At most {LISTENED_AT_MOST} \"MQTT message arrives\" nodes of rules that are on are listened for. Switch a rule that has some off.")));
                }
                // Each of the kind the node is for.
                let gone = rule.nodes.iter().find(|n| {
                    connector_of(n).is_some_and(|id| self.connectors.get(id).is_none_or(|c| if matches!(n.kind, Kind::Email(_)) { c.email().is_none() } else { c.mqtt().is_none() }))
                });
                if let Some(node) = gone {
                    return Err(Refused::Invalid(format!("The connector of \"{}\" no longer exists. Choose another.", title(node))));
                }
                let lost = rule.nodes.iter().find(|n| matches!(n.kind, Kind::Changed { .. }) && !point_of(n).is_some_and(|id| kinds.contains_key(&id)));
                if let Some(node) = lost {
                    return Err(Refused::Invalid(format!("The data point of \"{}\" no longer exists. Choose another.", title(node))));
                }
                let mut sensors: HashSet<String> = sensors_of(&rule).collect();
                if !sensors.is_empty() {
                    sensors.extend(held.values().filter(|l| l.rule.enabled && l.rule.id != rule.id).flat_map(|l| sensors_of(&l.rule)));
                    if sensors.len() > FOLLOWED_AT_MOST {
                        return Err(Refused::Invalid(format!("Rules that are on follow at most {FOLLOWED_AT_MOST} different metadata devices. Switch a rule that follows others off.")));
                    }
                }
                let mut others: Vec<&Rule> = held.values().map(|l| l.rule.as_ref()).collect();
                others.sort_by(|a, b| crate::report::natural(&a.name, &b.name));
                if let Some(other) = rule.loop_through(&others, &topics) {
                    return Err(Refused::Invalid(format!("This rule and the rule “{}” would trigger each other without end.", other.name)));
                }
            }
        }
        rule.modified = Utc::now();
        self.store.try_save_xrule(&rule).map_err(Refused::Store)?;
        {
            let mut held = self.held();
            let mut live = Live::new(rule.clone());
            live.memory.take_over(held.get(&rule.id).map(|old| (old.rule.as_ref(), &old.memory)), &rule, rule.modified.timestamp_millis());
            held.insert(rule.id, live);
        }
        self.connectors.rule_changed(rule.id);
        self.changed(rule.id);
        self.tell(Told::Rules);
        Ok(rule)
    }

    pub fn remove(&self, id: Uuid) -> Result<(), String> {
        self.store.try_delete_xrule(id)?;
        self.held().remove(&id);
        self.connectors.rule_changed(id);
        self.changed(id);
        self.tell(Told::Rules);
        Ok(())
    }

    /// The name of a rule that writes, compares or waits for the data point, when one does.
    pub fn uses_point(&self, id: Uuid) -> Option<String> {
        self.list().into_iter().find(|r| r.nodes.iter().any(|n| point_of(n) == Some(id))).map(|r| r.name)
    }

    /// A rule, on or off, with an action that changes the data point.
    pub fn writes_point(&self, id: Uuid) -> Option<String> {
        self.list().into_iter().find(|r| r.nodes.iter().any(|n| matches!(n.kind, Kind::Point { .. }) && point_of(n) == Some(id))).map(|r| r.name)
    }

    /// The names of the rules, on or off, with a node that names the connector or one of its data points.
    pub fn uses_connector(&self, id: Uuid) -> Vec<String> {
        let points = self.points.ids_of(id);
        let uses_it = |n: &Node| uses(n, id) || point_of(n).is_some_and(|p| points.contains(&p));
        let mut names: Vec<String> = self.held().values().filter(|l| l.rule.nodes.iter().any(uses_it)).map(|l| l.rule.name.clone()).collect();
        names.sort_by(|a, b| crate::report::natural(a, b));
        names
    }

    /// The units of the connector that its data points read; 0 for the connection itself, of a broker and of a
    /// device nothing is read from.
    pub fn units_of(&self, id: Uuid) -> HashSet<u32> {
        let units: HashSet<u32> = self.points.read_points(id).into_iter().filter_map(|p| p.register().map(|r| r.unit)).collect();
        if units.is_empty() { HashSet::from([0]) } else { units }
    }

    /// A point that reads a device was made, changed or deleted.
    pub fn points_changed(&self) {
        self.poll.notify_one();
    }

    /// A connector was changed: what its nodes read and said is of the device as it was, unless only
    /// the name is new.
    pub fn connector_changed(&self, id: Uuid, only_name: bool) {
        let mut told = vec![];
        for live in self.held().values_mut() {
            let rule = live.rule.clone();
            let mut used = false;
            for node in rule.nodes.iter().filter(|n| uses(n, id)) {
                used = true;
                if !only_name {
                    live.last.remove(&node.id);
                }
            }
            if used {
                told.push(rule.id);
            }
        }
        self.poll.notify_one();
        for rule in told {
            self.tell(Told::Status(rule));
        }
    }

    /// The connector a node names, when it can be used; else why not.
    fn usable(&self, id: &str) -> Result<Connector, String> {
        let found = Uuid::parse_str(id).ok().and_then(|id| self.connectors.get(id)).ok_or(NO_CONNECTOR)?;
        if !found.enabled {
            return Err(off(&found.name));
        }
        Ok(found)
    }

    /// Why nothing is written to the `what` of a connector that is known not to be connected: it would only wait for
    /// its time limit. None where it is connected, or where that is not known yet.
    fn not_connected(&self, connector: Uuid, what: &str) -> Option<String> {
        let connected = self.points.of(connector, What::Connected).and_then(|id| self.points.get(id))?;
        if connected.state != State::Good || connected.now() != Now::Switch(false) {
            return None;
        }
        let why = self.connectors.state(connector, &self.units_of(connector)).filter(|health| !health.ok).map(|health| format!(": {}", health.said));
        Some(format!("Not connected to the {what}{}", why.unwrap_or_default()))
    }

    /// The rules that show the view `old` show `new` from now on: a view made anew has another
    /// id. Answers their names. What they remember stays.
    pub fn follow_view(&self, old: &str, new: &str) -> Vec<String> {
        let mut followed = vec![];
        for mut rule in self.list() {
            let mut shows = false;
            for node in &mut rule.nodes {
                match &mut node.kind {
                    Kind::Wall { show, .. } if show.kind == "xview" && show.id.eq_ignore_ascii_case(old) => {
                        show.id = new.to_lowercase();
                        shows = true;
                    }
                    _ => {}
                }
            }
            if !shows {
                continue;
            }
            rule.modified = Utc::now();
            if self.store.try_save_xrule(&rule).is_ok() {
                followed.push(rule.name.clone());
                if let Some(live) = self.held().get_mut(&rule.id) {
                    live.rule = Arc::new(rule);
                }
            }
        }
        if !followed.is_empty() {
            self.tell(Told::Rules);
        }
        followed
    }

    pub fn status(&self, id: Uuid) -> Option<RuleStatus> {
        let values = self.points.values();
        let now = now_at(Utc::now().timestamp_millis(), &values);
        let held = self.held();
        let live = held.get(&id)?;
        let mut status = RuleStatus { nodes: live.memory.status(&live.rule, now), actions: live.last.iter().map(|(n, l)| (n.clone(), l.clone())).collect(), paused: live.memory.paused(now.at), now: now.at };
        // Said when asked, of the connector as it is now: nothing of it is kept with the rule.
        for node in live.rule.nodes.iter().filter(|_| live.rule.enabled) {
            let Some(connector) = connector_of(node).and_then(|id| self.connectors.get(id)).filter(|c| !c.enabled) else { continue };
            status.actions.insert(node.id.clone(), Last { time: connector.modified.timestamp_millis(), ok: false, said: off(&connector.name) });
        }
        Some(status)
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Told> {
        self.told.subscribe()
    }

    // ---------- the live sockets of the pages (`api/xrules.rs`)

    /// A place for one more socket of the user. None: they have `PAGES_PER_USER` open.
    pub fn seat(self: &Arc<Self>, sid: &str) -> Option<Seat> {
        let mut pages = self.pages.lock().unwrap_or_else(|e| e.into_inner());
        let open = pages.entry(sid.to_string()).or_default();
        if *open >= PAGES_PER_USER {
            return None;
        }
        *open += 1;
        Some(Seat { hub: self.clone(), sid: sid.to_string() })
    }

    /// An open socket, which hears of the stop of the service.
    pub(crate) fn enter(&self) -> crate::live::Door {
        self.sockets.enter()
    }

    /// For the stop of the service: every socket of the rules' page ends. Answers how many are left.
    pub async fn close_all(&self, limit: Duration) -> usize {
        self.sockets.close_all("xrules", limit, None).await
    }

    // ---------- events

    /// A page wants every event. None: too many do already.
    pub fn feed(self: &Arc<Self>) -> Option<Feed> {
        self.feeds.try_update(Ordering::SeqCst, Ordering::SeqCst, |n| (n < FEEDS_AT_MOST).then_some(n + 1)).ok()?;
        self.wall.listen_anew();
        Some(Feed { events: self.feed.subscribe(), hub: self.clone() })
    }

    /// None: nothing to listen for.
    pub fn wanted(&self) -> Option<Wanted> {
        let feed = self.feeds.load(Ordering::SeqCst) > 0;
        let (mut types, mut groups, mut rules) = (Vec::new(), Vec::<Link>::new(), 0);
        for live in self.held().values().filter(|l| l.rule.enabled) {
            let mut waits = false;
            for node in &live.rule.nodes {
                let Kind::Event(when) = &node.kind else { continue };
                if when.event.is_empty() {
                    continue;
                }
                waits = true;
                types.push(when.event.clone());
                groups.extend(when.sources.iter().filter(|s| s.kind.ends_with("Groups") && s.id.is_some()).cloned());
            }
            rules += usize::from(waits);
        }
        if rules == 0 && !feed {
            return None;
        }
        if feed {
            types = vec!["*".to_string()];
        } else {
            types.sort();
            types.dedup();
        }
        groups.sort_by(|a, b| (&a.kind, &a.id).cmp(&(&b.kind, &b.id)));
        groups.dedup();
        Some(Wanted { types, groups, rules, feed })
    }

    fn pass_on(&self, event: &Event) {
        let (kind, id) = event.source.split_once('/').unwrap_or((event.source.as_str(), ""));
        self.pass(Seen { id: crate::models::cut(&event.id, CAUSE_AT_MOST), time: event.time.clone(), event: event.kind.clone(), source_kind: kind.to_string(), source_id: id.to_string(), left_out: 0 });
    }

    /// One row of the feed, at most `FEED_A_SECOND` a second.
    fn pass(&self, mut seen: Seen) {
        if self.feeds.load(Ordering::SeqCst) == 0 {
            return;
        }
        seen.left_out = {
            let mut passed = self.passed.lock().unwrap_or_else(|e| e.into_inner());
            if passed.0.elapsed() >= Duration::from_secs(1) {
                (passed.0, passed.1) = (Instant::now(), 0);
            }
            if passed.1 >= FEED_A_SECOND {
                passed.2 = passed.2.saturating_add(1);
                return;
            }
            passed.1 += 1;
            std::mem::take(&mut passed.2)
        };
        let _ = self.feed.send(seen);
    }

    /// One event of the socket: every "Event" node of an enabled rule that waits for it starts a
    /// run. `members` are the devices of the device groups `wanted` named. Answers how many runs.
    pub fn take(self: &Arc<Self>, event: &Event, members: &HashMap<String, HashSet<String>>) -> usize {
        self.pass_on(event);
        let values = self.points.values();
        // One event, however many nodes it fires.
        let now = Moment { event: new_event(), ..now_at(Utc::now().timestamp_millis(), &values) };
        let came = DateTime::parse_from_rfc3339(&event.time).ok().map(|t| t.timestamp_millis());
        let by = Arc::new(Came { kind: "event", id: event.id.clone(), event: event.kind.clone(), source: event.source.clone(), said: None });
        let held = self.held();
        let mut found = vec![];
        for live in held.values().filter(|l| l.rule.enabled) {
            for node in live.rule.nodes.iter().filter(|n| matches!(&n.kind, Kind::Event(when) if when.matches(event, members))) {
                found.push(Fired { rule: live.rule.id, node: node.id.clone(), picks: vec![], came: by.clone() });
            }
        }
        self.fire_nodes(held, found, now, came).len()
    }

    // ---------- requests that arrive

    /// The "HTTP request arrives" node with this key, in a rule that is on. Every key is compared
    /// in a time that says nothing about it.
    pub fn hook(&self, key: &str) -> Option<HookAt> {
        self.held().values().filter(|l| l.rule.enabled).find_map(|l| {
            l.rule.nodes.iter().find_map(|n| match &n.kind {
                Kind::Hook(hook) if xhttp::same(hook.key.as_bytes(), key.as_bytes()) => Some(HookAt { rule: l.rule.id, modified: l.rule.modified, node: n.id.clone(), hook: hook.clone() }),
                _ => None,
            })
        })
    }

    /// A request came for the node `at`, and its sign-in was right: it fires as an event, and the
    /// actions run after. Of what came only the values the node picks go on. Nothing when the rule
    /// was changed or switched off meanwhile.
    pub fn arrived(self: &Arc<Self>, at: &HookAt, came: &xhttp::Arrived) {
        // Read before the lock is taken.
        let picks = at.hook.pick(came);
        // Its row of the feed and the row of its run carry the same.
        let request = Uuid::new_v4().simple().to_string();
        let values = self.points.values();
        let now = now_at(Utc::now().timestamp_millis(), &values);
        let held = self.held();
        // Not for a rule that was switched off or saved since its address was looked up: the sign-in was that one's.
        let Some(live) = held.get(&at.rule).filter(|l| l.rule.enabled && l.rule.modified == at.modified) else { return };
        let Some(node) = live.rule.node(&at.node) else { return };
        let label = if node.label.is_empty() { live.rule.name.clone() } else { node.label.clone() };
        let by = Came { kind: "hook", id: request, event: String::new(), source: String::new(), said: Some(("HTTP request".to_string(), label)) };
        let found = vec![Fired { rule: at.rule, node: at.node.clone(), picks, came: Arc::new(by) }];
        self.fire_nodes(held, found, now, None);
    }

    // ---------- buttons

    /// The "Button" node `node` of a rule that is on was pressed: it fires as an event does, with the
    /// limit of a minute, the waits and the row of the run log of any run.
    pub fn press(self: &Arc<Self>, id: Uuid, node: &str) -> Result<(), Refused> {
        let values = self.points.values();
        let now = now_at(Utc::now().timestamp_millis(), &values);
        let held = self.held();
        let rule = held.get(&id).map(|l| l.rule.clone()).ok_or(Refused::Gone)?;
        let pressed = rule.node(node).filter(|n| matches!(n.kind, Kind::Button {})).ok_or(Refused::Gone)?;
        if !rule.enabled {
            return Err(Refused::Invalid(OFF_TO_PRESS.to_string()));
        }
        let label = if pressed.label.is_empty() { "Button".to_string() } else { pressed.label.clone() };
        let by = Came { kind: "button", id: String::new(), event: String::new(), source: String::new(), said: Some(("Button".to_string(), label)) };
        let found = vec![Fired { rule: id, node: node.to_string(), picks: vec![], came: Arc::new(by) }];
        // What the limit drops without a row is said to who pressed.
        if self.fire_nodes(held, found, now, None).contains(&Storm::Dropped) {
            return Err(Refused::Invalid(format!("Not carried out: the rule is paused for a minute after more than {ACTS_AT_MOST} runs in a minute.")));
        }
        Ok(())
    }

    // ---------- Modbus devices

    /// One reading of a register of a connector by hand: nothing is kept.
    pub async fn read_now(&self, connector: Uuid, register: &Register) -> Result<String, String> {
        let target = self.usable(&connector.to_string())?.modbus().ok_or(NO_CONNECTOR)?;
        self.modbus.read(&target, register).await.map(|value| text_of(&value)).map_err(Fault::said)
    }

    /// The devices of the connectors that are on, also of those nothing is read from.
    fn polled_devices(&self) -> HashSet<String> {
        self.connectors.list().into_iter().filter(|c| c.enabled).filter_map(|c| c.modbus()).map(|t| t.device()).collect()
    }

    /// The connectors that are on and lead to `device`.
    fn leading_to(&self, device: &str) -> Vec<(Connector, xmodbus::Target)> {
        self.connectors.list().into_iter().filter(|c| c.enabled).filter_map(|c| c.modbus().filter(|t| t.device() == device).map(|t| (c, t))).collect()
    }

    /// The point of `device` that is due longest, with those one request reads along with it, else how long until one
    /// is due; none: nothing reads this device. A unit that is left alone holds all its points back.
    fn next_reading(&self, device: &str, units: &HashMap<u32, Unit>, polled: &HashMap<Uuid, Polled>) -> Option<Result<Vec<Job>, Duration>> {
        let now = tokio::time::Instant::now();
        // When it is due (none, never read, goes before every time), and whether it is read by itself.
        let mut all: Vec<(Option<tokio::time::Instant>, bool, Job)> = vec![];
        for (connector, target) in self.leading_to(device) {
            for point in self.points.read_points(connector.id) {
                let Some(register) = point.register().cloned() else { continue };
                let known = polled.get(&point.id).filter(|p| p.stamp == (point.modified, connector.modified));
                let own = if self.again().contains(&point.id) { None } else { known.and_then(|p| p.due) };
                let unit = units.get(&register.unit);
                let due = own.max(unit.and_then(|u| u.until));
                let alone = unit.is_some_and(|u| u.fails > 0) || known.is_some_and(|p| p.fails > 0 || p.alone.is_some_and(|until| until > now));
                all.push((due, alone, Job { point: point.id, modified: point.modified, register, of: point.name, connector: connector.id, connector_modified: connector.modified, target: target.clone() }));
            }
        }
        let at = all.iter().enumerate().min_by_key(|(_, (due, ..))| *due)?.0;
        let (due, alone, first) = all.swap_remove(at);
        let wait = due.map_or(Duration::ZERO, |due| due.saturating_duration_since(now));
        if !wait.is_zero() {
            return Some(Err(wait));
        }
        let mut jobs = vec![first];
        if !alone {
            // One that is due within half its time comes along, so that neighbours keep in step.
            let soon = |due: Option<tokio::time::Instant>, job: &Job| due.is_none_or(|due| due <= now + SECOND * job.register.every / 2);
            jobs = with_neighbours(jobs, all.into_iter().filter(|(due, alone, job)| !alone && soon(*due, job)).map(|(.., job)| job).collect());
        }
        let mut again = self.again();
        for job in &jobs {
            again.remove(&job.point);
        }
        drop(again);
        Some(Ok(jobs))
    }

    /// Reads the points of one device, neighbours in one request and the requests one after another, as long as a
    /// connector that is on leads there. One nothing is read from is only tried.
    async fn follow_device(self: Arc<Self>, device: String) -> String {
        let trouble = |unit: u32| format!("modbus {device} unit {unit}");
        let mut units: HashMap<u32, Unit> = HashMap::new();
        let mut polled: HashMap<Uuid, Polled> = HashMap::new();
        let mut knocked = Knocked::default();
        loop {
            let jobs = match self.next_reading(&device, &units, &polled) {
                Some(Ok(jobs)) => jobs,
                Some(Err(wait)) => {
                    tokio::time::sleep(wait.min(LOOK)).await;
                    continue;
                }
                None if self.knock(&device, &mut knocked).await => continue,
                None => break,
            };
            let started = tokio::time::Instant::now();
            let (jobs, got) = self.read_jobs(jobs, started, &mut polled).await;
            let Some(number) = jobs.first().map(|job| job.register.unit) else { continue };
            let unit = units.entry(number).or_default();
            match &got {
                Err(Fault::Link(said) | Fault::Unreachable(said)) => {
                    unit.fails = unit.fails.saturating_add(1);
                    unit.until = match &got {
                        _ if unit.fails >= FAILED_TIMES => Some(started + SECOND * FAILING_EVERY),
                        // Else the values that are due would try one after another, and a short break be three failures.
                        Err(Fault::Unreachable(_)) => Some(started + SECOND * RETRY_EVERY),
                        _ => None,
                    };
                    crate::log::trouble("xrules", &trouble(number), &format!("a Modbus device cannot be read {} unit={number} {}", crate::log::kv("device", &device), crate::log::kv("said", said)));
                }
                // A device that says no still answers: that is the point's matter, and the
                // log says nothing of it.
                Err(Fault::Device(_)) => *unit = Unit::default(),
                Ok(_) => {
                    *unit = Unit::default();
                    crate::log::recovered("xrules", &trouble(number), &format!("reading the Modbus device {device} unit {number}"));
                }
            }
            let dead = unit.fails >= FAILED_TIMES;
            let from = span_of(&jobs).0;
            for job in jobs {
                let value = got.as_ref().map_err(Fault::clone).and_then(|words| job.register.among(from, words));
                self.was_read(&device, job, started, value, dead, &mut polled);
            }
        }
        for unit in units.into_keys() {
            crate::log::forget("xrules", &trouble(unit));
        }
        crate::log::forget("xrules", &format!("modbus {device}"));
        device
    }

    /// Reads what `jobs` ask in one request. Where that fails the first is asked for by itself: some devices do not take
    /// a request over addresses they do not all have, or a long one. Answers what was read, with what came of it.
    async fn read_jobs(&self, mut jobs: Vec<Job>, started: tokio::time::Instant, polled: &mut HashMap<Uuid, Polled>) -> (Vec<Job>, Result<Vec<u16>, Fault>) {
        let Some(first) = jobs.first() else { return (jobs, Ok(vec![])) };
        let (target, like) = (first.target.clone(), first.register.clone());
        let (from, to) = span_of(&jobs);
        let mut got = self.modbus.read_span(&target, &like, from, to).await;
        if jobs.len() > 1 && got.is_err() {
            if !matches!(got, Err(Fault::Unreachable(_))) {
                let (from, to) = like.span();
                got = self.modbus.read_span(&target, &like, from, to).await;
            }
            // Without an answer to that either it is the unit, not what was asked.
            if matches!(got, Ok(_) | Err(Fault::Device(_))) {
                for job in &jobs {
                    Polled::of(polled, job).alone = Some(started + SECOND * APART_FOR);
                }
            }
            // One try that failed counts once.
            jobs.truncate(1);
        }
        (jobs, got)
    }

    /// Tries a device nothing is read from when that is due, and else waits a moment. False: no connector that is on
    /// leads there any more.
    async fn knock(&self, device: &str, knocked: &mut Knocked) -> bool {
        let to = self.leading_to(device);
        let Some(target) = to.first().map(|(_, target)| target.clone()) else { return false };
        let stamp: Vec<_> = to.iter().map(|(c, _)| (c.id, c.modified)).collect();
        if knocked.stamp != stamp {
            *knocked = Knocked { stamp, ..Knocked::default() };
        }
        let started = tokio::time::Instant::now();
        if let Some(wait) = knocked.due.map(|due| due.saturating_duration_since(started)).filter(|wait| !wait.is_zero()) {
            tokio::time::sleep(wait.min(LOOK)).await;
            return true;
        }
        let fault = self.modbus.knock(&target).await.err();
        let key = format!("modbus {device}");
        match &fault {
            Some(why) => crate::log::trouble("xrules", &key, &format!("a Modbus device cannot be reached {} {}", crate::log::kv("device", device), crate::log::kv("said", &why.clone().said()))),
            None => crate::log::recovered("xrules", &key, &format!("reaching the Modbus device {device}")),
        }
        knocked.fails = if fault.is_some() { knocked.fails.saturating_add(1) } else { 0 };
        let every = if (1..FAILED_TIMES).contains(&knocked.fails) { RETRY_EVERY } else { KNOCK_EVERY };
        knocked.due = Some(started + SECOND * every);
        for (c, _) in &to {
            // One that got its first data point meanwhile is said by that.
            if self.points.read_points(c.id).is_empty() {
                self.only_reached(c, fault.as_ref());
            }
        }
        true
    }

    /// Whether the device of a connector nothing is read from takes a connection.
    fn only_reached(&self, connector: &Connector, fault: Option<&Fault>) {
        self.connectors.in_use(connector.id, &HashSet::from([0]));
        self.reached(connector.id, connector.modified, 0, fault);
    }

    /// What an exchange with a Modbus device says of its connector: whether it is
    /// connected, and what went wrong.
    #[allow(clippy::too_many_arguments)]
    fn exchanged(&self, connector: Uuid, modified: DateTime<Utc>, unit: u32, doing: Doing, at: &str, of: &str, fault: Option<&Fault>) {
        self.reached(connector, modified, unit, fault);
        match fault {
            // Told by `reached`, as a trouble of connecting.
            Some(Fault::Unreachable(_)) => {}
            Some(Fault::Device(said) | Fault::Link(said)) => self.connectors.trouble(connector, modified, doing, at, of, said),
            None => self.connectors.went_well(connector, modified, doing, at),
        }
    }

    /// Whether an exchange with a unit got to the device of a connector.
    fn reached(&self, connector: Uuid, modified: DateTime<Utc>, unit: u32, fault: Option<&Fault>) {
        let miss = match fault {
            Some(Fault::Link(said)) => Some((Miss::Silent, said.as_str())),
            Some(Fault::Unreachable(said)) => Some((Miss::Connect, said.as_str())),
            Some(Fault::Device(_)) | None => None,
        };
        self.connectors.said(connector, modified, unit, miss);
        match fault {
            Some(Fault::Unreachable(said)) => self.connectors.trouble(connector, modified, Doing::Connect, "", "", said),
            _ => self.connectors.went_well(connector, modified, Doing::Connect, ""),
        }
    }

    /// What came of a reading: the point is told, or after `FAILED_TIMES` in a row it is not current; `dead`: its
    /// unit failed so often.
    fn was_read(&self, device: &str, job: Job, started: tokio::time::Instant, got: Result<Now, Fault>, dead: bool, polled: &mut HashMap<Uuid, Polled>) {
        // Not of a connector or a point that was changed or switched meanwhile.
        if self.connectors.get(job.connector).is_none_or(|c| c.modified != job.connector_modified) || self.points.get(job.point).is_none_or(|p| p.modified != job.modified) {
            return;
        }
        self.connectors.in_use(job.connector, &self.units_of(job.connector));
        self.exchanged(job.connector, job.connector_modified, job.register.unit, Doing::Read, &job.point.to_string(), &job.of, got.as_ref().err());
        // Every other connector with values of that unit hears it too: of a dead unit only one value is tried,
        // which is one connector's.
        for (other, _) in self.leading_to(device).into_iter().filter(|(c, _)| c.id != job.connector) {
            let units = self.units_of(other.id);
            if self.points.read_points(other.id).is_empty() {
                // A unit that is silent was reached all the same.
                self.only_reached(&other, got.as_ref().err().filter(|why| matches!(why, Fault::Unreachable(_))));
            } else if units.contains(&job.register.unit) {
                self.connectors.in_use(other.id, &units);
                self.reached(other.id, other.modified, job.register.unit, got.as_ref().err());
            }
        }
        let state = Polled::of(polled, &job);
        let failed = match &got {
            Ok(_) => {
                state.fails = 0;
                false
            }
            // Counted for the value too: others of the unit may answer while this one gets nothing.
            Err(fault @ (Fault::Device(_) | Fault::Link(_))) => {
                state.fails = state.fails.saturating_add(1);
                state.fails >= FAILED_TIMES || (dead && matches!(fault, Fault::Link(_)))
            }
            // Counted for the unit, by who reads.
            Err(Fault::Unreachable(_)) => dead,
        };
        let every = job.register.every;
        let every = match &got {
            Ok(_) => every,
            Err(_) if failed => every.max(FAILING_EVERY),
            Err(_) => every.min(RETRY_EVERY),
        };
        state.due = Some(started + SECOND * every);
        match got {
            Ok(value) => self.points.tell_read(job.point, job.modified, value),
            Err(Fault::Link(_) | Fault::Unreachable(_)) if dead => self.not_answering(device, job.register.unit),
            Err(_) if failed => self.points.not_current(job.point, false),
            Err(_) => {}
        }
    }

    /// Nothing comes of the unit of the device: no point of it is current.
    fn not_answering(&self, device: &str, unit: u32) {
        for (connector, _) in self.leading_to(device) {
            for point in self.points.read_points(connector.id).into_iter().filter(|p| p.register().is_some_and(|r| r.unit == unit)) {
                self.points.not_current(point.id, false);
            }
        }
    }

    // ---------- MQTT brokers

    /// One message of a topic at the broker of a connector, for who sets up a data point: nothing is kept.
    pub async fn hear_now(&self, connector: Uuid, topic: &xmqtt::Topic) -> Result<Vec<u8>, String> {
        let broker = self.usable(&connector.to_string())?.mqtt().ok_or(NO_CONNECTOR)?;
        xmqtt::hear(&broker, &topic.topic, topic.qos).await
    }

    /// What comes at the broker of a connector for some seconds, for who looks for topics: nothing is kept.
    pub async fn find_topics(&self, connector: Uuid, filter: &str) -> Result<xmqtt::Found, String> {
        let broker = self.usable(&connector.to_string())?.mqtt().ok_or(NO_CONNECTOR)?;
        xmqtt::find(&broker, filter).await
    }

    /// The connectors a connection is held for: every MQTT connector that is on, also one no rule
    /// uses, so that "Connected" is known.
    fn wanted_brokers(&self) -> HashSet<Uuid> {
        self.connectors.list().into_iter().filter(|c| c.enabled && c.mqtt().is_some()).map(|c| c.id).collect()
    }

    /// The broker a connection is to be held to, with when its connector was last changed.
    fn broker_of(&self, id: Uuid) -> Option<(xmqtt::Broker, DateTime<Utc>)> {
        let connector = self.connectors.get(id).filter(|c| c.enabled)?;
        Some((connector.mqtt()?, connector.modified))
    }

    /// Whether the connection to `broker` is still the one that is wanted.
    fn still_wanted(&self, id: Uuid, broker: &xmqtt::Broker) -> bool {
        self.broker_of(id).is_some_and(|(wanted, _)| wanted == *broker)
    }

    /// The nodes of rules that are on that are `wanted`: each rule as it is now with the place of the node.
    fn nodes_on(&self, wanted: impl Fn(&Node) -> bool) -> Vec<(Arc<Rule>, usize)> {
        let held = self.held();
        let mut all = vec![];
        for live in held.values().filter(|l| l.rule.enabled) {
            for (at, node) in live.rule.nodes.iter().enumerate() {
                if wanted(node) {
                    all.push((live.rule.clone(), at));
                }
            }
        }
        all
    }

    /// What nodes of rules that are on say of what they wait for; `said` none: not a node this is about. Told only
    /// where that changes.
    fn say_of_nodes(&self, said: impl Fn(&Node) -> Option<(bool, String)>) {
        let now = Utc::now().timestamp_millis();
        let mut told = vec![];
        for live in self.held().values_mut().filter(|l| l.rule.enabled) {
            let rule = live.rule.clone();
            let mut changed = false;
            for node in &rule.nodes {
                let Some((ok, said)) = said(node) else { continue };
                if live.last.get(&node.id).is_none_or(|last| last.ok != ok || last.said != said) {
                    live.last.insert(node.id.clone(), Last { time: now, ok, said });
                    changed = true;
                }
            }
            if changed {
                told.push(rule.id);
            }
        }
        for id in told {
            self.tell(Told::Status(id));
        }
    }

    /// The complete "MQTT message arrives" nodes of rules that are on of a connector.
    fn listening(&self, connector: Uuid) -> Vec<(Arc<Rule>, usize)> {
        self.nodes_on(|node| waiting_of(node).is_some() && uses(node, connector))
    }

    /// What the nodes that wait at a broker say, by their topic.
    fn say_of_broker(&self, connector: Uuid, said: impl Fn(&str) -> Option<(bool, String)>) {
        self.say_of_nodes(|node| waiting_of(node).filter(|_| uses(node, connector)).and_then(|w| said(&w.topic)));
    }

    /// Holds the connection to a broker as long as a rule needs it, connecting again after one that ended.
    async fn follow_broker(self: Arc<Self>, id: Uuid, mut outbox: mpsc::Receiver<Outgoing>) -> Uuid {
        let key = format!("mqtt {id}");
        // Connections in a row that did not hold.
        let mut failures = 0u32;
        // And how many of them the broker had taken before they were lost.
        let mut opened = 0u32;
        let mut of = None;
        let mut following = Following::default();
        while let Some((broker, modified)) = self.broker_of(id) {
            // Another broker, or a connector switched meanwhile, has not failed yet.
            let now = (broker.clone(), self.connectors.restarts(id));
            if of.as_ref() != Some(&now) {
                (of, failures, opened) = (Some(now), 0, 0);
            }
            let began = tokio::time::Instant::now();
            // Ended in order: the connector or what is needed changed.
            let Err(failed) = self.broker_connection(id, &broker, &mut outbox, &mut following, &mut opened).await else { continue };
            if began.elapsed() >= self.live.pace.healthy {
                failures = 0;
            }
            failures = failures.saturating_add(1);
            crate::log::trouble("xrules", &key, &format!("an MQTT broker cannot be used {} {}", crate::log::kv("broker", &broker.address()), crate::log::kv("said", &failed.said)));
            let miss = if failed.refused_sign_in { Miss::SignIn } else { Miss::Connect };
            self.connectors.said(id, modified, 0, Some((miss, &failed.said)));
            self.connectors.trouble(id, modified, Doing::Connect, "", "", &failed.said);
            self.say_of_broker(id, |_| Some((false, failed.said.clone())));
            let wait = crate::live::back_off(&RETRY, failures);
            let until = tokio::time::Instant::now() + if failed.refused_sign_in { wait.max(REFUSED_AT_LEAST) } else { wait };
            while tokio::time::Instant::now() < until && self.still_wanted(id, &broker) {
                tokio::select! {
                    Some(out) = outbox.recv() => out.not_sent(&failed.said),
                    _ = tokio::time::sleep_until(until.min(tokio::time::Instant::now() + LOOK)) => {}
                }
            }
        }
        while let Ok(out) = outbox.try_recv() {
            out.not_sent("The connection was ended");
        }
        crate::log::forget("xrules", &key);
        crate::log::forget("xrules", &format!("mqtt large {id}"));
        id
    }

    /// The broker took a connection, the `opened`th in a row that has not held yet (0: it holds). The trouble goes on
    /// until one holds, so that one that comes and goes is told once.
    fn broker_answers(&self, id: Uuid, modified: DateTime<Utc>, opened: u32) {
        if opened < FAILED_TIMES {
            self.connectors.said(id, modified, 0, None);
        }
        if opened <= 1 {
            self.connectors.went_well(id, modified, Doing::Connect, "");
        }
    }

    /// One connection, until it ends: why it did, or nothing when it is not the wanted one any more. `opened`
    /// counts those the broker took, and is 0 again once one has held: at the third in a row that was lost right
    /// away "Connected" is no longer taken from the sign-in alone.
    async fn broker_connection(self: &Arc<Self>, id: Uuid, broker: &xmqtt::Broker, outbox: &mut mpsc::Receiver<Outgoing>, following: &mut Following, opened: &mut u32) -> Result<(), xmqtt::Failed> {
        let opening = xmqtt::open(broker, true);
        tokio::pin!(opening);
        let mut open = loop {
            tokio::select! {
                got = &mut opening => break got?,
                _ = tokio::time::sleep(LOOK) => if !self.still_wanted(id, broker) {
                    return Ok(());
                }
            }
        };
        crate::log::recovered("xrules", &format!("mqtt {id}"), &format!("the connection to the MQTT broker {}", broker.address()));
        let took = tokio::time::Instant::now();
        *opened = opened.saturating_add(1);
        if let Some((_, modified)) = self.broker_of(id).filter(|(wanted, _)| wanted == broker) {
            self.broker_answers(id, modified, *opened);
        }
        let mut line = Line { restarts: self.connectors.restarts(id), ..Line::default() };
        let mut sent = tokio::time::Instant::now();
        let mut received = sent;
        let mut pinged: Option<tokio::time::Instant> = None;
        let mut look = tokio::time::interval(LOOK);
        let mut handled = 0u32;
        loop {
            while let Some(packet) = open.packet()? {
                // A burst of packets leaves the other tasks their turn.
                handled = handled.wrapping_add(1);
                if handled.is_multiple_of(100) {
                    tokio::task::yield_now().await;
                }
                let confirm = match packet {
                    xmqtt::Packet::Publish { topic, payload, retain, id: confirm } => {
                        self.message_came(id, broker, &topic, &payload, retain, following);
                        confirm
                    }
                    xmqtt::Packet::TooLarge { id: confirm } => {
                        crate::log::trouble("xrules", &format!("mqtt large {id}"), &format!("an MQTT message of more than {} KB was dropped {}", xmqtt::PACKET_AT_MOST / 1024, crate::log::kv("broker", &broker.address())));
                        confirm
                    }
                    xmqtt::Packet::Puback(of) => {
                        if let Some(answer) = line.waiting.remove(&of) {
                            let _ = answer.send(Ok("Sent and confirmed".to_string()));
                        }
                        None
                    }
                    xmqtt::Packet::Suback { id: of, codes } => {
                        if let Some(topic) = line.asked.remove(&of) {
                            let refused = codes.first() == Some(&0x80);
                            if let Some(modified) = self.connectors.get(id).map(|c| c.modified) {
                                if refused {
                                    self.connectors.trouble(id, modified, Doing::Listen, &topic, &topic, REFUSED_TOPIC);
                                } else {
                                    self.connectors.went_well(id, modified, Doing::Listen, &topic);
                                }
                            }
                            if refused {
                                line.granted.remove(&topic);
                                line.refused.insert(topic);
                            } else {
                                line.refused.remove(&topic);
                                line.granted.insert(topic);
                            }
                        }
                        None
                    }
                    xmqtt::Packet::Connack { .. } | xmqtt::Packet::Unsuback | xmqtt::Packet::Pingresp => None,
                };
                if let Some(confirm) = confirm {
                    open.write(&xmqtt::puback(confirm)).await?;
                    sent = tokio::time::Instant::now();
                }
            }
            // A ping when nothing was sent, or nothing came: a broker that hangs is noticed also while
            // rules keep sending.
            let due = match pinged {
                Some(at) => at + PONG_WITHIN,
                None => sent.min(received) + PING_AFTER,
            };
            tokio::select! {
                got = open.read() => {
                    got?;
                    received = tokio::time::Instant::now();
                    // Also a part of a long message says that the broker is there.
                    pinged = None;
                }
                Some(out) = outbox.recv(), if line.waiting.len() < RUNS_AT_ONCE => {
                    // Whoever gave up was told it may not have arrived: then it is not sent.
                    if out.answer.is_closed() {
                        continue;
                    }
                    // The connector was changed and the next look ends this connection.
                    if !self.still_wanted(id, broker) {
                        out.not_sent("The connector was changed");
                        continue;
                    }
                    let message = out.message;
                    let packet_id = if message.qos > 0 { line.free_id(&mut open) } else { 0 };
                    open.write(&xmqtt::publish(&message, packet_id)).await?;
                    sent = tokio::time::Instant::now();
                    if message.qos == 0 {
                        let _ = out.answer.send(Ok("Sent".to_string()));
                    } else {
                        line.waiting.insert(packet_id, out.answer);
                    }
                }
                _ = look.tick() => {
                    let Some((_, modified)) = self.broker_of(id).filter(|(wanted, _)| wanted == broker) else {
                        open.close().await;
                        return Ok(());
                    };
                    line.waiting.retain(|_, answer| !answer.is_closed());
                    let listening = self.listening(id);
                    let points = self.points.read_points(id);
                    let hearing: Vec<(Uuid, &xmqtt::Topic, PointKind)> = points.iter().filter_map(|p| Some((p.id, p.topic()?, p.kind))).collect();
                    let nodes = listening.iter().filter_map(|(rule, at)| waiting_of(rule.nodes.get(*at)?)).map(|w| (w.topic.as_str(), w.qos));
                    let wanted: BTreeSet<(String, u8)> = nodes.chain(hearing.iter().map(|(_, t, _)| (t.topic.as_str(), t.qos))).map(|(topic, qos)| (topic.to_string(), qos)).collect();
                    // Switched off and on, or changed in more than its name, on the same connection: every point is
                    // new, so that a kept message comes again.
                    let restarts = self.connectors.restarts(id);
                    if restarts != line.restarts {
                        (line.restarts, *opened) = (restarts, 0);
                        line.points.clear();
                    }
                    // What the broker refused is asked for again only when the connector or what is wanted changed.
                    let again = if line.modified != Some(modified) || line.wanted != wanted { std::mem::take(&mut line.refused) } else { HashSet::new() };
                    let topics = xmqtt::subscriptions(wanted.iter().map(|(topic, qos)| (topic.as_str(), *qos)), &line.refused);
                    self.connectors.listens(id, &wanted);
                    (line.modified, line.wanted) = (Some(modified), wanted);
                    // A point that is new or starts over: what is subscribed already and covers its topic is asked
                    // for again, so that a kept message comes.
                    let now: HashMap<Uuid, (xmqtt::Topic, PointKind)> = hearing.iter().map(|(point, t, kind)| (*point, (t.heard_as(), *kind))).collect();
                    let mut anew: HashSet<String> = now.iter().filter(|(point, of)| line.points.get(*point) != Some(*of)).flat_map(|(_, (t, _))| line.subscribed.keys().filter(move |filter| xmqtt::covers(filter, &t.topic))).cloned().collect();
                    anew.extend(again);
                    for (point, _) in now.iter().filter(|(point, of)| line.points.get(*point) != Some(*of)) {
                        following.filled.remove(point);
                        // What was wrong with the value it took before.
                        if line.points.contains_key(point) {
                            self.connectors.went_well(id, modified, Doing::Read, &point.to_string());
                        }
                    }
                    line.points = now;
                    // The new ones first: nothing is missed while one topic takes the place of another.
                    for (topic, qos) in &topics {
                        if line.subscribed.get(topic) != Some(qos) || anew.contains(topic) {
                            let packet_id = line.free_id(&mut open);
                            open.write(&xmqtt::subscribe(packet_id, topic, *qos)).await?;
                            line.asked.insert(packet_id, topic.clone());
                            sent = tokio::time::Instant::now();
                        }
                    }
                    let mut kept = vec![];
                    for (topic, qos) in line.subscribed.iter().filter(|(t, _)| !topics.contains_key(*t)) {
                        // What a wider one is to take the place of stays until the broker took that one.
                        if !line.refused.contains(topic) && topics.keys().any(|by| xmqtt::covers(by, topic) && !line.granted.contains(by) && !line.refused.contains(by)) {
                            kept.push((topic.clone(), *qos));
                            continue;
                        }
                        let packet_id = line.free_id(&mut open);
                        open.write(&xmqtt::unsubscribe(packet_id, topic)).await?;
                        line.granted.remove(topic);
                        line.refused.remove(topic);
                        self.connectors.went_well(id, modified, Doing::Listen, topic);
                        sent = tokio::time::Instant::now();
                    }
                    line.subscribed = topics;
                    line.subscribed.extend(kept);
                    for (point, topic, _) in &hearing {
                        if topic.stale > 0 && following.heard.get(point).is_some_and(|at| at.elapsed() >= SECOND * 60 * topic.stale) {
                            self.points.not_current(*point, false);
                        }
                    }
                    following.heard.retain(|point, _| line.points.contains_key(point));
                    following.filled.retain(|point| line.points.contains_key(point));
                    if took.elapsed() >= self.live.pace.healthy {
                        *opened = 0;
                    }
                    // Of the connector as it is now: a new name alone keeps the connection. A broker that drops
                    // each connection right after the sign-in is not connected.
                    self.broker_answers(id, modified, *opened);
                    self.say_of_broker(id, |topic| line.of(topic).map(|(ok, said)| (ok, said.to_string())));
                }
                _ = tokio::time::sleep_until(due) => {
                    if pinged.is_some() {
                        return Err(xmqtt::SILENT.into());
                    }
                    open.write(&xmqtt::PINGREQ).await?;
                    sent = tokio::time::Instant::now();
                    pinged = Some(sent);
                }
            }
        }
    }

    /// A message of a broker came: the data points of its topic take it, and every node whose topic matches starts
    /// its rule, but for a `kept` one. It is read once for all of them, outside the lock.
    fn message_came(self: &Arc<Self>, connector: Uuid, broker: &xmqtt::Broker, topic: &str, payload: &[u8], kept: bool, following: &mut Following) {
        // Not of a connector that was changed or switched meanwhile, up to the look that ends the connection:
        // no rule starts, and its points start over.
        let Some((_, modified)) = self.broker_of(connector).filter(|(wanted, _)| wanted == broker) else { return };
        // A kept message says how something was, not that something happened.
        let mut listening = if kept { vec![] } else { self.listening(connector) };
        listening.retain(|(rule, at)| rule.nodes.get(*at).and_then(waiting_of).is_some_and(|w| xmqtt::matches(&w.topic, topic)));
        let points = Some((modified, self.points.of_topic(connector, topic))).filter(|(_, points)| !points.is_empty());
        if listening.is_empty() && points.is_none() {
            return;
        }
        let message = xmqtt::Arrived::new(topic, payload);
        // The points first: a rule of this message compares with what it brought.
        if let Some((modified, points)) = points {
            self.points_heard(connector, modified, points, &message, kept, following);
        }
        if listening.is_empty() {
            return;
        }
        let found: Vec<(Arc<Rule>, usize, Vec<Picked>)> = listening
            .into_iter()
            .filter_map(|(rule, at)| {
                let picks = waiting_of(rule.nodes.get(at)?)?.pick(&message);
                Some((rule, at, picks))
            })
            .collect();
        let values = self.points.values();
        // One message, however many nodes hear it.
        let now = Moment { event: new_event(), ..now_at(Utc::now().timestamp_millis(), &values) };
        let held = self.held();
        let found: Vec<Fired> = found
            .into_iter()
            .filter_map(|(seen, at, picks)| {
                // Not for a rule that was switched off or saved meanwhile.
                held.get(&seen.id).filter(|l| l.rule.enabled && l.rule.modified == seen.modified)?;
                let node = seen.nodes.get(at)?;
                let label = if node.label.is_empty() { seen.name.clone() } else { node.label.clone() };
                // Its row of the feed and the row of its run carry the same.
                let request = Uuid::new_v4().simple().to_string();
                let by = Came { kind: "mqtt", id: request, event: String::new(), source: String::new(), said: Some(("MQTT message".to_string(), label)) };
                Some(Fired { rule: seen.id, node: node.id.clone(), picks, came: Arc::new(by) })
            })
            .collect();
        self.fire_nodes(held, found, now, None);
    }

    /// What the data points of a topic take of its message; one that finds no value of its kind keeps its own.
    fn points_heard(&self, connector: Uuid, modified: DateTime<Utc>, points: Vec<Point>, message: &xmqtt::Arrived, kept: bool, following: &mut Following) {
        for point in points {
            let Some(topic) = point.topic() else { continue };
            if kept && following.filled.contains(&point.id) {
                continue;
            }
            let at = point.id.to_string();
            match topic.value(message, point.kind) {
                Ok(value) => {
                    // Not for a message without a value: what gets old is the value.
                    following.heard.insert(point.id, tokio::time::Instant::now());
                    following.filled.insert(point.id);
                    self.points.tell_heard(point.id, point.modified, value, kept);
                    self.connectors.went_well(connector, modified, Doing::Read, &at);
                }
                // Said until the first value came: a wrong path shows, a message of other changes is no trouble.
                Err(_) if point.state != State::Waiting && topic.left_out(message) => {}
                Err(why) => self.connectors.trouble(connector, modified, Doing::Read, &at, &point.name, &why),
            }
        }
    }

    /// One message of a "Send MQTT message" node: over the held connection, else over one of its
    /// own. It is sent once.
    async fn publish(&self, connector: Uuid, broker: &xmqtt::Broker, message: xmqtt::Message) -> Result<String, String> {
        if let Some(why) = self.not_connected(connector, "broker") {
            return Err(why);
        }
        let link = self.links().get(&connector).filter(|link| !link.is_closed()).cloned();
        let Some(link) = link else {
            let done = if message.qos == 0 { "Sent" } else { "Sent and confirmed" };
            return xmqtt::once(broker, Some(&message)).await.map(|()| done.to_string());
        };
        let (answer, got) = oneshot::channel();
        let handed = async {
            link.send(Outgoing { message, answer }).await.map_err(|_| xmqtt::ENDED.to_string())?;
            got.await.unwrap_or_else(|_| Err(xmqtt::ENDED.to_string()))
        };
        tokio::time::timeout(xmqtt::WITHIN, handed).await.unwrap_or_else(|_| Err(xmqtt::NOT_CONFIRMED.to_string()))
    }

    // ---------- metadata devices

    /// The devices rules that are on follow: those of their complete "Metadata arrives" nodes.
    fn followed_devices(&self) -> HashSet<String> {
        let held = self.held();
        let watches = held.values().filter(|l| l.rule.enabled).flat_map(|l| l.rule.nodes.iter()).filter_map(watch_of);
        watches.filter(|w| w.lacks().is_none()).map(|w| w.device.to_ascii_lowercase()).collect()
    }

    /// The complete nodes of rules that are on that watch `device`.
    fn watching(&self, device: &str) -> Vec<(Arc<Rule>, usize)> {
        self.nodes_on(|node| watches(node, device))
    }

    /// Whether a rule that is on still has a node that watches `device`.
    fn watched(&self, device: &str) -> bool {
        !self.watching(device).is_empty()
    }

    /// What the nodes of `device` say of it.
    fn say_of_device(&self, device: &str, ok: bool, said: &str) {
        self.say_of_nodes(|node| watches(node, device).then(|| (ok, said.to_string())));
    }

    /// Follows one device as long as a rule watches it, connecting again after a connection that ended.
    async fn follow_metadata(self: Arc<Self>, device: String) -> String {
        let token = service_token(self.recorders.clone());
        let key = format!("metadata {device}");
        let mut failures = 0u32;
        while self.watched(&device) {
            let began = tokio::time::Instant::now();
            let Some(why) = self.follow_connection(&device, &token).await else { break };
            if began.elapsed() >= self.live.pace.healthy {
                failures = 0;
            }
            failures = failures.saturating_add(1);
            // Where the device is recorded is asked anew: it may have moved.
            self.live.forget(&device);
            crate::log::trouble("xrules", &key, &format!("a metadata device cannot be followed {} {}", crate::log::kv("device", &device), crate::log::kv("said", &why)));
            self.say_of_device(&device, false, &why);
            let until = tokio::time::Instant::now() + crate::live::back_off(&RETRY, failures);
            while tokio::time::Instant::now() < until && self.watched(&device) {
                tokio::time::sleep_until(until.min(tokio::time::Instant::now() + LOOK)).await;
            }
        }
        crate::log::forget("xrules", &key);
        device
    }

    /// The connection of a metadata device, asked to send what it has as it comes.
    async fn metadata_connection(&self, device: &str, token: &UserToken) -> Result<(Client, OwnToken), String> {
        let r = self.live.place_of("metadata", device).await.map_err(|(_, text)| text)?.recorder;
        let own = OwnToken::get(token).await?;
        let (addresses, _) = self.live.recorders.addresses(&r).await?;
        let io = imageserver::dial(&addresses, &r.host, r.tls, self.live.recorders.trust(), self.live.pace.dial).await.map_err(|e| crate::recorders::unreachable(&r.name, &r.uri, e.timed_out, &e.why))?;
        let mut client = Client::metadata_live(io, device);
        match tokio::time::timeout(self.live.pace.dial, client.connect(&own.token)).await {
            Ok(Ok(Ok(()))) => {}
            Ok(Ok(Err(reason))) => {
                if crate::live::token_trouble(&reason) {
                    own.refused().await;
                }
                return Err(format!("{} refused the metadata: {}.", r.name, reason.replace(&own.token, "<token>").trim_end_matches('.')));
            }
            // What a recording server does for a device that is disabled or that it does not know.
            Ok(Err(_)) => return Err(format!("{} {}", r.name, crate::metadata::NOTHING)),
            Err(_) => return Err(format!("{} did not answer the request for metadata.", r.name)),
        }
        client.listen().await?;
        Ok((client, own))
    }

    /// One connection, until it ends: why it did, or None when no rule watches the device any more.
    async fn follow_connection(self: &Arc<Self>, device: &str, token: &UserToken) -> Option<String> {
        let (mut client, mut own) = match self.metadata_connection(device, token).await {
            Ok(open) => open,
            Err(why) => return Some(why),
        };
        let recheck = self.live.pace.recheck;
        let mut look = tokio::time::interval(LOOK);
        let mut last = tokio::time::Instant::now();
        let mut heard = false;
        loop {
            tokio::select! {
                event = client.next() => match event {
                    imageserver::Event::Closed(why) => return Some(why),
                    imageserver::Event::Reply { connected: Some(false), .. } => {
                        own.refused().await;
                        return Some("The recording server did not take the renewed token.".into());
                    }
                    event @ (imageserver::Event::Metadata { .. } | imageserver::Event::Status(_)) => {
                        last = tokio::time::Instant::now();
                        if !heard {
                            heard = true;
                            crate::log::recovered("xrules", &format!("metadata {device}"), &format!("following the metadata device {device}"));
                            self.say_of_device(device, true, FOLLOWING);
                        }
                        if let imageserver::Event::Metadata { timestamp_ms, data } = event {
                            self.metadata_packet(device, i64::try_from(timestamp_ms).unwrap_or(i64::MAX), &data);
                        }
                    }
                    _ => {}
                },
                _ = look.tick() => {
                    if !self.watched(device) {
                        return None;
                    }
                    // A rule saved meanwhile starts with nothing said.
                    if heard {
                        self.say_of_device(device, true, FOLLOWING);
                    }
                    if last.elapsed() >= SILENT_FOR {
                        return Some(format!("The recording server sent nothing of this device for {} s.", SILENT_FOR.as_secs()));
                    }
                }
                _ = tokio::time::sleep_until(own.due(recheck).into()) => {
                    if let Some(fresh) = own.renewed().await {
                        if let Err(why) = client.update_token(&fresh).await {
                            return Some(why);
                        }
                    }
                }
            }
        }
    }

    /// One packet of a device: parsed once for all nodes that watch it, looked at outside the lock, and the rules it
    /// starts are run. `time` is the packet's own.
    fn metadata_packet(self: &Arc<Self>, device: &str, time: i64, data: &[u8]) {
        // A cut packet is no XML: it is not looked into.
        if data.len() > crate::metadata::XML_AT_MOST {
            return;
        }
        let watching = self.watching(device);
        if watching.is_empty() {
            return;
        }
        let (text, _) = crate::metadata::xml_of(data);
        let Some(doc) = crate::metadata::document(&text) else { return };
        let found: Vec<(Arc<Rule>, usize, xmeta::Match)> = watching
            .into_iter()
            .filter_map(|(rule, at)| {
                let found = watch_of(rule.nodes.get(at)?)?.matched(&doc)?;
                Some((rule, at, found))
            })
            .collect();
        if found.is_empty() {
            return;
        }
        let values = self.points.values();
        // One packet, however many nodes match it.
        let now = Moment { event: new_event(), ..now_at(Utc::now().timestamp_millis(), &values) };
        let mut held = self.held();
        let found: Vec<Fired> = found
            .into_iter()
            .filter_map(|(seen, at, found)| {
                // Not for a rule that was switched off or saved meanwhile.
                let live = held.get_mut(&seen.id).filter(|l| l.rule.enabled && l.rule.modified == seen.modified)?;
                let node = seen.nodes.get(at)?;
                let watch = watch_of(node)?;
                if !live.metas.entry(node.id.clone()).or_default().starts(watch.fires, time, &found) {
                    return None;
                }
                let label = [&node.label, &watch.device_name].into_iter().find(|l| !l.is_empty()).unwrap_or(&seen.name).clone();
                let by = Came { kind: "metadata", id: String::new(), event: String::new(), source: format!("metadata/{device}"), said: Some(("Metadata".to_string(), label)) };
                Some(Fired { rule: seen.id, node: node.id.clone(), picks: found.values, came: Arc::new(by) })
            })
            .collect();
        self.fire_nodes(held, found, now, None);
    }

    // ---------- data points

    /// A data point changed: every "Data point changes" node of a rule that is on that waits for
    /// that starts a run.
    fn point_changed(self: &Arc<Self>, change: &Change) {
        let Some(point) = self.points.get(change.point) else { return };
        let values = self.points.values();
        // One change, however many nodes wait for it.
        let now = Moment { event: new_event(), ..now_at(Utc::now().timestamp_millis(), &values) };
        let value = text_of(&change.now);
        let held = self.held();
        let mut found = vec![];
        for live in held.values().filter(|l| l.rule.enabled) {
            for node in &live.rule.nodes {
                let Kind::Changed { on, name, .. } = &node.kind else { continue };
                if point_of(node) != Some(change.point) || !on.takes(change.what, &change.now) {
                    continue;
                }
                let by = Came { kind: "point", id: String::new(), event: String::new(), source: String::new(), said: Some(("Data point changed".to_string(), point.shown.clone())) };
                let picks = vec![(name.clone(), Some(value.clone()))];
                found.push(Fired { rule: live.rule.id, node: node.id.clone(), picks, came: Arc::new(by) });
            }
        }
        self.fire_nodes(held, found, now, None);
    }

    // ---------- time

    /// Time went on to `now`: the waits that are over, and the "Time" nodes whose minute it is.
    pub fn tick(self: &Arc<Self>, now: Moment) {
        let mut due = vec![];
        let mut struck = false;
        for live in self.held().values_mut() {
            // A rule that is off still finishes what a test put into a "Wait".
            if !live.rule.enabled && live.memory.next_due().is_none() {
                continue;
            }
            let rule = live.rule.clone();
            for run in live.memory.time_passed(&rule, now) {
                struck |= run.wait.is_none() && rule.node(&run.from).is_some_and(|n| matches!(n.kind, Kind::Time { .. }));
                let by_clock = How { at: now.at, test: false, act: true, came: None };
                // Of a rule that is off only what a test put into a "Wait" is carried on.
                let how = match run.wait.map(|id| live.waiting.remove(&id)) {
                    Some(Some(how)) => how,
                    Some(None) if !rule.enabled => continue,
                    _ => by_clock,
                };
                due.push(live.settle(run, how, now.at));
            }
        }
        // Kept before anything is carried out, so that a restart within this minute does not strike again.
        if struck {
            if let Err(why) = self.store.try_set_setting(STRUCK, &now.at.div_euclid(60_000).to_string()) {
                crate::warn!("the minute a time of a rule struck was not kept {}", crate::log::kv("said", &why));
            }
        }
        for d in due {
            self.carry(d);
        }
    }

    fn next_wait(&self) -> Duration {
        let next = self.held().values().filter_map(|l| l.memory.next_due()).min();
        let until = next.map(|due| Duration::from_millis(u64::try_from(due.saturating_sub(Utc::now().timestamp_millis())).unwrap_or(0)));
        until.map_or(TICK, |u| u.clamp(Duration::from_millis(10), TICK))
    }

    /// The clock, the writer of the run log, the reading of Modbus devices, the following of metadata devices,
    /// the connections to MQTT brokers, the changes of data points and the end of recordings: run as long as the service.
    pub async fn run(self: Arc<Self>) {
        // Started again after a panic: the connections of before are gone, so every broker is connected anew.
        self.links().clear();
        let clock = async {
            loop {
                let wait = self.next_wait();
                tokio::select! {
                    _ = tokio::time::sleep(wait) => {}
                    _ = self.clock.notified() => {}
                }
                let values = self.points.values();
                self.tick(now_at(Utc::now().timestamp_millis(), &values));
                self.modbus.tidy();
            }
        };
        // One future for each device, so a silent one holds up no other. They end with this one.
        let poller = async {
            let mut devices = FuturesUnordered::new();
            let mut followed = HashSet::new();
            let mut sensors = FuturesUnordered::new();
            let mut watched = HashSet::new();
            let mut brokers = FuturesUnordered::new();
            loop {
                for id in self.wanted_brokers() {
                    if let Entry::Vacant(free) = self.links().entry(id) {
                        let (send, outbox) = mpsc::channel(OUTBOX);
                        free.insert(send);
                        brokers.push(self.clone().follow_broker(id, outbox));
                    }
                }
                for device in self.polled_devices() {
                    if followed.insert(device.clone()) {
                        devices.push(self.clone().follow_device(device));
                    }
                }
                for device in self.followed_devices() {
                    if watched.len() < FOLLOWED_AT_MOST && watched.insert(device.clone()) {
                        sensors.push(self.clone().follow_metadata(device));
                    }
                }
                tokio::select! {
                    _ = self.poll.notified() => {}
                    Some(device) = devices.next(), if !devices.is_empty() => { followed.remove(&device); }
                    Some(device) = sensors.next(), if !sensors.is_empty() => { watched.remove(&device); }
                    Some(id) = brokers.next(), if !brokers.is_empty() => { self.links().remove(&id); }
                }
            }
        };
        let writer = async {
            loop {
                self.queued.notified().await;
                let hub = self.clone();
                if let Err(e) = tokio::task::spawn_blocking(move || hub.flush()).await {
                    crate::error!("the run log of the rules could not be written {}", crate::log::kv("said", &e.to_string()));
                }
            }
        };
        let changed = async {
            let waiting = self.changes.lock().unwrap_or_else(|e| e.into_inner()).take();
            let mut heard = waiting.unwrap_or_else(|| self.points.changes());
            loop {
                match heard.recv().await {
                    Ok(change) => {
                        crate::log::recovered("xrules", "data points", "telling the rules the changes of data points");
                        self.point_changed(&change);
                    }
                    Err(RecvError::Lagged(missed)) => crate::log::trouble("xrules", "data points", &format!("changes of data points were missed by the rules count={missed}")),
                    Err(RecvError::Closed) => break,
                }
            }
        };
        tokio::join!(clock, writer, poller, changed, self.recordings.run());
    }

    // ---------- tests of a rule by hand

    /// As if the node had fired now (one that starts a rule). With `act` it is on the rule's real memory,
    /// as an event would be, and the actions are carried out. Without, it is on a copy of that
    /// memory: it shows what would happen now and changes nothing, also puts nothing into a
    /// "Wait". The row of the log is marked as a test.
    pub fn test(self: &Arc<Self>, id: Uuid, node: &str, act: bool) -> Result<(), Refused> {
        let values = self.points.values();
        let now = now_at(Utc::now().timestamp_millis(), &values);
        let due = {
            let mut held = self.held();
            let live = held.get_mut(&id).ok_or(Refused::Gone)?;
            let rule = live.rule.clone();
            let how = How { at: now.at, test: true, act, came: None };
            // A test carries nothing: every value of its node is missing.
            let picks = match rule.node(node).map(|n| &n.kind) {
                Some(Kind::Hook(hook)) => hook.pick(&xhttp::Arrived::default()),
                Some(Kind::Mqtt(waiting)) => waiting.picks.iter().map(|p| (p.name.clone(), None)).collect(),
                Some(Kind::Metadata(watch)) => watch.picks.iter().map(|p| (p.name.clone(), None)).collect(),
                // A data point has its value also without a change.
                Some(Kind::Changed { name, .. }) => {
                    let point = rule.node(node).and_then(point_of).and_then(|id| self.points.get(id));
                    vec![(name.clone(), point.filter(|p| p.state != State::Waiting).map(|p| text_of(&p.now())))]
                }
                _ => vec![],
            };
            let now = Moment { picks: &picks, ..now };
            if act {
                let run = live.memory.pretend(&rule, node, now).ok_or(Refused::Gone)?;
                live.settle(run, how, now.at)
            } else {
                let run = live.memory.clone().pretend(&rule, node, now).ok_or(Refused::Gone)?;
                Due { rule, run, how, storm: Storm::Act, more: Some(0) }
            }
        };
        self.carry(due);
        Ok(())
    }

    /// Carries out one action node now, logged as a test.
    pub fn run_now(self: &Arc<Self>, id: Uuid, node: &str) -> Result<(), Refused> {
        let rule = self.held().get(&id).map(|l| l.rule.clone()).ok_or(Refused::Gone)?;
        if !rule.node(node).is_some_and(|n| is_action(&n.kind)) {
            return Err(Refused::Gone);
        }
        let run = Run { from: node.to_string(), passed: vec![node.to_string()], actions: vec![node.to_string()], ..Run::default() };
        self.carry(Due { rule, run, how: How { at: Utc::now().timestamp_millis(), test: true, act: true, came: None }, storm: Storm::Act, more: Some(0) });
        Ok(())
    }

    // ---------- carrying out

    /// Nodes fired at `now`, under the lock their rules were looked at with: all of them fire, then each run is
    /// settled, the lock is let go, and each is logged, told to the feed where it came as a request, and carried
    /// out. `sent`: the time an event of Milestone has of its own, which its run goes by. Answers what was decided
    /// about each run.
    fn fire_nodes(self: &Arc<Self>, mut held: MutexGuard<'_, HashMap<Uuid, Live>>, found: Vec<Fired>, now: Moment, sent: Option<i64>) -> Vec<Storm> {
        let mut runs = vec![];
        for fired in found {
            let Some(live) = held.get_mut(&fired.rule) else { continue };
            let rule = live.rule.clone();
            let Some(run) = live.memory.fire(&rule, &fired.node, Moment { picks: &fired.picks, ..now }) else { continue };
            runs.push((fired, run));
        }
        // A later node's run may take back what an earlier one said: only once all fired, and before a stop is
        // noted as said.
        for (fired, run) in &mut runs {
            if let Some(live) = held.get(&fired.rule) {
                live.memory.take_back(run);
            }
        }
        let due: Vec<(String, Arc<Came>, Due)> = runs
            .into_iter()
            .filter_map(|(fired, run)| {
                let how = How { at: sent.unwrap_or(now.at), test: false, act: true, came: Some(fired.came.clone()) };
                Some((fired.node, fired.came, held.get_mut(&fired.rule)?.settle(run, how, now.at)))
            })
            .collect();
        drop(held);
        let storms = due.iter().map(|(.., due)| due.storm).collect();
        for (node, by, due) in due {
            let rule = crate::log::kv("rule", &due.rule.name);
            if by.kind == "event" {
                let lag = sent.map(|t| now.at.saturating_sub(t).to_string());
                let line = format!("rule fired {rule} {} {} {} lag_ms={}", crate::log::kv("event", &by.event), crate::log::kv("source", &by.source), crate::log::kv("id", &by.id), lag.unwrap_or_else(|| "-".to_string()));
                // One that does not act may come many times a second.
                if !due.run.actions.is_empty() && due.storm == Storm::Act {
                    crate::info!("{line}");
                } else {
                    crate::debug!("{line}");
                }
            } else {
                let event = if by.kind == "hook" { "http" } else { by.kind };
                // A request of a hook or a message of a broker is a row of the feed too.
                if let (true, Some((_, label))) = (matches!(by.kind, "hook" | "mqtt"), &by.said) {
                    self.pass(Seen { id: by.id.clone(), time: Utc::now().to_rfc3339(), event: event.to_string(), source_kind: by.kind.to_string(), source_id: label.clone(), left_out: 0 });
                }
                crate::debug!("rule fired {rule} event={event} node={node}");
            }
            self.carry(due);
        }
        storms
    }

    /// What becomes of a run: its row in the log, or its actions in a task of their own.
    fn carry(self: &Arc<Self>, due: Due) {
        let Due { rule, mut run, how, storm, more } = due;
        self.tell(Told::Status(rule.id));
        if !run.waiting.is_empty() {
            self.clock.notify_one();
        }
        if run.actions.is_empty() {
            // A run that only waits for more, or was put into a "Wait", is told by the later run.
            let said = match stopped(&run) {
                Some(stop) => more.map(|more| if more == 0 { stop.said.clone() } else { format!("{} (and {more} more like it)", stop.said) }),
                None => how.test.then(|| {
                    // A test without acting put nothing into a "Wait".
                    let held: Vec<String> = run.waiting.iter().filter(|_| !how.act).filter_map(|w| rule.node(&w.node)).map(|n| format!("“{}”", words(n))).collect();
                    if !held.is_empty() {
                        return format!("Would wait at {}", held.join(" and "));
                    }
                    run.stops.first().map(|s| s.said.clone()).unwrap_or_else(|| if run.waiting.is_empty() { "Nothing to carry out".to_string() } else { "Waiting".to_string() })
                }),
            };
            if let Some(said) = said {
                self.row(&rule, &how, said, &run, &[]);
            }
            return;
        }
        if !how.act {
            let done = each(&run, true, TEST_ONLY);
            self.row(&rule, &how, TEST_ONLY.to_string(), &run, &done);
            return;
        }
        match storm {
            Storm::Dropped => return,
            Storm::TooMany => {
                let said = format!("Paused for a minute: more than {ACTS_AT_MOST} runs in a minute");
                crate::warn!("rule paused for a minute {} {}", crate::log::kv("rule", &rule.name), crate::log::kv("said", &said));
                run.actions.clear();
                self.row(&rule, &how, said, &run, &[]);
                return;
            }
            Storm::Act => {}
        }
        self.queue_run(Queued { rule, run, how, latest: Instant::now() + RUN_WAITS_AT_MOST, rid: crate::log::rid(), assistant: crate::log::through_assistant() });
    }

    /// Puts a run behind the others of its rule: they are carried out one after another, in the order they came,
    /// by one task for the rule, which ends when none waits.
    fn queue_run(self: &Arc<Self>, queued: Queued) {
        let id = queued.rule.id;
        let (full, start) = match self.runs().entry(id) {
            Entry::Occupied(waiting) if waiting.get().len() >= RUNS_WAITING_AT_MOST => (Some(queued), false),
            Entry::Occupied(mut waiting) => {
                waiting.get_mut().push_back(queued);
                (None, false)
            }
            Entry::Vacant(free) => {
                free.insert(VecDeque::from([queued]));
                (None, true)
            }
        };
        if let Some(full) = full {
            self.not_carried_out(&full, &format!("Not carried out: {RUNS_WAITING_AT_MOST} runs of this rule wait already"));
        }
        if start {
            crate::log::spawn(self.clone().work(id));
        }
    }

    /// Carries out what waits of the rule `id`, each run when one of the places is free. Ends with the queue, or
    /// with the service.
    async fn work(self: Arc<Self>, id: Uuid) {
        let _worker = Worker(self.clone(), id);
        loop {
            {
                // Looked at and let go under one lock: no run is put in between.
                let mut runs = self.runs();
                if runs.get(&id).is_none_or(VecDeque::is_empty) {
                    runs.remove(&id);
                    return;
                }
            }
            let Ok(_place) = self.running.clone().acquire_owned().await else { return };
            let next = self.runs().get_mut(&id).and_then(VecDeque::pop_front);
            let Some(next) = next else { continue };
            if Instant::now() > next.latest {
                self.not_carried_out(&next, &format!("Not carried out: it waited longer than {} s", RUN_WAITS_AT_MOST.as_secs()));
                continue;
            }
            crate::log::with_mark(next.rid.clone(), next.assistant, self.carry_out(next)).await;
        }
    }

    fn not_carried_out(&self, queued: &Queued, why: &str) {
        let done = each(&queued.run, false, why);
        self.row(&queued.rule, &queued.how, why.to_string(), &queued.run, &done);
        self.tell(Told::Status(queued.rule.id));
    }

    /// The actions of one run, one after another, each within its limits.
    async fn carry_out(&self, queued: Queued) {
        let Queued { rule, run, how, .. } = queued;
        let mut done = vec![];
        for node in emails_last(run.actions.iter().filter_map(|id| rule.node(id)).collect()) {
            let result = match self.overtaken(&rule, &how) {
                Some(why) => Err(why.to_string()),
                None => self.action(&rule, node, &how, &run.picks).await,
            };
            done.push(self.ended(&rule, node, result));
        }
        self.row(&rule, &how, outcome(&done), &run, &done);
        self.tell(Told::Status(rule.id));
    }

    /// Why the next action of a run that began with `rule` is not carried out any more. What was
    /// asked for by hand is.
    fn overtaken(&self, rule: &Rule, how: &How) -> Option<&'static str> {
        if how.test {
            return None;
        }
        match self.held().get(&rule.id) {
            Some(live) if !live.rule.enabled => Some(OFF_MEANWHILE),
            Some(live) if live.rule.modified == rule.modified => None,
            _ => Some(CHANGED_MEANWHILE),
        }
    }

    fn ended(&self, rule: &Rule, node: &Node, result: Result<String, String>) -> Done {
        let (ok, said) = match result {
            Ok(said) => (true, said),
            Err(said) => (false, said),
        };
        if !ok {
            crate::warn!("rule action failed {} node={} {}", crate::log::kv("rule", &rule.name), node.id, crate::log::kv("said", &said));
        }
        // Not for a rule that was saved meanwhile: its nodes may be others.
        if let Some(live) = self.held().get_mut(&rule.id).filter(|l| l.rule.modified == rule.modified) {
            live.last.insert(node.id.clone(), Last { time: Utc::now().timestamp_millis(), ok, said: said.clone() });
        }
        Done { node: node.id.clone(), ok, said }
    }

    /// One action: what it did, or why it did not, as a sentence.
    async fn action(&self, rule: &Rule, node: &Node, how: &How, picks: &[Picked]) -> Result<String, String> {
        // Counted from here on for the write, not for what is read before it.
        let deadline = || tokio::time::Instant::now() + ACTION_WITHIN;
        match &node.kind {
            Kind::Wall { who, show, for_s } => {
                if show.kind.is_empty() {
                    return Err(NOTHING_CHOSEN.to_string());
                }
                let shown = Shown { id: rule.id, node: node.id.clone(), name: rule.name.clone(), who: who.clone(), show: show.clone(), for_s: *for_s };
                Ok(match self.wall.tell(&shown, how.test) {
                    None => "Shown a moment ago".to_string(),
                    Some(0) => "Nobody of them is viewing".to_string(),
                    Some(1) => "1 page was told".to_string(),
                    Some(pages) => format!("{pages} pages were told"),
                })
            }
            Kind::Point { point, op, value, text, from } => {
                let id = Uuid::parse_str(point).map_err(|_| NOTHING_CHOSEN.to_string())?;
                let number = value.unwrap_or(if *op == Op::Set { 0.0 } else { 1.0 });
                // A value of a device is written to the device, and read back from there.
                if let Some(point) = self.points.get(id).filter(|p| p.source.is_some()) {
                    return match &point.reads {
                        Some(Reads::Modbus(_)) => self.write_point(rule, node, how, picks, point, (*op, number, from.as_deref())).await,
                        Some(Reads::Mqtt(_)) => self.send_point(rule, node, how, picks, point, (*op, number, text.as_deref(), from.as_deref())).await,
                        // "Connected" and "Last error".
                        None => Err(READ_ONLY.to_string()),
                    };
                }
                let refused = |why: PointRefused| match why {
                    PointRefused::Gone => "This data point no longer exists".to_string(),
                    PointRefused::OfConnector => READ_ONLY.to_string(),
                    _ => UNFIT.to_string(),
                };
                if let Some(from) = from {
                    let value = picks.iter().find(|(name, _)| name == from).and_then(|(_, v)| v.as_deref()).ok_or_else(|| missing(from))?;
                    let mut unfit = None;
                    let new = self.points.change(id, |old| set_from(old, value).map_err(|why| unfit = Some(why)).ok());
                    if let Some(why) = unfit {
                        return Err(format!("“{from}” {why}"));
                    }
                    return Ok(match new.map_err(refused)? {
                        Now::Text(text) => format!("Now “{}”", short(&text)),
                        new => format!("Now {new}"),
                    });
                }
                let filled = self.filled_text(rule, how, picks, text.as_deref()).await?;
                let new = self.points.change(id, |old| applied(*op, number, filled.as_deref(), old)).map_err(refused)?;
                Ok(match new {
                    // What was filled in may be of what arrived.
                    Now::Text(value) if Some(&value) != text.as_ref() => format!("Now “{}”", short(&value)),
                    new => format!("Now {new}"),
                })
            }
            Kind::Trigger { event } => {
                chosen(event)?;
                let client = self.conn.client();
                let what = name_of(&read(client.as_ref(), "userDefinedEvents", event).await, event);
                let result = match &client {
                    Some(client) => within(deadline(), NOT_IN_TIME, async { crate::api::raise(client, event).await.map_err(|e| crate::api::not_raised(e).why()) }).await,
                    None => Err(NOT_CONNECTED.to_string()),
                };
                self.enter_write(rule, node, how, "User-defined event triggered", &result, || what);
                result.map(|_| "Triggered".to_string())
            }
            Kind::Output { output, on } => {
                chosen(output)?;
                let (task, action, did) = if *on { ("Activate", "Output activated", "activated") } else { ("Deactivate", "Output deactivated", "deactivated") };
                let client = self.conn.client();
                let found = read(client.as_ref(), "outputs", output).await;
                let what = name_of(&found, output);
                let result = async {
                    if found?["enabled"] != true {
                        return Err("This output is disabled".to_string());
                    }
                    let client = client.as_ref().ok_or(NOT_CONNECTED)?;
                    let by = format!("XRules: {}", rule.name);
                    within(deadline(), NOT_IN_TIME, async { crate::api::switch_now(&self.store, client, Some(client), output, task, did, ACTION_WITHIN, (&by, &what)).await.map_err(|e| e.why()) }).await
                }
                .await;
                self.enter_write(rule, node, how, action, &result, || what);
                result.map(|_| if *on { "Activated".to_string() } else { "Deactivated".to_string() })
            }
            Kind::Record { camera, on, for_s } => {
                chosen(camera)?;
                let found = read(self.conn.client().as_ref(), "cameras", camera).await;
                let what = name_of(&found, camera);
                let detail = for_s.map_or(what.clone(), |s| format!("{what}, for {s} s"));
                let result = async {
                    let item = found?;
                    if item["enabled"] != true {
                        return Err("This camera is disabled".to_string());
                    }
                    if *on && item["recordingEnabled"] == false {
                        return Err("Recording is switched off for this camera in Milestone".to_string());
                    }
                    within(deadline(), NOT_IN_TIME, async {
                        match for_s {
                            _ if !*on => self.recordings.stop(camera).await.map(|()| "Recording stopped".to_string()),
                            None => self.recordings.start(camera).await.map(|()| "Recording started".to_string()),
                            Some(s) if !self.recordings.start_for(camera, &what, &rule.name, *s).await? => Ok(BY_HAND.to_string()),
                            Some(s) => Ok(match own_end(&item).filter(|end| end < s) {
                                Some(end) => format!("Recording started; the camera ends it after {} min by its own setting", end / 60),
                                None => format!("Recording for {s} s"),
                            }),
                        }
                    })
                    .await
                }
                .await;
                // Nothing was changed at Milestone by a run that found it recording by hand.
                if !result.as_ref().is_ok_and(|said| said == BY_HAND) {
                    self.enter_write(rule, node, how, if *on { "Recording started" } else { "Recording stopped" }, &result, || detail);
                }
                result
            }
            Kind::Bookmark { camera, header, before, after } => {
                chosen(camera)?;
                let values = self.values_of(rule, how, picks, |place| header.contains(place)).await;
                all_there(&values, |place| header.contains(place))?;
                // A headline is one line of at most 100 characters (tidy_node), filled too.
                let filled: String = xhttp::fill(header, &values, xhttp::Escape::Plain).chars().map(|c| if c.is_control() { ' ' } else { c }).take(100).collect();
                let filled = filled.trim();
                if filled.is_empty() {
                    return Err("The headline is empty once its places are filled".to_string());
                }
                // Activity keeps the places of picked values and data points as they are written.
                let written = xhttp::fill(header, &xhttp::Values { picks: vec![], points: None, ..values.clone() }, xhttp::Escape::Plain);
                let client = self.conn.client();
                let name = name_of(&read(client.as_ref(), "cameras", camera).await, camera);
                let begin = how.at.saturating_sub(i64::from(*before) * 1000);
                let end = how.at.saturating_add(i64::from(*after) * 1000);
                let result = match &client {
                    // The token of `Login` of the service, which the management server takes for its own calls.
                    Some(client) => {
                        let deadline = deadline();
                        match within(deadline, NOTHING_SENT, async { self.recorders.token.get().await.map_err(|e| e.why()) }).await {
                            // A time that is over still lets what comes after it be polled once.
                            Ok(_) if tokio::time::Instant::now() >= deadline => Err(NOTHING_SENT.to_string()),
                            Ok(token) => within(deadline, NOT_IN_TIME, async { crate::api::add_bookmark(client, &token, camera, filled, "", begin, how.at, end).await.map_err(|e| e.why()) }).await,
                            Err(why) => Err(why),
                        }
                    }
                    None => Err(NOT_CONNECTED.to_string()),
                };
                let detail = format!("{name}: “{written}”, {} to {}", crate::models::moment(begin), crate::models::moment(end));
                self.enter_write(rule, node, how, "Bookmark added", &result, || detail);
                result.map(|_| "Bookmark added".to_string())
            }
            // Nothing at Milestone is changed: the run log says what came of it, Activity nothing.
            Kind::Http(request) => {
                let values = self.values_of(rule, how, picks, |place| request.uses(place)).await;
                all_there(&values, |place| request.uses(place))?;
                xhttp::send(request, &values).await
            }
            // Nothing at Milestone is changed: the run log says what came of it, Activity nothing.
            Kind::MqttSend(sending) => {
                if let Some(what) = sending.lacks() {
                    return Err(format!("\"{}\" needs {what}.", title(node)));
                }
                let connector = self.usable(&sending.connector)?;
                let broker = connector.mqtt().ok_or(NO_CONNECTOR)?;
                let values = self.values_of(rule, how, picks, |place| sending.uses(place)).await;
                all_there(&values, |place| sending.uses(place))?;
                let message = sending.filled(&values)?;
                let result = self.publish(connector.id, &broker, message).await;
                let at = format!("{}/{}", rule.id, node.id);
                match &result {
                    Ok(_) => self.connectors.went_well(connector.id, connector.modified, Doing::Send, &at),
                    Err(why) => self.connectors.trouble(connector.id, connector.modified, Doing::Send, &at, title(node), why),
                }
                result
            }
            // Nothing at Milestone is changed: the run log says what came of it, Activity nothing.
            // No line of the log has the text, the recipients or the subject.
            Kind::Email(sending) => {
                if let Some(what) = sending.lacks() {
                    return Err(format!("\"{}\" needs {what}.", title(node)));
                }
                let connector = self.usable(&sending.connector)?;
                let server = connector.email().ok_or(NO_CONNECTOR)?;
                let values = self.values_of(rule, how, picks, |place| sending.uses(place)).await;
                all_there(&values, |place| sending.uses(place))?;
                let (subject, text) = sending.filled(&values)?;
                let at = format!("{}/{}", rule.id, node.id);
                // Counted before the pictures are fetched: what is not sent costs no camera anything.
                if let Err(why) = self.connectors.take_a_send(connector.id) {
                    self.connectors.trouble(connector.id, connector.modified, Doing::Send, &at, title(node), &why);
                    return Err(why);
                }
                let pictures = self.pictures(sending, how).await;
                let of = pictures.len();
                let there = pictures.iter().filter(|p| p.data.is_ok()).count();
                let first_why = pictures.iter().find_map(|p| p.data.as_ref().err().cloned());
                let letter = xmail::Letter { to: sending.to.clone(), subject, text, pictures };
                // The pictures took their time: a connector switched off or changed meanwhile sends nothing any more.
                if let Err(why) = self.usable(&sending.connector).and_then(|now| if now.modified == connector.modified { Ok(()) } else { Err("The connector was changed meanwhile. Nothing was sent".to_string()) }) {
                    self.connectors.give_back_a_send(connector.id);
                    return Err(why);
                }
                match xmail::send(&server, &letter).await {
                    Ok(took) => {
                        self.connectors.said(connector.id, connector.modified, 0, None);
                        if took.refused == 0 {
                            self.connectors.went_well(connector.id, connector.modified, Doing::Send, &at);
                        } else {
                            self.connectors.trouble(connector.id, connector.modified, Doing::Send, &at, title(node), &took.said);
                        }
                        let to = sending.to.len() - took.refused;
                        let sent = format!("Sent to {to} {}", if to == 1 { "recipient" } else { "recipients" });
                        let sent = if took.refused == 0 { sent } else { format!("{sent}. {}", took.said) };
                        Ok(match first_why {
                            Some(why) => format!("{sent}, {there} of {of} pictures: {why}"),
                            None if of == 0 => sent,
                            None => format!("{sent}, {of} {}", if of == 1 { "picture" } else { "pictures" }),
                        })
                    }
                    Err(failed) => {
                        if failed.unsent() {
                            self.connectors.give_back_a_send(connector.id);
                        }
                        self.connectors.said(connector.id, connector.modified, 0, failed.miss.map(|miss| (miss, failed.said.as_str())));
                        self.connectors.trouble(connector.id, connector.modified, Doing::Send, &at, title(node), &failed.said);
                        Err(failed.said)
                    }
                }
            }
            // Only actions are in a run's actions.
            _ => Err("This node is no action".to_string()),
        }
    }

    /// The pictures of an email, all fetched at the same time. One that cannot be had says why, and
    /// the email goes out all the same.
    async fn pictures(&self, sending: &xmail::Sending, how: &How) -> Vec<xmail::Picture> {
        let mut cameras: Vec<Result<String, String>> = vec![];
        for camera in &sending.cameras {
            let camera = if camera == xmail::EVENT_CAMERA { self.camera_of(how).await } else { Ok(camera.clone()) };
            // The camera of the event may be chosen by name as well.
            if !cameras.contains(&camera) {
                cameras.push(camera);
            }
        }
        futures::future::join_all(cameras.into_iter().map(|camera| self.picture(camera, how.at))).await
    }

    /// The camera of the event: its source, or the first camera its source is related to.
    async fn camera_of(&self, how: &How) -> Result<String, String> {
        let Some(came) = &how.came else { return Err(if how.test { "This was a test, no event came" } else { NO_CAMERA }.to_string()) };
        let (kind, id) = came.source.split_once('/').unwrap_or((came.source.as_str(), ""));
        let id = Uuid::parse_str(id).map_err(|_| NO_CAMERA)?.to_string();
        if kind == "cameras" {
            return Ok(id);
        }
        let client = self.conn.client().ok_or(NOT_CONNECTED)?;
        let related = async { client.related_devices(kind, &id, "cameras").await.map_err(|e| e.why()) };
        let related = within(tokio::time::Instant::now() + NAME_WITHIN, "Milestone did not answer in time", related).await?;
        Ok(related.into_iter().next().ok_or(NO_CAMERA)?)
    }

    async fn picture(&self, camera: Result<String, String>, at: i64) -> xmail::Picture {
        let id = match camera {
            Ok(id) => id,
            Err(why) => return xmail::Picture { name: "Camera of the event".to_string(), time: at, data: Err(why) },
        };
        let found = read(self.conn.client().as_ref(), "cameras", &id).await;
        let name = name_of(&found, &id);
        let still = match found {
            // Nothing is sent by this read, so the words of a write do not fit.
            Err(why) => Err(if why == NOTHING_SENT { "Milestone did not answer in time".to_string() } else { why }),
            Ok(camera) if camera["enabled"] != true => Err("This camera is disabled".to_string()),
            Ok(_) => self.live.still(&id).await,
        };
        match still {
            Ok(still) => xmail::Picture { name, time: still.at, data: Ok(still.data) },
            Err(why) => xmail::Picture { name, time: at, data: Err(why) },
        }
    }

    /// A "Data point" action on a value of a device: what it asks is written to the device; the point is not set here,
    /// it is read at once. A device is not Milestone: Activity says what was written, with a picked value as its
    /// place. What is refused before it is sent is in the run log only.
    async fn write_point(&self, rule: &Rule, node: &Node, how: &How, picks: &[Picked], point: Point, (op, number, from): (Op, f64, Option<&str>)) -> Result<String, String> {
        let source = point.source.ok_or(READ_ONLY)?;
        let register = point.register().filter(|r| r.writable).cloned().ok_or(READ_ONLY)?;
        let connector = self.usable(&source.connector.to_string())?;
        let target = connector.modbus().ok_or(NO_CONNECTOR)?;
        let at = format!("{}/{}", rule.id, node.id);
        if let Some(why) = self.not_connected(connector.id, "device") {
            self.connectors.trouble(connector.id, connector.modified, Doing::Write, &at, &point.name, &why);
            let what = match (from, op) {
                (Some(from), _) => format!("{{{from}}}"),
                (None, Op::Up) => "up".to_string(),
                (None, Op::Down) => "down".to_string(),
                (None, Op::Toggle) => "toggle".to_string(),
                (None, Op::On) => "on".to_string(),
                (None, Op::Off) => "off".to_string(),
                (None, Op::Set) => number.to_string(),
            };
            let result: Result<(), String> = Err(why.clone());
            self.enter_write(rule, node, how, "Modbus written", &result, || register.detail(&connector.name, &target, &what));
            return Err(why);
        }
        let (wanted, said, result) = if from.is_none() && matches!(op, Op::Up | Op::Down | Op::Toggle) {
            // Reckoned from what the register holds now, not from what was last read: two quick ones
            // would both write the same number.
            let reckon = |held: &Now| -> Result<(xmodbus::Ask, (Now, String)), String> {
                let wanted = applied(op, number, None, held).ok_or(UNFIT)?;
                let (ask, said) = register.ask(&wanted, None)?;
                Ok((ask, (wanted, said)))
            };
            match self.modbus.change(&target, &register, reckon).await {
                xmodbus::Reckoned::Written((wanted, said), result) => (wanted, said, result),
                xmodbus::Reckoned::Unfit(why) => return Err(why),
                xmodbus::Reckoned::Unread(why) => {
                    self.exchanged(connector.id, connector.modified, register.unit, Doing::Write, &at, &point.name, Some(&why));
                    return Err(why.said());
                }
            }
        } else {
            let wanted = match from {
                Some(from) => picked_value(point.kind, from, picks)?,
                None => applied(op, number, None, &point.now()).ok_or(UNFIT)?,
            };
            let (ask, said) = register.ask(&wanted, from)?;
            (wanted, said, self.modbus.write(&target, register.unit, &ask).await)
        };
        // Also after a failure: it may have been written all the same.
        self.again().insert(point.id);
        self.exchanged(connector.id, connector.modified, register.unit, Doing::Write, &at, &point.name, result.as_ref().err());
        let result = result.map_err(Fault::said);
        self.enter_write(rule, node, how, "Modbus written", &result, || {
            let what = from.map_or_else(|| wanted.to_string(), |from| format!("{{{from}}}"));
            register.detail(&connector.name, &target, &what)
        });
        result.map(|_| said)
    }

    /// The entry in Activity about what was written to Milestone or a device. What a person runs by hand is always
    /// entered and is not counted.
    fn enter_write<T>(&self, rule: &Rule, node: &Node, how: &How, action: &str, result: &Result<T, String>, detail: impl FnOnce() -> String) {
        let more = if how.test { Some(String::new()) } else { self.to_enter(rule, &node.id, result.as_ref().err().map(String::as_str)) };
        if let Some(more) = more {
            self.audit(rule, action, &(detail() + &more), result);
        }
    }

    /// A "Data point" action on a value of a broker: what it asks is sent to the topic of the point; the point is not
    /// set here, the device says on its own topic what became of it. Entered in Activity as `write_point` does.
    async fn send_point(&self, rule: &Rule, node: &Node, how: &How, picks: &[Picked], point: Point, (op, number, text, from): (Op, f64, Option<&str>, Option<&str>)) -> Result<String, String> {
        let source = point.source.ok_or(READ_ONLY)?;
        let topic = point.topic().filter(|t| !t.to.is_empty()).cloned().ok_or(READ_ONLY)?;
        let connector = self.usable(&source.connector.to_string())?;
        let broker = connector.mqtt().ok_or(NO_CONNECTOR)?;
        let wanted = match from {
            Some(from) => picked_value(point.kind, from, picks)?,
            // A broker cannot be asked what the device holds: it is reckoned from what was heard last.
            None if matches!(op, Op::Up | Op::Down | Op::Toggle) && point.state != State::Good => return Err("The data point has no current value to go on from".to_string()),
            None => {
                let filled = self.filled_text(rule, how, picks, text).await?;
                applied(op, number, filled.as_deref(), &point.now()).ok_or(UNFIT)?
            }
        };
        let message = topic.message(&wanted).ok_or("The number is too large once it is divided by the factor")?;
        let result = self.publish(connector.id, &broker, message).await;
        let at = format!("{}/{}", rule.id, node.id);
        match &result {
            Ok(_) => self.connectors.went_well(connector.id, connector.modified, Doing::Write, &at),
            Err(why) => self.connectors.trouble(connector.id, connector.modified, Doing::Write, &at, &point.name, why),
        }
        self.enter_write(rule, node, how, "MQTT written", &result, || {
            // What a rule filled in stays a place: it came from outside.
            let what = match (from, text) {
                (Some(from), _) => format!("{{{from}}}"),
                (None, Some(template)) => format!("“{template}”"),
                (None, None) => wanted.to_string(),
            };
            format!("{} ({}) {}: {what}", connector.name, broker.address(), topic.to)
        });
        result.map(|sent| format!("{sent}: {}", match &wanted { Now::Text(text) => format!("“{}”", short(text)), other => other.to_string() }))
    }

    /// The text of a node with its places filled.
    async fn filled_text(&self, rule: &Rule, how: &How, picks: &[Picked], text: Option<&str>) -> Result<Option<String>, String> {
        let Some(template) = text else { return Ok(None) };
        let values = self.values_of(rule, how, picks, |place| template.contains(place)).await;
        all_there(&values, |place| template.contains(place))?;
        Ok(Some(xhttp::fill(template, &values, xhttp::Escape::Plain)))
    }

    /// What the places in braces stand for, of a text that `uses` some. Names are asked of
    /// Milestone only where there is a place for them; without one they are the ids.
    async fn values_of(&self, rule: &Rule, how: &How, picks: &[Picked], uses: impl Fn(&str) -> bool) -> xhttp::Values {
        let mut values = xhttp::Values { rule: rule.name.clone(), time: crate::models::moment(how.at), event: if how.test { "Test" } else { "Time" }.to_string(), ..Default::default() };
        // Every value the rule picks is a place; `all_there` refuses one this run does not have.
        values.picks = rule.pick_names().into_iter().map(|name| (name.to_string(), picks.iter().find(|(n, _)| n == name).and_then(|(_, v)| v.clone()))).collect();
        let points = if uses("{point:") { self.points.list() } else { vec![] };
        let (unread, known): (Vec<_>, Vec<_>) = points.into_iter().partition(|p| p.state == State::Waiting);
        let known: Vec<(String, String)> = known.into_iter().map(|p| {
            let value = text_of(&p.now());
            (p.shown, value)
        }).collect();
        // Of two of the same name the one that has a value is meant: the internal one.
        values.waiting = unread.into_iter().map(|p| p.shown).filter(|name| !known.iter().any(|(n, _)| n == name)).collect();
        values.points = Some(known);
        let Some(came) = &how.came else { return values };
        if let Some((event, source)) = &came.said {
            (values.event, values.source) = (event.clone(), source.clone());
            return values;
        }
        let (kind, id) = came.source.split_once('/').unwrap_or((came.source.as_str(), ""));
        (values.event, values.event_id) = (came.event.clone(), came.event.clone());
        (values.source, values.source_id, values.source_type) = (id.to_string(), id.to_string(), kind.to_string());
        let client = self.conn.client();
        if uses("{event}") && Uuid::parse_str(&came.event).is_ok() {
            values.event = name_of(&read(client.as_ref(), "eventTypes", &came.event).await, &came.event);
        }
        // Both go into an address at Milestone: a word and an id, nothing else.
        if uses("{source}") && !kind.is_empty() && kind.bytes().all(|b| b.is_ascii_alphabetic()) && Uuid::parse_str(id).is_ok() {
            values.source = name_of(&read(client.as_ref(), kind, id).await, id);
        }
        values
    }

    /// The entry in Activity about what a rule changed at Milestone.
    fn audit<T>(&self, rule: &Rule, action: &str, detail: &str, result: &Result<T, String>) {
        let who = format!("XRules: {}", rule.name);
        match result {
            Ok(_) => self.store.audit(&who, action, detail, true),
            Err(why) => self.store.audit(&who, action, &crate::api::with_why(detail, why), false),
        }
    }

    /// Whether a write of a node that ended so gets an Activity entry: it does when it ends
    /// otherwise than the last one entered, or that entry is old. Then what the entry adds about
    /// the writes that got none.
    fn to_enter(&self, rule: &Rule, node: &str, failed: Option<&str>) -> Option<String> {
        let mut held = self.held();
        // Of a rule saved meanwhile nothing is kept: the write is entered.
        let Some(live) = held.get_mut(&rule.id).filter(|l| l.rule.modified == rule.modified) else { return Some(String::new()) };
        let now = tokio::time::Instant::now();
        let mut added = String::new();
        if let Some(last) = live.written.get_mut(node) {
            if last.failed.as_deref() == failed && now.duration_since(last.at) < ENTERED_ANEW {
                last.more = last.more.saturating_add(1);
                return None;
            }
            if last.more > 0 {
                let writes = if last.more == 1 { "write like the one before was" } else { "writes like the one before were" };
                added = format!("; {} {writes} not entered since {}", last.more, crate::models::moment(last.time));
            }
        }
        live.written.insert(node.to_string(), Entered { failed: failed.map(str::to_string), at: now, time: Utc::now().timestamp_millis(), more: 0 });
        Some(added)
    }

    // ---------- the run log

    fn row(&self, rule: &Rule, how: &How, outcome: String, run: &Run, actions: &[Done]) {
        let test = how.test;
        crate::info!("rule ran {} test={test} {}", crate::log::kv("rule", &rule.name), crate::log::kv("outcome", &outcome));
        let mut detail = json!({ "passed": run.passed, "stops": run.stops, "actions": actions, "cause": cause(how) });
        if !run.picks.is_empty() {
            detail["values"] = json!(shown(&run.picks));
        }
        let row = LogRow { id: 0, time: Utc::now().timestamp_millis(), rule: rule.id, name: rule.name.clone(), test, outcome, detail };
        {
            let mut queue = self.queue();
            if queue.len() >= QUEUE_AT_MOST {
                queue.pop_front();
                crate::log::trouble("xrules", "run log", "the run log of the rules is written too slowly, the oldest waiting rows are dropped");
            }
            queue.push_back(row);
        }
        self.queued.notify_one();
    }

    /// Empties the run log, also of the rows that wait to be written, and tells the pages. A run that
    /// is being carried out writes its row afterwards. Answers how many rows of the log went.
    pub fn clear_log(&self) -> Result<usize, String> {
        let rows = self.store.clear_rule_log()?;
        self.queue().clear();
        self.tell(Told::Cleared);
        Ok(rows)
    }

    /// Writes the rows that wait; `main` calls it once more at the stop of the service.
    pub fn flush(&self) {
        loop {
            let Some(mut row) = self.queue().pop_front() else { break };
            // One the database did not take is an ERROR line of the store.
            if self.store.add_rule_log(&mut row).is_ok() {
                self.tell(Told::Row(Arc::new(row)));
            }
        }
        crate::log::recovered("xrules", "run log", "writing the run log of the rules");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recorders::tests::{stand_in, temp_store};
    use crate::points::{Takes, What};
    use crate::xmodbus::{Table, ValueType};
    use crate::wall::tests::{events_stand_in, next_command};

    const MOTION: &str = "6eb95dd6-7ccc-4bce-99f8-af0d0b582d77";
    const CAM: &str = "11111111-2222-3333-4444-555555555555";

    fn hub_on(store: Arc<Store>) -> (Arc<Conn>, Arc<Wall>, Arc<Points>, Arc<XRules>) {
        let conn = Arc::new(Conn::new(store.clone()));
        let recorders = Arc::new(Recorders::new(conn.clone(), store.clone()));
        let wall = Wall::new(store.clone(), conn.clone());
        let points = Points::new(store.clone());
        let live = crate::live::Live::new(conn.clone(), recorders.clone(), store.clone());
        let connectors = Connectors::new(store.clone(), points.clone());
        let hub = XRules::new(store, conn.clone(), recorders, wall.clone(), points.clone(), connectors, live);
        (conn, wall, points, hub)
    }

    /// One "Event" or "Time" node, what stands between, and a data point that counts one.
    fn counting(point: Uuid, first: Value, between: Option<Value>) -> Rule {
        let node = |id: &str, mut body: Value| {
            body["id"] = json!(id);
            body["x"] = json!(0);
            body["y"] = json!(0);
            serde_json::from_value::<Node>(body).unwrap()
        };
        let mut nodes = vec![node("a", first), node("p", json!({ "kind": "point", "point": point.to_string(), "op": "up" }))];
        let wire = |from: &str, to: &str| Wire { from: from.into(), to: to.into(), slot: 0 };
        let wires = match between {
            Some(body) => {
                nodes.push(node("n", body));
                vec![wire("a", "n"), wire("n", "p")]
            }
            None => vec![wire("a", "p")],
        };
        Rule { id: Uuid::new_v4(), name: "Door".into(), enabled: true, modified: DateTime::default(), nodes, wires }
    }

    fn motion() -> Value {
        json!({ "kind": "event", "group": "DevicePredefined", "event": MOTION })
    }

    fn ev(id: &str) -> Event {
        Event { id: id.into(), kind: MOTION.into(), source: format!("cameras/{CAM}"), time: Utc::now().to_rfc3339() }
    }

    /// The rows of the log, the oldest first, once there are `n`.
    async fn rows(hub: &Arc<XRules>, n: usize) -> Vec<LogRow> {
        for _ in 0..500 {
            hub.flush();
            let mut all = hub.store.rule_log(None, None, 200);
            if all.len() >= n {
                all.reverse();
                return all;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("no {n} rows in the log: {:?}", hub.store.rule_log(None, None, 200));
    }

    #[test]
    fn xvideo_wall_entries_become_rules_once() {
        let store = temp_store("xrules-carry");
        let who = Who { users: vec!["S-1-2".into()], groups: vec![] };
        let when = When { group: "DevicePredefined".into(), event: MOTION.into(), sources: vec![] };
        let mut good = WallEntry { name: "Door".into(), when: when.clone(), who: who.clone(), show: Show { kind: "blank".into(), ..Default::default() }, for_s: Some(30), ..Default::default() };
        let mut old = WallEntry { name: "Old".into(), when, who, show: Show { kind: "view".into(), id: CAM.into(), ..Default::default() }, ..Default::default() };
        store.try_save_wall(&mut good).unwrap();
        store.try_save_wall(&mut old).unwrap();
        let (_, _, _, hub) = hub_on(store.clone());
        assert!(store.walls().is_empty());
        let all = hub.list();
        assert_eq!(all.iter().map(|r| (r.id, r.name.as_str(), r.enabled)).collect::<Vec<_>>(), [(good.id, "Door", true), (old.id, "Old", false)]);
        let rule = &all[0];
        assert_eq!(rule.wires, [Wire { from: "e".into(), to: "w".into(), slot: 0 }]);
        assert_eq!(rule.nodes.iter().map(|n| (n.id.as_str(), n.x, n.y, n.label.as_str())).collect::<Vec<_>>(), [("e", 40, 80, ""), ("w", 420, 80, "")]);
        assert_eq!(rule.nodes[0].kind, Kind::Event(good.when.clone()));
        assert_eq!(rule.nodes[1].kind, Kind::Wall { who: good.who.clone(), show: good.show.clone(), for_s: Some(30) });
        // A second start changes nothing.
        let (_, _, _, again) = hub_on(store.clone());
        assert_eq!(again.list(), all);
        assert_eq!(store.audit_page("moved to XRules", 0, 10).1, 1);
    }

    #[test]
    fn the_run_log_keeps_the_newest_rows_of_each_rule_and_is_read_newest_first() {
        let store = temp_store("xrules-log");
        let (busy, rare) = (Uuid::new_v4(), Uuid::new_v4());
        let add = |rule: Uuid, time: i64| {
            let mut row = LogRow { id: 0, time, rule, name: "Door".into(), test: true, outcome: "Ran".into(), detail: json!({ "passed": ["a"] }) };
            store.add_rule_log(&mut row).unwrap();
            row.id
        };
        assert_eq!(add(rare, 0), 1);
        for time in 1..=LOG_KEPT_OF_A_RULE + 3 {
            add(busy, time);
        }
        let page = store.rule_log(None, None, 1000);
        assert_eq!((page.len(), page[0].id, page[0].test, page[0].detail["passed"][0].as_str()), (200, 204, true, Some("a")));
        assert!(store.rule_log(Some(busy), Some(5), 200).is_empty(), "the oldest three of the busy rule are gone");
        assert_eq!(store.rule_log(Some(busy), Some(7), 200).iter().map(|r| r.id).collect::<Vec<_>>(), [6, 5]);
        assert_eq!(store.rule_log(Some(rare), None, 200).len(), 1, "the row of a rare rule stays");
        // Rows of rules that are gone fill it up to the end of all: then the oldest goes, whose it is.
        store.run_sql(&format!("WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < {}) INSERT INTO xrule_log(time, rule, name, test, outcome, detail) SELECT i, 'gone' || i, 'old', 0, 'o', '{{}}' FROM n", LOG_KEPT - 201));
        add(Uuid::new_v4(), 1);
        assert!(store.rule_log(Some(rare), None, 200).is_empty());
        assert_eq!(store.rule_log(Some(busy), None, 200).len(), 200);
    }

    #[test]
    fn a_rule_is_checked_when_saved_starts_with_an_empty_memory_and_names_the_points_it_uses() {
        let (_, _, _, hub) = hub_on(temp_store("xrules-save"));
        let point = Uuid::new_v4();
        let rule = counting(point, motion(), Some(json!({ "kind": "once", "in": 3600 })));
        let mut wrong = rule.clone();
        wrong.name = " ".into();
        assert_eq!(hub.save(wrong), Err(Refused::Invalid("A name is needed.".into())));
        assert!(hub.list().is_empty() && hub.store.xrules().is_empty());
        let saved = hub.save(rule).unwrap();
        assert_eq!((hub.get(saved.id), hub.store.xrules()), (Some(saved.clone()), vec![saved.clone()]));
        assert_eq!((hub.uses_point(point), hub.uses_point(Uuid::new_v4())), (Some("Door".into()), None));
        let values = HashMap::new();
        let blocked = |hub: &XRules| serde_json::to_value(hub.status(saved.id).unwrap().nodes).unwrap()[0]["until"].is_i64();
        {
            let mut held = hub.held();
            let live = held.get_mut(&saved.id).unwrap();
            live.memory.fire(&live.rule, "a", now_at(Utc::now().timestamp_millis(), &values)).unwrap();
        }
        assert!(blocked(&hub));
        hub.save(saved.clone()).unwrap();
        assert!(!blocked(&hub), "a saved rule starts with a new memory");
        hub.remove(saved.id).unwrap();
        assert!(hub.list().is_empty() && hub.store.xrules().is_empty());
    }

    /// An "Event" node "a" wired to the node "p".
    fn then(body: Value) -> Rule {
        let mut rule = counting(Uuid::new_v4(), motion(), None);
        let mut body = body;
        (body["id"], body["x"], body["y"]) = (json!("p"), json!(0), json!(0));
        rule.nodes[1] = serde_json::from_value(body).unwrap();
        rule
    }

    #[tokio::test]
    async fn a_rule_switches_and_sets_data_points_and_another_compares_them() {
        let (_, _, points, hub) = hub_on(temp_store("xrules-kinds"));
        let door = points.add("Door".into(), String::new(), Now::Switch(false)).unwrap().id;
        let note = points.add("Note".into(), String::new(), Now::Text(String::new())).unwrap().id;
        let cars = points.add("Cars".into(), String::new(), 0.0).unwrap().id;
        let toggles = hub.save(then(json!({ "kind": "point", "point": door.to_string(), "op": "toggle" }))).unwrap().id;
        let writes = hub.save(then(json!({ "kind": "point", "point": note.to_string(), "op": "set", "text": "open" }))).unwrap().id;
        // An event, and only if the door is on and the note says "open".
        let mut reads = counting(cars, motion(), Some(json!({ "kind": "only" })));
        for (id, slot, mut body) in [("d", 1, json!({ "kind": "compare", "point": door.to_string(), "is": "on" })), ("t", 2, json!({ "kind": "compare", "point": note.to_string(), "is": "exactly", "text": "open" }))] {
            (body["id"], body["x"], body["y"]) = (json!(id), json!(0), json!(0));
            reads.nodes.push(serde_json::from_value(body).unwrap());
            reads.wires.push(Wire { from: id.into(), to: "n".into(), slot });
        }
        let reads = hub.save(reads).unwrap().id;
        for (n, id) in [reads, toggles, writes, reads].into_iter().enumerate() {
            hub.test(id, "a", true).unwrap();
            rows(&hub, n + 1).await;
        }
        let log = rows(&hub, 4).await;
        assert!(log[0].outcome.starts_with("Stopped at \"Only if\""), "{}", log[0].outcome);
        assert_eq!((log[1].outcome.as_str(), log[3].outcome.as_str()), ("Ran: 1 action ok", "Ran: 1 action ok"));
        assert_eq!((points.values().get(&door), points.values().get(&note), points.values().get(&cars)), (Some(&Now::Switch(true)), Some(&Now::Text("open".into())), Some(&Now::Number(1.0))));
    }

    #[tokio::test]
    async fn a_rule_that_does_not_fit_the_kind_of_its_data_point_is_refused_when_saved_and_fails_when_run() {
        let (_, _, points, hub) = hub_on(temp_store("xrules-unfit"));
        let cars = points.add("Cars".into(), String::new(), 0.0).unwrap().id;
        let unfit = then(json!({ "kind": "point", "point": cars.to_string(), "op": "on" }));
        assert_eq!(hub.save(unfit.clone()), Err(Refused::Invalid("The data point of \"Data point\" is a number: it is counted up, down or set to a number.".into())));
        assert!(hub.list().is_empty());
        // As if it had been stored all the same.
        hub.store.try_save_xrule(&unfit).unwrap();
        let (_, _, points, hub) = hub_on(hub.store.clone());
        hub.run_now(unfit.id, "p").unwrap();
        assert_eq!(rows(&hub, 1).await[0].outcome, "Ran, 1 of 1 failed: This action does not fit the kind of its data point");
        assert_eq!(points.values().get(&cars), Some(&Now::Number(0.0)));
    }

    #[tokio::test]
    async fn an_event_of_the_socket_runs_the_rules_that_wait_for_it() {
        let base = stand_in(|head, _| {
            if head.contains("/API/IDP/connect/token") { (200, "{\"access_token\":\"events-token-1\",\"expires_in\":3600}".into()) } else { (200, "{\"array\":[{\"name\":\"stand-in\",\"version\":\"26.2\"}]}".into()) }
        });
        let (conn, wall, points, hub) = hub_on(temp_store("xrules-listen"));
        let settings = crate::models::ConnectionSettings { server_url: base, username: "service".into(), password: Some("x".into()), ..Default::default() };
        conn.connect(settings).await.ok().unwrap();
        let point = points.add("Cars".into(), String::new(), 0.0).unwrap().id;
        let (address, mut commands, send) = events_stand_in().await;
        wall.listen_at(&address);
        tokio::spawn(wall.clone().run(hub.clone()));
        // A rule that is off is not listened for.
        let mut rule = counting(point, motion(), None);
        rule.enabled = false;
        let mut rule = hub.save(rule).unwrap();
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(commands.try_recv().is_err(), "nothing is asked for a rule that is off");
        hub.take(&ev("off"), &HashMap::new());
        rule.enabled = true;
        let rule = hub.save(rule).unwrap();
        assert_eq!(next_command(&mut commands).await["command"], "startSession");
        assert_eq!(next_command(&mut commands).await["filters"][0]["eventTypes"], json!([MOTION]));
        let event = |id: &str| json!({ "events": [{ "specversion": "1.0", "type": MOTION.to_uppercase(), "source": format!("cameras/{CAM}"), "id": id, "time": Utc::now().to_rfc3339() }] }).to_string();
        // The same event again (a resumed session repeats one) counts once.
        send.send(event("e1")).unwrap();
        send.send(event("e1")).unwrap();
        let log = rows(&hub, 1).await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(rows(&hub, 1).await.len(), 1);
        assert_eq!((points.get(point).unwrap().value, log[0].outcome.as_str(), log[0].rule, log[0].test), (1.0, "Ran: 1 action ok", rule.id, false));
        assert_eq!(log[0].detail["actions"], json!([{ "node": "p", "ok": true, "said": "Now 1" }]));
        assert_eq!(hub.status(rule.id).unwrap().actions["p"].said, "Now 1");
        // A page wants the feed: all types are subscribed to, and it is told of each event.
        let mut feed = hub.feed().unwrap();
        assert_eq!(next_command(&mut commands).await["filters"][0]["eventTypes"], json!(["*"]));
        assert_eq!(next_command(&mut commands).await["command"], "removeSubscription");
        send.send(event("e2")).unwrap();
        let seen = tokio::time::timeout(Duration::from_secs(5), feed.events.recv()).await.unwrap().unwrap();
        assert_eq!((seen.id.as_str(), seen.event.as_str(), seen.source_kind.as_str(), seen.source_id.as_str(), seen.left_out), ("e2", MOTION, "cameras", CAM, 0));
        drop(feed);
        // The rule goes: nothing is listened for any more.
        hub.remove(rule.id).unwrap();
        loop {
            if next_command(&mut commands).await == json!({ "closed": true }) {
                break;
            }
        }
    }

    #[tokio::test]
    async fn once_in_stops_the_second_run_and_its_row_says_so() {
        let (_, _, points, hub) = hub_on(temp_store("xrules-once"));
        let point = points.add("Cars".into(), String::new(), 0.0).unwrap().id;
        hub.save(counting(point, motion(), Some(json!({ "kind": "once", "in": 3600 })))).unwrap();
        assert_eq!(hub.take(&ev("1"), &HashMap::new()), 1);
        rows(&hub, 1).await;
        hub.take(&ev("2"), &HashMap::new());
        let log = rows(&hub, 2).await;
        assert_eq!(log[1].outcome, "Stopped at \"Once in 3600 s\"");
        assert_eq!(points.get(point).unwrap().value, 1.0);
    }

    #[tokio::test]
    async fn a_rule_that_fires_too_often_is_paused_with_one_row_and_says_until_when() {
        let (_, _, points, hub) = hub_on(temp_store("xrules-storm"));
        let point = points.add("Cars".into(), String::new(), 0.0).unwrap().id;
        hub.save(counting(point, motion(), None)).unwrap();
        for n in 0..ACTS_AT_MOST {
            hub.take(&ev(&n.to_string()), &HashMap::new());
            rows(&hub, n + 1).await;
        }
        hub.take(&ev("over"), &HashMap::new());
        hub.take(&ev("dropped"), &HashMap::new());
        let log = rows(&hub, ACTS_AT_MOST + 1).await;
        assert_eq!((log.len(), log[ACTS_AT_MOST].outcome.as_str()), (ACTS_AT_MOST + 1, "Paused for a minute: more than 60 runs in a minute"));
        // The page is told until when, and a rule that is saved anew is not paused.
        let rule = hub.list().remove(0);
        assert!(hub.status(rule.id).unwrap().paused.is_some_and(|until| until > Utc::now().timestamp_millis()));
        let saved = hub.save(rule).unwrap();
        assert_eq!(hub.status(saved.id).unwrap().paused, None);
        assert_eq!(points.get(point).unwrap().value, ACTS_AT_MOST as f64);
    }

    #[tokio::test]
    async fn what_comes_out_of_a_wait_is_carried_out_also_in_the_silent_minute() {
        let (_, _, points, hub) = hub_on(temp_store("xrules-storm-wait"));
        let door = points.add("Door".into(), String::new(), Now::Switch(false)).unwrap().id;
        let mut rule = then(json!({ "kind": "point", "point": door.to_string(), "op": "on" }));
        let quiet = json!({ "id": "q", "x": 0, "y": 0, "kind": "quiet", "for": 5 });
        let off = json!({ "id": "o", "x": 0, "y": 0, "kind": "point", "point": door.to_string(), "op": "off" });
        rule.nodes.extend([quiet, off].map(|n| serde_json::from_value::<Node>(n).unwrap()));
        rule.wires.extend([("a", "q"), ("q", "o")].map(|(from, to)| Wire { from: from.into(), to: to.into(), slot: 0 }));
        hub.save(rule).unwrap();
        for n in 0..ACTS_AT_MOST {
            hub.take(&ev(&n.to_string()), &HashMap::new());
            rows(&hub, n + 1).await;
        }
        hub.take(&ev("over"), &HashMap::new());
        rows(&hub, ACTS_AT_MOST + 1).await;
        assert_eq!(points.values().get(&door), Some(&Now::Switch(true)));
        let values = points.values();
        hub.tick(now_at(Utc::now().timestamp_millis() + 6000, &values));
        rows(&hub, ACTS_AT_MOST + 2).await;
        assert_eq!(points.values().get(&door), Some(&Now::Switch(false)));
    }

    #[tokio::test]
    async fn events_left_at_a_wait_are_counted_as_runs_that_act_are() {
        let (_, _, points, hub) = hub_on(temp_store("xrules-storm-delayed"));
        let count = points.add("Count".into(), String::new(), 0.0).unwrap().id;
        let mut rule = then(json!({ "kind": "wait", "for": 5 }));
        let add = json!({ "id": "o", "x": 0, "y": 0, "kind": "point", "point": count.to_string(), "op": "up" });
        rule.nodes.push(serde_json::from_value::<Node>(add).unwrap());
        rule.wires.push(Wire { from: "p".into(), to: "o".into(), slot: 0 });
        let rule = hub.save(rule).unwrap();
        for n in 0..ACTS_AT_MOST + 20 {
            hub.take(&ev(&n.to_string()), &HashMap::new());
        }
        assert!(hub.status(rule.id).unwrap().paused.is_some(), "one too many pauses the rule, though nothing acted yet");
        let values = points.values();
        hub.tick(now_at(Utc::now().timestamp_millis() + 6000, &values));
        for _ in 0..200 {
            if points.get(count).unwrap().value >= ACTS_AT_MOST as f64 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(points.get(count).unwrap().value, ACTS_AT_MOST as f64, "what was left waiting acts, and no more than that");
    }

    #[tokio::test]
    async fn an_action_at_milestone_that_ends_alike_is_entered_once_until_it_ends_otherwise() {
        let (base, _) = slow_milestone(&[]).await;
        let (conn, _, _, hub) = hub_on(temp_store("xrules-milestone-entries"));
        let rule = hub.save(then(json!({ "kind": "trigger", "event": CAM }))).unwrap();
        let act = async || {
            let node = rule.node("p").unwrap().clone();
            let _ = hub.action(&rule, &node, &How { at: 0, test: false, act: true, came: None }, &[]).await;
        };
        let entries = || hub.store.audit_page("User-defined event triggered", 0, 10).0;
        for _ in 0..3 {
            act().await;
        }
        assert_eq!((entries().len(), entries()[0].success), (1, false), "not connected, said once");
        let settings = crate::models::ConnectionSettings { server_url: base, username: "service".into(), password: Some("x".into()), ..Default::default() };
        conn.connect(settings).await.ok().unwrap();
        act().await;
        assert_eq!((entries().len(), entries()[0].success), (2, true));
        assert!(entries()[0].detail.contains("; 2 writes like the one before were not entered since "), "{}", entries()[0].detail);
    }

    #[tokio::test]
    async fn a_write_to_a_device_that_is_known_not_to_be_connected_fails_at_once() {
        let device = crate::xmodbus::tests::stand_in().await;
        let (_, _, _, hub) = hub_on(temp_store("xrules-modbus-not-connected"));
        let level = reads(&hub, device.port, "Level", Register { writable: true, ..Register::default() });
        let id = hub.save(then(json!({ "kind": "point", "point": level.to_string(), "op": "set", "value": 1 }))).unwrap().id;
        let meter = Uuid::parse_str(&to_device(&hub, device.port)).unwrap();
        let modified = hub.connectors.get(meter).unwrap().modified;
        for _ in 0..FAILED_TIMES {
            hub.connectors.said(meter, modified, 1, Some((Miss::Connect, "The device could not be reached")));
        }
        hub.run_now(id, "p").unwrap();
        assert_eq!(rows(&hub, 1).await[0].outcome, "Ran, 1 of 1 failed: Not connected to the device: The device could not be reached");
        assert_eq!(requests(&device), 0);
        hub.connectors.said(meter, modified, 1, None);
        hub.run_now(id, "p").unwrap();
        assert_eq!(rows(&hub, 2).await[1].outcome, "Ran: 1 action ok");
        assert_eq!(requests(&device), 1);
    }

    #[test]
    fn the_row_of_a_run_keeps_so_much_of_the_picked_values_and_no_more() {
        let picks: Vec<Picked> = (0..8).map(|i| (format!("v{i}"), Some("x".repeat(200)))).collect();
        let lines = shown(&picks);
        assert_eq!((lines.len(), lines.iter().map(|l| l.chars().count()).sum::<usize>()), (7, SHOWN_IN_ALL), "{lines:?}");
        assert_eq!(lines[0], format!("v0 = {}…", "x".repeat(59)));
    }

    #[tokio::test]
    async fn the_row_of_a_run_says_what_started_it_with_ids_and_words_cut() {
        let (_, _, points, hub) = hub_on(temp_store("xrules-cause"));
        let point = points.add("Cars".into(), String::new(), 0.0).unwrap().id;
        // The time is that of what started it, whatever that is.
        let cause = |row: &LogRow| {
            let mut cause = row.detail["cause"].clone();
            assert!(cause.as_object_mut().unwrap().remove("at").is_some_and(|at| at.is_i64()), "{row:?}");
            cause
        };

        let event = hub.save(counting(point, motion(), None)).unwrap().id;
        hub.take(&ev("e1"), &HashMap::new());
        assert_eq!(cause(&rows(&hub, 1).await[0]), json!({ "kind": "event", "id": "e1", "event": MOTION, "sourceKind": "cameras", "source": CAM }));
        hub.test(event, "a", true).unwrap();
        assert_eq!(cause(&rows(&hub, 2).await[1]), json!({ "kind": "test" }));
        hub.run_now(event, "p").unwrap();
        assert_eq!(cause(&rows(&hub, 3).await[2]), json!({ "kind": "test" }));
        let mut long = ev("e2");
        long.source = format!("cameras/{}", "x".repeat(300));
        hub.take(&long, &HashMap::new());
        assert_eq!(cause(&rows(&hub, 4).await[3])["source"], json!(format!("{}…", "x".repeat(CAUSE_AT_MOST))));
        hub.remove(event).unwrap();

        let timed = hub.save(counting(point, json!({ "kind": "time", "at": "06:00" }), None)).unwrap().id;
        let none = HashMap::new();
        hub.tick(Moment { at: 360 * 60 * 1000, weekday: 1, minute: 360, points: &none, picks: &[], event: 0 });
        assert_eq!(cause(&rows(&hub, 5).await[4]), json!({ "kind": "time" }));
        hub.remove(timed).unwrap();

        let pressed = hub.save(counting(point, json!({ "kind": "button", "label": "Try" }), None)).unwrap().id;
        hub.press(pressed, "a").unwrap();
        assert_eq!(cause(&rows(&hub, 6).await[5]), json!({ "kind": "button", "source": "Try" }));
        hub.remove(pressed).unwrap();

        let called = hub.save(counting(point, json!({ "kind": "hook" }), None)).unwrap();
        let Kind::Hook(hook) = &called.nodes[0].kind else { panic!() };
        let mut feed = hub.feed().unwrap();
        let at = hub.hook(&hook.key).unwrap();
        hub.arrived(&at, &xhttp::Arrived::default());
        let seen = feed.events.try_recv().unwrap();
        assert!(!seen.id.is_empty());
        assert_eq!(cause(&rows(&hub, 7).await[6]), json!({ "kind": "hook", "id": seen.id, "source": "Door" }));
    }

    #[tokio::test]
    async fn a_time_node_is_followed_when_its_minute_comes() {
        let (_, _, points, hub) = hub_on(temp_store("xrules-time"));
        let point = points.add("Cars".into(), String::new(), 0.0).unwrap().id;
        hub.save(counting(point, json!({ "kind": "time", "at": "06:00" }), None)).unwrap();
        let none = HashMap::new();
        let at = |minute: u16, second: i64| Moment { at: (i64::from(minute) * 60 + second) * 1000, weekday: 1, minute, points: &none, picks: &[], event: 0 };
        hub.tick(at(359, 50));
        hub.tick(at(360, 0));
        hub.tick(at(360, 30));
        rows(&hub, 1).await;
        assert_eq!((rows(&hub, 1).await.len(), points.get(point).unwrap().value), (1, 1.0));
    }

    #[tokio::test]
    async fn a_test_acts_only_when_asked_also_after_a_wait_and_one_action_runs_by_itself() {
        let (_, _, points, hub) = hub_on(temp_store("xrules-test"));
        let point = points.add("Cars".into(), String::new(), 0.0).unwrap().id;
        let id = hub.save(counting(point, motion(), None)).unwrap().id;
        assert_eq!((hub.test(id, "p", true), hub.run_now(id, "a"), hub.test(Uuid::new_v4(), "a", true)), (Err(Refused::Gone), Err(Refused::Gone), Err(Refused::Gone)));
        hub.test(id, "a", false).unwrap();
        let log = rows(&hub, 1).await;
        assert_eq!((log[0].test, log[0].outcome.as_str(), points.get(point).unwrap().value), (true, TEST_ONLY, 0.0));
        hub.test(id, "a", true).unwrap();
        rows(&hub, 2).await;
        hub.run_now(id, "p").unwrap();
        let log = rows(&hub, 3).await;
        assert_eq!((log[2].test, log[2].outcome.as_str(), points.get(point).unwrap().value), (true, "Ran: 1 action ok", 2.0));
        // Without acting nothing is put into a "Wait": the row says where it would wait.
        let mut off = counting(point, motion(), Some(json!({ "kind": "wait", "for": 5 })));
        off.enabled = false;
        let waits = hub.save(off).unwrap().id;
        hub.test(waits, "a", false).unwrap();
        let none = HashMap::new();
        hub.tick(Moment { at: Utc::now().timestamp_millis() + 6000, weekday: 1, minute: 0, points: &none, picks: &[], event: 0 });
        let log = rows(&hub, 4).await;
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!((rows(&hub, 4).await.len(), log[3].outcome.as_str(), log[3].test, points.get(point).unwrap().value), (4, "Would wait at “Wait 5 s”", true, 2.0));
    }

    #[tokio::test]
    async fn events_before_it_is_quiet_leave_nothing_behind_and_the_last_runs_once() {
        let (_, _, points, hub) = hub_on(temp_store("xrules-quiet"));
        let point = points.add("Cars".into(), String::new(), 0.0).unwrap().id;
        let id = hub.save(counting(point, motion(), Some(json!({ "kind": "quiet", "for": 5 })))).unwrap().id;
        for _ in 0..200 {
            hub.take(&ev(CAM), &HashMap::new());
        }
        assert_eq!(hub.held()[&id].waiting.len(), 1);
        let none = HashMap::new();
        hub.tick(moment(Utc::now().timestamp_millis() + 6000, &none));
        assert_eq!(rows(&hub, 1).await[0].outcome, "Ran: 1 action ok");
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!((rows(&hub, 1).await.len(), points.get(point).unwrap().value, hub.held()[&id].waiting.len()), (1, 1.0, 0));
    }

    /// A moment `ms` since 1970, for what is told the time.
    fn moment(ms: i64, points: &HashMap<Uuid, Now>) -> Moment<'_> {
        Moment { at: ms, weekday: 1, minute: 0, points, picks: &[], event: 0 }
    }

    #[tokio::test]
    async fn a_test_of_a_rule_that_is_off_never_starts_its_time_nodes() {
        let (_, _, points, hub) = hub_on(temp_store("xrules-off"));
        let point = points.add("Cars".into(), String::new(), 0.0).unwrap().id;
        let mut rule = counting(point, json!({ "kind": "time", "every": 1 }), Some(json!({ "kind": "wait", "for": 5 })));
        rule.enabled = false;
        let id = hub.save(rule).unwrap().id;
        hub.test(id, "a", false).unwrap();
        hub.test(id, "a", true).unwrap();
        let none = HashMap::new();
        let from = Utc::now().timestamp_millis();
        // Across striking minutes and far beyond the wait.
        for step in 1..=30 {
            hub.tick(moment(from + step * 10_000, &none));
        }
        rows(&hub, 3).await;
        tokio::time::sleep(Duration::from_millis(200)).await;
        let log = rows(&hub, 3).await;
        assert_eq!((log.len(), log.iter().all(|r| r.test), points.get(point).unwrap().value), (3, true, 1.0), "{log:?}");
    }

    #[tokio::test]
    async fn how_a_wait_was_started_stays_with_that_wait() {
        let (_, _, points, hub) = hub_on(temp_store("xrules-how"));
        let point = points.add("Cars".into(), String::new(), 0.0).unwrap().id;
        let id = hub.save(counting(point, motion(), Some(json!({ "kind": "wait", "for": 5 })))).unwrap().id;
        let none = HashMap::new();
        let now = Utc::now().timestamp_millis();
        {
            let mut held = hub.held();
            let live = held.get_mut(&id).unwrap();
            let rule = live.rule.clone();
            // The one that is over first is put in last (a clock that was set back).
            for (at, test) in [(now + 3000, false), (now, true)] {
                let run = live.memory.pretend(&rule, "a", moment(at, &none)).unwrap();
                live.settle(run, How { at, test, act: true, came: None }, at);
            }
        }
        hub.tick(moment(now + 6000, &none));
        assert!(rows(&hub, 1).await[0].test);
        hub.tick(moment(now + 9000, &none));
        assert!(!rows(&hub, 2).await[1].test);
    }

    #[tokio::test]
    async fn a_test_without_acting_changes_nothing_the_rule_remembers() {
        let (_, _, points, hub) = hub_on(temp_store("xrules-dry"));
        let point = points.add("Cars".into(), String::new(), 0.0).unwrap().id;
        let id = hub.save(counting(point, motion(), Some(json!({ "kind": "once", "in": 86400 })))).unwrap().id;
        hub.test(id, "a", false).unwrap();
        rows(&hub, 1).await;
        hub.take(&ev("1"), &HashMap::new());
        let log = rows(&hub, 2).await;
        assert_eq!((log[0].outcome.as_str(), log[1].outcome.as_str(), points.get(point).unwrap().value), (TEST_ONLY, "Ran: 1 action ok", 1.0));
    }

    #[tokio::test]
    async fn a_rule_says_that_it_stopped_once_in_ten_seconds_and_then_how_often_it_did() {
        let (_, _, points, hub) = hub_on(temp_store("xrules-quiet"));
        let point = points.add("Cars".into(), String::new(), 0.0).unwrap().id;
        let id = hub.save(counting(point, motion(), Some(json!({ "kind": "once", "in": 3600 })))).unwrap().id;
        for n in 0..5 {
            hub.take(&ev(&n.to_string()), &HashMap::new());
        }
        rows(&hub, 2).await;
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!(rows(&hub, 2).await.len(), 2, "the run and one row for the four that stopped");
        // A test by hand always writes one.
        hub.test(id, "a", true).unwrap();
        assert_eq!(rows(&hub, 3).await[2].outcome, "Stopped at \"Once in 3600 s\"");
        // The quiet time is over.
        hub.held().get_mut(&id).unwrap().quiet.get_mut("n").unwrap().0 -= STOPPED_EVERY_MS;
        hub.take(&ev("later"), &HashMap::new());
        assert_eq!(rows(&hub, 4).await[3].outcome, "Stopped at \"Once in 3600 s\" (and 3 more like it)");
    }

    #[tokio::test]
    async fn saving_a_rule_within_the_minute_of_a_time_node_does_not_fire_it() {
        let (_, _, points, hub) = hub_on(temp_store("xrules-again"));
        let point = points.add("Cars".into(), String::new(), 0.0).unwrap().id;
        let saved = hub.save(counting(point, json!({ "kind": "time", "every": 1 }), None)).unwrap();
        let none = HashMap::new();
        let at = saved.modified.timestamp_millis();
        hub.tick(moment(at, &none));
        hub.tick(moment(at + 60_000, &none));
        rows(&hub, 1).await;
        hub.save(saved).unwrap();
        hub.tick(moment(at + 60_000, &none));
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!((rows(&hub, 1).await.len(), points.get(point).unwrap().value), (1, 1.0));
    }

    #[tokio::test]
    async fn a_test_by_hand_is_neither_counted_nor_stopped_by_the_limit_of_a_minute() {
        let (_, _, points, hub) = hub_on(temp_store("xrules-uncounted"));
        let point = points.add("Cars".into(), String::new(), 0.0).unwrap().id;
        let id = hub.save(counting(point, motion(), None)).unwrap().id;
        for n in 0..ACTS_AT_MOST {
            hub.test(id, "a", true).unwrap();
            rows(&hub, n + 1).await;
        }
        // The tests did not count: the events have their sixty, and then one is one too many.
        for n in 0..=ACTS_AT_MOST {
            hub.take(&ev(&n.to_string()), &HashMap::new());
            rows(&hub, ACTS_AT_MOST + n + 1).await;
        }
        hub.test(id, "a", true).unwrap();
        let log = rows(&hub, 2 * ACTS_AT_MOST + 2).await;
        assert_eq!((log[2 * ACTS_AT_MOST - 1].outcome.as_str(), log[2 * ACTS_AT_MOST].outcome.as_str()), ("Ran: 1 action ok", "Paused for a minute: more than 60 runs in a minute"));
        assert_eq!((log[2 * ACTS_AT_MOST + 1].outcome.as_str(), points.get(point).unwrap().value), ("Ran: 1 action ok", (2 * ACTS_AT_MOST + 1) as f64));
    }

    /// Every place for a run taken: nothing is carried out until it is let go.
    async fn all_places(hub: &XRules) -> tokio::sync::OwnedSemaphorePermit {
        hub.running.clone().acquire_many_owned(RUNS_AT_ONCE as u32).await.unwrap()
    }

    #[tokio::test]
    async fn runs_of_a_rule_wait_for_a_place_and_are_carried_out_in_the_order_they_came() {
        let (_, _, points, hub) = hub_on(temp_store("xrules-order"));
        let point = points.add("Cars".into(), String::new(), 0.0).unwrap().id;
        hub.save(counting(point, motion(), None)).unwrap();
        let held = all_places(&hub).await;
        for n in 0..5 {
            hub.take(&ev(&n.to_string()), &HashMap::new());
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
        hub.flush();
        assert!(hub.store.rule_log(None, None, 200).is_empty(), "none is lost, none is carried out");
        drop(held);
        let log = rows(&hub, 5).await;
        let came: Vec<&str> = log.iter().filter_map(|r| r.detail["cause"]["id"].as_str()).collect();
        assert_eq!((came, points.get(point).unwrap().value), (vec!["0", "1", "2", "3", "4"], 5.0));
        // The task of the rule ends with its queue.
        until("no queue is left", || hub.runs().is_empty()).await;
    }

    #[tokio::test]
    async fn so_many_runs_of_a_rule_wait_and_none_for_longer_than_a_minute() {
        let (_, _, points, hub) = hub_on(temp_store("xrules-full"));
        let point = points.add("Cars".into(), String::new(), 0.0).unwrap().id;
        let id = hub.save(counting(point, motion(), None)).unwrap().id;
        let held = all_places(&hub).await;
        for _ in 0..=RUNS_WAITING_AT_MOST {
            hub.run_now(id, "p").unwrap();
        }
        assert_eq!(rows(&hub, 1).await[0].outcome, "Not carried out: 64 runs of this rule wait already");
        hub.runs().get_mut(&id).unwrap()[0].latest = Instant::now();
        tokio::time::sleep(Duration::from_millis(5)).await;
        drop(held);
        let log = rows(&hub, RUNS_WAITING_AT_MOST + 1).await;
        assert_eq!((log[1].outcome.as_str(), log[2].outcome.as_str()), ("Not carried out: it waited longer than 60 s", "Ran: 1 action ok"));
        assert_eq!(points.get(point).unwrap().value, (RUNS_WAITING_AT_MOST - 1) as f64);
    }

    #[tokio::test]
    async fn one_event_heard_by_two_nodes_fills_one_input() {
        let (_, _, points, hub) = hub_on(temp_store("xrules-twice"));
        let point = points.add("Cars".into(), String::new(), 0.0).unwrap().id;
        let mut rule = counting(point, motion(), Some(json!({ "kind": "all", "within": 3600 })));
        let mut second = rule.nodes[0].clone();
        second.id = "b".into();
        rule.nodes.push(second);
        rule.wires.push(Wire { from: "b".into(), to: "n".into(), slot: 1 });
        hub.save(rule).unwrap();
        hub.take(&ev("1"), &HashMap::new());
        assert!(hub.runs().is_empty(), "one motion is not two");
        hub.take(&ev("2"), &HashMap::new());
        rows(&hub, 1).await;
        assert_eq!(points.get(point).unwrap().value, 1.0);
    }

    #[tokio::test]
    async fn a_start_within_the_minute_a_time_node_struck_does_not_strike_it_again() {
        let store = temp_store("xrules-struck");
        let (_, _, points, hub) = hub_on(store.clone());
        let point = points.add("Cars".into(), String::new(), 0.0).unwrap().id;
        hub.save(counting(point, json!({ "kind": "time", "every": 1 }), None)).unwrap();
        let none = HashMap::new();
        let next = Utc::now().timestamp_millis() + 60_000;
        hub.tick(moment(next, &none));
        assert_eq!(store.setting(STRUCK), Some(next.div_euclid(60_000).to_string()));
        let now = Utc::now().timestamp_millis();
        store.set_setting(STRUCK, &now.div_euclid(60_000).to_string());
        let (_, _, _, again) = hub_on(store.clone());
        again.tick(moment(now, &none));
        assert!(again.runs().is_empty());
        again.tick(moment(now + 60_000, &none));
        assert_eq!(again.runs().len(), 1);
    }

    #[tokio::test]
    async fn started_again_it_connects_a_broker_it_was_connected_to_before() {
        let stand = broker_stand_in().await;
        let (_, _, _, hub) = hub_on(temp_store("xrules-relink"));
        let broker = to_broker(&hub, stand.port);
        // As a task that died left it: the way to a connection that is no more.
        hub.links().insert(Uuid::parse_str(&broker).unwrap(), mpsc::channel(1).0);
        tokio::spawn(hub.clone().run());
        until("connected", || state_of(&hub, &broker) == Some(true)).await;
    }

    #[tokio::test]
    async fn a_run_in_flight_ends_when_its_rule_is_switched_off_changed_or_deleted() {
        let (_, _, points, hub) = hub_on(temp_store("xrules-flight"));
        let point = points.add("Cars".into(), String::new(), 0.0).unwrap().id;
        for (n, said) in [OFF_MEANWHILE, CHANGED_MEANWHILE, CHANGED_MEANWHILE].into_iter().enumerate() {
            let mut rule = hub.save(counting(point, motion(), None)).unwrap();
            hub.take(&ev(&n.to_string()), &HashMap::new());
            // The run is a task of its own, which has not begun yet.
            match n {
                0 => {
                    rule.enabled = false;
                    hub.save(rule.clone()).unwrap();
                }
                1 => {
                    rule.name = "Gate".into();
                    hub.save(rule.clone()).unwrap();
                }
                _ => hub.remove(rule.id).unwrap(),
            }
            let log = rows(&hub, n + 1).await;
            assert_eq!(log[n].outcome, format!("Ran, 1 of 1 failed: {said}"));
            if n < 2 {
                hub.remove(rule.id).unwrap();
            }
        }
        assert_eq!(points.get(point).unwrap().value, 0.0);
        // What was asked for by hand is carried out all the same.
        let id = hub.save(counting(point, motion(), None)).unwrap().id;
        hub.test(id, "a", true).unwrap();
        hub.remove(id).unwrap();
        assert_eq!(rows(&hub, 4).await[3].outcome, "Ran: 1 action ok");
    }

    #[test]
    fn rules_that_would_trigger_each_other_are_not_saved_switched_on() {
        let (_, _, _, hub) = hub_on(temp_store("xrules-loop"));
        let ude = |n: u8| format!("aaaaaaaa-0000-4000-8000-{n:012}");
        let raising = |name: &str, from: u8, to: u8| {
            let node = |body: Value| serde_json::from_value::<Node>(body).unwrap();
            let nodes = vec![node(json!({ "id": "a", "x": 0, "y": 0, "kind": "event", "event": ude(from) })), node(json!({ "id": "t", "x": 0, "y": 0, "kind": "trigger", "event": ude(to) }))];
            Rule { id: Uuid::new_v4(), name: name.into(), enabled: true, modified: DateTime::default(), nodes, wires: vec![Wire { from: "a".into(), to: "t".into(), slot: 0 }] }
        };
        hub.save(raising("First", 1, 2)).unwrap();
        hub.save(raising("Second", 2, 3)).unwrap();
        let said = Err(Refused::Invalid("This rule and the rule “First” would trigger each other without end.".into()));
        let mut third = raising("Third", 3, 1);
        assert_eq!(hub.save(third.clone()), said);
        // Off it is kept, and then not switched on.
        third.enabled = false;
        let mut third = hub.save(third).unwrap();
        third.enabled = true;
        assert_eq!(hub.save(third), said);
    }

    #[test]
    fn an_entry_that_is_not_complete_is_carried_over_tidied_and_off() {
        let store = temp_store("xrules-carry-off");
        let when = When { group: "DevicePredefined".into(), event: MOTION.into(), sources: vec![] };
        let who = Who { users: vec!["s-1-2".into()], groups: vec![] };
        let mut entry = WallEntry { name: "Old".into(), when, who, show: Show { kind: "view".into(), id: CAM.into(), ..Default::default() }, ..Default::default() };
        store.try_save_wall(&mut entry).unwrap();
        let (_, _, _, hub) = hub_on(store);
        let rule = hub.get(entry.id).unwrap();
        assert!(!rule.enabled);
        assert!(matches!(&rule.nodes[1].kind, Kind::Wall { who, .. } if who.users == ["S-1-2"]), "{rule:?}");
    }

    #[test]
    fn an_entry_whose_rule_was_kept_already_is_only_removed() {
        let store = temp_store("xrules-carry-again");
        let mut entry = WallEntry { name: "Door".into(), ..Default::default() };
        store.try_save_wall(&mut entry).unwrap();
        // The start before this one kept the rule and ended before the entry was gone.
        let mut kept = counting(Uuid::new_v4(), motion(), None);
        kept.id = entry.id;
        store.try_save_xrule(&kept).unwrap();
        let (_, _, _, hub) = hub_on(store.clone());
        assert!(store.walls().is_empty());
        assert_eq!(hub.list(), [kept]);
    }

    #[test]
    fn the_feed_is_for_thirty_two_pages_and_passes_fifty_events_a_second_on() {
        let (_, _, _, hub) = hub_on(temp_store("xrules-feed"));
        let mut feeds: Vec<Feed> = (0..FEEDS_AT_MOST).map(|_| hub.feed().unwrap()).collect();
        assert!(hub.feed().is_none());
        feeds.pop();
        let mut feed = hub.feed().unwrap();
        hub.passed.lock().unwrap().0 = Instant::now();
        for n in 0..60 {
            hub.pass_on(&ev(&n.to_string()));
        }
        let came: Vec<u64> = std::iter::from_fn(|| feed.events.try_recv().ok()).map(|s| s.left_out).collect();
        assert_eq!(came, [0; FEED_A_SECOND as usize]);
        std::thread::sleep(Duration::from_millis(1050));
        hub.pass_on(&ev("after"));
        assert_eq!(feed.events.try_recv().unwrap().left_out, 10);
    }

    /// A management server of which the calls that begin with one of `slow` take far too long, each
    /// for itself. Answers its address and the calls it got.
    async fn slow_milestone(slow: &'static [&'static str]) -> (String, Arc<Mutex<Vec<String>>>) {
        let calls = Arc::new(Mutex::new(Vec::new()));
        let asked = calls.clone();
        let app = axum::Router::new().fallback(move |method: axum::http::Method, uri: axum::http::Uri| {
            let asked = asked.clone();
            async move {
                let call = format!("{method} {}", uri.path());
                asked.lock().unwrap().push(call.clone());
                if slow.iter().any(|s| call.starts_with(s)) {
                    tokio::time::sleep(Duration::from_secs(20)).await;
                }
                if call.ends_with("/API/IDP/connect/token") {
                    "{\"access_token\":\"slow-token-1\",\"expires_in\":3600}"
                } else if call.ends_with("/sites") {
                    "{\"array\":[{\"name\":\"stand-in\",\"version\":\"26.2\"}]}"
                } else {
                    "{}"
                }
            }
        });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await });
        (base, calls)
    }

    /// What an action of this kind says against such a server, and the calls that were made.
    async fn said_against(slow: &'static [&'static str], action: Value) -> (Result<String, String>, Vec<String>) {
        let (base, calls) = slow_milestone(slow).await;
        let (conn, _, _, hub) = hub_on(temp_store("xrules-slow"));
        let settings = crate::models::ConnectionSettings { server_url: base, username: "service".into(), password: Some("x".into()), ..Default::default() };
        conn.connect(settings).await.ok().unwrap();
        let mut body = action;
        (body["id"], body["x"], body["y"]) = (json!("m"), json!(0), json!(0));
        let node: Node = serde_json::from_value(body).unwrap();
        let rule = counting(Uuid::new_v4(), motion(), None);
        let said = hub.action(&rule, &node, &How { at: 0, test: false, act: true, came: None }, &[]).await;
        let calls = calls.lock().unwrap().clone();
        (said, calls)
    }

    #[tokio::test]
    async fn an_action_says_that_nothing_was_sent_only_when_nothing_was() {
        let trigger = || json!({ "kind": "trigger", "event": CAM });
        // A name that does not come takes nothing from the time of the write.
        let (said, calls) = said_against(&["GET /api/rest/v1/userDefinedEvents/"], trigger()).await;
        assert_eq!(said, Ok("Triggered".into()), "{calls:?}");
        let (said, _) = said_against(&["POST /api/rest/v1/events"], trigger()).await;
        assert_eq!(said, Err(NOT_IN_TIME.into()));
        let (said, calls) = said_against(&["GET /api/rest/v1/outputs/"], json!({ "kind": "output", "output": CAM, "on": true })).await;
        assert_eq!(said, Err(NOTHING_SENT.into()));
        assert!(!calls.iter().any(|c| c.starts_with("POST /api/rest/v1/outputs")), "{calls:?}");
    }

    /// A data point that reads `register` of the stand-in device at `port`.
    fn reads(hub: &XRules, port: u16, name: &str, register: Register) -> Uuid {
        let meter = Uuid::parse_str(&to_device(hub, port)).unwrap();
        let made = {
            let _editing = hub.store.editing();
            hub.points.add_read_points(meter, vec![(name.into(), String::new(), Takes::modbus(register))]).unwrap().remove(0).id
        };
        hub.points_changed();
        made
    }

    /// A holding register, read every second.
    fn often(address: u32) -> Register {
        Register { address, every: 1, ..Register::default() }
    }

    /// A rule whose node "a" waits for the data point `read` and sets `point` from its value.
    fn reading_rule(point: Uuid, read: Uuid) -> Rule {
        let mut rule = counting(point, json!({ "kind": "changed", "point": read.to_string() }), None);
        rule.nodes[1] = serde_json::from_value(json!({ "id": "p", "x": 0, "y": 0, "kind": "point", "point": point.to_string(), "op": "set", "from": "value" })).unwrap();
        rule
    }

    /// The connector to the stand-in device at `port`, made when there is none: its id as a node names it.
    fn to_device(hub: &XRules, port: u16) -> String {
        let name = format!("Meter {port}");
        if let Some(found) = hub.connectors.list().into_iter().find(|c| c.name == name) {
            return found.id.to_string();
        }
        let _editing = hub.store.editing();
        hub.connectors.add(name, true, crate::connectors::Kind::Modbus { host: "127.0.0.1".into(), port: port.into() }).unwrap().id.to_string()
    }

    /// Changes a connector as the route does.
    fn change(hub: &XRules, id: &str, enabled: bool, port: Option<u16>) {
        let id = Uuid::parse_str(id).unwrap();
        let mut c = hub.connectors.get(id).unwrap();
        if let Some(to) = port {
            c.kind = crate::connectors::Kind::Modbus { host: "127.0.0.1".into(), port: to.into() };
        }
        let _editing = hub.store.editing();
        hub.connectors.edit(id, c.name, enabled, c.kind).unwrap();
        hub.connector_changed(id, false);
    }

    fn requests(device: &crate::xmodbus::tests::Device) -> usize {
        device.got.lock().unwrap().len()
    }

    /// Waits until the device was asked `more` times again.
    async fn asked_again(device: &crate::xmodbus::tests::Device, more: usize) {
        let want = requests(device) + more;
        for _ in 0..500 {
            if requests(device) >= want {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("the device is not read");
    }

    #[tokio::test]
    async fn a_value_of_a_device_is_read_without_a_rule_and_its_change_starts_one_once_and_the_first_reading_none() {
        let device = crate::xmodbus::tests::stand_in().await;
        device.registers.lock().unwrap().insert(0, 215);
        let (_, _, points, hub) = hub_on(temp_store("xrules-modbus"));
        let point = points.add("Level".into(), String::new(), 0.0).unwrap().id;
        tokio::spawn(hub.clone().run());
        let meter = reads(&hub, device.port, "Power", Register { factor: 0.1, ..often(0) });
        // Saved before anything is read: the first reading starts nothing.
        hub.save(reading_rule(point, meter)).unwrap();
        until("read", || points.values().get(&meter) == Some(&Now::Number(21.5))).await;
        asked_again(&device, 3).await;
        hub.flush();
        assert!(hub.store.rule_log(None, None, 10).is_empty(), "neither the first reading nor the same again");
        device.registers.lock().unwrap().insert(0, 217);
        let log = rows(&hub, 1).await;
        assert_eq!((log[0].outcome.as_str(), &log[0].detail["values"]), ("Ran: 1 action ok", &json!(["value = 21.7"])));
        assert_eq!((&log[0].detail["cause"]["kind"], &log[0].detail["cause"]["source"]), (&json!("point"), &json!(format!("Meter {} / Power", device.port))));
        assert_eq!(points.values().get(&point), Some(&Now::Number(21.7)));
        asked_again(&device, 3).await;
        assert_eq!(rows(&hub, 1).await.len(), 1);
    }

    const NOBODY: &str = "<m><VideoAnalytics><Frame/></VideoAnalytics></m>";
    const SOMEBODY: &str = "<m><VideoAnalytics><Frame><Object ObjectId=\"1\"><Appearance><Class><Type>Human</Type></Class></Appearance></Object></Frame></VideoAnalytics></m>";

    /// A hub at the stand-in of a recording server whose metadata device sends live, at first a packet with nothing in it.
    async fn following() -> (crate::live::tests::Bench, Arc<Points>, Arc<XRules>) {
        let b = crate::live::tests::bench(crate::live::Limits::default()).await;
        b.fake.set(|s| s.live_metadata = Some(NOBODY.into()));
        let wall = Wall::new(b.store.clone(), b.live.conn.clone());
        let points = Points::new(b.store.clone());
        let connectors = Connectors::new(b.store.clone(), points.clone());
        let hub = XRules::new(b.store.clone(), b.live.conn.clone(), b.recorders.clone(), wall, points.clone(), connectors, b.live.clone());
        tokio::spawn(hub.clone().run());
        (b, points, hub)
    }

    /// A rule whose node "a" starts when a human is seen, and counts one.
    fn watching_rule(point: Uuid, device: &str) -> Rule {
        counting(point, json!({ "kind": "metadata", "device": device, "where": [{ "path": "Appearance/Class/Type", "is": "is", "value": "Human" }], "picks": [{ "name": "class", "path": "Appearance/Class/Type" }] }), None)
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_camera_is_recorded_for_a_while_by_a_run_and_activity_says_so() {
        let (b, _, hub) = following().await;
        let rule = counting(Uuid::new_v4(), motion(), None);
        let act = async |body: Value| {
            let mut body = body;
            (body["id"], body["x"], body["y"], body["kind"], body["camera"]) = (json!("m"), json!(0), json!(0), json!("record"), json!(crate::live::tests::CAMERA));
            hub.action(&rule, &serde_json::from_value(body).unwrap(), &How { at: 0, test: false, act: true, came: None }, &[]).await
        };
        assert_eq!(act(json!({ "on": true, "for": 60 })).await, Ok("Recording for 60 s".into()));
        assert!(b.fake.get(|s| s.manual));
        assert_eq!(act(json!({ "on": false })).await, Ok("Recording stopped".into()));
        assert!(!b.fake.get(|s| s.manual));
        assert_eq!(act(json!({ "on": true })).await, Ok("Recording started".into()));
        assert_eq!(act(json!({ "on": true, "for": 60 })).await, Ok(BY_HAND.into()));
        let said: Vec<String> = b.store.audit_page("Recording ", 0, 10).0.into_iter().rev().map(|a| format!("{}: {}", a.action, a.detail)).collect();
        assert_eq!(said, ["Recording started: Front door, for 60 s", "Recording stopped: Front door", "Recording started: Front door"]);
        assert_eq!(own_end(&json!({ "manualRecordingTimeoutEnabled": true, "manualRecordingTimeoutMinutes": 5 })), Some(300));
        assert_eq!(own_end(&json!({ "manualRecordingTimeoutEnabled": false, "manualRecordingTimeoutMinutes": 5 })), None);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_rule_starts_when_the_metadata_of_a_device_matches_and_carries_the_value_it_picks() {
        let (b, points, hub) = following().await;
        let point = points.add("Seen".into(), String::new(), 0.0).unwrap().id;
        let id = hub.save(watching_rule(point, crate::live::tests::METADATA)).unwrap().id;
        says(&hub, id, "Following").await;
        hub.flush();
        assert!(hub.store.rule_log(None, None, 10).is_empty(), "nothing is seen yet");
        b.fake.set(|s| s.live_metadata = Some(SOMEBODY.into()));
        let log = rows(&hub, 1).await;
        assert_eq!((log[0].outcome.as_str(), &log[0].detail["values"]), ("Ran: 1 action ok", &json!(["class = Human"])));
        assert_eq!((&log[0].detail["cause"]["kind"], &log[0].detail["cause"]["source"]), (&json!("metadata"), &json!("Door")));
        // The same person still there is no new beginning.
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!(rows(&hub, 1).await.len(), 1);
        assert_eq!(points.values().get(&point), Some(&Now::Number(1.0)));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_rules_of_one_device_share_one_connection_which_ends_with_the_last_of_them() {
        let (b, points, hub) = following().await;
        let point = points.add("Seen".into(), String::new(), 0.0).unwrap().id;
        let one = hub.save(watching_rule(point, crate::live::tests::METADATA)).unwrap();
        says(&hub, one.id, "Following").await;
        let two = hub.save(watching_rule(point, crate::live::tests::METADATA)).unwrap();
        says(&hub, two.id, "Following").await;
        b.fake.set(|s| s.live_metadata = Some(SOMEBODY.into()));
        rows(&hub, 2).await;
        let connections = || b.fake.get(|s| s.connects.iter().filter(|c| c.contains(crate::live::tests::METADATA)).count());
        assert_eq!((connections(), b.fake.get(|s| s.followed)), (1, 1));
        let mut off = one.clone();
        off.enabled = false;
        hub.save(off).unwrap();
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!((connections(), b.fake.get(|s| s.followed)), (1, 1), "the other one still watches");
        hub.remove(two.id).unwrap();
        b.fake.until("the connection ends", |s| s.followed == 0).await;
        assert_eq!(connections(), 1);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_metadata_connection_that_breaks_is_said_on_the_node_and_taken_up_again() {
        let (b, points, hub) = following().await;
        let point = points.add("Seen".into(), String::new(), 0.0).unwrap().id;
        b.fake.set(|s| s.cut_metadata = true);
        let id = hub.save(watching_rule(point, crate::live::tests::METADATA)).unwrap().id;
        for _ in 0..500 {
            if hub.status(id).unwrap().actions.get("a").is_some_and(|last| !last.ok) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let last = hub.status(id).unwrap().actions["a"].clone();
        assert!(!last.ok && !last.said.is_empty(), "{last:?}");
        b.fake.set(|s| s.cut_metadata = false);
        says(&hub, id, "Following").await;
        assert!(hub.status(id).unwrap().actions["a"].ok);
    }

    #[tokio::test]
    async fn rules_that_are_on_follow_so_many_metadata_devices_and_no_more() {
        let (_, _, points, hub) = hub_on(temp_store("xrules-metadata-most"));
        let point = points.add("Seen".into(), String::new(), 0.0).unwrap().id;
        let device = |n: usize| format!("00000000-0000-0000-0000-{n:012}");
        for n in 0..FOLLOWED_AT_MOST {
            hub.save(watching_rule(point, &device(n))).unwrap();
        }
        assert_eq!(hub.save(watching_rule(point, &device(FOLLOWED_AT_MOST))), Err(Refused::Invalid("Rules that are on follow at most 32 different metadata devices. Switch a rule that follows others off.".into())));
        // One more rule of a device that is followed already is no more device.
        assert!(hub.save(watching_rule(point, &device(0))).is_ok());
    }

    #[tokio::test]
    async fn a_device_that_says_no_three_times_makes_the_value_old_and_it_comes_back() {
        use crate::xmodbus::tests::Mood;
        let device = crate::xmodbus::tests::stand_in().await;
        device.registers.lock().unwrap().insert(0, 50);
        let (_, _, points, hub) = hub_on(temp_store("xrules-modbus-fail"));
        let count = |name: &str| points.add(name.into(), String::new(), 0.0).unwrap().id;
        let (lost, back, level) = (count("Lost"), count("Back"), count("Level"));
        tokio::spawn(hub.clone().run());
        let meter = reads(&hub, device.port, "Power", often(0));
        until("read", || points.values().contains_key(&meter)).await;
        hub.save(counting(lost, json!({ "kind": "changed", "point": meter.to_string(), "on": "lost" }), None)).unwrap();
        hub.save(counting(back, json!({ "kind": "changed", "point": meter.to_string(), "on": "back" }), None)).unwrap();
        hub.save(reading_rule(level, meter)).unwrap();
        *device.mood.lock().unwrap() = Mood::Refuses;
        until("old", || points.get(meter).is_some_and(|p| p.state == State::Old)).await;
        // The next try is after `FAILING_EVERY`, which is 600 ms here.
        let tried = requests(&device);
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!(requests(&device), tried);
        *device.mood.lock().unwrap() = Mood::Good;
        rows(&hub, 2).await;
        tokio::time::sleep(Duration::from_millis(100)).await;
        // The same value after it is no change.
        assert_eq!((rows(&hub, 2).await.len(), points.values()[&lost].clone(), points.values()[&back].clone()), (2, Now::Number(1.0), Now::Number(1.0)));
        let errors = hub.connectors.errors(Uuid::parse_str(&to_device(&hub, device.port)).unwrap());
        assert_eq!((errors.len(), errors[0].of.as_str(), errors[0].said.as_str()), (1, "Power", "The device says: there is no such address"));
    }

    #[tokio::test]
    async fn one_value_the_device_says_no_to_does_not_make_the_others_old() {
        let device = crate::xmodbus::tests::stand_in().await;
        device.registers.lock().unwrap().insert(10, 0x3F80);
        let (_, _, points, hub) = hub_on(temp_store("xrules-modbus-one"));
        tokio::spawn(hub.clone().run());
        let good = reads(&hub, device.port, "Good", often(0));
        let bad = reads(&hub, device.port, "Bad", Register { value_type: ValueType::Float32, ..often(10) });
        until("read", || points.values().contains_key(&good) && points.values().contains_key(&bad)).await;
        // What a float register holds is no number any more: the device's no to that one.
        device.registers.lock().unwrap().insert(10, 0x7FC0);
        until("old", || points.get(bad).is_some_and(|p| p.state == State::Old)).await;
        asked_again(&device, 4).await;
        assert_eq!(points.get(good).unwrap().state, State::Good);
    }

    #[tokio::test]
    async fn an_action_writes_a_value_of_a_device_which_is_read_back_and_says_why_it_cannot() {
        let device = crate::xmodbus::tests::stand_in().await;
        let (_, _, points, hub) = hub_on(temp_store("xrules-modbus-write"));
        let writable = |name: &str, register: Register| reads(&hub, device.port, name, Register { writable: true, ..register });
        let relay = writable("Relay", Register { table: Table::Coil, ..often(3) });
        let level = writable("Level", Register { factor: 0.1, ..often(7) });
        let total = writable("Total", Register { value_type: ValueType::Uint32, order: crate::xmodbus::Order::Low, ..often(8) });
        let fixed = reads(&hub, device.port, "Fixed", often(20));
        let done = async |point: Uuid, body: Value, picks: &[Picked]| {
            let mut body = body;
            (body["kind"], body["point"]) = (json!("point"), json!(point.to_string()));
            let rule = then(body);
            let node = rule.node("p").unwrap().clone();
            hub.action(&rule, &node, &How { at: 0, test: false, act: true, came: None }, picks).await
        };
        let frame = |n: usize| device.got.lock().unwrap()[n][7..].to_vec();
        assert_eq!(done(relay, json!({ "op": "on" }), &[]).await, Ok("Switched on".into()));
        assert_eq!(done(level, json!({ "op": "set", "value": 21.5 }), &[]).await, Ok("Written: 21.5".into()));
        assert_eq!(done(total, json!({ "op": "set", "value": 65538 }), &[]).await, Ok("Written: 65538".into()));
        assert_eq!((frame(0), frame(1), frame(2)), (vec![5, 0, 3, 0xFF, 0], vec![6, 0, 7, 0, 215], vec![16, 0, 8, 0, 2, 4, 0, 2, 0, 1]));
        // What was written is read from the device, not taken for granted.
        assert_eq!(points.get(level).unwrap().state, State::Waiting);
        assert_eq!(hub.store.audit_page("Modbus written", 0, 10).1, 3);
        // Refused before anything is sent: one that does not fit, one that is only read.
        assert_eq!(done(level, json!({ "op": "set", "value": 7000 }), &[]).await,Err("70000 does not fit uint16".into()));
        let picked = |value: &str| [("x".to_string(), Some(value.to_string()))];
        assert_eq!(done(level, json!({ "op": "set", "from": "x" }), &picked("warm")).await, Err("“x” is not a number".into()));
        assert_eq!(done(level, json!({ "op": "set", "from": "x" }), &picked("7000")).await, Err("“x” does not fit uint16".into()));
        assert_eq!(done(relay, json!({ "op": "set", "from": "x" }), &picked("open")).await, Err("“x” is not on or off".into()));
        let write = |point: Uuid| then(json!({ "kind": "point", "point": point.to_string(), "op": "set", "value": 1 }));
        assert_eq!(hub.save(write(fixed)), Err(Refused::Invalid("The data point of \"Data point\" belongs to a connector and is only read.".into())));
        assert_eq!(done(fixed, json!({ "op": "set", "value": 1 }), &[]).await, Err("This data point belongs to a connector and is only read".into()));
        assert_eq!((requests(&device), hub.store.audit_page("Modbus written", 0, 10).1), (3, 3));
        // A test without its actions writes nothing.
        let id = hub.save(write(level)).unwrap().id;
        hub.test(id, "a", false).unwrap();
        rows(&hub, 1).await;
        assert_eq!(requests(&device), 3);
        // Read back, and then counted on.
        tokio::spawn(hub.clone().run());
        until("read", || points.values().get(&level) == Some(&Now::Number(21.5)) && points.values().contains_key(&relay)).await;
        assert_eq!(done(level, json!({ "op": "up" }), &[]).await, Ok("Written: 22.5".into()));
        until("read back", || points.values().get(&level) == Some(&Now::Number(22.5))).await;
        assert_eq!(done(relay, json!({ "op": "toggle" }), &[]).await, Ok("Switched off".into()));
        until("read back", || points.values().get(&relay) == Some(&Now::Switch(false))).await;
        // A draft without a data point, run by hand.
        let mut draft = then(json!({ "kind": "point", "op": "on" }));
        draft.enabled = false;
        let id = hub.save(draft).unwrap().id;
        hub.run_now(id, "p").unwrap();
        assert_eq!(rows(&hub, 2).await[1].outcome, format!("Ran, 1 of 1 failed: {NOTHING_CHOSEN}"));
    }

    #[tokio::test]
    async fn counting_on_a_register_reckons_from_what_it_holds_and_two_at_once_count_twice() {
        use crate::xmodbus::tests::Mood;
        let device = crate::xmodbus::tests::stand_in().await;
        device.registers.lock().unwrap().insert(0, 5);
        let (_, _, points, hub) = hub_on(temp_store("xrules-modbus-count"));
        let level = reads(&hub, device.port, "Level", Register { writable: true, ..Register::default() });
        // What was read is old news, and the next reading is not yet due.
        points.tell_value(level, Now::Number(1.0));
        let up = async || {
            let rule = then(json!({ "kind": "point", "point": level.to_string(), "op": "up" }));
            let node = rule.node("p").unwrap().clone();
            hub.action(&rule, &node, &How { at: 0, test: false, act: true, came: None }, &[]).await
        };
        let (first, second) = tokio::join!(up(), up());
        let mut said = [first.unwrap(), second.unwrap()];
        said.sort();
        assert_eq!((said, device.registers.lock().unwrap()[&0]), (["Written: 6".to_string(), "Written: 7".to_string()], 7));
        // No reading: nothing is written.
        *device.mood.lock().unwrap() = Mood::Drops;
        let asked = requests(&device);
        assert_eq!(up().await, Err("The connection to the device was lost".into()));
        assert_eq!(requests(&device), asked + 1);
    }

    #[tokio::test]
    async fn a_value_that_alone_gets_no_answer_gets_old_beside_one_that_answers() {
        let device = crate::xmodbus::tests::stand_in().await;
        let (_, _, points, hub) = hub_on(temp_store("xrules-modbus-silent-value"));
        tokio::spawn(hub.clone().run());
        let good = reads(&hub, device.port, "Good", often(0));
        let bad = reads(&hub, device.port, "Bad", often(10));
        until("read", || points.values().contains_key(&good) && points.values().contains_key(&bad)).await;
        *device.dead_address.lock().unwrap() = Some(10);
        until("old", || points.get(bad).is_some_and(|p| p.state == State::Old)).await;
        asked_again(&device, 4).await;
        assert_eq!(points.get(good).unwrap().state, State::Good);
    }

    #[tokio::test]
    async fn a_device_nothing_is_read_from_is_tried_and_its_connector_says_how_it_is() {
        let device = crate::xmodbus::tests::stand_in().await;
        let (_, _, points, hub) = hub_on(temp_store("xrules-modbus-knock"));
        tokio::spawn(hub.clone().run());
        let meter = to_device(&hub, device.port);
        let id = Uuid::parse_str(&meter).unwrap();
        let connected = points.of(id, What::Connected).unwrap();
        hub.connector_changed(id, false);
        until("connected", || points.values().get(&connected) == Some(&Now::Switch(true)) && state_of(&hub, &meter) == Some(true)).await;
        assert_eq!((requests(&device), hub.connectors.errors(id).len()), (0, 0), "nothing is sent");
        // A port nobody listens on any more.
        let gone = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap().local_addr().unwrap().port();
        change(&hub, &meter, true, Some(gone));
        until("not connected", || points.values().get(&connected) == Some(&Now::Switch(false)) && state_of(&hub, &meter) == Some(false)).await;
        let errors = hub.connectors.errors(id);
        assert_eq!((errors.len(), errors[0].doing, errors[0].said.as_str()), (1, Doing::Connect, "The device could not be reached"));
        // Off: neither tried nor said.
        change(&hub, &meter, false, None);
        assert_eq!(state_of(&hub, &meter), None);
    }

    #[tokio::test]
    async fn neighbours_are_read_in_one_request_and_one_by_one_where_the_device_does_not_take_it() {
        let device = crate::xmodbus::tests::stand_in().await;
        device.registers.lock().unwrap().extend([(0, 7), (1, 1), (2, 2), (3, 9), (5, 5)]);
        let (_, _, points, hub) = hub_on(temp_store("xrules-modbus-neighbours"));
        let long = Register { value_type: crate::xmodbus::ValueType::Uint32, ..often(1) };
        let all = [reads(&hub, device.port, "A", often(0)), reads(&hub, device.port, "B", long), reads(&hub, device.port, "C", often(3)), reads(&hub, device.port, "Apart", often(5))];
        let held = |want: [f64; 4]| all.iter().zip(want).all(|(p, v)| points.values().get(p) == Some(&Now::Number(v)));
        tokio::spawn(hub.clone().run());
        until("read", || held([7.0, 65538.0, 9.0, 5.0])).await;
        asked_again(&device, 6).await;
        let asked = || device.got.lock().unwrap().iter().map(|r| crate::xmodbus::tests::reads_of(r)).collect::<Vec<_>>();
        assert!(asked().iter().all(|r| *r == (0..4) || *r == (5..6)), "{:?}", asked());
        // One address is gone: the others are read by themselves and stay good, and nobody says the unit is.
        *device.dead_address.lock().unwrap() = Some(3);
        until("old", || points.get(all[2]).is_some_and(|p| p.state == State::Old)).await;
        device.registers.lock().unwrap().insert(0, 8);
        until("read alone", || points.values().get(&all[0]) == Some(&Now::Number(8.0))).await;
        assert!([all[0], all[1], all[3]].iter().all(|p| points.get(*p).unwrap().state == State::Good));
        assert!(asked().contains(&(0..1)) && asked().contains(&(1..3)));
    }

    #[test]
    fn one_request_takes_what_lies_side_by_side_and_no_more_than_a_frame_holds() {
        let connector = Uuid::new_v4();
        let job = |register: Register| Job { point: Uuid::new_v4(), modified: Utc::now(), register, of: String::new(), connector, connector_modified: Utc::now(), target: xmodbus::Target { host: "192.0.2.1".into(), port: 502 } };
        let span = |first: u32, others: Vec<Register>| span_of(&with_neighbours(vec![job(often(first))], others.into_iter().map(job).collect()));
        assert_eq!(span(5, vec![often(9), often(6), often(4), often(3), often(1)]), (3, 7), "none over a gap");
        assert_eq!(span(5, vec![Register { unit: 2, ..often(6) }, Register { table: crate::xmodbus::Table::InputRegister, ..often(4) }]), (5, 6));
        assert_eq!(span(0, (1..300).map(often).collect()), (0, 125));
        assert_eq!(span(65_535, vec![often(65_534)]), (65_534, 65_536));
    }

    #[tokio::test]
    async fn every_connector_of_a_dead_unit_is_not_connected_any_more() {
        let device = crate::xmodbus::tests::stand_in().await;
        let (_, _, points, hub) = hub_on(temp_store("xrules-modbus-two"));
        tokio::spawn(hub.clone().run());
        reads(&hub, device.port, "First", often(0));
        let other = {
            let _editing = hub.store.editing();
            let other = hub.connectors.add("Other".into(), true, crate::connectors::Kind::Modbus { host: "127.0.0.1".into(), port: device.port.into() }).unwrap().id;
            hub.points.add_read_points(other, vec![("Second".into(), String::new(), Takes::modbus(often(1)))]).unwrap();
            other
        };
        hub.points_changed();
        let both = [points.of(Uuid::parse_str(&to_device(&hub, device.port)).unwrap(), What::Connected).unwrap(), points.of(other, What::Connected).unwrap()];
        until("connected", || both.iter().all(|p| points.values().get(p) == Some(&Now::Switch(true)))).await;
        *device.mood.lock().unwrap() = crate::xmodbus::tests::Mood::Drops;
        until("not connected", || both.iter().all(|p| points.values().get(p) == Some(&Now::Switch(false)))).await;
    }

    #[tokio::test]
    async fn writes_that_end_alike_are_entered_once_until_they_differ_or_time_has_passed() {
        use crate::xmodbus::tests::Mood;
        let device = crate::xmodbus::tests::stand_in().await;
        let (_, _, _, hub) = hub_on(temp_store("xrules-modbus-entries"));
        let level = reads(&hub, device.port, "Level", Register { writable: true, ..Register::default() });
        let rule = hub.save(then(json!({ "kind": "point", "point": level.to_string(), "op": "set", "value": 1 }))).unwrap();
        let write = |rule: Rule, mood: Mood| {
            *device.mood.lock().unwrap() = mood;
            let hub = hub.clone();
            async move {
                let node = rule.node("p").unwrap().clone();
                let _ = hub.action(&rule, &node, &How { at: 0, test: false, act: true, came: None }, &[]).await;
            }
        };
        // Newest first: how it ended, and whether it says that writes got no entry.
        let entries = || hub.store.audit_page("Modbus written", 0, 20).0.into_iter().map(|a| (a.success, a.detail)).collect::<Vec<_>>();
        for _ in 0..5 {
            write(rule.clone(), Mood::Good).await;
        }
        assert_eq!(entries().len(), 1);
        write(rule.clone(), Mood::Refuses).await;
        assert_eq!(entries().len(), 2);
        assert!(!entries()[0].0 && entries()[0].1.contains("; 4 writes like the one before were not entered since "), "{:?}", entries());
        write(rule.clone(), Mood::Refuses).await;
        write(rule.clone(), Mood::Good).await;
        assert_eq!(entries().len(), 3);
        assert!(entries()[0].0 && entries()[0].1.contains("; 1 write like the one before was not entered since "), "{:?}", entries());
        write(rule.clone(), Mood::Refuses).await;
        write(rule.clone(), Mood::Drops).await;
        assert_eq!(entries().len(), 5, "another sentence");
        write(rule.clone(), Mood::Good).await;
        write(rule.clone(), Mood::Good).await;
        write(rule.clone(), Mood::Good).await;
        assert_eq!(entries().len(), 6);
        tokio::time::sleep(ENTERED_ANEW + Duration::from_millis(100)).await;
        write(rule.clone(), Mood::Good).await;
        assert_eq!(entries().len(), 7);
        assert!(entries()[0].1.contains("; 2 writes like the one before were not entered since "), "{:?}", entries());
        // By hand: always entered, and the counting goes on as before.
        write(rule.clone(), Mood::Good).await;
        hub.run_now(rule.id, "p").unwrap();
        rows(&hub, 1).await;
        assert_eq!(entries().len(), 8);
        assert!(!entries()[0].1.contains("not entered"));
        write(rule.clone(), Mood::Good).await;
        assert_eq!(entries().len(), 8);
        // A save starts over.
        let saved = hub.save(rule).unwrap();
        write(saved, Mood::Good).await;
        assert_eq!(entries().len(), 9);
        assert!(!entries()[0].1.contains("not entered"));
    }

    #[tokio::test]
    async fn a_write_that_is_not_answered_is_sent_once_and_may_have_been_done() {
        let device = crate::xmodbus::tests::stand_in().await;
        *device.mood.lock().unwrap() = crate::xmodbus::tests::Mood::Late;
        let (_, _, _, hub) = hub_on(temp_store("xrules-modbus-late"));
        let level = reads(&hub, device.port, "Level", Register { writable: true, ..Register::default() });
        let id = hub.save(then(json!({ "kind": "point", "point": level.to_string(), "op": "set", "value": 1 }))).unwrap().id;
        hub.run_now(id, "p").unwrap();
        assert_eq!(rows(&hub, 1).await[0].outcome, "Ran, 1 of 1 failed: The device did not answer in time. It may have been written all the same");
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!(requests(&device), 1);
        let (entries, count) = hub.store.audit_page("Modbus written", 0, 10);
        assert_eq!((count, entries[0].success), (1, false));
    }

    /// Waits until the node "a" of the rule says this.
    async fn says(hub: &Arc<XRules>, id: Uuid, said: &str) {
        for _ in 0..500 {
            if hub.status(id).unwrap().actions.get("a").is_some_and(|last| last.said == said) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("the node does not say {said}: {:?}", hub.status(id).unwrap().actions);
    }

    #[tokio::test]
    async fn the_values_of_a_dead_unit_wait_together_and_are_old() {
        let device = crate::xmodbus::tests::stand_in().await;
        let (_, _, points, hub) = hub_on(temp_store("xrules-modbus-dead"));
        tokio::spawn(hub.clone().run());
        let both = [reads(&hub, device.port, "First", often(0)), reads(&hub, device.port, "Second", often(1))];
        until("read", || both.iter().all(|p| points.values().contains_key(p))).await;
        *device.mood.lock().unwrap() = crate::xmodbus::tests::Mood::Drops;
        until("old", || both.iter().all(|p| points.get(*p).is_some_and(|p| p.state == State::Old))).await;
        // The time between tries is 600 ms here, and it is one try for both.
        let tried = requests(&device);
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(requests(&device), tried);
        until("tried again", || requests(&device) > tried).await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(requests(&device), tried + 1);
    }

    #[tokio::test]
    async fn a_silent_unit_does_not_change_what_the_log_says_of_the_one_beside_it() {
        let device = crate::xmodbus::tests::stand_in().await;
        *device.dead_unit.lock().unwrap() = Some(2);
        let (_, _, _, hub) = hub_on(temp_store("xrules-modbus-units"));
        tokio::spawn(hub.clone().run());
        reads(&hub, device.port, "One", often(0));
        reads(&hub, device.port, "Two", Register { unit: 2, ..often(0) });
        let key = |unit: u32| format!("modbus 127.0.0.1:{} unit {unit}", device.port);
        asked_again(&device, 12).await;
        assert!(crate::log::in_trouble("xrules", &key(2)));
        assert!(!crate::log::in_trouble("xrules", &key(1)));
    }

    #[tokio::test]
    async fn a_connector_that_is_off_is_neither_read_nor_written_and_on_again_it_is_read_anew() {
        let device = crate::xmodbus::tests::stand_in().await;
        device.registers.lock().unwrap().insert(0, 50);
        let (_, _, points, hub) = hub_on(temp_store("xrules-connector-off"));
        let point = points.add("Level".into(), String::new(), 0.0).unwrap().id;
        tokio::spawn(hub.clone().run());
        let meter = to_device(&hub, device.port);
        let read = reads(&hub, device.port, "Power", Register { writable: true, ..often(0) });
        until("read", || points.values().contains_key(&read)).await;
        hub.save(reading_rule(point, read)).unwrap();
        change(&hub, &meter, false, None);
        assert_eq!(points.get(read).unwrap().state, State::Old);
        let said = format!("The connector “Meter {}” is off", device.port);
        // A reading on its way may still end.
        tokio::time::sleep(Duration::from_millis(200)).await;
        let asked = requests(&device);
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!(hub.read_now(Uuid::parse_str(&meter).unwrap(), &often(0)).await, Err(said.clone()));
        let writes = hub.save(then(json!({ "kind": "point", "point": read.to_string(), "op": "set", "value": 1 }))).unwrap().id;
        hub.run_now(writes, "p").unwrap();
        assert_eq!(rows(&hub, 1).await[0].outcome, format!("Ran, 1 of 1 failed: {said}"));
        assert_eq!((requests(&device), hub.store.audit_page("Modbus written", 0, 10).1), (asked, 0));
        device.registers.lock().unwrap().insert(0, 60);
        change(&hub, &meter, true, None);
        until("read anew", || points.values().get(&read) == Some(&Now::Number(60.0))).await;
        assert_eq!(rows(&hub, 1).await.len(), 1, "the first value after it is no change");
    }

    #[tokio::test]
    async fn a_connector_moved_to_another_device_reads_that_one_and_its_first_value_is_no_change() {
        let (old, new) = (crate::xmodbus::tests::stand_in().await, crate::xmodbus::tests::stand_in().await);
        old.registers.lock().unwrap().insert(0, 50);
        new.registers.lock().unwrap().insert(0, 60);
        let (_, _, points, hub) = hub_on(temp_store("xrules-connector-moved"));
        let point = points.add("Level".into(), String::new(), 0.0).unwrap().id;
        tokio::spawn(hub.clone().run());
        let meter = to_device(&hub, old.port);
        let read = reads(&hub, old.port, "Power", often(0));
        until("read", || points.values().get(&read) == Some(&Now::Number(50.0))).await;
        hub.save(reading_rule(point, read)).unwrap();
        change(&hub, &meter, true, Some(new.port));
        until("read there", || points.values().get(&read) == Some(&Now::Number(60.0))).await;
        hub.flush();
        assert!(hub.store.rule_log(None, None, 10).is_empty());
        new.registers.lock().unwrap().insert(0, 70);
        assert_eq!(rows(&hub, 1).await[0].detail["values"], json!(["value = 70"]));
    }

    #[test]
    fn a_rule_that_is_on_names_a_connector_that_exists() {
        let (_, _, _, hub) = hub_on(temp_store("xrules-connector-gone"));
        let mut rule = then(json!({ "kind": "mqttSend", "connector": Uuid::new_v4().to_string(), "topic": "site/a" }));
        assert_eq!(hub.save(rule.clone()), Err(Refused::Invalid("The connector of \"Send MQTT message\" no longer exists. Choose another.".into())));
        rule.enabled = false;
        assert!(hub.save(rule).is_ok());
    }

    #[tokio::test]
    async fn a_button_that_is_pressed_runs_its_rule_as_an_event_does_while_the_rule_is_on() {
        let (_, _, points, hub) = hub_on(temp_store("xrules-button"));
        let note = points.add("Note".into(), String::new(), Now::Text(String::new())).unwrap().id;
        let mut rule = then(json!({ "kind": "point", "point": note.to_string(), "op": "set", "text": "{event}: {source}" }));
        rule.nodes[0] = serde_json::from_value(json!({ "id": "a", "x": 0, "y": 0, "kind": "button", "label": "Try" })).unwrap();
        let id = hub.save(rule).unwrap().id;
        assert_eq!((hub.press(id, "p"), hub.press(Uuid::new_v4(), "a")), (Err(Refused::Gone), Err(Refused::Gone)));
        hub.press(id, "a").unwrap();
        let log = rows(&hub, 1).await;
        assert_eq!((log[0].test, log[0].outcome.as_str(), points.get(note).unwrap().text), (false, "Ran: 1 action ok", "Button: Try".to_string()));
        // Counted by the limit of a minute: the one over it has a row, what follows is refused.
        for n in 1..=ACTS_AT_MOST {
            hub.press(id, "a").unwrap();
            rows(&hub, n + 1).await;
        }
        assert!(matches!(hub.press(id, "a"), Err(Refused::Invalid(said)) if said.contains("paused")));
        let mut off = hub.get(id).unwrap();
        off.enabled = false;
        hub.save(off).unwrap();
        assert_eq!(hub.press(id, "a"), Err(Refused::Invalid(OFF_TO_PRESS.to_string())));
    }

    #[tokio::test]
    async fn a_request_that_arrives_runs_its_rule_and_a_rule_that_is_off_has_no_address() {
        let store = temp_store("xrules-hook");
        let (_conn, _wall, points, hub) = hub_on(store);
        let point = points.add("Calls".into(), String::new(), 0.0).unwrap().id;
        let saved = hub.save(counting(point, json!({ "kind": "hook" }), None)).unwrap();
        let Kind::Hook(hook) = &saved.nodes[0].kind else { panic!() };
        let mut feed = hub.feed().unwrap();
        let at = hub.hook(&hook.key).unwrap();
        hub.arrived(&at, &xhttp::Arrived::default());
        assert_eq!(rows(&hub, 1).await[0].outcome, "Ran: 1 action ok");
        let seen = feed.events.try_recv().unwrap();
        assert_eq!((seen.event.as_str(), seen.source_kind.as_str(), seen.source_id.as_str()), ("http", "hook", "Door"));
        assert!(hub.hook("0123456789abcdef0123456789abcdef").is_none());

        // Saving keeps the address; "new" asks for another.
        let again = hub.save(saved.clone()).unwrap();
        assert_eq!(again.nodes, saved.nodes);
        let mut renew = again.clone();
        let Kind::Hook(node) = &mut renew.nodes[0].kind else { panic!() };
        node.key = xhttp::NEW_ADDRESS.to_string();
        let renewed = hub.save(renew).unwrap();
        assert_ne!(renewed.nodes, saved.nodes);
        assert!(hub.hook(&hook.key).is_none(), "the old address is gone");
        let mut off = renewed.clone();
        off.enabled = false;
        hub.save(off).unwrap();
        let Kind::Hook(new) = &renewed.nodes[0].kind else { panic!() };
        assert!(hub.hook(&new.key).is_none());
        hub.arrived(&at, &xhttp::Arrived::default());
    }

    #[tokio::test]
    async fn a_request_for_a_rule_saved_since_its_address_was_looked_up_runs_nothing() {
        let (_, _, points, hub) = hub_on(temp_store("xrules-hook-saved"));
        let point = points.add("Calls".into(), String::new(), 0.0).unwrap().id;
        let saved = hub.save(counting(point, json!({ "kind": "hook" }), None)).unwrap();
        let Kind::Hook(hook) = &saved.nodes[0].kind else { panic!() };
        let mut feed = hub.feed().unwrap();
        let at = hub.hook(&hook.key).unwrap();
        hub.save(saved.clone()).unwrap();
        hub.arrived(&at, &xhttp::Arrived::default());
        assert!(feed.events.try_recv().is_err(), "the rule fired");
    }

    /// One message that two nodes of an "In order" hear, the second input first: the stop that is taken back is not
    /// noted as said, so the next real one gets its row.
    #[tokio::test]
    async fn a_stop_that_is_taken_back_does_not_keep_the_next_one_quiet() {
        let (_, _, points, hub) = hub_on(temp_store("xrules-mqtt-took-back"));
        let broker = to_broker(&hub, 1883);
        let point = points.add("Seen".into(), String::new(), 0.0).unwrap().id;
        let mut rule = counting(point, json!({ "kind": "mqtt", "connector": broker, "topic": "t/+" }), Some(json!({ "kind": "order", "within": 60 })));
        let first: Node = serde_json::from_value(json!({ "id": "b", "x": 0, "y": 0, "kind": "mqtt", "connector": broker, "topic": "t/both" })).unwrap();
        rule.nodes.push(first);
        // "a" hears every message and is the second input, "b" the first.
        rule.wires[0].slot = 1;
        rule.wires.push(Wire { from: "b".into(), to: "n".into(), slot: 0 });
        hub.save(rule).unwrap();
        let id = Uuid::parse_str(&broker).unwrap();
        let settings = hub.connectors.get(id).unwrap().mqtt().unwrap();
        for topic in ["t/both", "t/one", "t/one"] {
            hub.message_came(id, &settings, topic, b"1", false, &mut Following::default());
        }
        let outcomes: Vec<String> = rows(&hub, 2).await.into_iter().map(|r| r.outcome).collect();
        assert!(outcomes.iter().any(|o| o.starts_with("Stopped at")), "{outcomes:?}");
    }

    /// A connector to a stand-in mail server: its id as a node names it.
    fn to_mail(hub: &XRules, port: u16, per_hour: u32) -> String {
        let mail = crate::connectors::Email { host: "127.0.0.1".into(), port: port.into(), security: xmail::Security::None, from: "vms@vms.example".into(), per_hour, ..Default::default() };
        let _editing = hub.store.editing();
        hub.connectors.add("Mail".into(), true, crate::connectors::Kind::Email(Box::new(mail))).unwrap().id.to_string()
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_email_is_sent_with_its_places_filled_and_the_pictures_it_could_get() {
        let (_b, _, hub) = following().await;
        let mail = crate::xmail::tests::smtp::stand_in().await;
        let connector = to_mail(&hub, mail.port, 3);
        let rule = counting(Uuid::new_v4(), motion(), None);
        let node = |cameras: Value| -> Node { serde_json::from_value(json!({ "id": "m", "x": 0, "y": 0, "kind": "email", "connector": connector, "to": ["ops@vms.example"], "subject": "{rule} {event}", "body": "At {time}", "cameras": cameras })).unwrap() };
        let came = Came { kind: "event", id: String::new(), event: "e".into(), source: format!("cameras/{}", crate::live::tests::CAMERA), said: None };
        let how = How { at: 0, test: false, act: true, came: Some(Arc::new(came)) };
        // The camera of the event, chosen by name as well, is there once.
        let done = hub.action(&rule, &node(json!(["event", crate::live::tests::CAMERA])), &how, &[]).await;
        assert_eq!(done, Ok("Sent to 1 recipient, 1 picture".into()));
        let message = mail.messages().remove(0);
        assert!(message.contains(&format!("Subject: {} e", rule.name)) && message.contains("picture1@openxclient") && message.contains("Front door"), "{message}");

        let test = How { at: 0, test: true, act: true, came: None };
        let done = hub.action(&rule, &node(json!(["event"])), &test, &[]).await;
        assert_eq!(done, Ok("Sent to 1 recipient, 0 of 1 pictures: This was a test, no event came".into()));
        assert!(mail.messages()[1].contains("Camera of the event: no picture. This was a test, no event came"));

        assert_eq!(hub.action(&rule, &node(json!([])), &test, &[]).await, Ok("Sent to 1 recipient".into()));
        let done = hub.action(&rule, &node(json!([])), &test, &[]).await;
        assert!(done.as_ref().is_err_and(|why| why.starts_with("At most 3 emails an hour")), "{done:?}");
        assert_eq!(mail.messages().len(), 3);
    }

    #[test]
    fn the_emails_of_a_run_come_after_its_other_actions() {
        let node = |id: &str, kind: Value| -> Node {
            let mut node = json!({ "id": id, "x": 0, "y": 0 });
            node.as_object_mut().unwrap().extend(kind.as_object().unwrap().clone());
            serde_json::from_value(node).unwrap()
        };
        let mail = json!({ "kind": "email", "to": [], "subject": "" });
        let send = json!({ "kind": "mqttSend", "topic": "a" });
        let all = [node("m", mail.clone()), node("a", send.clone()), node("n", mail), node("b", send)];
        assert_eq!(emails_last(all.iter().collect()).iter().map(|n| n.id.as_str()).collect::<Vec<_>>(), ["a", "b", "m", "n"]);
    }

    #[tokio::test]
    async fn a_rule_that_is_on_names_a_connector_of_the_kind_of_its_node() {
        let (_, _, _, hub) = hub_on(temp_store("xrules-mail-kind"));
        let broker = to_broker(&hub, 1883);
        let mail = to_mail(&hub, 25, 60);
        let email = |connector: &str| then(json!({ "kind": "email", "connector": connector, "to": ["ops@vms.example"], "subject": "Alarm" }));
        assert!(matches!(hub.save(email(&broker)), Err(Refused::Invalid(why)) if why.starts_with("The connector of ")));
        assert!(hub.save(email(&mail)).is_ok());
        let sends = then(json!({ "kind": "mqttSend", "connector": mail, "topic": "site/door" }));
        assert!(matches!(hub.save(sends), Err(Refused::Invalid(why)) if why.starts_with("The connector of ")));
    }

    use crate::xmqtt::tests::broker::{stand_in as broker_stand_in, Mood as BrokerMood, Stand};

    /// A connector to the stand-in broker, with a status topic: its id as a node names it.
    fn to_broker(hub: &XRules, port: u16) -> String {
        let broker = crate::connectors::Mqtt { host: "127.0.0.1".into(), port: port.into(), status_topic: "oxc/status".into(), ..Default::default() };
        let _editing = hub.store.editing();
        hub.connectors.add("Broker".into(), true, crate::connectors::Kind::Mqtt(Box::new(broker))).unwrap().id.to_string()
    }

    /// A rule whose "MQTT message arrives" node "a" counts the data point up.
    fn hearing(point: Uuid, broker: &str, topic: &str) -> Rule {
        counting(point, json!({ "kind": "mqtt", "connector": broker, "topic": topic }), None)
    }

    async fn until(what: &str, holds: impl Fn() -> bool) {
        for _ in 0..500 {
            if holds() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("not: {what}");
    }

    fn state_of(hub: &XRules, broker: &str) -> Option<bool> {
        let id = Uuid::parse_str(broker).unwrap();
        hub.connectors.state(id, &hub.units_of(id)).map(|h| h.ok)
    }

    async fn brokered(name: &str) -> (Arc<Stand>, Arc<Points>, Arc<XRules>, String) {
        let stand = broker_stand_in().await;
        let (_, _, points, hub) = hub_on(temp_store(name));
        let broker = to_broker(&hub, stand.port);
        tokio::spawn(hub.clone().run());
        (stand, points, hub, broker)
    }

    #[tokio::test]
    async fn a_message_starts_a_rule_with_its_picked_values_and_a_kept_one_does_not() {
        let (stand, points, hub, broker) = brokered("xrules-mqtt").await;
        let note = points.add("Note".into(), String::new(), Now::Text(String::new())).unwrap().id;
        let mut rule = then(json!({ "kind": "point", "point": note.to_string(), "op": "set", "text": "{state} {room}" }));
        let picks = json!([{ "name": "state", "from": "json", "path": "state" }, { "name": "room", "from": "topic", "path": "2" }]);
        rule.nodes[0] = serde_json::from_value(json!({ "id": "a", "x": 0, "y": 0, "kind": "mqtt", "connector": broker, "topic": "site/+/door", "qos": 1, "picks": picks })).unwrap();
        let id = hub.save(rule).unwrap().id;
        says(&hub, id, LISTENING).await;
        assert_eq!(state_of(&hub, &broker), Some(true));
        assert_eq!(stand.published(), [("oxc/status".to_string(), "online".to_string(), 1, true)]);
        let mut feed = hub.feed().unwrap();
        stand.send("site/hall/door", r#"{"state":"kept"}"#, true);
        stand.send("site/hall/window", r#"{"state":"other"}"#, false);
        stand.send("site/hall/door", r#"{"state":"open"}"#, false);
        let log = rows(&hub, 1).await;
        assert_eq!((log.len(), &log[0].detail["cause"]["kind"], points.get(note).unwrap().text), (1, &json!("mqtt"), "open hall".to_string()));
        let seen = feed.events.try_recv().unwrap();
        assert_eq!((seen.event.as_str(), seen.source_kind.as_str(), seen.source_id.as_str()), ("mqtt", "mqtt", "Door"));
    }

    #[tokio::test]
    async fn every_node_that_matches_fires_once_and_other_topics_are_subscribed_on_the_same_connection() {
        let (stand, points, hub, broker) = brokered("xrules-mqtt-topics").await;
        let point = points.add("Seen".into(), String::new(), 0.0).unwrap().id;
        let all = hub.save(hearing(point, &broker, "a/#")).unwrap();
        let one = hub.save(hearing(point, &broker, "a/b")).unwrap();
        says(&hub, all.id, LISTENING).await;
        says(&hub, one.id, LISTENING).await;
        assert_eq!(stand.subscribed(), ["a/#"], "a covered topic is not asked for");
        stand.send("a/b", "1", false);
        rows(&hub, 2).await;
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!(rows(&hub, 2).await.len(), 2);
        hub.remove(all.id).unwrap();
        until("subscribed anew", || stand.subscribed().contains(&"a/b".to_string()) && stand.unsubscribed() == ["a/#"]).await;
        let mut other = one.clone();
        other.nodes[0] = hearing(point, &broker, "refused/x").nodes.remove(0);
        hub.save(other).unwrap();
        says(&hub, one.id, REFUSED_TOPIC).await;
        assert_eq!(stand.connections.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn a_broker_connector_that_is_off_says_offline_and_a_broker_that_is_gone_is_said_on_the_node() {
        let (stand, points, hub, broker) = brokered("xrules-mqtt-off").await;
        let point = points.add("Seen".into(), String::new(), 0.0).unwrap().id;
        let id = hub.save(hearing(point, &broker, "a")).unwrap().id;
        says(&hub, id, LISTENING).await;
        *stand.mood.lock().unwrap() = BrokerMood::Drop;
        stand.drop_all();
        says(&hub, id, "The broker closed the connection").await;
        assert_eq!(state_of(&hub, &broker), Some(false));
        *stand.mood.lock().unwrap() = BrokerMood::Accept;
        says(&hub, id, LISTENING).await;
        change(&hub, &broker, false, None);
        until("offline", || stand.disconnects() == 1).await;
        assert_eq!(stand.published().last().unwrap(), &("oxc/status".to_string(), "offline".to_string(), 1, true));
        says(&hub, id, "The connector “Broker” is off").await;
        change(&hub, &broker, true, None);
        says(&hub, id, LISTENING).await;
    }

    #[tokio::test]
    async fn a_counted_data_point_starts_the_rule_that_waits_for_it_and_no_other() {
        let (_, _, points, hub) = hub_on(temp_store("xrules-changed"));
        let cars = points.add("Cars".into(), String::new(), 0.0).unwrap().id;
        let seen = points.add("Seen".into(), String::new(), 0.0).unwrap().id;
        tokio::spawn(hub.clone().run());
        hub.save(counting(cars, motion(), None)).unwrap();
        hub.save(counting(seen, json!({ "kind": "changed", "point": cars.to_string() }), None)).unwrap();
        hub.take(&ev("changed"), &HashMap::new());
        rows(&hub, 2).await;
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!(rows(&hub, 2).await.len(), 2);
        assert_eq!((points.get(cars).unwrap().value, points.get(seen).unwrap().value), (1.0, 1.0));
    }

    #[tokio::test]
    async fn a_connector_that_is_not_connected_any_more_starts_a_rule_once() {
        let (_, _, points, hub) = hub_on(temp_store("xrules-connected"));
        let lost = points.add("Lost".into(), String::new(), 0.0).unwrap().id;
        let meter = Uuid::parse_str(&to_device(&hub, 502)).unwrap();
        let connected = points.of(meter, What::Connected).unwrap();
        tokio::spawn(hub.clone().run());
        hub.save(counting(lost, json!({ "kind": "changed", "point": connected.to_string(), "on": "off" }), None)).unwrap();
        let modified = hub.connectors.get(meter).unwrap().modified;
        hub.connectors.said(meter, modified, 1, None);
        for _ in 0..4 {
            hub.connectors.said(meter, modified, 1, Some((Miss::Connect, "The device could not be reached")));
        }
        rows(&hub, 1).await;
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!((rows(&hub, 1).await.len(), points.get(lost).unwrap().value), (1, 1.0));
    }

    #[tokio::test]
    async fn a_refused_write_is_the_last_error_and_the_connector_stays_connected() {
        let device = crate::xmodbus::tests::stand_in().await;
        *device.mood.lock().unwrap() = crate::xmodbus::tests::Mood::Refuses;
        let (_, _, points, hub) = hub_on(temp_store("xrules-last-error"));
        let meter = to_device(&hub, device.port);
        let level = reads(&hub, device.port, "Level", Register { writable: true, ..Register::default() });
        let rule = hub.save(then(json!({ "kind": "point", "point": level.to_string(), "op": "set", "value": 1 }))).unwrap().id;
        hub.run_now(rule, "p").unwrap();
        rows(&hub, 1).await;
        let meter = Uuid::parse_str(&meter).unwrap();
        let point = |what| points.get(points.of(meter, what).unwrap()).unwrap();
        assert_eq!(point(What::Connected).now(), Now::Switch(true));
        assert!(point(What::Error).text.starts_with("Write “Level”: "), "{}", point(What::Error).text);
        assert_eq!(hub.connectors.errors(meter).len(), 1);
        // It works again: nothing is wrong any more, the list still has it.
        *device.mood.lock().unwrap() = crate::xmodbus::tests::Mood::Good;
        hub.run_now(rule, "p").unwrap();
        rows(&hub, 2).await;
        assert_eq!((point(What::Error).text.as_str(), hub.connectors.errors(meter).len()), ("", 1));
    }

    #[tokio::test]
    async fn an_mqtt_connector_no_rule_uses_is_connected() {
        let (_stand, points, _hub, broker) = brokered("xrules-mqtt-alone").await;
        let point = points.of(Uuid::parse_str(&broker).unwrap(), What::Connected).unwrap();
        until("connected", || points.get(point).is_some_and(|p| p.state == State::Good && p.now() == Now::Switch(true))).await;
    }

    /// A data point of the broker that hears `topic`, made as the route does.
    fn heard_point(hub: &XRules, broker: &str, name: &str, kind: PointKind, (topic, path, stale): (&str, &str, u32)) -> Uuid {
        let topic = xmqtt::Topic { topic: topic.into(), path: path.into(), stale, ..Default::default() };
        let _editing = hub.store.editing();
        hub.points.add_read_points(Uuid::parse_str(broker).unwrap(), vec![(name.into(), String::new(), Takes::mqtt(kind, topic))]).unwrap().remove(0).id
    }

    /// A rule that counts `count` up when the data point does `on`.
    fn waits(count: Uuid, point: Uuid, on: &str) -> Rule {
        counting(count, json!({ "kind": "changed", "point": point.to_string(), "on": on }), None)
    }

    fn state_at(points: &Points, id: Uuid) -> State {
        points.get(id).unwrap().state
    }

    #[tokio::test]
    async fn a_kept_message_fills_a_data_point_without_an_event_and_the_next_one_starts_a_rule_once() {
        let (stand, points, hub, broker) = brokered("xrules-mqtt-kept").await;
        let count = points.add("Seen".into(), String::new(), 0.0).unwrap().id;
        let level = heard_point(&hub, &broker, "Level", PointKind::Number, ("site/a", "", 0));
        hub.save(waits(count, level, "value")).unwrap();
        until("subscribed", || stand.subscribed().contains(&"site/a".to_string())).await;
        stand.send("site/a", "5", true);
        until("filled", || points.values().get(&level) == Some(&Now::Number(5.0))).await;
        stand.send("site/a", "6", false);
        rows(&hub, 1).await;
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!((rows(&hub, 1).await.len(), points.get(count).unwrap().value, points.get(level).unwrap().value), (1, 1.0, 6.0));
    }

    #[tokio::test]
    async fn two_data_points_of_a_topic_take_their_own_paths_and_what_does_not_fit_leaves_the_value() {
        let (stand, points, hub, broker) = brokered("xrules-mqtt-paths").await;
        let first = heard_point(&hub, &broker, "First", PointKind::Number, ("site/a", "a", 0));
        let second = heard_point(&hub, &broker, "Second", PointKind::Switch, ("site/a", "b", 0));
        let third = heard_point(&hub, &broker, "Third", PointKind::Switch, ("site/a", "c", 0));
        until("subscribed", || stand.subscribed().contains(&"site/a".to_string())).await;
        stand.send("site/a", r#"{"a":1,"b":"ON"}"#, false);
        until("both", || points.values().get(&first) == Some(&Now::Number(1.0)) && points.values().get(&second) == Some(&Now::Switch(true))).await;
        stand.send("site/a", r#"{"a":"warm"}"#, false);
        let id = Uuid::parse_str(&broker).unwrap();
        until("both said", || hub.connectors.errors(id).len() == 2).await;
        let mut said: Vec<(String, String)> = hub.connectors.errors(id).into_iter().map(|t| (t.of, t.said)).collect();
        said.sort();
        assert_eq!(said, [("First".to_string(), "The message is not a number".to_string()), ("Third".to_string(), "The message has no “c”".to_string())]);
        assert_eq!(state_at(&points, third), State::Waiting);
        assert_eq!((points.values().get(&first), points.values().get(&second)), (Some(&Now::Number(1.0)), Some(&Now::Switch(true))));
    }

    #[tokio::test]
    async fn a_change_of_a_data_point_is_sent_to_its_topic_and_the_device_says_what_became_of_it() {
        let (stand, points, hub, broker) = brokered("xrules-mqtt-write").await;
        let made = |name: &str, kind, change: fn(&mut xmqtt::Topic)| {
            let mut topic = xmqtt::Topic { topic: format!("site/{name}"), ..Default::default() };
            change(&mut topic);
            let _editing = hub.store.editing();
            hub.points.add_read_points(Uuid::parse_str(&broker).unwrap(), vec![(name.into(), String::new(), Takes::mqtt(kind, topic))]).unwrap().remove(0).id
        };
        let lamp = made("lamp", PointKind::Switch, |t| (t.to, t.on, t.off, t.qos) = ("site/lamp/set".into(), "ON".into(), "OFF".into(), 1));
        let level = made("level", PointKind::Number, |t| (t.to, t.factor) = ("site/level/set".into(), 0.1));
        let sign = made("sign", PointKind::Text, |t| t.to = "site/sign/set".into());
        let fixed = made("fixed", PointKind::Number, |_| {});
        until("subscribed", || stand.subscribed().len() == 4).await;
        let done = async |point: Uuid, mut body: Value, picks: &[Picked]| {
            (body["kind"], body["point"]) = (json!("point"), json!(point.to_string()));
            let rule = then(body);
            hub.action(&rule, &rule.node("p").unwrap().clone(), &How { at: 0, test: false, act: true, came: None }, picks).await
        };
        assert_eq!(done(lamp, json!({ "op": "on" }), &[]).await, Ok("Sent and confirmed: on".into()));
        assert_eq!(done(level, json!({ "op": "set", "value": 21.5 }), &[]).await, Ok("Sent: 21.5".into()));
        let picked = |value: &str| [("x".to_string(), Some(value.to_string()))];
        let named = then(json!({ "kind": "point", "op": "on" })).name;
        assert_eq!(done(sign, json!({ "op": "set", "text": "Hall {rule}" }), &[]).await, Ok(format!("Sent: “Hall {named}”")));
        // Not taken for granted, and nothing to go on from before the device said something.
        assert_eq!(state_at(&points, lamp), State::Waiting);
        let none = Err("The data point has no current value to go on from".to_string());
        assert_eq!((done(lamp, json!({ "op": "toggle" }), &[]).await, done(level, json!({ "op": "up", "value": 1 }), &[]).await), (none.clone(), none));
        stand.send("site/lamp", "ON", false);
        until("on", || points.values().get(&lamp) == Some(&Now::Switch(true))).await;
        assert_eq!(done(lamp, json!({ "op": "toggle" }), &[]).await, Ok("Sent and confirmed: off".into()));
        assert_eq!(done(level, json!({ "op": "set", "from": "x" }), &picked("7")).await, Ok("Sent: 7".into()));
        assert_eq!(done(level, json!({ "op": "set", "from": "x" }), &picked("warm")).await, Err("“x” is not a number".into()));
        assert_eq!(done(fixed, json!({ "op": "set", "value": 1 }), &[]).await, Err("This data point belongs to a connector and is only read".into()));
        until("all sent", || stand.published().len() == 6).await;
        let sent: Vec<_> = stand.published().into_iter().skip(1).collect();
        let is = |topic: &str, said: &str, qos| (topic.to_string(), said.to_string(), qos, false);
        assert_eq!(sent, [is("site/lamp/set", "ON", 1), is("site/level/set", "215", 0), is("site/sign/set", &format!("Hall {named}"), 0), is("site/lamp/set", "OFF", 1), is("site/level/set", "70", 0)]);
        // Activity has the place of what came from outside, never the value.
        let entries: Vec<String> = hub.store.audit_page("MQTT written", 0, 10).0.into_iter().map(|a| a.detail).collect();
        assert_eq!(entries.len(), 5, "{entries:?}");
        assert!(entries.iter().any(|d| d.ends_with("site/sign/set: “Hall {rule}”")) && entries.iter().any(|d| d.ends_with("site/level/set: {x}")), "{entries:?}");
    }

    #[tokio::test]
    async fn a_rule_that_waits_for_what_its_data_point_sends_is_refused() {
        let (_stand, points, hub, broker) = brokered("xrules-mqtt-write-loop").await;
        let lamp = {
            let _editing = hub.store.editing();
            let topic = xmqtt::Topic { topic: "site/lamp".into(), to: "site/lamp/set".into(), ..Default::default() };
            hub.points.add_read_points(Uuid::parse_str(&broker).unwrap(), vec![("Lamp".into(), String::new(), Takes::mqtt(PointKind::Switch, topic))]).unwrap().remove(0).id
        };
        let switches = json!({ "kind": "point", "point": lamp.to_string(), "op": "on" });
        let mut own = then(switches.clone());
        own.nodes[0] = serde_json::from_value(json!({ "id": "a", "x": 0, "y": 0, "kind": "mqtt", "connector": broker, "topic": "site/+/set" })).unwrap();
        assert_eq!(hub.save(own).map(|r| r.id), Err(Refused::Invalid("\"Data point\" sends a message this rule waits for, so it would never end.".into())));
        // Another data point that hears the topic the first is sent to.
        let echo = heard_point(&hub, &broker, "Echo", PointKind::Switch, ("site/lamp/set", "", 0));
        let mut over = then(switches);
        over.nodes[0] = serde_json::from_value(json!({ "id": "a", "x": 0, "y": 0, "kind": "changed", "point": echo.to_string() })).unwrap();
        assert_eq!(hub.save(over).map(|r| r.id), Err(Refused::Invalid("\"Data point\" changes a data point this rule waits for, so it would never end.".into())));
        assert!(points.kinds()[&lamp].writable && !points.kinds()[&echo].writable);
    }

    #[tokio::test]
    async fn a_new_or_changed_data_point_under_a_covering_topic_asks_for_it_again() {
        let (stand, points, hub, broker) = brokered("xrules-mqtt-covered").await;
        let count = points.add("Seen".into(), String::new(), 0.0).unwrap().id;
        let id = hub.save(hearing(count, &broker, "site/#")).unwrap().id;
        says(&hub, id, LISTENING).await;
        let level = heard_point(&hub, &broker, "Level", PointKind::Number, ("site/a", "", 0));
        until("asked again", || stand.subscribed() == ["site/#", "site/#"]).await;
        stand.send("site/a", r#"{"a":3}"#, true);
        until("not a number", || !hub.connectors.errors(Uuid::parse_str(&broker).unwrap()).is_empty()).await;
        {
            let _editing = hub.store.editing();
            let topic = xmqtt::Topic { topic: "site/a".into(), path: "a".into(), ..Default::default() };
            hub.points.edit_read_points(vec![(level, "Level".into(), String::new(), Takes::mqtt(PointKind::Number, topic))]).unwrap();
        }
        until("asked for the change", || stand.subscribed().len() == 3).await;
        stand.send("site/a", r#"{"a":3}"#, true);
        until("filled", || points.values().get(&level) == Some(&Now::Number(3.0))).await;
        // So does one that is to hold something else, and the kept message is asked for again.
        {
            let _editing = hub.store.editing();
            let topic = xmqtt::Topic { topic: "site/a".into(), path: "a".into(), ..Default::default() };
            hub.points.edit_read_points(vec![(level, "Level".into(), "kW".into(), Takes::mqtt(PointKind::Text, topic))]).unwrap();
        }
        assert_eq!((state_at(&points, level), points.get(level).unwrap().unit), (State::Waiting, String::new()));
        until("asked for the text", || stand.subscribed().len() == 4).await;
        stand.send("site/a", r#"{"a":3}"#, true);
        until("a text", || points.values().get(&level) == Some(&Now::Text("3".into()))).await;
        // What comes again because another point asked is older than what this one has.
        stand.send("site/a", r#"{"a":4}"#, false);
        until("the newer one", || points.values().get(&level) == Some(&Now::Text("4".into()))).await;
        let other = heard_point(&hub, &broker, "Other", PointKind::Number, ("site/a", "a", 0));
        until("asked for the other", || stand.subscribed().len() == 5).await;
        stand.send("site/a", r#"{"a":3}"#, true);
        until("the other is filled", || points.values().get(&other) == Some(&Now::Number(3.0))).await;
        assert_eq!(points.values().get(&level), Some(&Now::Text("4".into())));
        // Another topic is another thing: it starts over.
        {
            let _editing = hub.store.editing();
            let topic = xmqtt::Topic { topic: "site/b".into(), path: "a".into(), ..Default::default() };
            hub.points.edit_read_points(vec![(level, "Level".into(), String::new(), Takes::mqtt(PointKind::Number, topic))]).unwrap();
        }
        assert_eq!((state_at(&points, level), points.values().get(&level)), (State::Waiting, None));
        assert!(stand.unsubscribed().is_empty());
    }

    #[tokio::test]
    async fn the_data_points_of_a_broker_that_is_gone_are_old_after_three_tries_and_back_with_the_next_message() {
        let (stand, points, hub, broker) = brokered("xrules-mqtt-gone").await;
        let lost = points.add("Lost".into(), String::new(), 0.0).unwrap().id;
        let back = points.add("Back".into(), String::new(), 0.0).unwrap().id;
        let level = heard_point(&hub, &broker, "Level", PointKind::Number, ("site/a", "", 0));
        hub.save(waits(lost, level, "lost")).unwrap();
        hub.save(waits(back, level, "back")).unwrap();
        until("subscribed", || stand.subscribed().len() == 1).await;
        stand.send("site/a", "5", false);
        until("read", || state_at(&points, level) == State::Good).await;
        // A short break changes nothing.
        stand.drop_all();
        until("again", || stand.subscribed().len() == 2).await;
        assert_eq!(state_at(&points, level), State::Good);
        *stand.mood.lock().unwrap() = BrokerMood::Drop;
        stand.drop_all();
        until("old", || state_at(&points, level) == State::Old).await;
        rows(&hub, 1).await;
        *stand.mood.lock().unwrap() = BrokerMood::Accept;
        until("subscribed anew", || stand.subscribed().len() == 3).await;
        stand.send("site/a", "5", true);
        rows(&hub, 2).await;
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!((rows(&hub, 2).await.len(), points.get(lost).unwrap().value, points.get(back).unwrap().value, state_at(&points, level)), (2, 1.0, 1.0, State::Good));
    }

    #[tokio::test]
    async fn a_data_point_gets_old_without_a_message_and_when_its_connector_is_off() {
        let (stand, points, hub, broker) = brokered("xrules-mqtt-stale").await;
        // A minute is 1.2 s here.
        let level = heard_point(&hub, &broker, "Level", PointKind::Number, ("site/a", "", 1));
        let kept = heard_point(&hub, &broker, "Kept", PointKind::Number, ("site/a", "", 0));
        until("subscribed", || !stand.subscribed().is_empty()).await;
        stand.send("site/a", "1", false);
        until("read", || state_at(&points, level) == State::Good).await;
        // What brings no value does not keep it current.
        until("old", || {
            stand.send("site/a", "broken", false);
            state_at(&points, level) == State::Old
        }).await;
        assert_eq!(state_at(&points, kept), State::Good);
        stand.send("site/a", "2", false);
        until("back", || state_at(&points, level) == State::Good).await;
        change(&hub, &broker, false, None);
        assert_eq!((state_at(&points, level), state_at(&points, kept)), (State::Old, State::Old));
    }

    #[test]
    fn a_rule_that_sends_what_a_data_point_it_waits_for_hears_is_not_saved() {
        let (_, _, points, hub) = hub_on(temp_store("xrules-mqtt-point-loop"));
        let broker = to_broker(&hub, 1883);
        let level = heard_point(&hub, &broker, "Level", PointKind::Number, ("x/y", "", 0));
        let rule = |first: Value, send: &str| {
            let mut rule = then(json!({ "kind": "mqttSend", "connector": broker, "topic": send }));
            let mut first = first;
            (first["id"], first["x"], first["y"]) = (json!("a"), json!(0), json!(0));
            rule.nodes[0] = serde_json::from_value(first).unwrap();
            rule.id = Uuid::new_v4();
            rule
        };
        let changed = |on: &str| json!({ "kind": "changed", "point": level.to_string(), "on": on });
        assert_eq!(hub.save(rule(changed("value"), "x/y")), Err(Refused::Invalid("\"Send MQTT message\" changes a data point this rule waits for, so it would never end.".into())));
        assert!(hub.save(rule(changed("lost"), "x/y")).is_ok());
        assert!(points.get(level).is_some());
        // Over two rules.
        hub.save(rule(json!({ "kind": "mqtt", "connector": broker, "topic": "q" }), "x/y")).unwrap();
        assert_eq!(hub.save(rule(changed("value"), "q")), Err(Refused::Invalid("This rule and the rule “Door” would trigger each other without end.".into())));
    }

    /// A rule, on or off, whose action "p" sends a message.
    fn sending(broker: &str, qos: u8, enabled: bool) -> Rule {
        let mut rule = then(json!({ "kind": "mqttSend", "connector": broker, "topic": "site/{rule}", "qos": qos, "body": "by {rule}" }));
        rule.enabled = enabled;
        rule
    }

    async fn said_of(hub: &Arc<XRules>, rule: Uuid, rows_wanted: usize) -> String {
        hub.run_now(rule, "p").unwrap();
        rows(hub, rows_wanted).await[rows_wanted - 1].detail["actions"][0]["said"].as_str().unwrap().to_string()
    }

    #[tokio::test]
    async fn a_message_is_sent_over_the_held_connection_also_while_the_rule_is_off() {
        let (stand, _, hub, broker) = brokered("xrules-mqtt-send").await;
        // The connector holds its connection without a rule that is on.
        until("connected", || stand.published().iter().any(|p| p.1 == "online")).await;
        until("said so", || state_of(&hub, &broker) == Some(true)).await;
        let off = hub.save(sending(&broker, 1, false)).unwrap().id;
        assert_eq!(said_of(&hub, off, 1).await, "Sent and confirmed");
        assert_eq!(stand.published().last().unwrap(), &("site/Door".to_string(), "by Door".to_string(), 1, false));
        let on = hub.save(sending(&broker, 0, true)).unwrap().id;
        assert_eq!(said_of(&hub, on, 2).await, "Sent");
        let mut confirmed = hub.get(on).unwrap();
        confirmed.nodes[1] = sending(&broker, 1, true).nodes.remove(1);
        hub.save(confirmed).unwrap();
        assert_eq!(said_of(&hub, on, 3).await, "Sent and confirmed");
        assert_eq!(stand.connections.load(Ordering::SeqCst), 1);
        *stand.mood.lock().unwrap() = BrokerMood::NoAck;
        assert_eq!(said_of(&hub, on, 4).await, xmqtt::NOT_CONFIRMED);
        *stand.mood.lock().unwrap() = BrokerMood::Refuse(5);
        stand.drop_all();
        let refused = "The broker refused the sign-in. Check the user name and password";
        let id = Uuid::parse_str(&broker).unwrap();
        until("refused", || hub.connectors.state(id, &hub.units_of(id)).is_some_and(|h| h.said == refused)).await;
        assert_eq!(said_of(&hub, on, 5).await, format!("Not connected to the broker: {refused}"));
        assert_eq!(hub.store.audit_page("MQTT", 0, 10).1, 0);
    }

    #[tokio::test]
    async fn a_refused_wider_topic_leaves_the_one_that_works_and_is_not_asked_for_again_and_again() {
        let (stand, points, hub, broker) = brokered("xrules-mqtt-refused-wide").await;
        let point = points.add("Seen".into(), String::new(), 0.0).unwrap().id;
        let narrow = hub.save(hearing(point, &broker, "walled/a")).unwrap().id;
        says(&hub, narrow, LISTENING).await;
        let wide = hub.save(hearing(point, &broker, "walled/#")).unwrap().id;
        says(&hub, wide, REFUSED_TOPIC).await;
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!((stand.subscribed(), stand.unsubscribed()), (vec!["walled/a".to_string(), "walled/#".to_string()], vec![]));
        says(&hub, narrow, LISTENING).await;
        // A new one under it asks the wide one again, and is asked for by itself once that was refused.
        hub.save(hearing(point, &broker, "walled/b")).unwrap();
        until("asked for itself", || stand.subscribed().contains(&"walled/b".to_string())).await;
        assert!(stand.unsubscribed().is_empty());
    }

    #[tokio::test]
    async fn a_broker_that_drops_every_connection_after_the_sign_in_is_not_connected() {
        let (stand, points, hub, broker) = brokered("xrules-mqtt-drops").await;
        *stand.mood.lock().unwrap() = BrokerMood::ThenDrop;
        let id = Uuid::parse_str(&broker).unwrap();
        let connected = points.of(id, What::Connected).unwrap();
        until("not connected", || points.values().get(&connected) == Some(&Now::Switch(false))).await;
        let more = stand.connections.load(Ordering::SeqCst) + 3;
        until("tried on", || stand.connections.load(Ordering::SeqCst) >= more).await;
        assert_eq!((points.values().get(&connected), hub.connectors.errors(id).len()), (Some(&Now::Switch(false)), 1));
    }

    #[tokio::test]
    async fn a_broker_that_hangs_is_noticed_while_messages_are_sent() {
        let (stand, _, hub, broker) = brokered("xrules-mqtt-hangs").await;
        until("connected", || stand.published().iter().any(|p| p.1 == "online")).await;
        *stand.mood.lock().unwrap() = BrokerMood::Silent;
        let id = Uuid::parse_str(&broker).unwrap();
        let settings = hub.connectors.get(id).unwrap().mqtt().unwrap();
        for _ in 0..30 {
            if stand.connections.load(Ordering::SeqCst) > 1 {
                break;
            }
            let _ = hub.publish(id, &settings, xmqtt::Message { topic: "x".into(), payload: vec![], qos: 0, retain: false }).await;
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert!(stand.connections.load(Ordering::SeqCst) > 1);
    }

    #[tokio::test]
    async fn a_broker_connector_switched_off_and_on_at_once_subscribes_again_and_a_new_name_does_not() {
        let (stand, points, hub, broker) = brokered("xrules-mqtt-switched").await;
        let level = heard_point(&hub, &broker, "Level", PointKind::Number, ("site/a", "", 0));
        until("subscribed", || stand.subscribed().len() == 1).await;
        let id = Uuid::parse_str(&broker).unwrap();
        {
            let kind = hub.connectors.get(id).unwrap().kind;
            let _editing = hub.store.editing();
            hub.connectors.edit(id, "Renamed".into(), true, kind).unwrap();
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!(stand.subscribed().len(), 1);
        // No look in between: the connection stays.
        change(&hub, &broker, false, None);
        change(&hub, &broker, true, None);
        until("subscribed again", || stand.subscribed().len() == 2).await;
        stand.send("site/a", "4", true);
        until("good", || state_at(&points, level) == State::Good).await;
        assert_eq!(stand.connections.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn after_a_change_of_the_broker_its_old_messages_start_nothing_and_nothing_is_sent_to_it() {
        let (stand, points, hub, broker) = brokered("xrules-mqtt-moved").await;
        let other = broker_stand_in().await;
        let point = points.add("Seen".into(), String::new(), 0.0).unwrap().id;
        let rule = hub.save(hearing(point, &broker, "a")).unwrap().id;
        says(&hub, rule, LISTENING).await;
        let id = Uuid::parse_str(&broker).unwrap();
        let old = hub.connectors.get(id).unwrap();
        let settings = old.mqtt().unwrap();
        let mut kind = old.kind.clone();
        let crate::connectors::Kind::Mqtt(m) = &mut kind else { panic!() };
        m.port = other.port.into();
        {
            let _editing = hub.store.editing();
            hub.connectors.edit(id, old.name.clone(), true, kind).unwrap();
        }
        // Before the next look: the old connection is still there.
        hub.message_came(id, &settings, "a", b"1", false, &mut Following::default());
        let _ = hub.publish(id, &settings, xmqtt::Message { topic: "x".into(), payload: vec![], qos: 0, retain: false }).await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        hub.flush();
        assert!(hub.store.rule_log(None, None, 10).is_empty());
        assert!(stand.published().iter().all(|p| p.0 != "x"));
    }

    #[test]
    fn a_rule_that_sends_what_it_waits_for_is_not_saved() {
        let (_, _, _, hub) = hub_on(temp_store("xrules-mqtt-loop"));
        let broker = to_broker(&hub, 1883);
        let mut rule = then(json!({ "kind": "mqttSend", "connector": broker, "topic": "a/b" }));
        rule.nodes[0] = hearing(Uuid::new_v4(), &broker, "a/+").nodes.remove(0);
        assert_eq!(hub.save(rule.clone()), Err(Refused::Invalid("\"Send MQTT message\" sends a message this rule waits for, so it would never end.".into())));
        // Over two rules.
        let other = |topic: &str, send: &str| {
            let mut rule = then(json!({ "kind": "mqttSend", "connector": broker, "topic": send }));
            rule.nodes[0] = hearing(Uuid::new_v4(), &broker, topic).nodes.remove(0);
            rule.id = Uuid::new_v4();
            rule
        };
        hub.save(other("x", "y")).unwrap();
        assert_eq!(hub.save(other("y", "x")), Err(Refused::Invalid("This rule and the rule “Door” would trigger each other without end.".into())));
        let meter = to_device(&hub, 502);
        rule.nodes[0] = serde_json::from_value(json!({ "id": "a", "x": 0, "y": 0, "kind": "mqtt", "connector": meter, "topic": "a" })).unwrap();
        assert_eq!(hub.save(rule), Err(Refused::Invalid("The connector of \"MQTT message arrives\" no longer exists. Choose another.".into())));
    }
}

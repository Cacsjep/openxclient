//! XRules (xengine.rs): the reading of the SNMP devices of the connectors, the writing of their values and the
//! listening for their traps. What is read goes to the data points (points.rs); how a reading and a connector fare goes
//! to the connectors.

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::{DateTime, Utc};
use tokio::net::UdpSocket;
use tokio::time::Instant;
use uuid::Uuid;

use super::session::{self, Ended, Session, FAULT};
use super::{picked_value, text_of, uses, Came, Fired, How, Moment, XRules, LOOK, NO_CONNECTOR, READ_ONLY, SECOND, UNFIT};
use crate::connectors::{Connector, Doing, Miss, FAILED_TIMES};
use crate::points::{Now, Point, PointKind};
use crate::xhttp::{self, Picked};
use crate::xmodbus::{Fault, Reckoned};
use crate::xrules::{applied, new_event, Kind, Node, Op, Rule};
use crate::xsnmp::{self, Agent, Item, Oid, Sort, Var};

/// As of Modbus devices: the next try after a failure, until `FAILED_TIMES` in a row failed, then the longer one.
const RETRY_EVERY: u32 = 5;
const FAILING_EVERY: u32 = 30;
/// A device nothing is read from is asked how long it is up after this many seconds.
const ASK_UPTIME_EVERY: u32 = 30;
/// Values a device did not give in one request are asked for one by one for this many seconds.
const APART_FOR: u32 = 600;
/// Packets a trap port takes in a second; the others are dropped.
pub(super) const TRAPS_A_SECOND: u32 = 50;
/// A port that could not be opened is tried again after this long.
const BIND_AGAIN: Duration = Duration::from_millis(if cfg!(test) { 200 } else { 30_000 });
/// The host of a connector is looked up anew after this long, and what is dropped at a port is told so often at most.
const LOOK_UP_EVERY: Duration = Duration::from_secs(60);
const DROPPED_TOLD_EVERY: Duration = Duration::from_secs(60);
const LOOK_UP_WITHIN: Duration = Duration::from_secs(3);
const NO_TRAP_PORT: &str = "The connector takes no traps: it has no port for them";
const NOT_FOUND: &str = "The host of the connector could not be looked up";

/// What the reading of a device keeps of a point from one reading to the next.
#[derive(Default)]
struct Polled {
    stamp: (DateTime<Utc>, DateTime<Utc>),
    /// Readings of this value in a row that failed.
    fails: u32,
    due: Option<Instant>,
    /// Until when it is read by itself: the device did not take one request for it and others.
    alone: Option<Instant>,
}

/// One value that is due.
struct Job {
    point: Uuid,
    modified: DateTime<Utc>,
    item: Item,
    kind: PointKind,
    of: String,
}

/// What a following of a device keeps between readings.
#[derive(Default)]
struct Reading {
    /// The connector as it was: after a change everything is read anew.
    stamp: DateTime<Utc>,
    polled: HashMap<Uuid, Polled>,
    /// Readings in a row that got no answer, and until when nothing is read.
    fails: u32,
    until: Option<Instant>,
    /// Of a device nothing is read from.
    asked_fails: u32,
    ask_at: Option<Instant>,
}

/// The following of one connector's device.
struct AgentSession {
    hub: Arc<XRules>,
    id: Uuid,
}

impl Session for AgentSession {
    fn name(&self) -> String {
        format!("XRules SNMP {}", self.id)
    }

    fn begin(&mut self) -> Option<bool> {
        self.waits().then_some(false)
    }

    async fn run(&mut self) -> Ended {
        self.hub.read_agent(self.id).await;
        Ended::Unwanted
    }

    fn panicked(&mut self) {
        if let Some((connector, _)) = self.hub.agent_of(self.id) {
            self.hub.connectors.said(self.id, connector.modified, 0, Some((Miss::Connect, FAULT)));
            self.hub.connectors.trouble(self.id, connector.modified, Doing::Connect, "", "", FAULT);
        }
    }

    fn waits(&mut self) -> bool {
        self.hub.agent_of(self.id).is_some()
    }

    fn forget(&mut self) {
        crate::log::forget("xrules", &format!("snmp {}", self.id));
    }
}

/// A connector whose traps are taken at a port, as it is looked up.
#[derive(Clone)]
struct Sender {
    connector: Uuid,
    name: String,
    modified: DateTime<Utc>,
    community: Vec<u8>,
    addresses: Vec<IpAddr>,
    looked: Instant,
}

/// The listening at one port for the traps of the connectors that name it.
struct TrapSession {
    hub: Arc<XRules>,
    port: u16,
    /// Why the port could not be opened.
    why: String,
}

impl Session for TrapSession {
    fn name(&self) -> String {
        format!("XRules SNMP traps {}", self.port)
    }

    fn begin(&mut self) -> Option<bool> {
        self.waits().then_some(false)
    }

    async fn run(&mut self) -> Ended {
        let bound = UdpSocket::bind((if cfg!(test) { "127.0.0.1" } else { "0.0.0.0" }, self.port)).await;
        let socket = match bound {
            Ok(socket) => socket,
            Err(why) => {
                let in_use = matches!(why.kind(), std::io::ErrorKind::AddrInUse | std::io::ErrorKind::PermissionDenied);
                let reason = if in_use { "another program uses it (Windows’ own SNMP Trap service holds 162 where it runs)" } else { "Windows did not allow it" };
                self.why = format!("Port {} cannot be opened: {reason}. It is tried again every 30 s", self.port);
                crate::log::trouble("xrules", &format!("snmp traps {}", self.port), &format!("the port for SNMP traps cannot be opened port={} {}", self.port, crate::log::kv("said", &why.to_string())));
                self.hub.say_of_traps(self.port, false, &self.why);
                self.hub.traps_trouble(self.port, Some(&self.why));
                return Ended::Failed(BIND_AGAIN);
            }
        };
        crate::log::recovered("xrules", &format!("snmp traps {}", self.port), &format!("listening for SNMP traps at port {}", self.port));
        self.hub.take_traps(self.port, socket).await;
        Ended::Unwanted
    }

    fn panicked(&mut self) {
        self.why = FAULT.to_string();
        self.hub.say_of_traps(self.port, false, FAULT);
        self.hub.traps_trouble(self.port, Some(FAULT));
    }

    fn waits(&mut self) -> bool {
        self.hub.wanted_trap_ports().contains(&self.port)
    }

    /// A node that is new while the port cannot be opened hears why.
    async fn pause(&mut self, until: Instant) {
        self.hub.say_of_traps(self.port, false, &self.why);
        tokio::time::sleep_until(until).await;
    }

    fn forget(&mut self) {
        self.hub.traps_trouble(self.port, None);
        crate::log::forget("xrules", &format!("snmp traps {}", self.port));
    }
}

/// The complete "A trap arrives" node.
fn waiting_trap(node: &Node) -> Option<&xsnmp::Waiting> {
    match &node.kind {
        Kind::SnmpTrap(waiting) if waiting.lacks().is_none() => Some(waiting),
        _ => None,
    }
}

impl XRules {
    // ---------- reading

    /// The connector when it is on and of an SNMP device.
    fn agent_of(&self, id: Uuid) -> Option<(Connector, Agent)> {
        let connector = self.connectors.get(id).filter(|c| c.enabled)?;
        let agent = connector.snmp()?;
        Some((connector, agent))
    }

    /// The connectors whose devices are read: every SNMP connector that is on.
    pub(super) fn wanted_agents(&self) -> Vec<Uuid> {
        self.connectors.list().into_iter().filter(|c| c.enabled && c.snmp().is_some()).map(|c| c.id).collect()
    }

    pub(super) async fn follow_agent(self: Arc<Self>, id: Uuid) {
        let healthy = self.live.pace.healthy;
        session::supervise(AgentSession { hub: self, id }, healthy).await;
    }

    /// One reading by hand: nothing is kept. Without a `kind` the value as the device has it.
    pub async fn snmp_now(&self, connector: Uuid, item: &Item, kind: Option<PointKind>) -> Result<String, String> {
        let agent = self.usable(&connector.to_string())?.snmp().ok_or(NO_CONNECTOR)?;
        let oid = item.object().map_err(Fault::said)?;
        let vars = self.snmp.get(&agent, &[oid]).await.map_err(Fault::said)?;
        let value = &vars.first().ok_or(xsnmp::NO_SUCH)?.value;
        let said = match kind {
            Some(kind) => text_of(&item.value(value, kind)?),
            None => value.shown(crate::points::TEXT_MOST).ok_or(xsnmp::NO_SUCH)?,
        };
        Ok(format!("{said} ({})", value.sort().word()))
    }

    /// The values under `start` of the device of a connector: nothing is kept.
    pub async fn walk_now(&self, connector: Uuid, start: &Oid) -> Result<xsnmp::Walked, String> {
        let agent = self.usable(&connector.to_string())?.snmp().ok_or(NO_CONNECTOR)?;
        self.snmp.walk(&agent, start).await.map_err(Fault::said)
    }

    /// The test of a connector: nothing of it counts for its state.
    pub async fn test_agent(&self, agent: &Agent) -> Result<String, String> {
        self.snmp.test(agent).await
    }

    /// The value of the connector that is due longest, with those one request reads along with it, else how long until
    /// one is due; none: it has no values.
    fn due_values(&self, connector: &Connector, reading: &Reading) -> Option<Result<Vec<Job>, Duration>> {
        let now = Instant::now();
        let mut all: Vec<(Option<Instant>, bool, Job)> = vec![];
        for point in self.points.read_points(connector.id) {
            let Some(item) = point.item().cloned() else { continue };
            let known = reading.polled.get(&point.id).filter(|p| p.stamp == (point.modified, connector.modified));
            let own = if self.again().contains(&point.id) { None } else { known.and_then(|p| p.due) };
            let alone = reading.fails > 0 || known.is_some_and(|p| p.fails > 0 || p.alone.is_some_and(|until| until > now));
            all.push((own.max(reading.until), alone, Job { point: point.id, modified: point.modified, item, kind: point.kind, of: point.name }));
        }
        let at = all.iter().enumerate().min_by_key(|(_, (due, ..))| *due)?.0;
        let (due, alone, first) = all.swap_remove(at);
        let wait = due.map_or(Duration::ZERO, |due| due.saturating_duration_since(now));
        if !wait.is_zero() {
            return Some(Err(wait));
        }
        let mut jobs = vec![first];
        if !alone {
            // One that is due within half its time comes along, so that they keep in step.
            let soon = |due: Option<Instant>, job: &Job| due.is_none_or(|due| due <= now + SECOND * job.item.every / 2);
            jobs.extend(all.into_iter().filter(|(due, alone, job)| !alone && soon(*due, job)).map(|(.., job)| job).take(xsnmp::GROUP_AT_MOST - 1));
        }
        let mut again = self.again();
        for job in &jobs {
            again.remove(&job.point);
        }
        drop(again);
        Some(Ok(jobs))
    }

    /// Reads the values of one connector, those due together in one request, as long as it is on.
    async fn read_agent(&self, id: Uuid) {
        let mut reading = Reading::default();
        let key = format!("snmp {id}");
        while let Some((connector, agent)) = self.agent_of(id) {
            if reading.stamp != connector.modified {
                reading = Reading { stamp: connector.modified, ..Reading::default() };
            }
            let mut jobs = match self.due_values(&connector, &reading) {
                Some(Ok(jobs)) => jobs,
                Some(Err(wait)) => {
                    tokio::time::sleep(wait.min(LOOK)).await;
                    continue;
                }
                None => {
                    self.ask_uptime(&connector, &agent, &mut reading).await;
                    continue;
                }
            };
            let started = Instant::now();
            let mut got = self.get_jobs(&agent, &jobs).await;
            if jobs.len() > 1 && matches!(got, Err(Fault::Device(_))) {
                // The device says no to the request: each is asked for by itself.
                for job in &jobs {
                    Self::polled_of(&mut reading.polled, job, connector.modified).alone = Some(started + SECOND * APART_FOR);
                }
                jobs.truncate(1);
                got = self.get_jobs(&agent, &jobs).await;
            }
            match &got {
                Err(Fault::Link(said) | Fault::Unreachable(said)) => {
                    reading.fails = reading.fails.saturating_add(1);
                    let wait = if reading.fails >= FAILED_TIMES { FAILING_EVERY } else { RETRY_EVERY };
                    reading.until = Some(started + SECOND * wait);
                    crate::log::trouble("xrules", &key, &format!("an SNMP device cannot be read {} {}", crate::log::kv("device", &agent.device()), crate::log::kv("said", said)));
                }
                Err(Fault::Device(_)) => (reading.fails, reading.until) = (0, None),
                Ok(_) => {
                    (reading.fails, reading.until) = (0, None);
                    crate::log::recovered("xrules", &key, &format!("reading the SNMP device {}", agent.device()));
                }
            }
            self.reached(connector.id, connector.modified, 0, got.as_ref().err());
            let dead = reading.fails >= FAILED_TIMES;
            for (at, job) in jobs.into_iter().enumerate() {
                let var = got.as_ref().map_err(Fault::clone).and_then(|vars| vars.get(at).ok_or_else(|| Fault::Link(xsnmp::NO_SUCH.to_string())));
                self.was_asked(&connector, job, started, var, dead, &mut reading.polled);
            }
            if dead {
                for point in self.points.read_points(id) {
                    self.points.not_current(point.id, false);
                }
            }
        }
    }

    async fn get_jobs(&self, agent: &Agent, jobs: &[Job]) -> Result<Vec<Var>, Fault> {
        let oids = jobs.iter().map(|job| job.item.object()).collect::<Result<Vec<_>, _>>()?;
        self.snmp.get(agent, &oids).await
    }

    fn polled_of<'a>(polled: &'a mut HashMap<Uuid, Polled>, job: &Job, connector: DateTime<Utc>) -> &'a mut Polled {
        let stamp = (job.modified, connector);
        let state = polled.entry(job.point).or_default();
        if state.stamp != stamp {
            *state = Polled { stamp, ..Polled::default() };
        }
        state
    }

    /// What came of a reading of one value: the point is told, or after `FAILED_TIMES` in a row it is not current.
    fn was_asked(&self, connector: &Connector, job: Job, started: Instant, got: Result<&Var, Fault>, dead: bool, polled: &mut HashMap<Uuid, Polled>) {
        // Not of a connector or a point that was changed or switched meanwhile.
        if self.connectors.get(connector.id).is_none_or(|c| c.modified != connector.modified) || self.points.get(job.point).is_none_or(|p| p.modified != job.modified) {
            return;
        }
        let value = got.and_then(|var| {
            self.keep_sort(job.point, [job.modified, connector.modified], var.value.sort());
            job.item.value(&var.value, job.kind).map_err(Fault::Device)
        });
        self.connectors.in_use(connector.id, &self.units_of(connector.id));
        // Whether the device was reached is told once for the request, by who sent it: a request of twenty values
        // that nobody answers is one failure, not twenty.
        match value.as_ref().err() {
            Some(Fault::Unreachable(_)) => {}
            Some(Fault::Device(said) | Fault::Link(said)) => self.connectors.trouble(connector.id, connector.modified, Doing::Read, &job.point.to_string(), &job.of, said),
            None => self.connectors.went_well(connector.id, connector.modified, Doing::Read, &job.point.to_string()),
        }
        let state = Self::polled_of(polled, &job, connector.modified);
        let every = job.item.every;
        let (every, failed) = match &value {
            Ok(_) => {
                state.fails = 0;
                (every, false)
            }
            Err(_) => {
                state.fails = state.fails.saturating_add(1);
                let failed = state.fails >= FAILED_TIMES || dead;
                (if failed { every.max(FAILING_EVERY) } else { every.min(RETRY_EVERY) }, failed)
            }
        };
        state.due = Some(started + SECOND * every);
        match value {
            Ok(value) => self.points.tell_read(job.point, job.modified, value),
            Err(_) if failed => self.points.not_current(job.point, false),
            Err(_) => {}
        }
    }

    /// Asks a device nothing is read from how long it is up when that is due, and else waits a moment.
    async fn ask_uptime(&self, connector: &Connector, agent: &Agent, reading: &mut Reading) {
        let started = Instant::now();
        if let Some(wait) = reading.ask_at.map(|due| due.saturating_duration_since(started)).filter(|wait| !wait.is_zero()) {
            tokio::time::sleep(wait.min(LOOK)).await;
            return;
        }
        // A device that says no answers all the same.
        let fault = self.snmp.get(agent, &[Oid(xsnmp::UPTIME.to_vec())]).await.err().filter(|why| !matches!(why, Fault::Device(_)));
        let key = format!("snmp {}", connector.id);
        match &fault {
            Some(why) => crate::log::trouble("xrules", &key, &format!("an SNMP device cannot be read {} {}", crate::log::kv("device", &agent.device()), crate::log::kv("said", &why.clone().said()))),
            None => crate::log::recovered("xrules", &key, &format!("reaching the SNMP device {}", agent.device())),
        }
        reading.asked_fails = if fault.is_some() { reading.asked_fails.saturating_add(1) } else { 0 };
        let every = if (1..FAILED_TIMES).contains(&reading.asked_fails) { RETRY_EVERY } else { ASK_UPTIME_EVERY };
        reading.ask_at = Some(started + SECOND * every);
        // One that got its first data point meanwhile is said by that.
        if self.points.read_points(connector.id).is_empty() {
            self.only_reached(connector, fault.as_ref());
        }
    }

    // ---------- writing

    fn sorts(&self) -> std::sync::MutexGuard<'_, super::Sorts> {
        self.sorts.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The type the value of a point had when it was last read, of the point and its connector as they were then: a
    /// number is written with it.
    fn keep_sort(&self, point: Uuid, stamp: [DateTime<Utc>; 2], sort: Sort) {
        if sort == Sort::Missing {
            return;
        }
        let mut sorts = self.sorts();
        if sorts.len() >= crate::points::CONNECTOR_POINTS_AT_MOST && !sorts.contains_key(&point) {
            // Those of points that are gone.
            sorts.retain(|id, _| self.points.get(*id).is_some());
        }
        sorts.insert(point, (stamp, sort));
    }

    /// A "Data point" action on a value of an SNMP device: what it asks is written to the device; the point is not set
    /// here, it is read at once. Entered in Activity as `write_point` does.
    pub(super) async fn set_snmp(&self, rule: &Rule, node: &Node, how: &How, picks: &[Picked], point: Point, (op, number, text, from): (Op, f64, Option<&str>, Option<&str>)) -> Result<String, String> {
        let source = point.source.ok_or(READ_ONLY)?;
        let item = point.item().filter(|i| i.writable).cloned().ok_or(READ_ONLY)?;
        let connector = self.usable(&source.connector.to_string())?;
        let agent = connector.snmp().ok_or(NO_CONNECTOR)?;
        let oid = item.object().map_err(Fault::said)?;
        let at = format!("{}/{}", rule.id, node.id);
        // What a rule filled in stays a place: it came from outside.
        let what = |wanted: Option<&Now>| match (from, text, wanted) {
            (Some(from), ..) => format!("{{{from}}}"),
            (None, Some(template), _) => format!("“{template}”"),
            (None, None, Some(wanted)) => wanted.to_string(),
            (None, None, None) => match op {
                Op::Up => "up".to_string(),
                Op::Down => "down".to_string(),
                _ => number.to_string(),
            },
        };
        if let Some(why) = self.not_connected(connector.id, "device") {
            self.again().insert(point.id);
            self.connectors.trouble(connector.id, connector.modified, Doing::Write, &at, &point.name, &why);
            let result: Result<(), String> = Err(why.clone());
            self.enter_write(rule, node, how, "SNMP written", &result, || item.detail(&connector.name, &agent, &what(None)));
            return Err(why);
        }
        let counting = from.is_none() && matches!(op, Op::Up | Op::Down);
        let wanted = if counting { None } else { Some(match from {
            Some(from) => picked_value(point.kind, from, picks)?,
            None => self.wanted_of(rule, how, picks, &point, (op, number, text, from)).await?,
        }) };
        let sort = self.sorts().get(&point.id).filter(|(stamp, _)| *stamp == [point.modified, connector.modified]).map(|(_, sort)| *sort);
        // A text is a text whatever was there; a number needs the type, and counting what is there now.
        let direct = wanted.as_ref().and_then(|wanted| match wanted {
            Now::Text(_) => Some((wanted, Sort::Bytes)),
            _ => sort.map(|sort| (wanted, sort)),
        });
        let (wanted, said, result) = match direct {
            Some((wanted, sort)) => {
                let (value, said) = item.ask(wanted, from, sort)?;
                let result = self.snmp.set(&agent, &oid, value).await;
                (wanted.clone(), said, result)
            }
            None => {
                let reckon = |held: &xsnmp::Val| -> Result<(xsnmp::Val, (Now, String)), String> {
                    let wanted = match &wanted {
                        Some(wanted) => wanted.clone(),
                        None => applied(op, number, None, &item.value(held, point.kind)?).ok_or(UNFIT)?,
                    };
                    let (value, said) = item.ask(&wanted, from, held.sort())?;
                    Ok((value, (wanted, said)))
                };
                match self.snmp.change(&agent, &oid, reckon).await {
                    Reckoned::Written((wanted, said), result) => (wanted, said, result),
                    Reckoned::Unfit(why) => return Err(why),
                    Reckoned::Unread(why) => {
                        self.exchanged(connector.id, connector.modified, 0, Doing::Write, &at, &point.name, Some(&why));
                        return Err(why.said());
                    }
                }
            }
        };
        // Also after a failure: it may have been written all the same.
        self.again().insert(point.id);
        self.exchanged(connector.id, connector.modified, 0, Doing::Write, &at, &point.name, result.as_ref().err());
        let result = result.map_err(Fault::said);
        self.enter_write(rule, node, how, "SNMP written", &result, || item.detail(&connector.name, &agent, &what(Some(&wanted))));
        result.map(|_| said)
    }

    // ---------- traps

    /// The connectors that are on whose traps a rule that is on waits for, each with its port.
    fn trapping(&self) -> Vec<(Connector, u16)> {
        let listening = self.nodes_on(|node| waiting_trap(node).is_some());
        self.connectors
            .list()
            .into_iter()
            .filter(|c| c.enabled)
            .filter_map(|c| c.trap_port().map(|port| (c, port)))
            .filter(|(c, _)| listening.iter().any(|(rule, at)| rule.nodes.get(*at).is_some_and(|node| uses(node, c.id))))
            .collect()
    }

    pub(super) fn wanted_trap_ports(&self) -> std::collections::HashSet<u16> {
        self.trapping().into_iter().map(|(_, port)| port).collect()
    }

    /// The nodes whose connector has no port for traps say so: nothing listens for them.
    pub(super) fn say_of_no_port(&self) {
        self.say_of_nodes(|node| {
            let waiting = waiting_trap(node)?;
            let connector = self.connectors.get(Uuid::parse_str(&waiting.connector).ok()?)?;
            (connector.enabled && connector.snmp().is_some() && connector.trap_port().is_none()).then(|| (false, NO_TRAP_PORT.to_string()))
        });
    }

    /// What the nodes of the connectors of `port` say.
    fn say_of_traps(&self, port: u16, ok: bool, said: &str) {
        let at: Vec<Uuid> = self.trapping().into_iter().filter(|(_, p)| *p == port).map(|(c, _)| c.id).collect();
        self.say_of_nodes(|node| at.iter().any(|id| waiting_trap(node).is_some() && uses(node, *id)).then(|| (ok, said.to_string())));
    }

    /// "Last error" of the connectors of `port`: why it cannot be listened at, or that this is over.
    fn traps_trouble(&self, port: u16, why: Option<&str>) {
        for connector in self.connectors.list().into_iter().filter(|c| c.enabled && c.trap_port() == Some(port)) {
            match why {
                Some(why) => self.connectors.trouble(connector.id, connector.modified, Doing::Listen, "traps", "traps", why),
                None => self.connectors.went_well(connector.id, connector.modified, Doing::Listen, "traps"),
            }
        }
    }

    pub(super) async fn follow_traps(self: Arc<Self>, port: u16) {
        let healthy = self.live.pace.healthy;
        session::supervise(TrapSession { hub: self, port, why: String::new() }, healthy).await;
    }

    /// Whose traps are taken at `port` now: a host is looked up when its connector is new or changed, and now and then.
    /// A look-up that fails leaves the addresses that were known.
    async fn senders_of(&self, port: u16, mut before: Vec<Sender>) -> Vec<Sender> {
        let mut now = vec![];
        for (connector, _) in self.trapping().into_iter().filter(|(_, p)| *p == port) {
            let known = before.iter().position(|s| s.connector == connector.id && s.modified == connector.modified).map(|at| before.swap_remove(at));
            let known = match known {
                Some(known) if known.looked.elapsed() < if known.addresses.is_empty() { LOOK * 5 } else { LOOK_UP_EVERY } => {
                    now.push(known);
                    continue;
                }
                known => known,
            };
            let Some(agent) = connector.snmp() else { continue };
            let looked = tokio::time::timeout(LOOK_UP_WITHIN, xhttp::resolve(&agent.host, 0)).await;
            let addresses = match (looked.ok().and_then(Result::ok), known) {
                (Some(found), _) => found.into_iter().map(|a| a.ip().to_canonical()).collect(),
                (None, known) => known.map(|s| s.addresses).unwrap_or_default(),
            };
            let community = agent.community.open().unwrap_or_default().into_bytes();
            now.push(Sender { connector: connector.id, name: connector.name, modified: connector.modified, community, addresses, looked: Instant::now() });
        }
        now
    }

    /// Takes what comes at the port until no rule waits for it. A packet starts something only when it came from the
    /// address of a connector and carries its community; all else is dropped without an answer. The hosts are looked
    /// up beside the taking, so a name that is slow to look up holds no trap back.
    async fn take_traps(self: &Arc<Self>, port: u16, socket: UdpSocket) {
        let senders: Mutex<Vec<Sender>> = Mutex::new(vec![]);
        let dropped = AtomicU64::new(0);
        tokio::select! {
            () = self.look_at_senders(port, &senders, &dropped) => {}
            () = self.receive_traps(&socket, &senders, &dropped) => {}
        }
    }

    /// Ends when no rule waits for a trap at the port any more.
    async fn look_at_senders(&self, port: u16, senders: &Mutex<Vec<Sender>>, dropped: &AtomicU64) {
        let mut told = None::<Instant>;
        let mut look = tokio::time::interval(LOOK);
        loop {
            look.tick().await;
            if !self.wanted_trap_ports().contains(&port) {
                return;
            }
            let before = senders.lock().unwrap().clone();
            let now = self.senders_of(port, before).await;
            self.traps_trouble(port, None);
            let listening = format!("Listening on port {port}");
            self.say_of_nodes(|node| {
                let waiting = waiting_trap(node)?;
                let sender = now.iter().find(|s| Uuid::parse_str(&waiting.connector) == Ok(s.connector))?;
                Some(if sender.addresses.is_empty() { (false, NOT_FOUND.to_string()) } else { (true, listening.clone()) })
            });
            *senders.lock().unwrap() = now;
            if dropped.load(Ordering::Relaxed) > 0 && told.is_none_or(|at| at.elapsed() >= DROPPED_TOLD_EVERY) {
                let count = dropped.swap(0, Ordering::Relaxed);
                crate::info!("packets at the port for SNMP traps were dropped port={port} count={count}");
                told = Some(Instant::now());
            }
        }
    }

    async fn receive_traps(self: &Arc<Self>, socket: &UdpSocket, senders: &Mutex<Vec<Sender>>, dropped: &AtomicU64) {
        // One more than a packet may have, to see that it is longer.
        let mut buffer = vec![0u8; xsnmp::PACKET_AT_MOST + 1];
        let mut second = (Instant::now(), 0u32);
        loop {
            let got = socket.recv_from(&mut buffer).await;
            if second.0.elapsed() >= Duration::from_secs(1) {
                second = (Instant::now(), 0);
            }
            second.1 = second.1.saturating_add(1);
            // One too large for the buffer is an error on Windows.
            let Ok((got, from)) = got else {
                dropped.fetch_add(1, Ordering::Relaxed);
                tokio::time::sleep(Duration::from_millis(10)).await;
                continue;
            };
            let trap = (second.1 <= TRAPS_A_SECOND).then(|| buffer.get(..got).and_then(xsnmp::trap_of)).flatten();
            let Some((community, trap)) = trap else {
                dropped.fetch_add(1, Ordering::Relaxed);
                continue;
            };
            let from = from.ip().to_canonical();
            let of: Vec<(Uuid, DateTime<Utc>, String)> = {
                let senders = senders.lock().unwrap();
                let fit = senders.iter().filter(|s| !s.community.is_empty() && s.addresses.contains(&from) && xhttp::same(&s.community, &community));
                fit.map(|s| (s.connector, s.modified, s.name.clone())).collect()
            };
            if of.is_empty() {
                dropped.fetch_add(1, Ordering::Relaxed);
            }
            for (connector, modified, name) in of {
                self.trap_came(connector, modified, &name, &trap);
            }
        }
    }

    /// A trap of a connector came: every node of a rule that is on that waits for it starts its rule.
    fn trap_came(self: &Arc<Self>, connector: Uuid, modified: DateTime<Utc>, name: &str, trap: &xsnmp::Trap) {
        // Not of a connector that was changed or switched meanwhile.
        if self.connectors.get(connector).is_none_or(|c| !c.enabled || c.modified != modified) {
            return;
        }
        let found: Vec<(Arc<Rule>, usize, Vec<Picked>)> = self
            .nodes_on(|node| waiting_trap(node).is_some_and(|w| w.takes(trap)) && uses(node, connector))
            .into_iter()
            .filter_map(|(rule, at)| {
                let picks = waiting_trap(rule.nodes.get(at)?)?.pick(trap);
                Some((rule, at, picks))
            })
            .collect();
        if found.is_empty() {
            return;
        }
        let values = self.points.values();
        // One trap, however many nodes wait for it.
        let now = Moment { event: new_event(), ..super::now_at(Utc::now().timestamp_millis(), &values) };
        let held = self.held();
        let found: Vec<Fired> = found
            .into_iter()
            .filter_map(|(seen, at, picks)| {
                // Not for a rule that was switched off or saved meanwhile.
                held.get(&seen.id).filter(|l| l.rule.enabled && l.rule.modified == seen.modified)?;
                let node = seen.nodes.get(at)?;
                // Its row of the feed and the row of its run carry the same.
                let request = Uuid::new_v4().simple().to_string();
                let by = Came { kind: "snmpTrap", id: request, event: String::new(), source: String::new(), said: Some((trap.oid.to_string(), name.to_string())) };
                Some(Fired { rule: seen.id, node: node.id.clone(), picks, came: Arc::new(by) })
            })
            .collect();
        self.fire_nodes(held, found, now, None);
    }
}

//! XRules (xengine.rs): the reading of the Modbus devices of the connectors. What is read goes to the data points
//! (points.rs); how a read, a unit and a connector fare goes to the connectors.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, Utc};
use uuid::Uuid;

use super::session::{self, Ended, Session, FAULT};
use super::{text_of, XRules, LOOK, NO_CONNECTOR, SECOND};
use crate::connectors::{Connector, Doing, Miss, FAILED_TIMES};
use crate::points::Now;
use crate::xmodbus::{self, Fault, Register};

/// After a reading that failed the next try comes after this long at most, until `FAILED_TIMES` in a row failed.
const RETRY_EVERY: u32 = 5;
/// After `FAILED_TIMES` readings in a row that failed, this many seconds lie between tries: of a unit
/// that gives no answer for all its points together, of a point the device says no to for that one.
const FAILING_EVERY: u32 = 30;
/// A device nothing is read from is tried after this many seconds, so that its connectors say how it is.
const KNOCK_EVERY: u32 = 30;
/// Values a device did not give in one request are asked for one by one for this many seconds.
const APART_FOR: u32 = 600;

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
pub(super) struct Job {
    pub(super) point: Uuid,
    /// Of the point as it was when the reading began.
    pub(super) modified: DateTime<Utc>,
    pub(super) register: Register,
    /// What the point is called.
    pub(super) of: String,
    /// The point's connector, as it was when the reading began.
    pub(super) connector: Uuid,
    pub(super) connector_modified: DateTime<Utc>,
    pub(super) target: xmodbus::Target,
}

/// What the reading of a device keeps of one of its units: readings in a row that got no answer,
/// and until when none of its points is read.
#[derive(Default)]
struct Unit {
    fails: u32,
    until: Option<tokio::time::Instant>,
}

/// The addresses the readings take together: the first, and the one after the last.
pub(super) fn span_of(jobs: &[Job]) -> (u32, u32) {
    let spans = || jobs.iter().map(|job| job.register.span());
    (spans().map(|(from, _)| from).min().unwrap_or(0), spans().map(|(_, to)| to).max().unwrap_or(0))
}

/// `jobs`, one reading, with those of `others` that one request reads along with it: of the same connector, unit and
/// table, and without an address in between that nobody asked for, which the device may not have.
pub(super) fn with_neighbours(mut jobs: Vec<Job>, mut others: Vec<Job>) -> Vec<Job> {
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

/// The following of one device: one session reads it for as long as a connector leads there.
struct DeviceSession {
    hub: Arc<XRules>,
    device: String,
}

impl Session for DeviceSession {
    fn name(&self) -> String {
        format!("XRules Modbus {}", self.device)
    }

    fn begin(&mut self) -> Option<bool> {
        self.waits().then_some(false)
    }

    async fn run(&mut self) -> Ended {
        self.hub.read_device(&self.device).await;
        Ended::Unwanted
    }

    fn panicked(&mut self) {
        for (connector, _) in self.hub.leading_to(&self.device) {
            for unit in self.hub.units_of(connector.id) {
                self.hub.connectors.said(connector.id, connector.modified, unit, Some((Miss::Connect, FAULT)));
            }
            self.hub.connectors.trouble(connector.id, connector.modified, Doing::Connect, "", "", FAULT);
        }
    }

    fn waits(&mut self) -> bool {
        !self.hub.leading_to(&self.device).is_empty()
    }

    fn forget(&mut self) {
        crate::log::forget("xrules", &format!("modbus {}", self.device));
    }
}

impl XRules {
    /// One reading of a register of a connector by hand: nothing is kept.
    pub async fn read_now(&self, connector: Uuid, register: &Register) -> Result<String, String> {
        let target = self.usable(&connector.to_string())?.modbus().ok_or(NO_CONNECTOR)?;
        self.modbus.read(&target, register).await.map(|value| text_of(&value)).map_err(Fault::said)
    }

    /// The devices of the connectors that are on, also of those nothing is read from.
    pub(super) fn polled_devices(&self) -> HashSet<String> {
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

    /// Follows one device as long as a connector that is on leads there.
    pub(super) async fn follow_device(self: Arc<Self>, device: String) {
        let healthy = self.live.pace.healthy;
        session::supervise(DeviceSession { hub: self, device }, healthy).await;
    }

    /// Reads the points of one device, neighbours in one request and the requests one after another, as long as a
    /// connector that is on leads there. One nothing is read from is only tried.
    async fn read_device(&self, device: &str) {
        let trouble = |unit: u32| format!("modbus {device} unit {unit}");
        let mut units: HashMap<u32, Unit> = HashMap::new();
        let mut polled: HashMap<Uuid, Polled> = HashMap::new();
        let mut knocked = Knocked::default();
        loop {
            let jobs = match self.next_reading(device, &units, &polled) {
                Some(Ok(jobs)) => jobs,
                Some(Err(wait)) => {
                    tokio::time::sleep(wait.min(LOOK)).await;
                    continue;
                }
                None if self.knock(device, &mut knocked).await => continue,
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
                    crate::log::trouble("xrules", &trouble(number), &format!("a Modbus device cannot be read {} unit={number} {}", crate::log::kv("device", device), crate::log::kv("said", said)));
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
                self.was_read(device, job, started, value, dead, &mut polled);
            }
        }
        for unit in units.into_keys() {
            crate::log::forget("xrules", &trouble(unit));
        }
        crate::log::forget("xrules", &format!("modbus {device}"));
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
    pub(super) fn only_reached(&self, connector: &Connector, fault: Option<&Fault>) {
        self.connectors.in_use(connector.id, &HashSet::from([0]));
        self.reached(connector.id, connector.modified, 0, fault);
    }

    /// What an exchange with a Modbus device says of its connector: whether it is
    /// connected, and what went wrong.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn exchanged(&self, connector: Uuid, modified: DateTime<Utc>, unit: u32, doing: Doing, at: &str, of: &str, fault: Option<&Fault>) {
        self.reached(connector, modified, unit, fault);
        match fault {
            // Told by `reached`, as a trouble of connecting.
            Some(Fault::Unreachable(_)) => {}
            Some(Fault::Device(said) | Fault::Link(said)) => self.connectors.trouble(connector, modified, doing, at, of, said),
            None => self.connectors.went_well(connector, modified, doing, at),
        }
    }

    /// Whether an exchange with a unit got to the device of a connector.
    pub(super) fn reached(&self, connector: Uuid, modified: DateTime<Utc>, unit: u32, fault: Option<&Fault>) {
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
        #[cfg(test)]
        assert!(job.of != "panic", "a fault of a session, made by a test");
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
}

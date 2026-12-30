//! XRules (xengine.rs): the held connections to the MQTT brokers of the connectors, with what is subscribed for the
//! rules and the data points, and what is published over them.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, Utc};
use tokio::sync::{mpsc, oneshot};
use uuid::Uuid;

use super::session::{self, Ended, Session, FAULT};
use super::{uses, waiting_of, XRules, LOOK, NO_CONNECTOR, RUNS_AT_ONCE, SECOND};
use crate::connectors::{Doing, Miss, FAILED_TIMES};
use crate::points::{Point, PointKind, State};
use crate::xmqtt::{self, REFUSED_TOPIC};
use crate::xrules::Rule;

/// PINGREQ after this long without sending, and without a byte this long after it the connection is broken.
const PING_AFTER: Duration = Duration::from_millis(if cfg!(test) { 300 } else { 20_000 });
const PONG_WITHIN: Duration = Duration::from_millis(if cfg!(test) { 1000 } else { 10_000 });
/// A broker or a server that refused the sign-in is not asked again sooner.
pub(super) const REFUSED_AT_LEAST: Duration = Duration::from_millis(if cfg!(test) { 500 } else { 60_000 });
/// What an "MQTT message arrives" node says while its topic is subscribed.
pub(super) const LISTENING: &str = "Listening";

/// What following a broker keeps of its data points, over its connections.
#[derive(Default)]
pub(super) struct Following {
    /// When each last got a value, for those that get old without one.
    heard: HashMap<Uuid, tokio::time::Instant>,
    /// Those that got one since their topic was asked for on this connection: a kept message that comes again, because
    /// another one was asked for, may be older than what they have.
    filled: HashSet<Uuid>,
}

/// A message on its way to a held connection, with where the answer goes.
pub(super) struct Outgoing {
    message: xmqtt::Message,
    answer: oneshot::Sender<Result<String, String>>,
}

impl Outgoing {
    fn not_sent(self, why: &str) {
        // Whoever gave up hears nothing any more.
        let _ = self.answer.send(Err(format!("Not connected to the broker: {why}")));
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

/// The following of one broker: a session is one held connection.
struct BrokerSession {
    hub: Arc<XRules>,
    id: Uuid,
    /// The messages to be published, over all sessions.
    outbox: mpsc::Receiver<Outgoing>,
    following: Following,
    /// Connections in a row that the broker had taken before they were lost, without one that held.
    opened: u32,
    /// The broker and how often its connector was switched, as the session before was of them.
    of: Option<(xmqtt::Broker, u64)>,
    /// What this session is of.
    broker: Option<(xmqtt::Broker, DateTime<Utc>)>,
    /// Why the last one failed, for what is to be published while it is waited.
    said: String,
}

impl Session for BrokerSession {
    fn name(&self) -> String {
        format!("XRules MQTT {}", self.id)
    }

    fn begin(&mut self) -> Option<bool> {
        let (broker, modified) = self.hub.broker_of(self.id)?;
        // Another broker, or a connector switched meanwhile, has not failed yet.
        let now = (broker.clone(), self.hub.connectors.restarts(self.id));
        let anew = self.of.as_ref() != Some(&now);
        if anew {
            (self.of, self.opened) = (Some(now), 0);
        }
        self.broker = Some((broker, modified));
        Some(anew)
    }

    async fn run(&mut self) -> Ended {
        let Some((broker, modified)) = self.broker.clone() else { return Ended::Unwanted };
        let id = self.id;
        // Ended in order: the connector or what is needed changed.
        let Err(failed) = self.hub.broker_connection(id, &broker, &mut self.outbox, &mut self.following, &mut self.opened).await else { return Ended::Again };
        crate::log::trouble("xrules", &format!("mqtt {id}"), &format!("an MQTT broker cannot be used {} {}", crate::log::kv("broker", &broker.address()), crate::log::kv("said", &failed.said)));
        let miss = if failed.refused_sign_in { Miss::SignIn } else { Miss::Connect };
        self.hub.connectors.said(id, modified, 0, Some((miss, &failed.said)));
        self.hub.connectors.trouble(id, modified, Doing::Connect, "", "", &failed.said);
        self.hub.say_of_broker(id, |_| Some((false, failed.said.clone())));
        self.said = failed.said;
        Ended::Failed(if failed.refused_sign_in { REFUSED_AT_LEAST } else { Duration::ZERO })
    }

    fn panicked(&mut self) {
        // It may be half changed.
        self.following = Following::default();
        self.said = FAULT.to_string();
        let Some((_, modified)) = self.broker else { return };
        self.hub.connectors.said(self.id, modified, 0, Some((Miss::Connect, FAULT)));
        self.hub.connectors.trouble(self.id, modified, Doing::Connect, "", "", FAULT);
        self.hub.say_of_broker(self.id, |_| Some((false, FAULT.to_string())));
    }

    fn waits(&mut self) -> bool {
        self.broker.as_ref().is_some_and(|(broker, _)| self.hub.still_wanted(self.id, broker))
    }

    async fn pause(&mut self, until: tokio::time::Instant) {
        tokio::select! {
            Some(out) = self.outbox.recv() => out.not_sent(&self.said),
            _ = tokio::time::sleep_until(until) => {}
        }
    }

    fn forget(&mut self) {
        while let Ok(out) = self.outbox.try_recv() {
            out.not_sent("The connection was ended");
        }
        crate::log::forget("xrules", &format!("mqtt {}", self.id));
        crate::log::forget("xrules", &format!("mqtt large {}", self.id));
    }
}

impl XRules {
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
    pub(super) fn wanted_brokers(&self) -> HashSet<Uuid> {
        self.connectors.list().into_iter().filter(|c| c.enabled && c.mqtt().is_some()).map(|c| c.id).collect()
    }

    /// The broker a connection is to be held to, with when its connector was last changed.
    pub(super) fn broker_of(&self, id: Uuid) -> Option<(xmqtt::Broker, DateTime<Utc>)> {
        let connector = self.connectors.get(id).filter(|c| c.enabled)?;
        Some((connector.mqtt()?, connector.modified))
    }

    /// Whether the connection to `broker` is still the one that is wanted.
    fn still_wanted(&self, id: Uuid, broker: &xmqtt::Broker) -> bool {
        self.broker_of(id).is_some_and(|(wanted, _)| wanted == *broker)
    }

    /// The complete "MQTT message arrives" nodes of rules that are on of a connector.
    pub(super) fn listening(&self, connector: Uuid) -> Vec<(Arc<Rule>, usize)> {
        self.nodes_on(|node| waiting_of(node).is_some() && uses(node, connector))
    }

    /// What the nodes that wait at a broker say, by their topic.
    fn say_of_broker(&self, connector: Uuid, said: impl Fn(&str) -> Option<(bool, String)>) {
        self.say_of_nodes(|node| waiting_of(node).filter(|_| uses(node, connector)).and_then(|w| said(&w.topic)));
    }

    /// Holds the connection to a broker as long as a rule needs it, connecting again after one that ended.
    pub(super) async fn follow_broker(self: Arc<Self>, id: Uuid, outbox: mpsc::Receiver<Outgoing>) {
        let healthy = self.live.pace.healthy;
        session::supervise(BrokerSession { hub: self, id, outbox, following: Following::default(), opened: 0, of: None, broker: None, said: String::new() }, healthy).await;
    }

    /// The broker, or a server whose connection is held, took a connection, the `opened`th in a row that has not held yet (0: it holds). The trouble goes on
    /// until one holds, so that one that comes and goes is told once.
    pub(super) fn held_answers(&self, id: Uuid, modified: DateTime<Utc>, opened: u32) {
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
            self.held_answers(id, modified, *opened);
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
                    self.held_answers(id, modified, *opened);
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

    /// What the data points of a topic take of its message; one that finds no value of its kind keeps its own.
    pub(super) fn points_heard(&self, connector: Uuid, modified: DateTime<Utc>, points: Vec<Point>, message: &xmqtt::Arrived, kept: bool, following: &mut Following) {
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
    pub(super) async fn publish(&self, connector: Uuid, broker: &xmqtt::Broker, message: xmqtt::Message) -> Result<String, String> {
        let link = self.links().get(&connector).filter(|link| !link.is_closed()).cloned();
        let Some(link) = link else {
            // Over a connection that is open it is sent, whatever is said of the broker.
            if let Some(why) = self.not_connected(connector, "broker") {
                return Err(why);
            }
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
}

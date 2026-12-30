//! XRules (xengine.rs): the held sessions with the OPC UA servers of the connectors, with the subscription
//! that brings the values of their data points, and what rules write over them.
//! The library's waits are all under limits of ours, and it is told not to connect again on its own (xopcua.rs): a
//! session that fails ends here, and the next one is a new connection.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use chrono::{DateTime, Utc};
use opcua::client::{DataChangeCallback, Session as ServerSide};
use opcua::types::{AttributeId, DataValue, MonitoredItemCreateRequest, MonitoringMode, MonitoringParameters, NodeId, ReadValueId, TimestampsToReturn};
use tokio::sync::Notify;
use uuid::Uuid;

use super::mqtt::REFUSED_AT_LEAST;
use super::session::{self, Ended, Session, FAULT};
use super::{short, How, XRules, LOOK, NO_CONNECTOR, READ_ONLY};
use crate::connectors::{Doing, Miss, OpcUa};
use crate::points::{Now, Point};
use crate::xhttp::Picked;
use crate::xopcua::{self, Failed, Link, Node as Held, PART};
use crate::xrules::{Node, Op, Rule};

/// How often the server is asked how it is.
const ALIVE: Duration = Duration::from_millis(if cfg!(test) { 300 } else { 5_000 });
const PUBLISH_EVERY: Duration = Duration::from_millis(500);

/// What a rule writes over: the held session of one server, with the data types of the nodes written so far.
#[derive(Clone)]
pub(super) struct Writer {
    /// The server the session is with: a connector that was changed is not written to over it.
    server: OpcUa,
    session: Arc<ServerSide>,
    types: Arc<Mutex<HashMap<NodeId, NodeId>>>,
}

/// What a subscription was made of: how often the connector was switched or changed, and the points as they were then.
type Made = (u64, Vec<(Uuid, DateTime<Utc>)>);

/// The subscription of a session and what it watches.
#[derive(Default)]
struct Watched {
    subscription: Option<u32>,
    of: Option<Made>,
    /// The last handle of a monitored item; never used twice.
    handles: u32,
    /// By handle, the point and whether a value of it came.
    points: HashMap<u32, (Point, bool)>,
}

/// The latest value of each monitored item that is not taken yet, by its handle.
type Came = Arc<Mutex<BTreeMap<u32, DataValue>>>;

/// A call that failed ends the session.
fn lost(said: String) -> Failed {
    Failed { miss: if said == xopcua::SILENT { Miss::Silent } else { Miss::Connect }, said }
}

/// The following of one server: a session is one held connection.
struct ServerFollowing {
    hub: Arc<XRules>,
    id: Uuid,
    /// Connections in a row that the server had taken before they were lost, without one that held.
    opened: u32,
    /// The server and how often its connector was switched, as the session before was of them.
    of: Option<(OpcUa, u64)>,
    /// What this session is of.
    server: Option<OpcUa>,
}

impl Session for ServerFollowing {
    fn name(&self) -> String {
        format!("XRules OPC UA {}", self.id)
    }

    fn begin(&mut self) -> Option<bool> {
        let (server, _) = self.hub.server_of(self.id)?;
        // Another server, or a connector switched meanwhile, has not failed yet.
        let now = (server.clone(), self.hub.connectors.restarts(self.id));
        let anew = self.of.as_ref() != Some(&now);
        if anew {
            (self.of, self.opened) = (Some(now), 0);
        }
        self.server = Some(server);
        Some(anew)
    }

    async fn run(&mut self) -> Ended {
        let Some(server) = self.server.clone() else { return Ended::Unwanted };
        let id = self.id;
        // Ended in order: the connector changed.
        let Err(failed) = self.hub.server_connection(id, &server, &mut self.opened).await else { return Ended::Again };
        let Some((_, modified)) = self.hub.server_of(id).filter(|(wanted, _)| *wanted == server) else { return Ended::Again };
        crate::log::trouble("xrules", &format!("opcua {id}"), &format!("an OPC UA server cannot be used {} {}", crate::log::kv("server", &server.address), crate::log::kv("said", &failed.said)));
        self.hub.connectors.said(id, modified, 0, Some((failed.miss, &failed.said)));
        self.hub.connectors.trouble(id, modified, Doing::Connect, "", "", &failed.said);
        Ended::Failed(if failed.miss == Miss::SignIn { REFUSED_AT_LEAST } else { Duration::ZERO })
    }

    fn panicked(&mut self) {
        self.hub.writers().remove(&self.id);
        let Some((_, modified)) = self.hub.server_of(self.id) else { return };
        self.hub.connectors.said(self.id, modified, 0, Some((Miss::Connect, FAULT)));
        self.hub.connectors.trouble(self.id, modified, Doing::Connect, "", "", FAULT);
    }

    fn waits(&mut self) -> bool {
        self.server.as_ref().is_some_and(|server| self.hub.still_served(self.id, server))
    }

    fn forget(&mut self) {
        self.hub.writers().remove(&self.id);
        crate::log::forget("xrules", &format!("opcua {}", self.id));
    }
}

impl XRules {
    /// The value of a node at the server of a connector, for who sets up a data point: nothing is kept.
    pub async fn node_now(&self, data: &std::path::Path, connector: Uuid, node: &xopcua::Node, kind: crate::points::PointKind) -> Result<Now, String> {
        let server = self.usable(&connector.to_string())?.opcua().cloned().ok_or(NO_CONNECTOR)?;
        xopcua::read_once(data, &server, node, kind).await
    }

    /// The nodes under one at the server of a connector, for who looks for nodes: nothing is kept.
    pub async fn find_nodes(&self, data: &std::path::Path, connector: Uuid, parent: Option<NodeId>) -> Result<xopcua::Found, String> {
        let server = self.usable(&connector.to_string())?.opcua().cloned().ok_or(NO_CONNECTOR)?;
        xopcua::find(data, &server, parent).await
    }

    pub(super) fn writers(&self) -> MutexGuard<'_, HashMap<Uuid, Writer>> {
        self.writers.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The connectors a session is held for: every OPC UA connector that is on.
    pub(super) fn wanted_servers(&self) -> HashSet<Uuid> {
        self.connectors.list().into_iter().filter(|c| c.enabled && c.opcua().is_some()).map(|c| c.id).collect()
    }

    /// The server a session is to be held with, with when its connector was last changed.
    fn server_of(&self, id: Uuid) -> Option<(OpcUa, DateTime<Utc>)> {
        let connector = self.connectors.get(id).filter(|c| c.enabled)?;
        Some((connector.opcua()?.clone(), connector.modified))
    }

    fn still_served(&self, id: Uuid, server: &OpcUa) -> bool {
        self.server_of(id).is_some_and(|(wanted, _)| wanted == *server)
    }

    /// Holds the session with a server, connecting again after one that ended.
    pub(super) async fn follow_server(self: Arc<Self>, id: Uuid) {
        let healthy = self.live.pace.healthy;
        session::supervise(ServerFollowing { hub: self, id, opened: 0, of: None, server: None }, healthy).await;
    }

    /// One connection, until it ends: why it did, or nothing when it is not the wanted one any more.
    async fn server_connection(&self, id: Uuid, server: &OpcUa, opened: &mut u32) -> Result<(), Failed> {
        let connecting = xopcua::connect(self.store.folder(), server);
        tokio::pin!(connecting);
        let link = loop {
            tokio::select! {
                got = &mut connecting => break got?,
                _ = tokio::time::sleep(LOOK) => if !self.still_served(id, server) {
                    return Ok(());
                }
            }
        };
        let ended = self.server_held(id, server, &link, opened).await;
        self.writers().remove(&id);
        match ended {
            Ok(()) => link.close().await,
            // Nothing more is said to a server that stopped answering.
            Err(_) => link.stop().await,
        }
        ended
    }

    async fn server_held(&self, id: Uuid, server: &OpcUa, link: &Link, opened: &mut u32) -> Result<(), Failed> {
        crate::log::recovered("xrules", &format!("opcua {id}"), &format!("the connection to the OPC UA server {}", server.address));
        let took = tokio::time::Instant::now();
        *opened = opened.saturating_add(1);
        if let Some((_, modified)) = self.server_of(id).filter(|(wanted, _)| wanted == server) {
            self.held_answers(id, modified, *opened);
        }
        self.writers().insert(id, Writer { server: server.clone(), session: link.session.clone(), types: Default::default() });
        let (came, news) = (Came::default(), Arc::new(Notify::new()));
        let mut watched = Watched::default();
        let mut look = tokio::time::interval(LOOK);
        let mut alive = tokio::time::interval(ALIVE);
        loop {
            tokio::select! {
                _ = news.notified() => self.server_said(id, &came, &mut watched),
                _ = look.tick() => {
                    if link.ended() {
                        return Err(lost("The server closed the connection".to_string()));
                    }
                    let Some((_, modified)) = self.server_of(id).filter(|(wanted, _)| wanted == server) else { return Ok(()) };
                    let points: Vec<Point> = self.points.read_points(id).into_iter().filter(|p| p.node().is_some()).collect();
                    let restarts = self.connectors.restarts(id);
                    let now = (restarts, points.iter().map(|p| (p.id, p.modified)).collect::<Vec<_>>());
                    if watched.of.as_ref() != Some(&now) {
                        if watched.of.as_ref().is_some_and(|(before, _)| *before != restarts) {
                            *opened = 0;
                        }
                        self.watch_nodes(id, modified, &link.session, points, &mut watched, (&came, &news)).await?;
                        watched.of = Some(now);
                    }
                    if took.elapsed() >= self.live.pace.healthy {
                        *opened = 0;
                    }
                    self.held_answers(id, modified, *opened);
                }
                _ = alive.tick() => link.alive().await.map_err(lost)?,
            }
        }
    }

    /// A subscription for the points as they are now, in place of the one before: each gets its value anew.
    async fn watch_nodes(&self, id: Uuid, modified: DateTime<Utc>, session: &ServerSide, points: Vec<Point>, watched: &mut Watched, (came, news): (&Came, &Arc<Notify>)) -> Result<(), Failed> {
        if let Some(before) = watched.subscription.take() {
            xopcua::call(session.delete_subscription(before)).await.map_err(lost)?;
        }
        came.lock().unwrap_or_else(|e| e.into_inner()).clear();
        watched.points.clear();
        if points.is_empty() {
            return Ok(());
        }
        let (into, told) = (came.clone(), news.clone());
        let taken = DataChangeCallback::new(move |value, item| {
            into.lock().unwrap_or_else(|e| e.into_inner()).insert(item.client_handle(), value);
            told.notify_one();
        });
        let subscription = xopcua::call(session.create_subscription(PUBLISH_EVERY, 60, 10, PART as u32, 0, true, taken)).await.map_err(lost)?;
        watched.subscription = Some(subscription);
        for part in points.chunks(PART) {
            let mut asked = vec![];
            let mut of = vec![];
            for point in part {
                let Some(node) = point.node().and_then(|n| xopcua::node_id(&n.node)) else { continue };
                watched.handles = watched.handles.wrapping_add(1).max(1);
                asked.push(MonitoredItemCreateRequest {
                    item_to_monitor: ReadValueId { node_id: node, attribute_id: AttributeId::Value as u32, ..Default::default() },
                    monitoring_mode: MonitoringMode::Reporting,
                    requested_parameters: MonitoringParameters { client_handle: watched.handles, sampling_interval: 500.0, queue_size: 1, discard_oldest: true, ..Default::default() },
                });
                of.push(point);
                // Known before the server answers: its first value may come first.
                watched.points.insert(watched.handles, (point.clone(), false));
            }
            let made = xopcua::call(session.create_monitored_items(subscription, TimestampsToReturn::Neither, asked)).await.map_err(lost)?;
            for (point, item) in of.iter().zip(&made) {
                if item.result.status_code.is_bad() {
                    let why = xopcua::status_said(item.result.status_code);
                    self.points.not_current(point.id, false);
                    self.connectors.trouble(id, modified, Doing::Read, &point.id.to_string(), &point.name, &why);
                }
            }
        }
        Ok(())
    }

    /// What the data points take of the values that came.
    fn server_said(&self, id: Uuid, came: &Came, watched: &mut Watched) {
        let values = std::mem::take(&mut *came.lock().unwrap_or_else(|e| e.into_inner()));
        let Some((_, modified)) = self.server_of(id) else { return };
        for (handle, data) in values {
            let Some((point, heard)) = watched.points.get_mut(&handle) else { continue };
            let Some(node) = point.node() else { continue };
            let at = point.id.to_string();
            match node.value(&data, point.kind) {
                Ok(value) => {
                    // The first says how it is, not that something happened.
                    self.points.tell_heard(point.id, point.modified, value, !*heard);
                    *heard = true;
                    self.connectors.went_well(id, modified, Doing::Read, &at);
                }
                Err(why) => {
                    self.points.not_current(point.id, false);
                    self.connectors.trouble(id, modified, Doing::Read, &at, &point.name, &why);
                }
            }
        }
    }

    /// One write over the held session; without one it is not written.
    async fn write_node(&self, connector: Uuid, server: &OpcUa, held: &Held, wanted: &Now) -> Result<(), String> {
        let writer = self.writers().get(&connector).cloned();
        let Some(writer) = writer else {
            return Err(self.not_connected(connector, "server").unwrap_or_else(|| "Not connected to the server".to_string()));
        };
        // The next look ends this session.
        if writer.server != *server {
            return Err("The connector was changed".to_string());
        }
        let node = xopcua::node_id(&held.node).ok_or("The node is no node id")?;
        let known = writer.types.lock().unwrap_or_else(|e| e.into_inner()).get(&node).cloned();
        let data_type = match known {
            Some(data_type) => data_type,
            None => {
                let data_type = xopcua::data_type(&writer.session, &node).await?;
                writer.types.lock().unwrap_or_else(|e| e.into_inner()).insert(node.clone(), data_type.clone());
                data_type
            }
        };
        xopcua::write(&writer.session, &node, held.variant(&data_type, wanted)?).await
    }

    /// A "Data point" action on a value of an OPC UA server: what it asks is written to the node of the point; the
    /// point is not set here, the subscription brings what became of it. Entered in Activity as `write_point` does.
    pub(super) async fn set_node(&self, rule: &Rule, node: &Node, how: &How, picks: &[Picked], point: Point, asked: (Op, f64, Option<&str>, Option<&str>)) -> Result<String, String> {
        let source = point.source.ok_or(READ_ONLY)?;
        let held = point.node().filter(|n| n.writable).cloned().ok_or(READ_ONLY)?;
        let connector = self.usable(&source.connector.to_string())?;
        let server = connector.opcua().ok_or(NO_CONNECTOR)?;
        let (_, _, text, from) = asked;
        let wanted = self.wanted_of(rule, how, picks, &point, asked).await?;
        let result = self.write_node(connector.id, server, &held, &wanted).await;
        let at = format!("{}/{}", rule.id, node.id);
        match &result {
            Ok(()) => self.connectors.went_well(connector.id, connector.modified, Doing::Write, &at),
            Err(why) => self.connectors.trouble(connector.id, connector.modified, Doing::Write, &at, &point.name, why),
        }
        self.enter_write(rule, node, how, "OPC UA written", &result, || {
            // What a rule filled in stays a place: it came from outside.
            let what = match (from, text) {
                (Some(from), _) => format!("{{{from}}}"),
                (None, Some(template)) => format!("“{template}”"),
                (None, None) => wanted.to_string(),
            };
            format!("{} ({}) {}: {what}", connector.name, server.address, held.node)
        });
        result.map(|()| format!("Written: {}", match &wanted { Now::Text(text) => format!("“{}”", short(text)), other => other.to_string() }))
    }
}

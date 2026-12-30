//! XRules (xengine.rs): the metadata devices that rules which are on follow, one connection to a recording server
//! for each.

use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

use super::session::{self, Ended, Session, FAULT};
use super::{service_token, watch_of, XRules, LOOK};
use crate::imageserver::{self, Client};
use crate::ptz::UserToken;
use crate::recorders::OwnToken;
use crate::xrules::{Node, Rule};

/// A metadata device that says nothing at all for this long, neither packet nor status, has lost its connection
/// ([M] 2026 R2: a status comes every 4 s also when there is no metadata).
const SILENT_FOR: Duration = Duration::from_millis(if cfg!(test) { 2000 } else { 30_000 });
/// What a "Metadata arrives" node says while its device is followed.
const FOLLOWING: &str = "Following";

/// Whether `node` is a complete "Metadata arrives" node of `device`.
fn watches(node: &Node, device: &str) -> bool {
    watch_of(node).is_some_and(|w| w.lacks().is_none() && w.device.eq_ignore_ascii_case(device))
}

/// The following of one metadata device: a session is one connection to its recording server.
struct DeviceSession {
    hub: Arc<XRules>,
    device: String,
    token: UserToken,
}

impl DeviceSession {
    fn key(&self) -> String {
        format!("metadata {}", self.device)
    }
}

impl Session for DeviceSession {
    fn name(&self) -> String {
        format!("XRules metadata {}", self.device)
    }

    fn begin(&mut self) -> Option<bool> {
        self.waits().then_some(false)
    }

    async fn run(&mut self) -> Ended {
        let Some(why) = self.hub.follow_connection(&self.device, &self.token).await else { return Ended::Unwanted };
        // Where the device is recorded is asked anew: it may have moved.
        self.hub.live.forget(&self.device);
        crate::log::trouble("xrules", &self.key(), &format!("a metadata device cannot be followed {} {}", crate::log::kv("device", &self.device), crate::log::kv("said", &why)));
        self.hub.say_of_device(&self.device, false, &why);
        Ended::Failed(Duration::ZERO)
    }

    fn panicked(&mut self) {
        self.hub.live.forget(&self.device);
        self.hub.say_of_device(&self.device, false, FAULT);
    }

    fn waits(&mut self) -> bool {
        self.hub.watched(&self.device)
    }

    fn forget(&mut self) {
        crate::log::forget("xrules", &self.key());
    }
}

impl XRules {
    /// The devices rules that are on follow: those of their complete "Metadata arrives" nodes.
    pub(super) fn followed_devices(&self) -> HashSet<String> {
        let held = self.held();
        let watches = held.values().filter(|l| l.rule.enabled).flat_map(|l| l.rule.nodes.iter()).filter_map(watch_of);
        watches.filter(|w| w.lacks().is_none()).map(|w| w.device.to_ascii_lowercase()).collect()
    }

    /// The complete nodes of rules that are on that watch `device`.
    pub(super) fn watching(&self, device: &str) -> Vec<(Arc<Rule>, usize)> {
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
    pub(super) async fn follow_metadata(self: Arc<Self>, device: String) {
        let healthy = self.live.pace.healthy;
        let token = service_token(self.recorders.clone());
        session::supervise(DeviceSession { hub: self, device, token }, healthy).await;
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
}

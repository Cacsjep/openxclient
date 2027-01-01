//! XRules (xengine.rs): the health of the system for the "System health" nodes of rules that are on. While there are
//! any, the system status is collected (sysstatus.rs) and each reading of it is judged (xhealth.rs); while one of them
//! is about recordings, every watched camera is asked about once an hour, paced as the statistics do it. A round of
//! that reading is judged as a whole, so that what begins together is one run.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use chrono::Utc;

use super::{now_at, Came, Fired, Last, Told, XRules};
use crate::api::AppState;
use crate::statistics::{Spans, SPAN_WITHIN};
use crate::wall::Link;
use crate::xhealth::{self, Health, Reading, Span};
use crate::xrules::Kind;

/// How often what is known is judged.
const EVERY: Duration = Duration::from_millis(if cfg!(test) { 50 } else { 5000 });
/// Camera groups are read again this often, and after a reading that failed this much later.
const GROUPS_FOR: Duration = Duration::from_secs(300);
const GROUPS_RETRY: Duration = Duration::from_secs(30);
const GROUPS_WITHIN: Duration = Duration::from_secs(60);

const WATCHING: &str = "Watching";
const FIRST_READING: &str = "Watching · the recordings are read for the first time";
const NO_GROUPS: &str = "The camera groups could not be read";

/// What the two loops share.
#[derive(Default)]
struct Recordings {
    pacer: Arc<Spans>,
    /// What is to be asked: the oldest and the newest recording.
    oldest: bool,
    newest: bool,
    /// By camera, what the round that goes on has read, and what the rounds before have.
    fresh: HashMap<String, Span>,
    read: HashMap<String, Span>,
    /// A round is through.
    whole: bool,
}

impl Recordings {
    fn none() -> Recordings {
        Recordings { pacer: Arc::new(Spans::for_part("xrules")), ..Recordings::default() }
    }
}

fn lock(shared: &Mutex<Recordings>) -> MutexGuard<'_, Recordings> {
    shared.lock().unwrap_or_else(|e| e.into_inner())
}

/// Runs as long as the service; both loops in this one task, so the stop ends both.
pub async fn run(app: Arc<AppState>) {
    let shared = Mutex::new(Recordings::none());
    tokio::join!(judge(&app, &shared), read_recordings(&app, &shared));
}

async fn judge(app: &AppState, shared: &Mutex<Recordings>) {
    let mut members: HashMap<String, HashSet<String>> = HashMap::new();
    let mut named: Vec<Link> = vec![];
    let mut resolve_at: Option<Instant> = None;
    let mut of = 0;
    loop {
        tokio::time::sleep(EVERY).await;
        let watches = app.xrules.health_watches();
        if !watches.iter().any(|w| w.what.reads_recordings()) {
            *lock(shared) = Recordings::none();
        }
        if watches.is_empty() {
            (members, named, resolve_at) = (HashMap::new(), vec![], None);
            continue;
        }
        app.sysstatus.touch();
        let links: BTreeSet<(String, String)> = watches.iter().flat_map(|w| w.sources.iter().cloned()).filter(|l| l.kind.ends_with("Groups")).filter_map(|l| Some((l.kind, l.id?))).collect();
        let wanted: Vec<Link> = links.into_iter().map(|(kind, id)| Link { kind, id: Some(id) }).collect();
        if !wanted.is_empty() && (named != wanted || resolve_at.is_none_or(|at| Instant::now() >= at)) {
            let read = match app.conn.client() {
                Some(client) => tokio::time::timeout(GROUPS_WITHIN, crate::wall::resolve_groups(&client, &wanted)).await.ok(),
                None => None,
            };
            let whole = read.as_ref().is_some_and(|(_, whole)| *whole);
            // A group that could not be read keeps the members it had.
            members.extend(read.into_iter().flat_map(|(found, _)| found));
            members.retain(|id, _| wanted.iter().any(|l| l.id.as_ref() == Some(id)));
            resolve_at = Some(Instant::now() + if whole { GROUPS_FOR } else { GROUPS_RETRY });
            named = wanted;
        }
        let mut reading = match app.sysstatus.health() {
            Ok(reading) => reading,
            Err(why) => {
                app.xrules.health_unread(&why);
                continue;
            }
        };
        if std::mem::replace(&mut of, reading.of) != reading.of {
            *lock(shared) = Recordings::none();
            members.clear();
            resolve_at = None;
            continue;
        }
        let whole = attach(&mut reading, &watches, &members, &mut lock(shared));
        app.xrules.health_read(&reading, &members, whole, Utc::now().timestamp_millis());
    }
}

/// Says which cameras are to be asked about their recordings, and gives each what was read of it. Answers whether a
/// round is through.
fn attach(reading: &mut Reading, watches: &[xhealth::Watch], members: &HashMap<String, HashSet<String>>, shared: &mut Recordings) -> bool {
    let recordings: Vec<&xhealth::Watch> = watches.iter().filter(|w| w.what.reads_recordings()).collect();
    if recordings.is_empty() {
        return false;
    }
    shared.oldest = recordings.iter().any(|w| w.what == xhealth::What::Retention);
    shared.newest = recordings.iter().any(|w| w.what == xhealth::What::Recordings);
    let watched = reading.cameras.iter().filter(|c| c.health != Health::Off && uuid::Uuid::parse_str(&c.id).is_ok() && recordings.iter().any(|w| w.covers("cameras", &c.id, members)));
    let asked: Vec<(String, String)> = watched.map(|c| (c.id.clone(), c.recorder_id.clone())).collect();
    shared.pacer.set_cameras(asked);
    for camera in &mut reading.cameras {
        camera.span = shared.read.get(&camera.id).copied();
    }
    let there: HashSet<&str> = reading.cameras.iter().map(|c| c.id.as_str()).collect();
    shared.read.retain(|id, _| there.contains(id.as_str()));
    shared.whole
}

/// Asks one camera after the other for its oldest and newest recording, with the token of the service.
async fn read_recordings(app: &AppState, shared: &Mutex<Recordings>) {
    loop {
        let pacer = lock(shared).pacer.clone();
        tokio::time::sleep(pacer.wait(Instant::now())).await;
        let Some((camera, recorder)) = pacer.next(Instant::now()) else { continue };
        let (oldest, newest) = {
            let shared = lock(shared);
            (shared.oldest, shared.newest)
        };
        let found = app.conn.recorders().await.ok().and_then(|all| all.iter().find(|r| r.enabled && !r.uri.is_empty() && r.id.eq_ignore_ascii_case(&recorder)).cloned());
        let got = match found.filter(|r| !pacer.skips(&recorder, app.recorders.reach(&r.id).wait())) {
            Some(r) => Some(
                async {
                    let now = Utc::now().timestamp_millis();
                    let oldest = match oldest {
                        true => Some(app.recorders.oldest_recording(&r, &camera, now, SPAN_WITHIN).await?),
                        false => None,
                    };
                    let newest = match newest {
                        true => Some(app.recorders.newest_recording(&r, &camera, now, SPAN_WITHIN).await?),
                        false => None,
                    };
                    Ok::<_, String>((oldest, newest))
                }
                .await,
            ),
            None => None,
        };
        let now = Utc::now().timestamp_millis();
        let said = got.as_ref().map(|got| got.as_ref().map(|(oldest, newest)| oldest.or(*newest).flatten()).map_err(String::clone));
        pacer.answered(&camera, &recorder, said, now, Instant::now());
        let mut shared = lock(shared);
        if let Some(Ok((oldest, newest))) = got {
            let had = shared.read.get(&camera);
            let span = Span { at: now, first: had.map_or(now, |s| s.first), oldest, before: had.and_then(|s| s.oldest.flatten()), newest };
            shared.fresh.insert(camera, span);
        }
        if pacer.round_over() {
            let fresh = std::mem::take(&mut shared.fresh);
            shared.read.extend(fresh);
            shared.whole = true;
        }
    }
}

impl XRules {
    /// The "System health" nodes of rules that are on.
    fn health_watches(&self) -> Vec<xhealth::Watch> {
        let held = self.held();
        held.values()
            .filter(|l| l.rule.enabled)
            .flat_map(|l| l.rule.nodes.iter())
            .filter_map(|n| match &n.kind {
                Kind::Health(watch) => Some((**watch).clone()),
                _ => None,
            })
            .collect()
    }

    /// The system status cannot be read: what the nodes remember stays, and they say why.
    fn health_unread(&self, why: &str) {
        self.say_of_nodes(|node| matches!(node.kind, Kind::Health(_)).then(|| (false, why.to_string())));
    }

    /// Judges one reading for every node: one run for what newly has a problem and one for what no longer has.
    /// `recordings`: a round of the reading of the recordings is through.
    pub(super) fn health_read(self: &Arc<Self>, reading: &Reading, members: &HashMap<String, HashSet<String>>, recordings: bool, at: i64) {
        let values = self.points.values();
        let now = now_at(at, &values);
        let (mut found, mut told) = (vec![], vec![]);
        let mut held = self.held();
        for (id, live) in held.iter_mut().filter(|(_, l)| l.rule.enabled) {
            let rule = live.rule.clone();
            for node in &rule.nodes {
                let Kind::Health(watch) = &node.kind else { continue };
                let memory = live.healths.entry(node.id.clone()).or_default();
                let (ok, said) = match memory.judge(watch, reading, members, at) {
                    None => (false, NO_GROUPS.to_string()),
                    Some(changed) => {
                        for (begins, names) in [(true, changed.begun), (false, changed.ended)] {
                            let wanted = if begins { watch.on != xhealth::On::Ends } else { watch.on != xhealth::On::Begins };
                            if names.is_empty() || !wanted {
                                continue;
                            }
                            let said = (xhealth::sentence(watch.what, begins, names.len()), xhealth::listed(&names).0);
                            let by = Came { kind: "health", id: String::new(), event: String::new(), source: String::new(), said: Some(said) };
                            found.push(Fired { rule: *id, node: node.id.clone(), picks: xhealth::picks(begins, &names), came: Arc::new(by) });
                        }
                        let said = match memory.counting().len() {
                            0 if watch.what.reads_recordings() && !recordings => FIRST_READING.to_string(),
                            0 => WATCHING.to_string(),
                            1 => format!("{WATCHING} · 1 has a problem"),
                            n => format!("{WATCHING} · {n} have a problem"),
                        };
                        (true, said)
                    }
                };
                if live.last.get(&node.id).is_none_or(|last| last.ok != ok || last.said != said) {
                    live.last.insert(node.id.clone(), Last { time: at, ok, said });
                    told.push(*id);
                }
            }
        }
        self.fire_nodes(held, found, now, None);
        told.dedup();
        for id in told {
            self.tell(Told::Status(id));
        }
    }
}

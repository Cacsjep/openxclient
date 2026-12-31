//! The action "Record a camera" of XRules (4.5.15): the manual recording of a camera, begun, begun for a while, or
//! ended, over the command service of its recording server (command.rs) with the service account.
//!
//! What is to be ended is kept in the settings until it was: a restart of the service in between leaves no camera
//! recording. A manual recording somebody else began is left alone by "for a while".

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use chrono::Utc;
use futures::stream::{FuturesUnordered, StreamExt};
use serde::{Deserialize, Serialize};
use tokio::sync::Notify;

use crate::command::Failed;
use crate::live::Live;
use crate::ptz::UserToken;
use crate::store::Store;

const SETTING: &str = "xrulesRecordings";
/// A stop that failed is sent again after this long, so many times in all.
const AGAIN: Duration = Duration::from_millis(if cfg!(test) { 50 } else { 15_000 });
const TRIES: u32 = 40;
/// After so many tries the failure is told once, and the stop is tried this far apart,
const LATER: Duration = Duration::from_millis(if cfg!(test) { 500 } else { 300_000 });
/// until this long after the end was due.
const GIVE_UP_MS: i64 = 24 * 3_600_000;
/// The clock is looked at this often also when nothing is due, for one that was set meanwhile.
const LOOK: Duration = Duration::from_secs(60);

/// Why the manual recording of this camera is not begun (`on`) or ended, if it is not: said before anything is sent,
/// to a rule and to whoever presses the button of a live picture.
pub fn why_not(camera: &serde_json::Value, on: bool) -> Option<&'static str> {
    if camera["enabled"] != true {
        Some("This camera is disabled")
    } else if on && camera["recordingEnabled"] == false {
        Some("Recording is switched off for this camera in Milestone")
    } else {
        None
    }
}

/// A manual recording a rule began for a while.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Timed {
    /// When it ends, in milliseconds; None: a rule began it anew without an end while it was being ended.
    until: Option<i64>,
    /// The camera's name and the rule's, for Activity.
    camera: String,
    rule: String,
    /// When it was to end, once a stop failed: `until` is then when the next one is sent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    since: Option<i64>,
    /// That it could not be stopped was entered in Activity.
    #[serde(default)]
    said: bool,
    #[serde(skip)]
    ending: bool,
    #[serde(skip)]
    tries: u32,
}

pub struct Recordings {
    store: Arc<Store>,
    live: Arc<Live>,
    /// The service's own login at a recording server.
    token: UserToken,
    /// By camera. Written into the settings while it is held, so that the last state is what is kept.
    held: Mutex<BTreeMap<String, Timed>>,
    /// By camera: what is sent to one and what is held of it change one caller at a time. Only those in use are kept.
    alone: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    changed: Notify,
}

impl Recordings {
    pub fn new(store: Arc<Store>, live: Arc<Live>, token: UserToken) -> Recordings {
        let held = store.setting(SETTING).and_then(|v| serde_json::from_str(&v).ok()).unwrap_or_default();
        Recordings { store, live, token, held: Mutex::new(held), alone: Mutex::default(), changed: Notify::new() }
    }

    /// Held over a send and over what is noted of it; other cameras do not wait.
    async fn alone(&self, camera: &str) -> tokio::sync::OwnedMutexGuard<()> {
        let lock = {
            let mut all = self.alone.lock().unwrap_or_else(|e| e.into_inner());
            all.retain(|_, lock| Arc::strong_count(lock) > 1);
            all.entry(camera.to_string()).or_default().clone()
        };
        lock.lock_owned().await
    }

    fn held(&self) -> MutexGuard<'_, BTreeMap<String, Timed>> {
        self.held.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn keep(&self, held: &BTreeMap<String, Timed>) -> Result<(), String> {
        let written = serde_json::to_string(held).map_err(|e| e.to_string())?;
        self.store.try_set_setting(SETTING, &written)
    }

    /// Keeps what is held where a failure changes nothing for whoever asked: the stop is sent all the same, only a
    /// restart would not know of it.
    fn keep_or_say(&self, held: &BTreeMap<String, Timed>) {
        if let Err(why) = self.keep(held) {
            crate::warn!("the recordings to be ended were not kept {}", crate::log::kv("said", &why));
        }
    }

    async fn switch(&self, camera: &str, on: bool) -> Result<(), Failed> {
        let place = self.live.place(camera).await.map_err(|(_, said)| Failed::Other(said))?;
        self.live.recorders.manual_recording(&place.recorder, &self.token, camera, on).await
    }

    /// Begins, until somebody or something ends it.
    pub async fn start(&self, camera: &str) -> Result<(), String> {
        let _alone = self.alone(camera).await;
        self.switch(camera, true).await.map_err(|e| e.sentence().to_string())?;
        let mut held = self.held();
        if let Some(timed) = held.get_mut(camera) {
            timed.until = None;
            self.keep_or_say(&held);
            drop(held);
            self.changed.notify_one();
        }
        Ok(())
    }

    /// Begins and ends after so many seconds; one a rule began for a while already goes on until then. False: somebody
    /// else began a manual recording, which is left as it is.
    pub async fn start_for(&self, camera: &str, name: &str, rule: &str, seconds: u32) -> Result<bool, String> {
        let _alone = self.alone(camera).await;
        let place = self.live.place(camera).await.map_err(|(_, said)| said)?;
        let known = self.held().contains_key(camera);
        if !known && self.live.recorders.is_manual_recording(&place.recorder, &self.token, camera).await.map_err(|e| e.sentence().to_string())? {
            return Ok(false);
        }
        let until = Utc::now().timestamp_millis() + i64::from(seconds) * 1000;
        // Kept before it is sent: where the answer is lost it may have begun all the same.
        {
            let mut held = self.held();
            let before = held.get(camera).cloned();
            let timed = held.entry(camera.to_string()).or_insert_with(|| Timed { until: Some(until), camera: name.to_string(), rule: rule.to_string(), since: None, said: false, ending: false, tries: 0 });
            // Where a stop failed, `until` is only when the next is sent: the new end stands.
            let failing = timed.since.is_some();
            timed.until = timed.until.map(|had| if failing { until } else { had.max(until) });
            (timed.since, timed.said, timed.tries) = (None, false, 0);
            if let Err(why) = self.keep(&held) {
                match before {
                    Some(before) => held.insert(camera.to_string(), before),
                    None => held.remove(camera),
                };
                return Err(why);
            }
        }
        self.changed.notify_one();
        let result = self.live.recorders.manual_recording(&place.recorder, &self.token, camera, true).await;
        // It said no, so nothing began that would have to be ended.
        if matches!(result, Err(Failed::Fault { .. } | Failed::Token(_))) && !known {
            let mut held = self.held();
            held.remove(camera);
            self.keep_or_say(&held);
        }
        result.map(|()| true).map_err(|e| e.sentence().to_string())
    }

    /// Ends the manual recording, whoever began it.
    pub async fn stop(&self, camera: &str) -> Result<(), String> {
        let _alone = self.alone(camera).await;
        self.switch(camera, false).await.map_err(|e| e.sentence().to_string())?;
        let mut held = self.held();
        if held.remove(camera).is_some() {
            self.keep_or_say(&held);
        }
        Ok(())
    }

    /// Those that are due, marked as being ended, each with the end it had; and how long until the next.
    fn due(&self, now: i64) -> (Vec<(String, i64)>, Duration) {
        let mut held = self.held();
        let before = held.len();
        held.retain(|_, t| t.ending || t.until.is_some());
        if held.len() < before {
            self.keep_or_say(&held);
        }
        let mut due = vec![];
        let mut next = LOOK;
        for (camera, timed) in held.iter_mut().filter(|(_, t)| !t.ending) {
            let Some(until) = timed.until else { continue };
            if until <= now {
                timed.ending = true;
                due.push((camera.clone(), until));
            } else {
                next = next.min(Duration::from_millis(until.abs_diff(now)));
            }
        }
        (due, next)
    }

    /// Sends the stop of one that is due, unless a rule began it anew while it waited its turn.
    async fn end(&self, camera: String, until: i64) {
        let _alone = self.alone(&camera).await;
        {
            let mut held = self.held();
            let Some(timed) = held.get_mut(&camera) else { return };
            if timed.until != Some(until) {
                timed.ending = false;
                return;
            }
        }
        let result = self.switch(&camera, false).await;
        let mut held = self.held();
        let Some(timed) = held.get_mut(&camera) else { return };
        timed.ending = false;
        let who = format!("XRules: {}", timed.rule);
        let name = timed.camera.clone();
        match &result {
            Ok(()) => {
                held.remove(&camera);
                self.store.audit(&who, "Recording stopped", &format!("{name}, its time was over"), true);
            }
            Err(e) => {
                let now = Utc::now().timestamp_millis();
                timed.tries = timed.tries.saturating_add(1);
                let since = *timed.since.get_or_insert(until);
                if timed.tries >= TRIES && !timed.said {
                    timed.said = true;
                    crate::error!("a camera a rule let record could not be stopped {} {}", crate::log::kv("camera", &name), crate::log::kv("said", e.sentence()));
                    self.store.audit(&who, "Recording stopped", &crate::api::with_why(&format!("{name}, its time was over"), e.sentence()), false);
                }
                if timed.said && now.saturating_sub(since) >= GIVE_UP_MS {
                    crate::error!("the stop of a camera a rule let record is given up {} {}", crate::log::kv("camera", &name), crate::log::kv("said", e.sentence()));
                    held.remove(&camera);
                } else {
                    let wait = if timed.said { LATER } else { AGAIN };
                    timed.until = Some(now + wait.as_millis() as i64);
                }
            }
        }
        self.keep_or_say(&held);
    }

    /// Ends what is due, as long as the service runs; also what an earlier run of the service began.
    pub async fn run(&self) {
        // Started again after a panic: no stop is on its way any more.
        for timed in self.held().values_mut() {
            timed.ending = false;
        }
        let mut ending = FuturesUnordered::new();
        loop {
            let (due, next) = self.due(Utc::now().timestamp_millis());
            for (camera, until) in due {
                ending.push(self.end(camera, until));
            }
            tokio::select! {
                _ = tokio::time::sleep(next) => {}
                _ = self.changed.notified() => {}
                Some(()) = ending.next(), if !ending.is_empty() => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::live::tests::{bench, Bench, CAMERA};

    async fn on_bench() -> (Bench, Arc<Recordings>) {
        let b = bench(crate::live::Limits::default()).await;
        let made = again(&b);
        (b, made)
    }

    /// The service as it starts, with what the settings hold.
    fn again(b: &Bench) -> Arc<Recordings> {
        Arc::new(Recordings::new(b.store.clone(), b.live.clone(), crate::xengine::service_token(b.recorders.clone())))
    }

    /// What was asked of the recording server about manual recordings.
    fn asked(b: &Bench) -> Vec<String> {
        b.fake.get(|s| s.commands.iter().filter_map(|c| c.split_whitespace().next()).filter(|m| m.ends_with("ManualRecording")).map(str::to_string).collect())
    }

    async fn until(what: impl Fn() -> bool) {
        for _ in 0..500 {
            if what() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("it did not come to it");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_recording_for_a_while_is_ended_once_and_said_in_activity() {
        let (b, r) = on_bench().await;
        let running = r.clone();
        tokio::spawn(async move { running.run().await });
        assert_eq!(r.start_for(CAMERA, "Front door", "Night", 1).await, Ok(true));
        assert_eq!(asked(&b), ["IsManualRecording", "StartManualRecording"]);
        until(|| !b.fake.get(|s| s.manual)).await;
        until(|| r.held().is_empty()).await;
        assert_eq!(asked(&b).last().map(String::as_str), Some("StopManualRecording"));
        let entry = b.store.audit_page("Recording stopped", 0, 10).0[0].clone();
        assert_eq!((entry.detail.as_str(), entry.success), ("Front door, its time was over", true));
        assert_eq!(b.store.setting(SETTING).as_deref(), Some("{}"));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn what_somebody_else_began_is_not_ended_but_a_stop_ends_it() {
        let (b, r) = on_bench().await;
        b.fake.set(|s| s.manual = true);
        assert_eq!(r.start_for(CAMERA, "Front door", "Night", 1).await, Ok(false));
        assert!(r.held().is_empty());
        assert_eq!(asked(&b), ["IsManualRecording"]);
        r.stop(CAMERA).await.unwrap();
        assert!(!b.fake.get(|s| s.manual));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_later_run_makes_it_longer_never_shorter_and_a_start_without_an_end_takes_the_end_away() {
        let (_b, r) = on_bench().await;
        r.start_for(CAMERA, "Front door", "Night", 100).await.unwrap();
        let first = r.held()[CAMERA].until;
        r.start_for(CAMERA, "Front door", "Night", 5).await.unwrap();
        assert_eq!(r.held()[CAMERA].until, first);
        r.start_for(CAMERA, "Front door", "Night", 200).await.unwrap();
        assert!(r.held()[CAMERA].until > first);
        r.start(CAMERA).await.unwrap();
        assert_eq!(r.due(i64::MAX).0, []);
        assert!(r.held().is_empty());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn after_a_restart_the_recording_is_ended_all_the_same() {
        let (b, r) = on_bench().await;
        r.start_for(CAMERA, "Front door", "Night", 1).await.unwrap();
        drop(r);
        assert!(b.fake.get(|s| s.manual));
        let r = again(&b);
        tokio::spawn(async move { r.run().await });
        until(|| !b.fake.get(|s| s.manual)).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_recording_begun_anew_while_it_is_ended_goes_on() {
        let (b, r) = on_bench().await;
        r.start_for(CAMERA, "Front door", "Night", 1).await.unwrap();
        let (due, _) = r.due(i64::MAX);
        // The start of a new run comes between "it is due" and the stop.
        r.start_for(CAMERA, "Front door", "Night", 100).await.unwrap();
        r.end(due[0].0.clone(), due[0].1).await;
        assert!(b.fake.get(|s| s.manual) && r.held().contains_key(CAMERA), "{:?}", asked(&b));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_refused_start_leaves_nothing_to_end_and_a_failed_stop_is_sent_again() {
        let (b, r) = on_bench().await;
        b.fake.set(|s| s.manual_refused = 1);
        assert!(r.start_for(CAMERA, "Front door", "Night", 1).await.unwrap_err().contains("Not today"));
        assert!(r.held().is_empty());
        r.start_for(CAMERA, "Front door", "Night", 1).await.unwrap();
        b.fake.set(|s| s.manual_refused = 2);
        let running = r.clone();
        tokio::spawn(async move { running.run().await });
        until(|| !b.fake.get(|s| s.manual)).await;
        assert_eq!(asked(&b).iter().filter(|m| *m == "StopManualRecording").count(), 3);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn two_starts_of_one_camera_take_turns() {
        let (b, r) = on_bench().await;
        let (one, two) = tokio::join!(r.start_for(CAMERA, "Front door", "Night", 100), r.start_for(CAMERA, "Front door", "Night", 100));
        assert_eq!((one, two), (Ok(true), Ok(true)));
        assert_eq!(asked(&b), ["IsManualRecording", "StartManualRecording", "StartManualRecording"]);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_refused_start_beside_another_does_not_take_the_end_of_that_one() {
        let (b, r) = on_bench().await;
        b.fake.set(|s| s.manual_refused = 1);
        let (one, two) = tokio::join!(r.start_for(CAMERA, "Front door", "Night", 100), r.start_for(CAMERA, "Front door", "Night", 100));
        assert!(one.is_ok() != two.is_ok(), "{one:?} {two:?}");
        assert!(r.held().contains_key(CAMERA));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_stop_that_keeps_failing_is_told_once_tried_on_and_given_up_after_a_day() {
        let (b, r) = on_bench().await;
        r.start_for(CAMERA, "Front door", "Night", 1).await.unwrap();
        b.fake.set(|s| s.manual_refused = 1000);
        let next = |r: &Recordings| r.held()[CAMERA].until.unwrap();
        for _ in 0..=TRIES {
            r.end(CAMERA.to_string(), next(&r)).await;
        }
        assert!(next(&r) - Utc::now().timestamp_millis() > AGAIN.as_millis() as i64, "tried further apart");
        let failed = || b.store.audit_page("Recording stopped", 0, 10).1;
        assert_eq!(failed(), 1);
        // Kept over a restart: no second entry.
        let r = again(&b);
        r.end(CAMERA.to_string(), next(&r)).await;
        assert!(r.held().contains_key(CAMERA));
        assert_eq!(failed(), 1);
        r.held().get_mut(CAMERA).unwrap().since = Some(Utc::now().timestamp_millis() - GIVE_UP_MS);
        r.end(CAMERA.to_string(), next(&r)).await;
        assert!(r.held().is_empty());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn started_again_it_sends_the_stop_that_was_on_its_way() {
        let (b, r) = on_bench().await;
        r.start_for(CAMERA, "Front door", "Night", 1).await.unwrap();
        // As a task that died while it ended it leaves things.
        assert_eq!(r.due(i64::MAX).0.len(), 1);
        tokio::spawn(async move { r.run().await });
        until(|| !b.fake.get(|s| s.manual)).await;
    }
}

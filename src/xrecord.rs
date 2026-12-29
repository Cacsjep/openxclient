//! The action "Record a camera" of XRules (4.5.15): the manual recording of a camera, begun, begun for a while, or
//! ended, over the command service of its recording server (command.rs) with the service account.
//!
//! What is to be ended is kept in the settings until it was: a restart of the service in between leaves no camera
//! recording. A manual recording somebody else began is left alone by "for a while".

use std::collections::BTreeMap;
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
/// The clock is looked at this often also when nothing is due, for one that was set meanwhile.
const LOOK: Duration = Duration::from_secs(60);

/// A manual recording a rule began for a while.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Timed {
    /// When it ends, in milliseconds; None: a rule began it anew without an end while it was being ended.
    until: Option<i64>,
    /// The camera's name and the rule's, for Activity.
    camera: String,
    rule: String,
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
    changed: Notify,
}

impl Recordings {
    pub fn new(store: Arc<Store>, live: Arc<Live>, token: UserToken) -> Recordings {
        let held = store.setting(SETTING).and_then(|v| serde_json::from_str(&v).ok()).unwrap_or_default();
        Recordings { store, live, token, held: Mutex::new(held), changed: Notify::new() }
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
            let timed = held.entry(camera.to_string()).or_insert_with(|| Timed { until: Some(until), camera: name.to_string(), rule: rule.to_string(), ending: false, tries: 0 });
            timed.until = timed.until.map(|had| had.max(until));
            timed.tries = 0;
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

    /// Sends the stop of one that is due. One that a rule began anew meanwhile is begun again: the stop may have come
    /// after its start.
    async fn end(&self, camera: String, until: i64) {
        let result = self.switch(&camera, false).await;
        let again = {
            let mut held = self.held();
            let Some(timed) = held.get_mut(&camera) else { return };
            timed.ending = false;
            let anew = timed.until != Some(until);
            let who = format!("XRules: {}", timed.rule);
            let name = timed.camera.clone();
            match &result {
                _ if anew => {}
                Ok(()) => {
                    held.remove(&camera);
                    self.store.audit(&who, "Recording stopped", &format!("{name}, its time was over"), true);
                }
                Err(e) => {
                    timed.tries += 1;
                    if timed.tries >= TRIES {
                        crate::error!("a camera a rule let record could not be stopped {} {}", crate::log::kv("camera", &name), crate::log::kv("said", e.sentence()));
                        self.store.audit(&who, "Recording stopped", &crate::api::with_why(&format!("{name}, its time was over"), e.sentence()), false);
                        held.remove(&camera);
                    } else {
                        timed.until = Some(Utc::now().timestamp_millis() + AGAIN.as_millis() as i64);
                    }
                }
            }
            self.keep_or_say(&held);
            anew && result.is_ok()
        };
        if again {
            if let Err(e) = self.switch(&camera, true).await {
                crate::warn!("a camera a rule let record anew was not started again {}", crate::log::kv("said", e.sentence()));
            }
        }
    }

    /// Ends what is due, as long as the service runs; also what an earlier run of the service began.
    pub async fn run(&self) {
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
}

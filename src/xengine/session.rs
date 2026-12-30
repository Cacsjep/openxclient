//! XRules (xengine.rs): one following of a Modbus device, an MQTT broker or a metadata device, session after
//! session: whether it is still wanted, one session, the wait before the next after one that failed, and what is
//! forgotten at its end. A session that panics failed: it ends nothing else.

use std::future::Future;
use std::panic::AssertUnwindSafe;
use std::time::Duration;

use futures::FutureExt;
use tokio::time::Instant;

use super::LOOK;

/// What is waited before the next session after this many in a row that failed.
const RETRY: [Duration; 5] = if cfg!(test) { [Duration::from_millis(50); 5] } else { [Duration::from_secs(1), Duration::from_secs(2), Duration::from_secs(5), Duration::from_secs(10), Duration::from_secs(30)] };
/// What a connector or a node says after a session that panicked.
pub(super) const FAULT: &str = "OpenXClient ran into a fault and tries again";

/// How a session ended.
pub(super) enum Ended {
    /// Nothing wants it any more.
    Unwanted,
    /// What it was of changed: the next one begins at once.
    Again,
    /// It failed: the next one after a wait, of at least this long.
    Failed(Duration),
}

/// What one kind of following brings to `supervise`.
pub(super) trait Session: Send {
    /// What the ERROR line of a panic calls it.
    fn name(&self) -> String;
    /// Asked before each session. None: not wanted any more. True: this one is of something else than the one before,
    /// which has not failed yet.
    fn begin(&mut self) -> Option<bool>;
    /// One session, until it ends.
    fn run(&mut self) -> impl Future<Output = Ended> + Send;
    /// The session panicked: what it is of says that it failed.
    fn panicked(&mut self);
    /// Whether the wait for the next session still makes sense.
    fn waits(&mut self) -> bool;
    /// A part of that wait, until `until` at the latest.
    fn pause(&mut self, until: Instant) -> impl Future<Output = ()> + Send {
        tokio::time::sleep_until(until)
    }
    /// The following ends.
    fn forget(&mut self);
}

/// Follows as long as it is wanted. One that held for `healthy` begins the waits anew.
pub(super) async fn supervise(mut session: impl Session, healthy: Duration) {
    // Sessions in a row that failed.
    let mut failures = 0u32;
    while let Some(anew) = session.begin() {
        if anew {
            failures = 0;
        }
        let began = Instant::now();
        let (least, fault) = match AssertUnwindSafe(session.run()).catch_unwind().await {
            Ok(Ended::Unwanted) => break,
            Ok(Ended::Again) => continue,
            Ok(Ended::Failed(least)) => (least, None),
            Err(panic) => {
                let said = panic.downcast_ref::<&str>().map(|s| s.to_string()).or_else(|| panic.downcast_ref::<String>().cloned()).unwrap_or_default();
                // Should this panic too, the following still waits before it goes on.
                let _ = std::panic::catch_unwind(AssertUnwindSafe(|| session.panicked()));
                (Duration::ZERO, Some(said))
            }
        };
        if began.elapsed() >= healthy {
            failures = 0;
        }
        failures = failures.saturating_add(1);
        let wait = crate::live::back_off(&RETRY, failures).max(least);
        // As `log::background` says it.
        if let Some(said) = fault {
            crate::error!("background work stopped unexpectedly and starts again {} pause_s={} {}", crate::log::kv("work", &session.name()), wait.as_secs(), crate::log::kv("said", &said));
        }
        let until = Instant::now() + wait;
        while Instant::now() < until && session.waits() {
            session.pause(until.min(Instant::now() + LOOK)).await;
        }
    }
    session.forget();
}

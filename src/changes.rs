//! Configuration changes that Milestone announces, so that what the service keeps of its
//! configuration (names of event types, plug-in items and kinds, event groups of alarm
//! definitions, the alarm book) is read again at once instead of only when its time is up.
//!
//! Measured on 2026 R2 (AGENTS.md 6.18): the events socket of the management server sends the
//! event type "System configuration changed" (`CONFIGURATION_CHANGED`) about a second after an item
//! is made or deleted, with `data.RelatedItem.RelatedItemRestResource` ("userDefinedEvents/<id>")
//! and `data.Action` ("created", "deleted"). One socket with the service account, subscribed to that
//! one type, open while something is kept (and ten minutes after); any such event forgets everything kept of that
//! management server. Whatever is kept still goes after its time (five minutes): a change while
//! the socket is down, or one Milestone does not announce, is then read at the latest.

use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::events::{BackOff, Came};
use crate::milestone::Milestone;
use crate::sync::Conn;

/// "System configuration changed" (2026 R2; a built-in event type of the management server).
pub const CONFIGURATION_CHANGED: &str = "06c5010d-11f2-4d70-bd79-4cec3a20d589";
/// How often the listener looks whether there is something kept to listen for.
const LOOK_EVERY: Duration = Duration::from_secs(15);
/// The longest wait before a socket that failed is opened again.
const BACK_OFF_MOST: Duration = Duration::from_secs(300);
/// The socket stays open this long after the last thing kept went, so that a reading right after a
/// change (which forgets everything) does not close and open it each time.
const IDLE_FOR: Duration = Duration::from_secs(600);

/// Forgets what is kept of the management server at `base`: the kept lists, the names of event
/// types and the alarm book, and marks the shared reading of the service as old.
pub fn forget(conn: &Conn, base: &str) {
    crate::api::forget_kept(base);
    conn.invalidate();
}

/// The listener: runs as long as the service does.
pub async fn run(conn: Arc<Conn>) {
    let mut back_off = BackOff::new(BACK_OFF_MOST);
    loop {
        let Some(client) = conn.client().filter(|c| crate::api::keeps_anything(c.base())) else {
            tokio::time::sleep(LOOK_EVERY).await;
            continue;
        };
        let started = Instant::now();
        let wait = match follow(&conn, &client).await {
            Ok(()) => back_off.after(started.elapsed()),
            Err(e) => {
                let wait = back_off.after(Duration::ZERO);
                crate::log::trouble("changes", "socket", &format!("the events socket for configuration changes could not be opened {} retry_s={}", crate::log::kv("said", &e), wait.as_secs()));
                wait
            }
        };
        tokio::time::sleep(wait).await;
    }
}

/// One socket, from its opening to its end. An error: it could not be opened.
async fn follow(conn: &Conn, client: &Arc<Milestone>) -> Result<(), String> {
    let started = Instant::now();
    let accept = conn.settings().is_some_and(|s| s.accept_invalid_certificates);
    let (mut socket, renew_at) = crate::events::connect(client, accept, None).await.map_err(|e| e.message)?;
    socket.start_session("", "").await?;
    socket.subscribe(&[CONFIGURATION_CHANGED.to_string()]).await?;
    crate::log::recovered("changes", "socket", "the events socket for configuration changes");
    // What changed while no socket listened is not known: what is kept is read again.
    forget(conn, client.base());
    crate::info!("configuration changes followed ms={}", started.elapsed().as_millis());
    let mut changes = 0u64;
    let mut last_kept = Instant::now();
    let mut look = tokio::time::interval(LOOK_EVERY);
    let reason = loop {
        tokio::select! {
            came = socket.next() => match came {
                Came::Closed(why) => break if why.is_empty() { "the management server closed it".to_string() } else { why },
                Came::Events(list) => {
                    let mine: Vec<_> = list.iter().filter(|e| e.kind == CONFIGURATION_CHANGED).collect();
                    if !mine.is_empty() {
                        changes += mine.len() as u64;
                        crate::debug!("configuration changed, kept names forgotten {}", crate::log::kv("what", &mine.iter().map(|e| e.source.as_str()).collect::<Vec<_>>().join(" ")));
                        forget(conn, client.base());
                    }
                }
            },
            _ = look.tick() => {
                if crate::api::keeps_anything(client.base()) {
                    last_kept = Instant::now();
                }
                if last_kept.elapsed() > IDLE_FOR {
                    break "nothing kept to follow".to_string();
                }
                if !conn.client().is_some_and(|c| Arc::ptr_eq(&c, client)) {
                    break "the connection to Milestone was changed".to_string();
                }
                if Instant::now() >= renew_at {
                    break "the token is due for renewal".to_string();
                }
            }
        }
    };
    socket.close().await;
    crate::info!("configuration changes no longer followed changes={changes} s={} {}", started.elapsed().as_secs(), crate::log::kv("reason", &reason));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_configuration_change_as_milestone_announces_it_is_recognised() {
        // As measured on 2026 R2, an item made through the product (ids invented).
        let text = r#"{"events":[{"specversion":"1.0","type":"06C5010D-11F2-4D70-BD79-4CEC3A20D589","source":"sites/aaaaaaaa-0000-4000-8000-000000000001","id":"e1","time":"2026-12-16T16:59:11.4222058Z","data":{"RelatedItem":{"RelatedItemRestResource":"userDefinedEvents/aaaaaaaa-0000-4000-8000-000000000002","Name":"x"},"Action":"created"}}]}"#;
        let events = crate::events::events_of(text);
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].kind, CONFIGURATION_CHANGED);
    }
}

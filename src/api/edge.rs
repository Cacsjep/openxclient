//! Recordings retrieved from a camera's own storage (edge storage, 6.8): the recording server fetches the
//! recordings of a span from the camera, started from the Archive. With the user's own login: Milestone
//! decides; the service asks first whether the camera is enabled and online and whether the user has "Retrieve remote
//! recordings" on it. Not whether `edgeStorageEnabled` is on: [M] 2026 R2, the Smart Client retrieves from a camera
//! whose property reads false; what the camera has is Milestone's to say.
//! The task is followed in the background: the route answers once it is started, the round button of
//! the tasks shows it meanwhile (`devadmin::running`), and Activity gets its outcome when it ends.

use std::sync::Arc;
use std::time::Duration;

use axum::extract::{Path, State};
use axum::http::{Method, StatusCode};
use axum::{Extension, Json};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::{json, Value};

use super::devadmin::{follow, follow_paced, lost, still_at_it, unknown};
use super::viewing::{camera_id, may};
use super::{bad, conflict, fail, not_found, not_too_often, not_too_often_by, note, note_refused, ApiError, App, Me, Who, R};
use crate::milestone::Visible;
use crate::sysstatus::CamState;

/// Readings of whether a camera may be retrieved from, by one user in a minute: the page asks when the camera of the timeline changes.
const READS_A_MINUTE: u32 = 120;
/// Cameras whose recordings one user has retrieved in a minute, each counted: each has a recording server fetch
/// recordings from a camera. Two requests of the most cameras fit.
const STARTS_A_MINUTE: u32 = 32;
/// The longest span retrieved at once.
const SPAN_AT_MOST_MS: i64 = 86_400_000;
/// A moment before this (2000-01-01) is no moment of a recording.
const EARLIEST_MS: i64 = 946_684_800_000;
/// How long the task is followed; one that runs longer is told by the timer of the left tasks ("Task ended").
const FOLLOWED_FOR: Duration = Duration::from_secs(30 * 60);
const ACTION: &str = "Recordings retrieved from the camera";
/// Cameras of one request, the camera of the address included: as many as an Archive session plays together.
const CAMERAS_AT_MOST: usize = 16;
const NO_RIGHT: &str = "Milestone does not allow you to retrieve the recordings of this camera.";

/// What may be sent; any other key is refused. Times in milliseconds.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Asked {
    from: i64,
    to: i64,
    /// Further cameras of the same span, each started as a task of its own after the camera of the address.
    #[serde(default)]
    also: Vec<String>,
}

/// A moment as Milestone takes a time: ISO in UTC.
fn stamp(ms: i64) -> String {
    DateTime::<Utc>::from_timestamp_millis(ms).map(|t| t.format("%Y-%m-%dT%H:%M:%S%.3fZ").to_string()).unwrap_or_default()
}

/// The span asked for, checked: it begins before it ends, lies no more than a minute ahead and is at most a day long.
fn checked(asked: &Asked, now: i64) -> Result<(), ApiError> {
    if asked.from < EARLIEST_MS || asked.to <= asked.from || asked.to > now + 60_000 {
        return Err(bad("The recordings retrieved must begin in the past and end after they begin"));
    }
    if asked.to - asked.from > SPAN_AT_MOST_MS {
        return Err(bad("Recordings of at most 24 hours are retrieved at once"));
    }
    Ok(())
}

/// The body of the task, as the OpenAPI description of Milestone names it, with an identifier of its own and no related
/// retrievals. [M] 2026 R2, 2026-12-18: an empty identifier is refused with 400 "identifier property must be valid GUID".
fn task_body(asked: &Asked, identifier: uuid::Uuid) -> Value {
    json!({ "startTime": stamp(asked.from), "endTime": stamp(asked.to), "identifier": identifier.to_string(), "relatedTasks": [] })
}

/// The camera as this user reads it, with what the user sees as read once for the request; gone, or not to be
/// seen by this user, is 404 alike.
async fn camera(me: &Me, seen: &Option<Arc<Visible>>, id: &str) -> Result<(Value, bool), ApiError> {
    if !may(seen, id, |s| &s.cameras) {
        return Err(not_found("This camera"));
    }
    let item = me.client.item("cameras", id).await.map_err(lost("This camera"))?;
    Ok((item, may(seen, id, |s| &s.retrieve)))
}

/// How often a retrieval is asked about while it runs: as any task for its first minute, then every 10 seconds, as
/// one may take half an hour.
fn retrieval_pause(since: Duration) -> Duration {
    if since < Duration::from_secs(60) { super::devadmin::poll_pause(since) } else { Duration::from_secs(10) }
}

/// Why this camera cannot be retrieved from by this user now, if it cannot.
fn why_not(item: &Value, right: bool) -> Option<ApiError> {
    if !right {
        Some(fail(StatusCode::FORBIDDEN, NO_RIGHT))
    } else if item["enabled"] != true {
        Some(conflict("This camera is disabled."))
    } else {
        None
    }
}

/// `GET /api/cameras/{id}/retrieve`: whether the user may retrieve recordings of this camera from its own storage now.
pub async fn may_retrieve(State(app): State<App>, Extension(me): Extension<Me>, Path(id): Path<String>) -> R {
    let id = camera_id(&id).map_err(|_| not_found("This camera"))?;
    not_too_often(&me.user, "retrievals from cameras looked at", READS_A_MINUTE)?;
    let seen = me.sees(&app, false).await;
    let (item, right) = camera(&me, &seen, &id).await?;
    Ok(Json(json!({ "may": why_not(&item, right).is_none() })))
}

/// `POST /api/cameras/{id}/retrieve` `{from, to, also}`: the recording server fetches the recordings of this span from the
/// camera's own storage, and from each camera of `also` (one task each, in that order). Each is sent once, never again,
/// and followed in the background. One camera: its refusal is the answer. Several: 200 with what became of each
/// (`cameras`: `{id, ok, said}`), the first refusal does not keep the others back.
pub async fn retrieve(State(app): State<App>, Extension(me): Extension<Me>, Extension(Who(who)): Extension<Who>, Path(id): Path<String>, Json(asked): Json<Asked>) -> R {
    let id = camera_id(&id).map_err(|_| not_found("This camera"))?;
    checked(&asked, Utc::now().timestamp_millis())?;
    if asked.also.len() >= CAMERAS_AT_MOST {
        return Err(bad("Recordings of at most 16 cameras are retrieved at once"));
    }
    let mut ids = vec![id];
    for other in &asked.also {
        let other = camera_id(other).map_err(|_| bad("A camera is named twice or is no camera"))?;
        if ids.contains(&other) {
            return Err(bad("A camera is named twice or is no camera"));
        }
        ids.push(other);
    }
    // Every camera counts, before the cameras and the rights are read: a request that would pass the limit starts
    // none, and a refused loop must cost Milestone little.
    not_too_often_by(&me.user, "retrievals from cameras", STARTS_A_MINUTE, ids.len() as u32)?;
    let seen = me.sees(&app, true).await;
    if ids.len() == 1 {
        let done = start_one(&app, &me, &seen, &who, &ids[0], &asked).await?;
        return Ok(Json(json!({ "ok": true, "done": done })));
    }
    let mut each = Vec::with_capacity(ids.len());
    for id in ids {
        if crate::api::stopping() {
            each.push(json!({ "id": id, "ok": false, "said": "The service is stopping." }));
            continue;
        }
        each.push(match start_one(&app, &me, &seen, &who, &id, &asked).await {
            Ok(_) => json!({ "id": id, "ok": true }),
            Err(e) => json!({ "id": id, "ok": false, "said": e.1["error"] }),
        });
    }
    Ok(Json(json!({ "ok": each.iter().all(|c| c["ok"] == true), "cameras": each })))
}

/// Starts the retrieval of one camera: checked, sent once, then followed in the background. True when it ended at once.
async fn start_one(app: &App, me: &Me, seen: &Option<Arc<Visible>>, who: &str, id: &str, asked: &Asked) -> Result<bool, ApiError> {
    let (item, right) = camera(me, seen, id).await?;
    let detail = format!("{}: {} to {}", item["name"].as_str().unwrap_or(id), crate::models::moment(asked.from), crate::models::moment(asked.to));
    if let Some(refused) = why_not(&item, right) {
        note_refused(app, who, ACTION, &detail, &refused);
        return Err(refused);
    }
    // [C] 2026 R2: for a camera that is offline the task is taken all the same and then stays "Idle" without an end.
    if let Some((state, why)) = app.sysstatus.not_running(&app.conn, &app.recorders, id).await {
        let refused = conflict(if state == CamState::Offline { "This camera is offline.".into() } else { format!("This camera does not run: {why}.") });
        note_refused(app, who, ACTION, &detail, &refused);
        return Err(refused);
    }
    let started = match me.client.change_once(Method::POST, &format!("cameras/{id}?task=RetrieveEdgeStorage"), task_body(asked, uuid::Uuid::new_v4())).await {
        Ok(started) => started,
        Err(e) => {
            // No answer, or one of something in between: it may have got through. Never sent again.
            let failed = if e.retry_in().is_none() && e.status.is_none_or(|status| status >= 500) {
                unknown("Milestone did not say whether it retrieves the recordings. Look at the timeline before you try again.".into(), "unknown")
            } else {
                lost("This camera")(e)
            };
            note_refused(app, who, ACTION, &detail, &failed);
            return Err(failed);
        }
    };
    let first = if started["result"].is_object() { &started["result"] } else { &started };
    let task = first["path"]["type"] == "tasks" && first["path"]["id"].as_str().is_some_and(|t| !t.is_empty());
    let service = app.conn.client();
    let who = who.to_string();
    if !task {
        // Answered at once, without a task record: how it ended is known now.
        let ended = follow(&app.store, &me.client, service.as_deref(), &started, FOLLOWED_FOR, "Retrieving the recordings", (&who, &detail)).await;
        note(app, &who, ACTION, &detail, &ended);
        ended?;
        return Ok(true);
    }
    crate::info!("retrieving recordings from the camera began {} {}", crate::log::kv("camera", id), crate::log::kv("span", &detail));
    // Asked about with the service account where the service is connected: a half hour of questions must not hold
    // places of the user's own login. The outcome is still the user's, in Activity.
    let client = service.clone().unwrap_or_else(|| me.client.clone());
    let (store, app, id) = (app.store.clone(), app.clone(), id.to_string());
    crate::log::spawn(async move {
        let ended = follow_paced(&store, &client, service.as_deref(), &started, FOLLOWED_FOR, "Retrieving the recordings", (&who, &detail), retrieval_pause).await;
        // Still running when the wait is over: the timer of the left tasks tells its end ("Task ended").
        if !still_at_it(&ended) {
            note(&app, &who, ACTION, &detail, &ended);
        }
        crate::info!("retrieving recordings from the camera ended {} {}", crate::log::kv("camera", &id), crate::log::kv("outcome", if ended.is_ok() { "done" } else if still_at_it(&ended) { "still running" } else { "failed" }));
    });
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_retrieval_is_asked_about_every_ten_seconds_after_its_first_minute() {
        assert_eq!(retrieval_pause(Duration::from_secs(2)), Duration::from_millis(400));
        assert_eq!(retrieval_pause(Duration::from_secs(30)), Duration::from_secs(1));
        assert_eq!(retrieval_pause(Duration::from_secs(61)), Duration::from_secs(10));
    }

    #[test]
    fn a_retrieval_spans_up_to_a_day_in_the_past_and_its_task_is_sent_as_milestone_names_it() {
        let now = 1_797_500_000_000;
        let span = |from: i64, to: i64| Asked { from, to, also: Vec::new() };
        assert!(checked(&span(now - 600_000, now - 60_000), now).is_ok());
        assert!(checked(&span(now - 600_000, now + 60_000), now).is_ok(), "a minute ahead, as the span round the time shown may end");
        assert!(checked(&span(now - SPAN_AT_MOST_MS, now), now).is_ok());
        for (from, to) in [(now - 60_000, now - 600_000), (now, now), (now - 60_000, now + 60_001), (now - SPAN_AT_MOST_MS - 1, now), (EARLIEST_MS - 1, EARLIEST_MS + 1000)] {
            assert!(checked(&span(from, to), now).is_err(), "{from} {to}");
        }
        let id = uuid::Uuid::parse_str("bbbbbbbb-0000-4000-8000-000000000001").unwrap();
        assert_eq!(task_body(&span(1_797_500_000_000, 1_797_500_060_500), id), json!({ "startTime": "2026-12-17T09:33:20.000Z", "endTime": "2026-12-17T09:34:20.500Z", "identifier": "bbbbbbbb-0000-4000-8000-000000000001", "relatedTasks": [] }));
    }
}

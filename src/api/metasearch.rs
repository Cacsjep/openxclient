//! Metadata search in the Archive (metasearch.rs): which cameras of a view can be searched, the search, and the small
//! picture of a find. What is recorded is fetched with the user's own token; the rights to the camera and to its
//! metadata device are asked first.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use axum::extract::ws::WebSocketUpgrade;
use axum::extract::{Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use futures::StreamExt;
use serde_json::{json, Value};

use super::viewing::{camera_id, cameras_asked, may, still_played};
use super::{bad, cookie, fail, not_found, not_too_often, ApiError, App, Me, Who, NO_PLAYBACK, R};
use crate::metasearch::Plan;

const CHECKS_A_MINUTE: u32 = 60;
const SEARCHES_A_MINUTE: u32 = 30;
const PICTURES_A_MINUTE: u32 = 120;
const BOXES_A_MINUTE: u32 = 120;
/// Boxes are asked for a short while ahead of the picture.
const BOXES_AT_MOST_MS: i64 = 60_000;
/// As long as the timeline shows at most.
const SPAN_AT_MOST_MS: i64 = 7 * 86_400_000;
/// How long the check waits for where one device recorded. Not known is no reason against a search.
const LINE_WITHIN: Duration = Duration::from_secs(4);

fn asked_for(q: &HashMap<String, String>) -> Result<(Vec<String>, (i64, i64)), ApiError> {
    let ids = cameras_asked(q.get("cameras").map_or("", String::as_str))?;
    let time = |key: &str| q.get(key).and_then(|v| v.parse::<i64>().ok()).filter(|t| (0..=8_640_000_000_000_000).contains(t));
    let (Some(from), Some(to)) = (time("from"), time("to")) else { return Err(bad("A search needs the times it is from and to")) };
    if ids.is_empty() || to <= from || to - from > SPAN_AT_MOST_MS {
        return Err(bad("A search needs cameras and a time of at most seven days"));
    }
    Ok((ids, (from, to)))
}

/// Why a camera cannot be searched: a word for the page, and the sentence.
type Why = (&'static str, &'static str);
/// The devices of a camera with their place among all it has, or why there is none, with the device that is about. The place is
/// part of the number of an object: it has to be the same for every time asked for.
type Found = Result<Vec<(usize, String)>, (Why, Option<String>)>;
const NONE: Why = ("none", "No metadata device");
const OFF: Why = ("off", "Metadata device is disabled");
const NOT_KEPT: Why = ("unrecorded", "Metadata is not recorded");
const EMPTY: Why = ("empty", "No metadata recorded in this time");
const RIGHT: Why = ("right", "You may not play its metadata");

/// The metadata devices of a camera that can be searched, or why there is none, with the device it is about.
/// `allowed` are the devices the user may play (None: all, or Milestone did not say; then the recording server decides).
/// Without a span nobody asks where they recorded.
async fn usable(app: &App, me: &Me, camera: &str, allowed: &Option<HashSet<String>>, span: Option<(i64, i64)>) -> Found {
    let unknown: Why = ("unknown", "Milestone did not say which metadata belongs to this camera");
    let devices = app.searches.devices(&me.client, &me.user, camera).await.map_err(|e| {
        crate::warn!("the metadata devices of a camera could not be read camera={camera} {}", crate::log::kv("said", &e.message));
        (unknown, None)
    })?;
    let mut why = (NONE, None);
    let mut good = vec![];
    for (n, (id, state)) in devices.into_iter().enumerate() {
        let (enabled, recording) = match state {
            Some(state) if allowed.as_ref().is_none_or(|ids| ids.contains(&id)) => state,
            _ => {
                why = (RIGHT, None);
                continue;
            }
        };
        if !enabled {
            why = (OFF, Some(id));
            continue;
        }
        let Some((from, to)) = span else {
            good.push((n, id));
            continue;
        };
        // What is recorded counts, not the switch: older recordings can be searched.
        let line = async {
            let place = app.live.place_of("metadata", &id).await.ok()?;
            app.recorders.timeline(&place.recorder, &super::presets::token_of(me), &id, from, (to - from) / 200 + 1, 200).await.ok()
        };
        match tokio::time::timeout(LINE_WITHIN, line).await.ok().flatten() {
            Some(line) if !line.recorded.contains('1') => why = (if recording { EMPTY } else { NOT_KEPT }, Some(id)),
            _ => good.push((n, id)),
        }
    }
    if good.is_empty() { Err(why) } else { Ok(good) }
}

/// What can be searched of some cameras, in their order.
async fn look(app: &App, me: &Me, ids: Vec<String>, span: Option<(i64, i64)>) -> Vec<Found> {
    let seen = me.sees(app, false).await;
    let allowed = me.client.playable_metadata(false).await.unwrap_or(None);
    let (seen, allowed) = (&seen, &allowed);
    futures::stream::iter(ids.into_iter().map(|id| async move { if may(seen, &id, |s| &s.playback) { usable(app, me, &id, allowed, span).await } else { Err((RIGHT, None)) } })).buffered(4).collect().await
}

/// `GET /api/archive/search/check?cameras=id,id&from=ms&to=ms`: the cameras that cannot be searched, each with the reason.
pub async fn check(State(app): State<App>, Extension(me): Extension<Me>, Query(q): Query<HashMap<String, String>>) -> R {
    let (ids, span) = asked_for(&q)?;
    not_too_often(&me.user, "metadata search check", CHECKS_A_MINUTE)?;
    let found = look(&app, &me, ids.clone(), Some(span)).await;
    let out: Vec<Value> = ids.iter().zip(found).filter_map(|(camera, found)| found.err().map(|((why, said), device)| json!({ "camera": camera, "why": why, "said": said, "device": device }))).collect();
    Ok(Json(json!({ "not": out })))
}

/// `GET /api/archive/search?cameras=id,id&from=ms&to=ms`: the WebSocket that searches, and sends the finds as they come.
pub async fn search(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Query(q): Query<HashMap<String, String>>, headers: HeaderMap, ws: WebSocketUpgrade) -> Response {
    let (ids, span) = match asked_for(&q).and_then(|asked| not_too_often(&me.user, "metadata search", SEARCHES_A_MINUTE).map(|()| asked)) {
        Ok(asked) => asked,
        Err(refused) => return refused.into_response(),
    };
    if owes_reason(&app, &me, &q) {
        return crate::archive::refuse_without_reason(who, super::reasons::ARCHIVE_FIRST, &headers, app.secure, ws);
    }
    let token = cookie(&headers);
    let seen = me.sees(&app, false).await;
    let (app_of, me_of, all) = (app.clone(), me.clone(), ids.clone());
    let allowed: crate::live::Allowed = Arc::new(move || {
        let (app, me, ids, token, seen) = (app_of.clone(), me_of.clone(), all.clone(), token.clone(), seen.clone());
        Box::pin(async move { me.still_signed_in(&app, token.as_deref()) && still_played(&seen, &me.sees(&app, false).await, &ids) })
    });
    let own = super::presets::token_of(&me);
    let (app_of, name) = (app.clone(), who.clone());
    let plans = Box::pin(async move {
        let found = look(&app_of, &me, ids.clone(), Some(span)).await;
        let plans: Vec<Plan> = found.into_iter().enumerate().map(|(camera, found)| match found {
            Ok(devices) => Plan { camera, devices, said: None },
            Err(((_, said), _)) => Plan { camera, devices: vec![], said: Some(said.into()) },
        }).collect();
        // Whom cameras recognised is looked up: written down with the cameras and the time.
        let mut names = vec![];
        for plan in plans.iter().filter(|p| !p.devices.is_empty()) {
            names.push(app_of.live.name(&ids[plan.camera]).await);
        }
        if !names.is_empty() {
            let at = |ms: i64| chrono::DateTime::from_timestamp_millis(ms).map(|t| t.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M:%S").to_string()).unwrap_or_default();
            app_of.store.audit(&name, "Metadata searched", &format!("{}, {} to {}", names.join(", "), at(span.0), at(span.1)), true);
        }
        plans
    });
    crate::metasearch::upgrade(app.searches.clone(), who, own, plans, span, &headers, app.secure, allowed, ws)
}

/// Who is to give a reason before recordings are opened gives it with each request for what was recorded.
fn owes_reason(app: &App, me: &Me, q: &HashMap<String, String>) -> bool {
    super::reasons::asked(app, me) && super::reasons::given(q.get("reason").map(String::as_str)).is_none()
}

/// The boxes of one camera, of all its metadata devices.
async fn boxes_of(app: &App, token: &crate::ptz::UserToken, found: Found, span: (i64, i64)) -> Value {
    let devices = match found {
        Ok(devices) => devices,
        Err(((why, said), _)) => return json!({ "why": why, "said": said }),
    };
    let mut sources = vec![];
    for (n, device) in &devices {
        match app.searches.boxes(token, device, span).await {
            Ok(Some(mut source)) => {
                source["device"] = json!(n);
                sources.push(source);
            }
            Ok(None) => {}
            Err(said) => return json!({ "why": "failed", "said": crate::log::without_os_error(&said) }),
        }
    }
    if sources.is_empty() {
        return json!({ "why": EMPTY.0, "said": EMPTY.1 });
    }
    json!({ "sources": sources })
}

/// `GET /api/archive/boxes?cameras=id,id&from=ms&to=ms`: what the cameras recognised in up to a minute, to be drawn over their
/// pictures: one entry per camera in their order, `{"sources": [one per metadata device, metasearch::boxes]}`, or `{"why", "said"}`.
pub async fn boxes(State(app): State<App>, Extension(me): Extension<Me>, Query(q): Query<HashMap<String, String>>) -> R {
    let (ids, span) = asked_for(&q)?;
    if span.1 - span.0 > BOXES_AT_MOST_MS {
        return Err(bad("Boxes are given for a minute at most"));
    }
    not_too_often(&me.user, "metadata boxes", BOXES_A_MINUTE)?;
    if owes_reason(&app, &me, &q) {
        return Err(fail(StatusCode::FORBIDDEN, super::reasons::ARCHIVE_FIRST));
    }
    let _seat = crate::metadata::Seat::take(&format!("boxes {}", me.user)).ok_or_else(|| fail(StatusCode::TOO_MANY_REQUESTS, "Too many requests of this kind. Wait a moment"))?;
    let found = look(&app, &me, ids, None).await;
    let token = super::presets::token_of(&me);
    let mut asked = vec![];
    for found in found {
        asked.push(boxes_of(&app, &token, found, span));
    }
    let out: Vec<Value> = futures::stream::iter(asked).buffered(4).collect().await;
    Ok(Json(json!({ "cameras": out })))
}

/// `GET /api/archive/search/picture?camera=id&time=ms[&full=1]`: the small picture of a find, or with `full` the picture as large
/// as it was recorded (the part in a box, metaboxes.js); 404 where there is none to show.
pub async fn picture(State(app): State<App>, Extension(me): Extension<Me>, Query(q): Query<HashMap<String, String>>) -> Result<Response, ApiError> {
    let id = camera_id(q.get("camera").map_or("", String::as_str))?;
    let time = q.get("time").and_then(|t| t.parse::<i64>().ok()).filter(|t| *t > 0).ok_or_else(|| bad("The time is missing"))?;
    let full = q.get("full").is_some_and(|v| v == "1");
    not_too_often(&me.user, "metadata search picture", PICTURES_A_MINUTE)?;
    if !may(&me.sees(&app, false).await, &id, |s| &s.playback) {
        return Err(fail(StatusCode::FORBIDDEN, NO_PLAYBACK));
    }
    if owes_reason(&app, &me, &q) {
        return Err(fail(StatusCode::FORBIDDEN, super::reasons::ARCHIVE_FIRST));
    }
    let _seat = crate::metadata::Seat::take(&format!("picture {}", me.user)).ok_or_else(|| fail(StatusCode::TOO_MANY_REQUESTS, "Too many requests of this kind. Wait a moment"))?;
    let found = crate::metasearch::still(&app.live, &super::presets::token_of(&me), &id, time, full).await;
    let data = found.map_err(|text| fail(StatusCode::BAD_GATEWAY, crate::log::without_os_error(&text)))?.ok_or_else(|| not_found("A picture of this moment"))?;
    Ok(([(header::CONTENT_TYPE, "image/jpeg")], data).into_response())
}

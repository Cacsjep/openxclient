//! XRules (xengine.rs): the rules of nodes and wires. They are OpenXClient's own, so only
//! administrators list, make, change, delete and try them, read the run log and follow the live
//! socket (`admin_only` by the path `xrules`).
//!
//! `/api/hook/{key}` (the "HTTP request arrives" node) is the one route a foreign program calls:
//! it has no session and no origin, so it stands outside those checks of the guard. The key in the
//! address is the secret, the node may ask for a sign-in on top, and the answer says nothing of
//! what the rule does. No cookie is read.

use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, Query, Request, State};
use axum::http::{header, HeaderMap, HeaderValue, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use chrono::{DateTime, Utc};
use futures::StreamExt;
use serde::Deserialize;
use serde_json::{json, Value};
use tokio::sync::broadcast::error::RecvError;
use uuid::Uuid;

use super::{bad, conflict, cookie, fail, passed_on, peer_of, SignIns, kept, must_name_modified, not_found, not_too_often, note, note_refused, same_origin, unchanged_since, ApiError, App, Me, Who, OPEN_AGAIN, R};
use crate::live::{Allowed, Browser, Recheck, GOING_AWAY, STOPPING};
use crate::models::cut;
use crate::points::{Now, Points};
use crate::wall::SIGNED_OUT;
use crate::xhttp::{self, Scheme, Verdict};
use crate::xengine::{Feed, Refused, Seat, Seen, Told, XRules, PAGES_PER_USER, RULES_AT_MOST};
use crate::xrules::{Kind, Rule, NAME_AT_MOST};

/// Rules made, changed and deleted by a user in a minute.
const CHANGES_A_MINUTE: u32 = 30;
/// Tests and actions run by hand by a user in a minute: they act at Milestone.
const TRIES_A_MINUTE: u32 = 30;
/// Requests to hooks in a minute, from one address and to one hook.
const CALLS_FROM_ONE: u32 = 120;
const CALLS_TO_ONE: u32 = 120;
const NO_ADDRESS: &str = "There is no such address";
/// Addresses whose requests to hooks are counted apart; the ones beyond share one count: whoever
/// calls has no session and chooses the address it calls from.
const HOOK_CALLERS: usize = 1000;
type Callers = std::collections::HashMap<String, (Instant, u32)>;
static HOOK_CALLS: std::sync::LazyLock<std::sync::Mutex<Callers>> = std::sync::LazyLock::new(Default::default);

/// One more request to a hook from `peer`: whether it is one of the `CALLS_FROM_ONE` of this minute.
fn called_from(callers: &mut Callers, peer: &str, now: Instant) -> bool {
    let minute = Duration::from_secs(60);
    if callers.len() >= HOOK_CALLERS {
        callers.retain(|_, (since, _)| now.saturating_duration_since(*since) < minute);
    }
    let peer = if callers.len() >= HOOK_CALLERS && !callers.contains_key(peer) { "(others)" } else { peer };
    let entry = callers.entry(peer.to_string()).or_insert((now, 0));
    if now.saturating_duration_since(entry.0) >= minute {
        *entry = (now, 0);
    }
    entry.1 = entry.1.saturating_add(1);
    entry.1 <= CALLS_FROM_ONE
}

/// Wrong sign-ins of hooks, counted as sign-in attempts are, but apart from them: a device with an
/// old password must not lock anybody out of the page.
static HOOK_SIGN_INS: std::sync::LazyLock<SignIns> = std::sync::LazyLock::new(SignIns::default);
const ROWS_USUAL: u32 = 100;
const ROWS_MOST: u32 = 200;

/// The session and the right of an open socket are asked again, and the page is pinged, this often.
const RECHECK: Duration = Duration::from_millis(if cfg!(test) { 1000 } else { 20_000 });
/// The watched rule's status is said again this often, so what counts down on the page stays true.
const STATUS_EVERY: Duration = Duration::from_secs(2);
/// The data points' values are said at most this often.
const POINTS_EVERY: Duration = Duration::from_secs(1);
/// A message of the page is no longer than this.
const WORD_AT_MOST: usize = 1024;

const WHAT: &str = "This rule";
const TOO_SLOW: &str = "the page did not take it";

fn refusal(why: Refused) -> ApiError {
    match why {
        Refused::Gone => not_found(WHAT),
        Refused::Full => conflict(format!("There are {RULES_AT_MOST} rules already, the most there may be.")),
        Refused::Invalid(said) => bad(said),
        Refused::Store(said) => fail(StatusCode::INTERNAL_SERVER_ERROR, said),
    }
}

/// What a saved change did, for Activity.
fn changed(before: &Rule, after: &Rule) -> String {
    let mut parts = vec![];
    if before.name != after.name {
        parts.push(format!("name: {} -> {}", json!(before.name), json!(after.name)));
    }
    if before.enabled != after.enabled {
        parts.push(if after.enabled { "off -> on" } else { "on -> off" }.to_string());
    }
    if before.nodes != after.nodes || before.wires != after.wires {
        parts.push("nodes or wires changed".to_string());
    }
    cut(&format!("{}: {}", before.name, parts.join("; ")), 600)
}

/// `GET /api/xrules`: every rule, by name.
pub async fn list(State(app): State<App>) -> R {
    Ok(Json(json!({ "rules": app.xrules.list().into_iter().map(Rule::shown).collect::<Vec<_>>() })))
}

/// `POST /api/xrules`: a new rule.
pub async fn create(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Json(mut rule): Json<Rule>) -> R {
    not_too_often(&me.user, "XRules changes", CHANGES_A_MINUTE)?;
    rule.id = Uuid::new_v4();
    let name = cut(rule.name.trim(), NAME_AT_MOST);
    let _editing = app.store.editing();
    let saved = app.xrules.save(rule).map_err(refusal);
    note(&app, &who, "XRule created", &name, &saved);
    Ok(Json(json!(saved?.shown())))
}

/// `PUT /api/xrules/{id}`: the whole rule, changed. One that only switches it on or off is said so.
pub async fn change(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Path(id): Path<Uuid>, Json(mut rule): Json<Rule>) -> R {
    not_too_often(&me.user, "XRules changes", CHANGES_A_MINUTE)?;
    let _editing = app.store.editing();
    let before = app.xrules.get(id).ok_or_else(|| not_found(WHAT))?;
    rule.id = id;
    // What the page was not told (sealed secrets, the address of a hook) is taken from the stored rule.
    rule.keep_secrets(Some(&before)).map_err(|said| {
        let refused = bad(said);
        note_refused(&app, &who, "XRule changed", &before.name, &refused);
        refused
    })?;
    let seen = (rule.modified != DateTime::<Utc>::default()).then_some(rule.modified);
    // What was asked for as it would be kept, without the switch: a draft passes the check whatever it lacks.
    let mut asked = rule.clone();
    asked.enabled = false;
    let checked = asked.tidy_and_check();
    asked.enabled = before.enabled;
    asked.modified = before.modified;
    let same = checked.is_ok() && asked == before;
    let action = match (same && rule.enabled != before.enabled, rule.enabled) {
        (true, true) => "XRule switched on",
        (true, false) => "XRule switched off",
        _ => "XRule changed",
    };
    let refused = |e: ApiError| { note_refused(&app, &who, action, &before.name, &e); e };
    let seen = must_name_modified(seen).map_err(refused)?;
    unchanged_since(Some(seen), before.modified, WHAT, OPEN_AGAIN).map_err(refused)?;
    if same && rule.enabled == before.enabled {
        return Ok(Json(json!(before.shown())));
    }
    let saved = app.xrules.save(rule).map_err(refusal);
    let detail = match &saved {
        Ok(after) if !same => changed(&before, after),
        _ => before.name.clone(),
    };
    note(&app, &who, action, &detail, &saved);
    Ok(Json(json!(saved?.shown())))
}

/// `DELETE /api/xrules/{id}`.
pub async fn remove(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Path(id): Path<Uuid>) -> R {
    not_too_often(&me.user, "XRules changes", CHANGES_A_MINUTE)?;
    let _editing = app.store.editing();
    let rule = app.xrules.get(id).ok_or_else(|| not_found(WHAT))?;
    let written = kept(app.xrules.remove(id));
    note(&app, &who, "XRule deleted", &rule.name, &written);
    written?;
    super::done()
}

#[derive(Deserialize)]
pub struct LogAsked {
    rule: Option<Uuid>,
    /// The id of a row: only older ones.
    before: Option<i64>,
    take: Option<u32>,
}

/// `GET /api/xrules/log`: rows of the run log, the newest first.
pub async fn log(State(app): State<App>, Query(q): Query<LogAsked>) -> R {
    let take = q.take.unwrap_or(ROWS_USUAL).min(ROWS_MOST);
    Ok(Json(json!({ "rows": app.store.rule_log(q.rule, q.before, take) })))
}

/// `DELETE /api/xrules/log`: every row of the run log goes, of all rules, for everybody.
pub async fn clear_log(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>) -> R {
    not_too_often(&me.user, "XRules changes", CHANGES_A_MINUTE)?;
    let _editing = app.store.editing();
    let cleared = app.xrules.clear_log();
    let detail = match &cleared {
        Ok(1) => "1 row".to_string(),
        Ok(rows) => format!("{rows} rows"),
        Err(_) => "all rows".to_string(),
    };
    let written = kept(cleared.map(|_| ()));
    note(&app, &who, "XRules run log cleared", &detail, &written);
    written?;
    super::done()
}

#[derive(Deserialize)]
pub struct Tested {
    node: String,
    act: bool,
}

/// `POST /api/xrules/{id}/test`: as if an "Event", "HTTP request arrives" or "Time" node had fired. What came of it is a row
/// of the run log.
pub async fn test(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Path(id): Path<Uuid>, Json(asked): Json<Tested>) -> R {
    not_too_often(&me.user, "XRules tries", TRIES_A_MINUTE)?;
    let rule = app.xrules.get(id).ok_or_else(|| not_found(WHAT))?;
    // The rule is there: what is gone is a node of the kind asked for.
    let done = app.xrules.test(id, &asked.node, asked.act).map_err(|why| if why == Refused::Gone { not_found("This node") } else { refusal(why) });
    let how = if asked.act { "with its actions" } else { "without its actions" };
    note(&app, &who, "XRule tested", &format!("{}: {how}", rule.name), &done);
    done?;
    super::done()
}

#[derive(Deserialize)]
pub struct Ran {
    node: String,
}

/// `POST /api/xrules/{id}/run`: carries out one action node now.
pub async fn run(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Path(id): Path<Uuid>, Json(asked): Json<Ran>) -> R {
    not_too_often(&me.user, "XRules tries", TRIES_A_MINUTE)?;
    let rule = app.xrules.get(id).ok_or_else(|| not_found(WHAT))?;
    let done = app.xrules.run_now(id, &asked.node).map_err(|why| if why == Refused::Gone { not_found("This node") } else { refusal(why) });
    note(&app, &who, "XRule action run", &rule.name, &done);
    done?;
    super::done()
}

/// `POST /api/xrules/{id}/press`: a "Button" node of the rule as saved is pressed. A run like that
/// of an event, not a test; what came of it is a row of the run log.
pub async fn press(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Path(id): Path<Uuid>, Json(asked): Json<Ran>) -> R {
    not_too_often(&me.user, "XRules tries", TRIES_A_MINUTE)?;
    let rule = app.xrules.get(id).ok_or_else(|| not_found(WHAT))?;
    let done = app.xrules.press(id, &asked.node).map_err(|why| if why == Refused::Gone { not_found("This node") } else { refusal(why) });
    note(&app, &who, "XRule button pressed", &rule.name, &done);
    done?;
    super::done()
}

/// `POST /api/xrules/{id}/read`: reads the "Modbus value" node as it is saved, once. No run is
/// started; `{ok, said}` is the value, or why there is none.
pub async fn read(State(app): State<App>, Extension(me): Extension<Me>, Path(id): Path<Uuid>, Json(asked): Json<Ran>) -> R {
    not_too_often(&me.user, "XRules Modbus readings", TRIES_A_MINUTE)?;
    let rule = app.xrules.get(id).ok_or_else(|| not_found(WHAT))?;
    let Some(Kind::Modbus(reading)) = rule.node(&asked.node).map(|n| &n.kind) else { return Err(not_found("This node")) };
    // Of what a rule needs, a reading needs the host only.
    if reading.host.is_empty() {
        return Err(bad("This node needs a host."));
    }
    let (ok, said) = match app.xrules.read_now(reading).await {
        Ok(value) => (true, value),
        Err(said) => (false, said),
    };
    Ok(Json(json!({ "ok": ok, "said": said })))
}

/// `GET` and `POST /api/hook/{key}`: fires the "HTTP request arrives" node of that address and
/// answers 204 at once; the rule runs after. A key nobody has, a rule that is off and a draft
/// answer the same 404. A body is read up to the limit of who is not signed in; of it only the
/// values the node picks go on.
pub async fn hook(State(app): State<App>, Path(key): Path<String>, request: Request) -> Response {
    // HEAD would be served by the handler of GET, and must not fire anything.
    if !matches!(*request.method(), Method::GET | Method::POST) {
        return fail(StatusCode::METHOD_NOT_ALLOWED, "This address takes GET and POST.").into_response();
    }
    let peer = request.extensions().get::<axum::extract::ConnectInfo<std::net::SocketAddr>>().map(|c| peer_of(&c.0)).unwrap_or_default();
    if !called_from(&mut HOOK_CALLS.lock().unwrap_or_else(|e| e.into_inner()), &peer, Instant::now()) {
        return fail(StatusCode::TOO_MANY_REQUESTS, "Too many requests of this kind. Wait a moment").into_response();
    }
    let Some(at) = xhttp::is_key(&key).then(|| app.xrules.hook(&key)).flatten() else {
        return fail(StatusCode::NOT_FOUND, NO_ADDRESS).into_response();
    };
    if at.hook.auth != Scheme::None {
        let mut tried = match HOOK_SIGN_INS.attempt_at(&key, &peer, passed_on(request.headers())) {
            Ok(tried) => tried,
            Err(e) => return e.into_response(),
        };
        let uri = request.uri().path_and_query().map_or("", |p| p.as_str());
        let calling = xhttp::Calling { method: request.method().as_str(), uri, headers: request.headers() };
        if let Verdict::Refused { wrong, challenges } = xhttp::admit(&at.hook, at.hook.secret.open().as_deref(), &calling) {
            tried.wrong = wrong;
            let mut response = fail(StatusCode::UNAUTHORIZED, "The sign-in of this address is missing or wrong").into_response();
            for line in challenges.iter().filter_map(|c| HeaderValue::from_str(c).ok()) {
                response.headers_mut().append(header::WWW_AUTHENTICATE, line);
            }
            return response;
        }
    }
    // Counted only here: who has the address but not the sign-in cannot use up what the hook takes.
    if let Err(e) = not_too_often(&key, "Requests to one hook", CALLS_TO_ONE) {
        return e.into_response();
    }
    // `to_the_end` has read the body of a POST already; of a GET it is read here, with the same
    // limits and the same answers, and nothing runs when it is refused.
    let (parts, body) = request.into_parts();
    let body = match super::whole_body(body, super::UNKNOWN_BODY_AT_MOST, super::UNKNOWN_BODY_WITHIN).await {
        Ok(body) => body,
        Err(refused) => return refused,
    };
    let content_type = parts.headers.get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).unwrap_or("");
    app.xrules.arrived(&at, &xhttp::Arrived { body: std::str::from_utf8(&body).ok(), content_type, query: parts.uri.query().unwrap_or("") });
    StatusCode::NO_CONTENT.into_response()
}

/// `GET /api/xrules/live`: the socket of the page of the rules. The page says which rule it watches
/// (`{"watch": id | null}`) and whether it wants the incoming events (`{"feed": bool}`); it is told
/// of rows of the run log and that it was emptied, the watched rule's status, events, data point
/// values and that rules were saved or removed.
pub async fn live(State(app): State<App>, Extension(me): Extension<Me>, headers: HeaderMap, ws: WebSocketUpgrade) -> Response {
    if !same_origin(&headers, None, app.secure) {
        return fail(StatusCode::FORBIDDEN, "This request did not come from the page of this service").into_response();
    }
    let Some(seat) = app.xrules.seat(&me.sid().to_uppercase()) else {
        return fail(StatusCode::TOO_MANY_REQUESTS, format!("At most {PAGES_PER_USER} pages of one user follow XRules at once.")).into_response();
    };
    let token = cookie(&headers);
    let (app_of, me_of) = (app.clone(), me.clone());
    let allowed: Allowed = Arc::new(move || {
        let (app, me, token) = (app_of.clone(), me_of.clone(), token.clone());
        Box::pin(async move { me.still_signed_in(&app, token.as_deref()) && me.is_admin() })
    });
    let rid = crate::log::rid();
    let (hub, points, user) = (app.xrules.clone(), app.points.clone(), me.user.clone());
    ws.max_message_size(WORD_AT_MOST).max_frame_size(WORD_AT_MOST).on_upgrade(move |socket| crate::log::with(rid, serve(hub, points, socket, user, allowed, seat)))
}

/// Every data point's value by its id, as the socket says it: a number (of a switch 1 or 0), or
/// the text of a point that holds one.
fn said_values(points: &Points) -> serde_json::Map<String, Value> {
    let said = |now: Now| match now {
        Now::Number(v) => json!(v),
        Now::Switch(on) => json!(u8::from(on)),
        Now::Text(text) => json!(text),
    };
    points.values().into_iter().map(|(id, now)| (id.to_string(), said(now))).collect()
}

/// The live status of the rule as a word to the page; none: there is no such rule.
fn status_of(hub: &XRules, id: Uuid) -> Option<String> {
    let status = hub.status(id)?;
    let mut word = json!(status);
    word["rule"] = json!(id);
    Some(json!({ "status": word }).to_string())
}

/// The next event of the feed; never done without one.
async fn next_seen(feed: &mut Option<Feed>) -> Result<Seen, RecvError> {
    match feed {
        Some(feed) => feed.events.recv().await,
        None => std::future::pending().await,
    }
}

/// One open page. What it cannot take in time ends the socket: nothing is queued beyond the
/// hub's bounded channels, and a page that reads anew has the log to go by.
async fn serve(hub: Arc<XRules>, points: Arc<Points>, socket: WebSocket, user: String, allowed: Allowed, _seat: Seat) {
    let (sink, mut source) = socket.split();
    let mut page = Browser::new(sink, Duration::from_secs(10));
    let mut door = hub.enter();
    let started = Instant::now();
    crate::info!("xrules socket open {}", crate::log::kv("user", &user));
    let mut told = hub.subscribe();
    let mut values = points.subscribe();
    // So that the first second's look, which is at once, says all values.
    values.mark_changed();
    let mut watched: Option<Uuid> = None;
    let mut feed: Option<Feed> = None;
    let mut feed_full = false;
    let mut check = Recheck::new(allowed, RECHECK * 3);
    let mut ping = tokio::time::interval_at(tokio::time::Instant::now() + RECHECK, RECHECK);
    let mut status = tokio::time::interval(STATUS_EVERY);
    let mut second = tokio::time::interval(POINTS_EVERY);
    let mut heard = Instant::now();
    let reason = 'socket: loop {
        let words: Vec<String> = tokio::select! {
            said = told.recv() => match said {
                Ok(Told::Row(row)) => vec![json!({ "row": row.as_ref() }).to_string()],
                Ok(Told::Status(id)) => watched.filter(|w| *w == id).and_then(|id| status_of(&hub, id)).into_iter().collect(),
                Ok(Told::Rules) => vec![json!({ "rules": true }).to_string()],
                Ok(Told::Cleared) => vec![json!({ "cleared": true }).to_string()],
                Err(RecvError::Lagged(_)) => break TOO_SLOW,
                Err(RecvError::Closed) => break "the service let go of it",
            },
            seen = next_seen(&mut feed) => match seen {
                Ok(seen) => vec![json!({ "event": seen }).to_string()],
                Err(RecvError::Lagged(_)) => break TOO_SLOW,
                Err(RecvError::Closed) => break "the service let go of it",
            },
            came = source.next() => match came {
                Some(Ok(Message::Text(text))) => {
                    heard = Instant::now();
                    let said: Value = serde_json::from_str(text.as_str()).unwrap_or(Value::Null);
                    let mut words = vec![];
                    match said.get("watch") {
                        Some(Value::Null) => watched = None,
                        Some(watch) => {
                            if let Some(id) = watch.as_str().and_then(|w| Uuid::parse_str(w).ok()) {
                                watched = Some(id);
                                words.extend(status_of(&hub, id));
                            }
                        }
                        None => {}
                    }
                    match said.get("feed").and_then(Value::as_bool) {
                        Some(true) if feed.is_none() => {
                            feed = hub.feed();
                            if feed.is_none() && !feed_full {
                                feed_full = true;
                                words.push(json!({ "feedFull": true }).to_string());
                            }
                        }
                        Some(false) => feed = None,
                        _ => {}
                    }
                    words
                }
                Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break "the page closed it",
                Some(Ok(_)) => {
                    heard = Instant::now();
                    vec![]
                }
            },
            _ = status.tick() => watched.and_then(|id| status_of(&hub, id)).into_iter().collect(),
            _ = second.tick() => {
                if values.has_changed().unwrap_or(false) {
                    let _ = values.borrow_and_update();
                    vec![json!({ "points": said_values(&points) }).to_string()]
                } else {
                    vec![]
                }
            }
            _ = ping.tick() => {
                if heard.elapsed() > RECHECK * 3 {
                    break "the page no longer answers";
                }
                check.begin();
                if !page.ping().await {
                    break "the page is gone";
                }
                vec![]
            }
            still = check.answer() => {
                if !still {
                    page.close(Some(SIGNED_OUT), &mut source).await;
                    break "the session is over";
                }
                vec![]
            }
            _ = door.stopping() => {
                page.close(Some(GOING_AWAY), &mut source).await;
                break STOPPING;
            }
        };
        for word in words {
            if !page.say(word).await {
                break 'socket TOO_SLOW;
            }
        }
    };
    crate::info!("xrules socket closed {} s={} sent={} {}", crate::log::kv("user", &user), started.elapsed().as_secs(), page.sent, crate::log::kv("reason", reason));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_callers_of_hooks_are_counted_and_only_so_many_apart() {
        let mut callers = Callers::default();
        let now = Instant::now();
        assert_eq!((0..CALLS_FROM_ONE + 1).filter(|_| called_from(&mut callers, "192.0.2.1", now)).count(), CALLS_FROM_ONE as usize);
        for n in 0..HOOK_CALLERS * 3 {
            called_from(&mut callers, &format!("2001:db8::{n:x}"), now);
        }
        assert_eq!(callers.len(), HOOK_CALLERS + 1);
        assert!(!called_from(&mut callers, "2001:db8::ffff:1", now), "the ones beyond share one count");
        assert!(called_from(&mut callers, "2001:db8::ffff:1", now + Duration::from_secs(61)), "a new minute");
        assert!(callers.len() <= 2);
    }
}

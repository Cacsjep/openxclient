//! Patrolling profiles of a PTZ camera, read and written with the signed-in user's own login:
//! which presets the camera goes to, in which order, and how long it stays at each. Started and
//! stopped at the recording server, as everything that moves a camera (`ptz.rs`).
//!
//! Measured on 2026 R2, all of it answered at once and without a task record: a profile is made
//! without its presets (a `POST` that carries `patrollingEntry` is a 404), each is added with the
//! task `AddPatrollingEntry`, the nth is changed by the nth place of a `PATCH`, and
//! `RemovePatrollingEntry` takes away the one of that place, counted from 0. Times are whole
//! seconds written as whole numbers: 7.5, and 7.0 too, is taken without a word and stored as 0.
//! So every write is read back.

use axum::extract::{Path, State};
use axum::http::{Method, StatusCode};
use axum::{Extension, Json};
use serde::Deserialize;
use serde_json::{json, Map, Value};

use super::devadmin::lost;
use super::events::{guid, used_by};
use super::presets::{self, description_of, is, name, named_twice, rights, token_of};
use super::{bad, conflict, done, fail, gone, name_of, not_found, not_too_often, note, ApiError, App, Me, Who, NAME_AT_MOST, R};

const CHANGES_A_MINUTE: u32 = 60;
const READS_A_MINUTE: u32 = 120;
const ORDERS_A_MINUTE: u32 = 30;
const STOPS_AT_MOST: usize = 50;
const WAIT_AT_MOST: u32 = 86_400;
const MOVE_AT_MOST: u32 = 3_600;
/// How much of the stops Activity says before and after a change.
const WORDS_AT_MOST: usize = 600;

const THIS: &str = "This patrolling profile";
const NO_CHANGE: &str = "Milestone does not allow you to change the patrolling profiles of this camera";
const NO_PATROL: &str = "Milestone does not allow you to start or stop patrolling with this camera";

/// A movement: how fast (0 to 1, 1 is full speed) and how many seconds it is expected to take.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
struct Movement {
    speed: f64,
    time: u32,
}

/// What Milestone gives a movement nobody set.
const PLAIN: Movement = Movement { speed: 1.0, time: 3 };

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
struct Stop {
    preset: String,
    wait: u32,
    /// The movement to the next one; only with `transitions`.
    next: Option<Movement>,
}

/// Where the camera goes when the patrolling ends.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
struct End {
    preset: String,
    speed: f64,
    time: u32,
}

impl End {
    fn of(preset: String, by: Movement) -> End {
        End { preset, speed: by.speed, time: by.time }
    }

    fn by(&self) -> Movement {
        Movement { speed: self.speed, time: self.time }
    }
}

/// A whole profile, as the page sends it; any other key is refused.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    name: String,
    #[serde(default)]
    description: String,
    stops: Vec<Stop>,
    /// Whether the movements have a speed and a time of their own.
    #[serde(default)]
    transitions: bool,
    /// The movement to the first preset; only with `transitions`.
    first: Option<Movement>,
    end: Option<End>,
}

fn moved(m: Movement) -> Result<Movement, ApiError> {
    if !(0.0..=1.0).contains(&m.speed) || !(1..=MOVE_AT_MOST).contains(&m.time) {
        return Err(bad(format!("A movement has a speed of 0 to 1 and takes 1 to {MOVE_AT_MOST} seconds.")));
    }
    Ok(m)
}

/// The profile as it is to be, or what is wrong with it.
fn checked(asked: Profile) -> Result<Profile, ApiError> {
    if asked.stops.is_empty() || asked.stops.len() > STOPS_AT_MOST {
        return Err(bad(format!("A patrolling profile has 1 to {STOPS_AT_MOST} presets.")));
    }
    if asked.stops.iter().any(|s| s.wait > WAIT_AT_MOST) {
        return Err(bad(format!("The camera stays at a preset for 0 to {WAIT_AT_MOST} seconds.")));
    }
    let own = |m: Option<Movement>| asked.transitions.then(|| moved(m.unwrap_or(PLAIN))).transpose();
    Ok(Profile {
        name: name_of(Some(&asked.name), "A patrolling profile", NAME_AT_MOST)?,
        description: description_of(&asked.description)?.to_string(),
        first: own(asked.first)?,
        stops: asked.stops.iter().map(|s| Ok(Stop { preset: guid(&s.preset, "a preset")?, wait: s.wait, next: own(s.next)? })).collect::<Result<_, ApiError>>()?,
        transitions: asked.transitions,
        end: asked.end.map(|e| Ok::<_, ApiError>(End::of(guid(&e.preset, "a preset")?, moved(e.by())?))).transpose()?,
    })
}

fn movement(of: &Value, speed: &str, time: &str) -> Movement {
    Movement { speed: of[speed].as_f64().unwrap_or(PLAIN.speed), time: of[time].as_f64().unwrap_or(0.0) as u32 }
}

fn id_of(v: &Value) -> String {
    v.as_str().unwrap_or("").to_lowercase()
}

fn entries(raw: &Value) -> &[Value] {
    raw["patrollingEntry"].as_array().map(Vec::as_slice).unwrap_or(&[])
}

/// What Milestone has, in the same shape.
fn as_kept(raw: &Value) -> Profile {
    let transitions = raw["customizeTransitions"] == true;
    let mut stops: Vec<&Value> = entries(raw).iter().collect();
    stops.sort_by_key(|e| e["order"].as_i64().unwrap_or(0));
    let end = id_of(&raw["endPresetId"]);
    Profile {
        name: name(raw).to_string(),
        description: raw["description"].as_str().unwrap_or("").to_string(),
        stops: stops.iter().map(|e| Stop { preset: id_of(&e["presetId"]), wait: e["waitTime"].as_f64().unwrap_or(0.0) as u32, next: transitions.then(|| movement(e, "speed", "transitionTime")) }).collect(),
        transitions,
        first: transitions.then(|| movement(raw, "initSpeed", "initTransitionTime")),
        end: (!end.is_empty()).then(|| End::of(end, movement(raw, "endSpeed", "endTransitionTime"))),
    }
}

/// What a `PATCH` has to say so that `old` becomes `new`: only what differs, the presets by their place.
fn patch(old: &Value, new: &Profile) -> Map<String, Value> {
    let differs = |of: &Value, all: Vec<(&str, Value)>| -> Map<String, Value> {
        let same = |key: &str, a: &Value, b: &Value| if key.ends_with("resetId") { json!(id_of(a)) == *b } else { a == b || a.as_f64().is_some_and(|a| Some(a) == b.as_f64()) };
        all.into_iter().filter(|(key, v)| !same(key, &of[*key], v)).map(|(key, v)| (key.to_string(), v)).collect()
    };
    let mut all = vec![("name", json!(new.name)), ("description", json!(new.description)), ("customizeTransitions", json!(new.transitions))];
    if let Some(m) = new.first {
        all.extend([("initSpeed", json!(m.speed)), ("initTransitionTime", json!(m.time))]);
    }
    all.push(("endPresetId", json!(new.end.as_ref().map(|e| e.preset.as_str()).unwrap_or(""))));
    let mut out = differs(old, all);
    if let Some(end) = &new.end {
        let by = differs(old, vec![("endSpeed", json!(end.speed)), ("endTransitionTime", json!(end.time))]);
        // Milestone takes a preset for the end only together with a movement to it.
        if !by.is_empty() || out.contains_key("endPresetId") {
            out.extend([("endPresetId".into(), json!(end.preset)), ("endSpeed".into(), json!(end.speed)), ("endTransitionTime".into(), json!(end.time))]);
        }
    }
    let places: Vec<Map<String, Value>> = new
        .stops
        .iter()
        .enumerate()
        .map(|(place, stop)| {
            let mut all = vec![("order", json!(place)), ("presetId", json!(stop.preset)), ("waitTime", json!(stop.wait))];
            if let Some(m) = stop.next {
                all.extend([("speed", json!(m.speed)), ("transitionTime", json!(m.time))]);
            }
            differs(entries(old).get(place).unwrap_or(&Value::Null), all)
        })
        .collect();
    if places.iter().any(|p| !p.is_empty()) {
        out.insert("patrollingEntry".into(), json!(places));
    }
    out
}

/// A profile in words, part by part, for Activity.
fn words(p: &Profile, presets: &[Value]) -> Vec<(&'static str, String)> {
    let preset = |id: &str| presets.iter().find(|x| is(x, id)).map(|x| name(x).to_string()).unwrap_or_else(|| "unknown preset".into());
    let by = |m: Movement| format!("speed {}, {} s", m.speed, m.time);
    let next = |m: Option<Movement>| m.map(|m| format!(", then {}", by(m))).unwrap_or_default();
    vec![
        ("name", format!("\"{}\"", p.name)),
        ("description", format!("\"{}\"", crate::models::cut(&p.description, 200))),
        ("presets", crate::models::cut(&p.stops.iter().map(|s| format!("“{}” for {} s{}", preset(&s.preset), s.wait, next(s.next))).collect::<Vec<_>>().join(", "), WORDS_AT_MOST)),
        ("first movement", p.first.map(by).unwrap_or_else(|| "plain".into())),
        ("at the end", p.end.as_ref().map(|e| format!("“{}”, {}", preset(&e.preset), by(e.by()))).unwrap_or_else(|| "nothing".into())),
    ]
}

async fn read(me: &Me, camera: &str) -> Result<Vec<Value>, ApiError> {
    let all = me.client.call(Method::GET, &format!("cameras/{camera}/patrollingProfiles"), None).await.map_err(gone("This camera"))?;
    Ok(all["array"].as_array().cloned().unwrap_or_default())
}

/// For a change: the camera's id and name.
async fn to_change(app: &App, me: &Me, camera: &str) -> Result<(String, String), ApiError> {
    let (id, [_, edit, _]) = rights(app, me, camera).await?;
    if !edit {
        return Err(fail(StatusCode::FORBIDDEN, NO_CHANGE));
    }
    not_too_often(&me.user, "patrolling profile changes", CHANGES_A_MINUTE)?;
    let called = camera_name(me, &id).await?;
    Ok((id, called))
}

async fn camera_name(me: &Me, id: &str) -> Result<String, ApiError> {
    let item = me.client.item("cameras", id).await.map_err(gone("This camera"))?;
    Ok(item["name"].as_str().unwrap_or(id).to_string())
}

/// `GET /api/patrols/{camera}`: the profiles by name, the presets they may name, and what the user may do.
pub async fn list(State(app): State<App>, Extension(me): Extension<Me>, Path(camera): Path<String>) -> R {
    let (id, [go, edit, _]) = rights(&app, &me, &camera).await?;
    not_too_often(&me.user, "patrolling profiles", READS_A_MINUTE)?;
    let (mut all, mut presets) = tokio::try_join!(read(&me, &id), presets::read(&me, &id))?;
    all.sort_by(|a, b| crate::report::natural(name(a), name(b)));
    presets.sort_by(|a, b| crate::report::natural(name(a), name(b)));
    let by = |m: Movement| json!({ "speed": m.speed, "time": m.time });
    let items: Vec<Value> = all
        .iter()
        .map(|raw| {
            let p = as_kept(raw);
            json!({ "id": raw["id"], "name": p.name, "description": p.description, "transitions": p.transitions, "first": p.first.map(by),
                "stops": p.stops.iter().map(|s| json!({ "preset": s.preset, "wait": s.wait, "next": s.next.map(by) })).collect::<Vec<_>>(),
                "end": p.end.map(|e| json!({ "preset": e.preset, "speed": e.speed, "time": e.time })) })
        })
        .collect();
    let presets: Vec<Value> = presets.iter().map(|p| json!({ "id": id_of(&p["id"]), "name": name(p) })).collect();
    Ok(Json(json!({ "items": items, "presets": presets, "may": { "go": go, "edit": edit } })))
}

/// `GET /api/patrols/{camera}/running`: the profile the camera runs now (`id` is null when it does
/// not patrol), as its recording server says.
pub async fn running(State(app): State<App>, Extension(me): Extension<Me>, Path(camera): Path<String>) -> R {
    let (id, [go, ..]) = rights(&app, &me, &camera).await?;
    if !go {
        return Err(fail(StatusCode::FORBIDDEN, NO_PATROL));
    }
    let now = app.ptz.patrolling(&me.user, &id, token_of(&me)).await.map_err(|(status, said)| fail(status, said))?;
    Ok(Json(json!({ "id": now })))
}

/// Writes `new` over what Milestone has (`old`) and reads it back. Presets are added first and
/// taken away last: whatever fails on the way, nothing of the old order was lost before.
async fn write(me: &Me, camera: &str, id: &str, old: &Value, new: &Profile) -> Result<(), ApiError> {
    let path = format!("patrollingProfiles/{id}");
    let had = entries(old).len();
    let mut now = old.clone();
    for (place, stop) in new.stops.iter().enumerate().skip(had) {
        let entry = json!({ "order": place, "presetId": stop.preset, "waitTime": stop.wait });
        me.client.change_once(Method::POST, &format!("{path}?task=AddPatrollingEntry"), entry).await.map_err(lost(THIS))?;
    }
    if new.stops.len() > had {
        now = one(&read(me, camera).await?, id)?.clone();
    }
    let body = patch(&now, new);
    if !body.is_empty() {
        me.client.change_once(Method::PATCH, &path, Value::Object(body)).await.map_err(lost(THIS))?;
    }
    for place in (new.stops.len()..had).rev() {
        me.client.change_once(Method::POST, &format!("{path}?task=RemovePatrollingEntry"), json!({ "itemSelection": format!("PatrollingEntry[{place}]") })).await.map_err(lost(THIS))?;
    }
    if as_kept(one(&read(me, camera).await?, id)?) != *new {
        return Err(fail(StatusCode::BAD_GATEWAY, "Milestone stored this patrolling profile otherwise than it was sent. Look at it before it is used."));
    }
    Ok(())
}

fn one<'a>(all: &'a [Value], id: &str) -> Result<&'a Value, ApiError> {
    all.iter().find(|p| is(p, id)).ok_or_else(|| not_found(THIS))
}

/// Every preset named is one of this camera.
fn known(p: &Profile, presets: &[Value]) -> Result<(), ApiError> {
    let named = p.stops.iter().map(|s| &s.preset).chain(p.end.as_ref().map(|e| &e.preset));
    if named.into_iter().any(|id| !presets.iter().any(|x| is(x, id))) {
        return Err(conflict("A preset of this patrolling profile no longer exists on this camera."));
    }
    Ok(())
}

/// `POST /api/patrols/{camera}`: a new profile. One that could not be written whole is deleted again.
pub async fn create(State(app): State<App>, Extension(me): Extension<Me>, Extension(Who(who)): Extension<Who>, Path(camera): Path<String>, Json(asked): Json<Profile>) -> R {
    let new = checked(asked)?;
    let (id, camera) = to_change(&app, &me, &camera).await?;
    let mut detail = format!("{camera}: {}", new.name);
    let made = async {
        let (all, presets) = tokio::try_join!(read(&me, &id), presets::read(&me, &id))?;
        known(&new, &presets)?;
        named_twice("patrolling profile", &all, &new.name, "")?;
        detail += &words(&new, &presets)[2..].iter().filter(|(_, v)| v != "plain" && v != "nothing").map(|(k, v)| format!("; {k}: {v}")).collect::<String>();
        let made = me.client.change_once(Method::POST, &format!("cameras/{id}/patrollingProfiles"), json!({ "name": new.name, "description": new.description })).await.map_err(lost("This camera"))?;
        let profile = guid(made["result"]["id"].as_str().unwrap_or(""), "a patrolling profile").map_err(|_| fail(StatusCode::BAD_GATEWAY, "Milestone did not say whether it made the patrolling profile. Look at the list before you try again."))?;
        if let Err(e) = write(&me, &id, &profile, &made["result"], &new).await {
            let back = me.client.call(Method::DELETE, &format!("cameras/{id}/patrollingProfiles/{profile}"), None).await;
            detail += if back.is_ok() { "; it was deleted again" } else { "; it exists, not whole" };
            return Err(e);
        }
        Ok(profile)
    }
    .await;
    note(&app, &who, "Patrolling profile created", &detail, &made);
    super::forget_kept(me.client.base());
    Ok(Json(json!({ "ok": true, "id": made? })))
}

/// `PUT /api/patrols/{camera}/{id}`: the whole profile as it is to be. It keeps its id.
pub async fn change(State(app): State<App>, Extension(me): Extension<Me>, Extension(Who(who)): Extension<Who>, Path((camera, profile)): Path<(String, String)>, Json(asked): Json<Profile>) -> R {
    let profile = guid(&profile, "a patrolling profile")?;
    let new = checked(asked)?;
    let (id, camera) = to_change(&app, &me, &camera).await?;
    let mut detail = format!("{camera}: {profile}");
    let result = async {
        let (all, presets) = tokio::try_join!(read(&me, &id), presets::read(&me, &id))?;
        let old = one(&all, &profile)?;
        let was = as_kept(old);
        let changes: Vec<String> = words(&was, &presets).into_iter().zip(words(&new, &presets)).filter(|(a, b)| a != b).map(|((key, a), (_, b))| format!("{key}: {a} -> {b}")).collect();
        detail = format!("{camera}: {}", [vec![was.name.clone()], changes].concat().join("; "));
        if was == new {
            return Ok(false);
        }
        known(&new, &presets)?;
        named_twice("patrolling profile", &all, &new.name, &profile)?;
        write(&me, &id, &profile, old, &new).await.map(|()| true)
    }
    .await;
    if !matches!(result, Ok(false)) {
        note(&app, &who, "Patrolling profile changed", &detail, &result);
        super::forget_kept(me.client.base());
    }
    result?;
    done()
}

/// `GET /api/patrols/{camera}/{id}/usedby`: the rules that name it (`users` is null when they
/// could not be read), for the question before it is deleted.
pub async fn used(State(app): State<App>, Extension(me): Extension<Me>, Path((camera, profile)): Path<(String, String)>) -> R {
    rights(&app, &me, &camera).await?;
    let profile = guid(&profile, "a patrolling profile")?;
    not_too_often(&me.user, "patrolling profiles", READS_A_MINUTE)?;
    Ok(Json(json!({ "users": used_by(&me, &[profile]).await })))
}

/// `DELETE /api/patrols/{camera}/{id}`
pub async fn remove(State(app): State<App>, Extension(me): Extension<Me>, Extension(Who(who)): Extension<Who>, Path((camera, profile)): Path<(String, String)>) -> R {
    let profile = guid(&profile, "a patrolling profile")?;
    let (id, camera) = to_change(&app, &me, &camera).await?;
    let mut detail = format!("{camera}: {profile}");
    let result = async {
        detail = format!("{camera}: {}", name(one(&read(&me, &id).await?, &profile)?));
        detail += &presets::named_by(&used_by(&me, std::slice::from_ref(&profile)).await.unwrap_or_default());
        me.client.call(Method::DELETE, &format!("cameras/{id}/patrollingProfiles/{profile}"), None).await.map_err(lost(THIS))
    }
    .await;
    note(&app, &who, "Patrolling profile deleted", &detail, &result);
    super::forget_kept(me.client.base());
    result?;
    done()
}

/// Starts (`on`) or stops a profile with the user's own token, so Milestone applies their PTZ
/// permission and priority.
async fn order(app: &App, me: &Me, who: &str, camera: &str, profile: &str, on: bool) -> R {
    let profile = guid(profile, "a patrolling profile")?;
    let (id, [go, ..]) = rights(app, me, camera).await?;
    if !go {
        return Err(fail(StatusCode::FORBIDDEN, NO_PATROL));
    }
    not_too_often(&me.user, "patrolling started or stopped", ORDERS_A_MINUTE)?;
    let camera = camera_name(me, &id).await?;
    let mut detail = format!("{camera}: {profile}");
    let result = async {
        detail = format!("{camera}: {}", name(one(&read(me, &id).await?, &profile)?));
        app.ptz.patrol(&me.user, &id, &profile, on, token_of(me)).await.map_err(|(status, said)| fail(status, said))
    }
    .await;
    note(app, who, if on { "PTZ patrolling started" } else { "PTZ patrolling stopped" }, &detail, &result);
    result?;
    done()
}

/// `POST /api/patrols/{camera}/{id}/start`
pub async fn start(State(app): State<App>, Extension(me): Extension<Me>, Extension(Who(who)): Extension<Who>, Path((camera, profile)): Path<(String, String)>) -> R {
    order(&app, &me, &who, &camera, &profile, true).await
}

/// `POST /api/patrols/{camera}/{id}/stop`
pub async fn stop(State(app): State<App>, Extension(me): Extension<Me>, Extension(Who(who)): Extension<Who>, Path((camera, profile)): Path<(String, String)>) -> R {
    order(&app, &me, &who, &camera, &profile, false).await
}

/// The profiles of a camera that go to one of these presets (ids in small letters), as `used_by` says the rules; None when they could not be read.
pub(super) async fn that_use(me: &Me, camera: &str, presets: &[String]) -> Option<Vec<Value>> {
    let all = read(me, camera).await.ok()?;
    let goes = |id: &Value| presets.contains(&id_of(id));
    Some(all.iter().filter(|p| goes(&p["endPresetId"]) || entries(p).iter().any(|e| goes(&e["presetId"]))).map(|p| json!({ "kind": "patrol", "id": p["id"], "name": name(p) })).collect())
}

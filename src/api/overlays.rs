//! Data point overlays: OpenXClient's own objects under the area Visuals, each the value of one data point over the live
//! picture of cameras, at a corner or an edge. Administrators make, change and delete them (`admin_only` by the path
//! `viewitems`) and choose the Milestone roles whose members see them, as for a dashboard (`dashboards.rs`);
//! administrators see every one. An overlay grants nothing: a viewer gets it only for cameras they may watch live.

use std::collections::{HashMap, HashSet};

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::{Extension, Json};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

use super::dashboards::{role_names, roles_of, seen_by, shared_with, shares};
use super::datastore::{history_of, stretch, HISTORY};
use super::maps::point_look;
use super::points::{values_of, VALUES_A_MINUTE};
use super::{bad, changed_meanwhile, conflict, fail, from_to, kept, name_of, not_found, not_too_often, note, note_refused, ApiError, App, Me, Who, NAME_AT_MOST, OPEN_AGAIN, R};
use crate::models::{counted, cut, Overlay};
use crate::points::Use;

const OVERLAYS_AT_MOST: usize = 200;
/// Cameras one overlay names.
const CAMERAS_AT_MOST: usize = 200;
/// A word for on or off.
const WORD_AT_MOST: usize = 20;
/// Overlays made, changed and deleted by one user in a minute.
const CHANGES_A_MINUTE: u32 = 30;
/// The corners and edges of a picture.
const PLACES: [&str; 8] = ["top-left", "top", "top-right", "left", "right", "bottom-left", "bottom", "bottom-right"];
const WHAT: &str = "This overlay";

/// `GET /api/viewing/overlays`: the overlays this user sees, with the values now: `{items, points}`, the points as
/// `values_of` gives them, but by their own name. The page asks every 5 s while a live picture is in sight.
pub async fn seen(State(app): State<App>, Extension(me): Extension<Me>) -> R {
    not_too_often(&me.user, "data point values of overlays", VALUES_A_MINUTE)?;
    let all = visible(&app, &me).await?;
    let points: Vec<String> = all.iter().filter_map(|o| o.point).map(|p| p.to_string()).collect();
    let mut told = values_of(&app, points.iter().map(String::as_str)).0;
    // Over a picture there is little room: a data point is called by its own name, without its connector.
    for o in &all {
        if let Some(p) = o.point.and_then(|id| app.points.get(id)) {
            told["points"][p.id.to_string()]["name"] = json!(p.name);
        }
    }
    told["items"] = all.into_iter().map(|o| json!({ "id": o.id, "point": o.point, "cameras": o.cameras, "place": o.place, "hover": o.hover, "style": o.style })).collect();
    Ok(Json(told))
}

/// `GET /api/viewing/overlays/history?from=<ms>&to=<ms>`: what the data points of the overlays this user sees were
/// over a stretch of the Archive, as `datastore::read` answers.
pub async fn seen_history(State(app): State<App>, Extension(me): Extension<Me>, Query(q): Query<HashMap<String, String>>) -> R {
    not_too_often(&me.user, HISTORY, VALUES_A_MINUTE)?;
    let mut asked = stretch(&q, Utc::now().timestamp()).map_err(bad)?;
    let mut seen = HashSet::new();
    asked.ids = visible(&app, &me).await?.into_iter().filter_map(|o| o.point).filter(|p| seen.insert(*p)).collect();
    history_of(&app, asked).await
}

/// The overlays this user sees, each with the cameras they may watch live; none without a camera or a data point.
async fn visible(app: &App, me: &Me) -> Result<Vec<Overlay>, ApiError> {
    let store = app.store.clone();
    let mut all = tokio::task::spawn_blocking(move || store.overlays()).await.map_err(|_| fail(StatusCode::INTERNAL_SERVER_ERROR, "The overlays could not be read"))?;
    all.retain(|o| !o.cameras.is_empty() && o.point.is_some_and(|p| app.points.get(p).is_some()));
    if !all.is_empty() {
        let roles = roles_of(app, me).await?;
        all.retain(|o| shares(&roles, &o.roles));
    }
    if !all.is_empty() {
        if let Some(seen) = me.sees(app, false).await {
            for o in &mut all {
                o.cameras.retain(|c| seen.live.contains(c));
            }
            all.retain(|o| !o.cameras.is_empty());
        }
    }
    Ok(all)
}

/// What a page sends of an overlay; what it leaves out stays as it was.
#[derive(Deserialize, Default)]
#[serde(default)]
pub struct Asked {
    name: Option<String>,
    roles: Option<Vec<String>>,
    point: Option<String>,
    cameras: Option<Vec<String>>,
    place: Option<String>,
    hover: Option<bool>,
    style: Option<Value>,
    /// When it was last written as the page read it: a change of somebody else since is a conflict.
    modified: Option<DateTime<Utc>>,
}

/// The look, as on a map (`point_look`), and for a lamp or an icon the words for on and off.
fn styled(asked: &Value) -> Result<Value, String> {
    let o = asked.as_object().ok_or("The look of an overlay is an object.")?;
    let mut style = json!({});
    point_look(o, &mut style)?;
    if style["look"] == "lamp" || style["look"] == "icon" {
        for (key, default) in [("onWord", "On"), ("offWord", "Off")] {
            let word = match o.get(key) {
                None | Some(Value::Null) => "",
                Some(v) => v.as_str().map(str::trim).filter(|w| w.chars().count() <= WORD_AT_MOST && !w.chars().any(char::is_control)).ok_or_else(|| format!("A word for on or off has at most {WORD_AT_MOST} characters."))?,
            };
            style[key] = json!(if word.is_empty() { default } else { word });
        }
    }
    Ok(style)
}

/// What was asked, checked, over what was there before. `known`: whether a data point is there.
fn shaped(asked: Asked, before: &Overlay, names: &HashMap<String, String>, known: impl Fn(Uuid) -> bool) -> Result<Overlay, ApiError> {
    let name = name_of(Some(asked.name.as_deref().unwrap_or(&before.name)), "An overlay", NAME_AT_MOST)?;
    let roles = shared_with(asked.roles, &before.roles, names, "An overlay", "overlay")?;
    let point = match asked.point {
        None => before.point,
        Some(id) => {
            let id = Uuid::parse_str(id.trim()).map_err(|_| bad("A data point is named by its id."))?;
            // One that went meanwhile stays named; a new one has to be there.
            if before.point != Some(id) && !known(id) {
                return Err(bad("This data point is gone. Choose another."));
            }
            Some(id)
        }
    };
    let cameras = match asked.cameras {
        None => before.cameras.clone(),
        Some(ids) => {
            if ids.len() > CAMERAS_AT_MOST {
                return Err(bad(format!("An overlay is on at most {CAMERAS_AT_MOST} cameras.")));
            }
            let mut cameras: Vec<String> = vec![];
            for id in ids {
                let id = Uuid::parse_str(id.trim()).map(|u| u.to_string()).map_err(|_| bad("A camera is named by its id."))?;
                if !cameras.contains(&id) {
                    cameras.push(id);
                }
            }
            cameras
        }
    };
    let place = asked.place.unwrap_or_else(|| before.place.clone());
    if !PLACES.contains(&place.as_str()) {
        return Err(bad("An overlay stands at a corner or an edge of the picture."));
    }
    let style = match &asked.style {
        None => before.style.clone(),
        Some(style) => styled(style).map_err(bad)?,
    };
    Ok(Overlay { id: before.id, name, roles, point, cameras, place, hover: asked.hover.unwrap_or(before.hover), style, modified: before.modified })
}

fn shown_words(o: &Overlay) -> &str {
    if o.hover { "on hover" } else { "always" }
}

fn point_words(app: &App, o: &Overlay) -> String {
    match o.point.map(|id| app.points.get(id)) {
        None => "no data point".into(),
        Some(None) => "a data point that is gone".into(),
        Some(Some(p)) => format!("data point “{}”", p.shown),
    }
}

fn place_words(o: &Overlay) -> String {
    o.place.replace('-', " ")
}

/// An overlay in words, for Activity.
fn words(app: &App, o: &Overlay, names: &HashMap<String, String>) -> String {
    format!("seen by {}; {}, {}, {}, {}", seen_by(&o.roles, names), point_words(app, o), counted(o.cameras.len(), "camera"), place_words(o), shown_words(o))
}

/// What a change changed, in words.
fn changes(app: &App, before: &Overlay, after: &Overlay, names: &HashMap<String, String>) -> Vec<String> {
    let mut parts = vec![];
    let mut said = |what: &str, old: &str, new: &str| parts.push(from_to(what, old, new));
    if before.name != after.name {
        said("name", &before.name, &after.name);
    }
    if before.roles != after.roles {
        said("seen by", &seen_by(&before.roles, names), &seen_by(&after.roles, names));
    }
    if before.point != after.point {
        said("shows", &point_words(app, before), &point_words(app, after));
    }
    if before.cameras.len() != after.cameras.len() {
        said("cameras", &before.cameras.len().to_string(), &after.cameras.len().to_string());
    } else if before.cameras != after.cameras {
        parts.push("cameras: chosen anew".into());
    }
    let mut said = |what: &str, old: &str, new: &str| parts.push(from_to(what, old, new));
    if before.place != after.place {
        said("place", &place_words(before), &place_words(after));
    }
    if before.hover != after.hover {
        said("shown", shown_words(before), shown_words(after));
    }
    if before.style != after.style {
        parts.push("look: changed".into());
    }
    parts
}

fn name_taken(all: &[Overlay], o: &Overlay) -> Result<(), ApiError> {
    if all.iter().any(|x| x.id != o.id && x.name.eq_ignore_ascii_case(&o.name)) {
        return Err(conflict(format!("An overlay named “{}” exists already.", o.name)));
    }
    Ok(())
}

/// `GET /api/viewitems/overlays`: every overlay, with the names of Milestone's roles.
pub async fn list(State(app): State<App>, Extension(me): Extension<Me>) -> R {
    let names = role_names(&app, &me).await.unwrap_or_default();
    Ok(Json(json!({ "items": app.store.overlays(), "names": names })))
}

/// `GET /api/viewitems/overlays/{id}`: one overlay, with the names of Milestone's roles.
pub async fn one(State(app): State<App>, Extension(me): Extension<Me>, Path(id): Path<Uuid>) -> R {
    let o = app.store.overlay(id).ok_or_else(|| not_found(WHAT))?;
    let names = role_names(&app, &me).await.unwrap_or_default();
    Ok(Json(json!({ "overlay": o, "names": names })))
}

/// `POST /api/viewitems/overlays`: a new overlay.
pub async fn create(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Json(asked): Json<Asked>) -> R {
    not_too_often(&me.user, "overlay changes", CHANGES_A_MINUTE)?;
    let named = name_of(asked.name.as_deref(), "An overlay", NAME_AT_MOST)?;
    let refused = |e: ApiError| { note_refused(&app, &who, "Overlay created", &named, &e); e };
    let names = role_names(&app, &me).await.map_err(refused)?;
    let mut o = shaped(asked, &Overlay::default(), &names, |id| app.points.get(id).is_some()).map_err(refused)?;
    app.points.may_show(o.point.into_iter(), Use::Overlay).map_err(bad).map_err(refused)?;
    let written = {
        let _editing = app.store.editing();
        let all = app.store.overlays();
        if all.len() >= OVERLAYS_AT_MOST {
            Err(conflict(format!("There are {OVERLAYS_AT_MOST} overlays already, the most there may be.")))
        } else {
            name_taken(&all, &o).and_then(|()| kept(app.store.try_save_overlay(&mut o)))
        }
    };
    note(&app, &who, "Overlay created", &format!("{}: {}", o.name, words(&app, &o, &names)), &written);
    written?;
    Ok(Json(json!(o)))
}

/// `PUT /api/viewitems/overlays/{id}`: an overlay changed.
pub async fn change(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Path(id): Path<Uuid>, Json(asked): Json<Asked>) -> R {
    not_too_often(&me.user, "overlay changes", CHANGES_A_MINUTE)?;
    let before = app.store.overlay(id).ok_or_else(|| not_found(WHAT))?;
    let refused = |e: ApiError| { note_refused(&app, &who, "Overlay changed", &before.name, &e); e };
    super::unchanged_since(asked.modified, before.modified, WHAT, OPEN_AGAIN).map_err(refused)?;
    let names = role_names(&app, &me).await.map_err(refused)?;
    let mut o = shaped(asked, &before, &names, |id| app.points.get(id).is_some()).map_err(refused)?;
    app.points.may_show(o.point.into_iter(), Use::Overlay).map_err(bad).map_err(refused)?;
    let parts = changes(&app, &before, &o, &names);
    if parts.is_empty() {
        return Ok(Json(json!(before)));
    }
    // Milestone was asked meanwhile: what is written goes by the overlays as they are now.
    let written = {
        let _editing = app.store.editing();
        let all = app.store.overlays();
        match all.iter().find(|x| x.id == id) {
            None => Err(not_found(WHAT)),
            Some(now) if now.modified != before.modified => Err(changed_meanwhile(WHAT)),
            _ => name_taken(&all, &o).and_then(|()| kept(app.store.try_save_overlay(&mut o))),
        }
    };
    note(&app, &who, "Overlay changed", &format!("{}: {}", before.name, cut(&parts.join("; "), 600)), &written);
    written?;
    Ok(Json(json!(o)))
}

/// `DELETE /api/viewitems/overlays/{id}`.
pub async fn remove(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Path(id): Path<Uuid>) -> R {
    not_too_often(&me.user, "overlay changes", CHANGES_A_MINUTE)?;
    let (o, written) = {
        let _editing = app.store.editing();
        let o = app.store.overlay(id).ok_or_else(|| not_found(WHAT))?;
        (o, kept(app.store.try_delete_overlay(id)))
    };
    note(&app, &who, "Overlay deleted", &o.name, &written);
    written?;
    super::done()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(asked: Value) -> Result<Overlay, String> {
        shaped(serde_json::from_value(asked).unwrap(), &Overlay::default(), &HashMap::new(), |id| id == Uuid::nil()).map_err(|e| e.1["error"].as_str().unwrap_or("").to_string())
    }

    #[test]
    fn an_overlay_takes_only_what_it_knows() {
        let refused = |more: Value| {
            let mut asked = json!({ "name": "A" });
            asked.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            of(asked).err().unwrap_or_default()
        };
        assert_eq!(of(json!({})).unwrap_err(), "An overlay needs a name of up to 256 characters.");
        assert_eq!(refused(json!({ "place": "middle" })), "An overlay stands at a corner or an edge of the picture.");
        assert_eq!(refused(json!({ "point": Uuid::new_v4() })), "This data point is gone. Choose another.");
        assert_eq!(refused(json!({ "cameras": ["../x"] })), "A camera is named by its id.");
        let many: Vec<String> = (0..201).map(|n| format!("cccccccc-0000-4000-8000-{n:012}")).collect();
        assert_eq!(refused(json!({ "cameras": many })), "An overlay is on at most 200 cameras.");
        assert_eq!(refused(json!({ "style": { "look": "gauge" } })), "A data point is drawn as a badge, a bar, a lamp or an icon.");
        assert_eq!(refused(json!({ "style": { "look": "lamp", "onWord": "x".repeat(21) } })), "A word for on or off has at most 20 characters.");
        assert_eq!(refused(json!({ "style": { "icon": "<svg>" } })), "The icon of a data point is missing or is not the name of a drawing.");
        let range = json!({ "from": 3, "colour": "red" });
        assert_eq!(refused(json!({ "style": { "look": "bar", "least": 5, "most": 5 } })), "The least of a gauge or bar is below its most.");
        assert_eq!(refused(json!({ "style": { "look": "bar", "ranges": [{ "from": 101, "colour": "red" }] } })), "A coloured range begins between the least and the most of its gauge or bar.");
        assert_eq!(refused(json!({ "style": { "ranges": [range, range, range, range, range] } })), "A gauge or bar has at most 4 coloured ranges.");
        let styled = |style: Value| of(json!({ "name": "A", "style": style })).unwrap().style;
        assert_eq!(styled(json!({ "look": "bar", "onWord": "x" })), json!({ "look": "bar", "least": 0.0, "most": 100.0, "ranges": [] }));
        assert_eq!(styled(json!({ "ranges": [range] })), json!({ "ranges": [{ "from": 3.0, "colour": "red" }] }));
        assert_eq!(styled(json!({})), json!({}));
        for place in PLACES {
            assert_eq!(of(json!({ "name": "A", "place": place, "point": Uuid::nil() })).unwrap().place, place);
        }
        let lamp = of(json!({ "name": "A", "style": { "look": "lamp", "onWord": " Open ", "more": 1 } })).unwrap().style;
        assert_eq!(lamp, json!({ "look": "lamp", "onColour": "green", "offColour": "grey", "onWord": "Open", "offWord": "Off" }));
    }
}

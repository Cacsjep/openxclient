//! XVideo-Wall (wall.rs): its entries are OpenXClient's own, so only administrators list, make,
//! change and delete them and press "Show now" (`admin_only` by the path `walls`). The socket of a
//! page that follows the wall (`/api/wall`) is open to every signed-in user: it only receives what
//! an entry shows that user, fitted to what the user may see.

use std::collections::HashSet;
use std::sync::Arc;

use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::response::Response;
use axum::{Extension, Json};
use serde_json::{json, Map, Value};
use uuid::Uuid;

use super::{bad, conflict, cookie, kept, not_found, not_too_often, note, ApiError, App, Me, Who, R};
use crate::models::cut;
use crate::wall::{Entry, Fired, ENTRIES_AT_MOST};

/// Changes of entries and "Show now" a user may make in a minute.
const CHANGES_A_MINUTE: u32 = 30;

/// The names an entry's parts are said with: event, sources and cameras, users, user groups and
/// own views, by id in small letters (SIDs in capitals). Views of XProtect are named by the page.
async fn names_for(app: &App, me: &Me, entries: &[Entry]) -> Map<String, Value> {
    let mut names = Map::new();
    let links: Vec<Value> = entries.iter().flat_map(|e| e.when.sources.iter().filter(|s| s.id.is_some()).map(|s| json!({ "type": s.kind, "id": s.id })).chain(e.show.cameras.iter().map(|c| json!({ "type": "cameras", "id": c })))).collect();
    if !links.is_empty() {
        names.extend(super::rules::names_and_why(me, &links).await.0);
    }
    let types = super::rules::event_types(app, me).await.unwrap_or_default();
    for e in entries {
        let name = match types.get(&e.when.event).and_then(Value::as_str) {
            Some(n) => Some(n.to_string()),
            None => super::rules::event_name(app, me, &e.when.event).await,
        };
        if let Some(n) = name {
            names.insert(e.when.event.clone(), json!(n));
        }
    }
    if let Ok(users) = me.users(app).await {
        for u in users.iter().filter(|u| entries.iter().any(|e| e.who.users.contains(&u.sid.to_uppercase()))) {
            names.insert(u.sid.to_uppercase(), json!(if u.display_name.is_empty() { &u.account } else { &u.display_name }));
        }
    }
    for g in app.store.groups() {
        names.insert(g.id.to_string(), json!(g.name));
    }
    for v in app.store.views() {
        names.insert(v.id.to_string(), json!(v.name));
    }
    names
}

/// `GET /api/walls`: every entry with the names of what it names.
pub async fn list(State(app): State<App>, Extension(me): Extension<Me>) -> R {
    let items = app.store.walls();
    let names = names_for(&app, &me, &items).await;
    Ok(Json(json!({ "items": items, "names": names })))
}

/// An entry in words, for Activity: "when Motion started from Door camera; for anna, Night shift;
/// shows the cameras Door camera into cell 2; for 60 s".
fn words(e: &Entry, names: &Map<String, Value>) -> String {
    let name = |id: &str| names.get(id).and_then(Value::as_str).map(String::from).unwrap_or_else(|| id.to_string());
    let sources: Vec<String> = e.when.sources.iter().map(|s| match &s.id { Some(id) => name(id), None => format!("all {}", s.kind) }).collect();
    let when = format!("when {}{}", name(&e.when.event), if sources.is_empty() { String::new() } else { format!(" from {}", sources.join(", ")) });
    let who: Vec<String> = e.who.users.iter().map(|u| name(u)).chain(e.who.groups.iter().map(|g| name(&g.to_string()))).collect();
    let show = match e.show.kind.as_str() {
        "view" => format!("shows the view {}", name(&e.show.id)),
        "xview" => format!("shows the XProtect view {}", name(&e.show.id)),
        "cameras" => format!("shows {}{}", e.show.cameras.iter().map(|c| name(c)).collect::<Vec<_>>().join(", "), e.show.cell.map(|c| format!(" into cell {c}")).unwrap_or_default()),
        "blank" => "shows nothing".to_string(),
        _ => "goes back to what was shown before".to_string(),
    };
    let time = e.for_s.map(|s| format!("; for {s} s")).unwrap_or_default();
    format!("{when}; to {}; {show}{time}{}", who.join(", "), if e.enabled { "" } else { "; off" })
}

/// The name of a view of XProtect, read with the user's own login.
async fn xview_name(me: &Me, id: &str) -> Result<Value, crate::milestone::MsError> {
    me.client.look_up(&format!("views/{id}")).await.map(|v| v["data"]["name"].clone())
}

/// What an entry names must be there: the event, the users, the user groups, the view, the
/// cameras. Answers the names (from Milestone and the own data, never from the request).
async fn checked(app: &App, me: &Me, e: &mut Entry) -> Result<Map<String, Value>, ApiError> {
    e.tidy_and_check().map_err(bad)?;
    let mut names = names_for(app, me, std::slice::from_ref(e)).await;
    if !names.contains_key(&e.when.event) {
        return Err(bad("Milestone does not name this event. Choose it again."));
    }
    if let Some(u) = e.who.users.iter().find(|u| !names.contains_key(*u)) {
        return Err(bad(format!("The user {u} is not known to Milestone.")));
    }
    let groups = app.store.groups();
    if e.who.groups.iter().any(|g| !groups.iter().any(|x| x.id == *g)) {
        return Err(bad("A user group of this entry no longer exists."));
    }
    match e.show.kind.as_str() {
        "view" if !app.store.views().iter().any(|v| v.id.to_string() == e.show.id) => return Err(bad("This view no longer exists.")),
        "xview" => match xview_name(me, &e.show.id).await {
            Err(err) if err.status == Some(404) => return Err(bad("This view of XProtect no longer exists.")),
            Err(err) => return Err(err.into()),
            Ok(name) => {
                names.insert(e.show.id.clone(), name);
            }
        },
        "cameras" if e.show.cameras.iter().any(|c| !names.contains_key(c)) => return Err(bad("A camera of this entry is not known to Milestone.")),
        _ => {}
    }
    Ok(names)
}

const WHAT: &str = "This XVideo-Wall entry";

/// `POST /api/walls`: a new entry.
pub async fn create(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Json(mut e): Json<Entry>) -> R {
    not_too_often(&me.user, "XVideo-Wall changes", CHANGES_A_MINUTE)?;
    e.id = Uuid::new_v4();
    let names = checked(&app, &me, &mut e).await?;
    let _editing = app.store.editing();
    let all = app.store.walls();
    if all.len() >= ENTRIES_AT_MOST {
        return Err(conflict(format!("There are {ENTRIES_AT_MOST} XVideo-Wall entries already, the most there may be.")));
    }
    if all.iter().any(|x| x.name.eq_ignore_ascii_case(&e.name)) {
        return Err(conflict(format!("An XVideo-Wall entry named “{}” exists already.", e.name)));
    }
    let written = app.store.try_save_wall(&mut e);
    let written = kept(written);
    note(&app, &who, "XVideo-Wall entry created", &format!("{}: {}", e.name, words(&e, &names)), &written);
    written?;
    app.wall.entries_changed();
    Ok(Json(json!({ "id": e.id, "name": e.name })))
}

/// `PUT /api/walls/{id}`: the whole entry, changed.
pub async fn change(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Path(id): Path<Uuid>, Json(asked): Json<super::Saved<Entry>>) -> R {
    not_too_often(&me.user, "XVideo-Wall changes", CHANGES_A_MINUTE)?;
    let mut e = asked.it;
    let Some(before) = app.store.walls().into_iter().find(|x| x.id == id) else { return Err(not_found("This XVideo-Wall entry")) };
    super::unchanged_since(asked.modified, before.modified, WHAT, super::OPEN_AGAIN)?;
    e.id = id;
    let names = checked(&app, &me, &mut e).await?;
    let mut was = before.clone();
    was.modified = e.modified;
    if was == e {
        return Ok(Json(json!({ "id": e.id, "name": e.name })));
    }
    let mut before_names = names_for(&app, &me, std::slice::from_ref(&before)).await;
    if before.show.kind == "xview" {
        // One that is gone meanwhile is said by its id.
        if let Ok(name) = xview_name(&me, &before.show.id).await {
            before_names.insert(before.show.id.clone(), name);
        }
    }
    let mut parts = vec![];
    if before.name != e.name {
        parts.push(format!("name: {} -> {}", json!(before.name), json!(e.name)));
    }
    let (old, new) = (words(&before, &before_names), words(&e, &names));
    if old != new {
        parts.push(format!("{} -> {}", json!(old), json!(new)));
    }
    // Milestone was asked meanwhile: what is written goes by the entries as they are now.
    let _editing = app.store.editing();
    let all = app.store.walls();
    let Some(now) = all.iter().find(|x| x.id == id) else { return Err(not_found("This XVideo-Wall entry")) };
    super::unchanged_since(Some(before.modified), now.modified, WHAT, super::OPEN_AGAIN)?;
    if all.iter().any(|x| x.id != id && x.name.eq_ignore_ascii_case(&e.name)) {
        return Err(conflict(format!("An XVideo-Wall entry named “{}” exists already.", e.name)));
    }
    let written = app.store.try_save_wall(&mut e);
    let written = kept(written);
    note(&app, &who, "XVideo-Wall entry changed", &format!("{}: {}", e.name, cut(&parts.join("; "), 600)), &written);
    written?;
    app.wall.entries_changed();
    Ok(Json(json!({ "id": e.id, "name": e.name })))
}

/// `DELETE /api/walls/{id}`.
pub async fn remove(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Path(id): Path<Uuid>) -> R {
    not_too_often(&me.user, "XVideo-Wall changes", CHANGES_A_MINUTE)?;
    let Some(e) = app.store.walls().into_iter().find(|x| x.id == id) else { return Err(not_found("This XVideo-Wall entry")) };
    let written = app.store.try_delete_wall(id);
    let written = kept(written);
    note(&app, &who, "XVideo-Wall entry deleted", &e.name, &written);
    written?;
    app.wall.entries_changed();
    Ok(Json(json!({ "ok": true })))
}

/// `POST /api/walls/{id}/show`: "Show now", to try an entry without its event. Every open page of
/// its users is told, whatever the events socket does; an entry that is off is shown too.
pub async fn show_now(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Path(id): Path<Uuid>) -> R {
    not_too_often(&me.user, "XVideo-Wall changes", CHANGES_A_MINUTE)?;
    let Some(e) = app.store.walls().into_iter().find(|x| x.id == id) else { return Err(not_found("This XVideo-Wall entry")) };
    let pages = app.wall.fire(&e, true);
    app.store.audit(&who, "XVideo-Wall shown", &format!("{}: shown now on {pages} open {}", e.name, if pages == 1 { "page" } else { "pages" }), true);
    crate::info!("wall shown now {} delivered={pages} {}", crate::log::kv("entry", &e.name), crate::log::kv("user", &me.user));
    Ok(Json(json!({ "pages": pages })))
}

/// `GET /api/wall`: the WebSocket of a page that follows XVideo-Wall (wall.rs `upgrade`).
pub async fn socket(State(app): State<App>, Extension(me): Extension<Me>, headers: HeaderMap, ws: axum::extract::ws::WebSocketUpgrade) -> Response {
    let token = cookie(&headers);
    let (app_of, me_of) = (app.clone(), me.clone());
    let allowed: crate::live::Allowed = Arc::new(move || {
        let (app, me, token) = (app_of.clone(), me_of.clone(), token.clone());
        Box::pin(async move { me.still_signed_in(&app, token.as_deref()) })
    });
    let (app_of, me_of) = (app.clone(), me.clone());
    let shape: crate::wall::Shape = Arc::new(move |fired| {
        let (app, me) = (app_of.clone(), me_of.clone());
        Box::pin(async move { shaped(&app, &me, fired).await })
    });
    crate::wall::upgrade(app.wall.clone(), me.user.clone(), me.sid().to_string(), &headers, app.secure, allowed, shape, ws)
}

/// What one user's page is told of a firing: a camera the user may not see stays an empty cell
/// (its place kept), and an own view of somebody else that is not shared is not named.
pub(crate) async fn shaped(app: &App, me: &Me, f: Fired) -> Value {
    let e = f.entry;
    let seen: Option<HashSet<String>> = me.sees(app, false).await.map(|s| s.cameras.clone());
    let cameras: Vec<Value> = e.show.cameras.iter().map(|c| if seen.as_ref().is_none_or(|s| s.contains(c)) { json!(c) } else { Value::Null }).collect();
    let id = match e.show.kind.as_str() {
        "view" => app.store.views().into_iter().find(|v| v.id.to_string() == e.show.id).filter(|v| v.shared || v.owner.eq_ignore_ascii_case(&me.user)).map(|v| v.id.to_string()).unwrap_or_default(),
        _ => e.show.id.clone(),
    };
    json!({ "type": "wall", "entry": e.id, "name": e.name, "why": f.why, "show": { "kind": e.show.kind, "id": id, "cameras": cameras, "cell": e.show.cell }, "for": e.for_s })
}


//! Alarm views: OpenXClient's own objects under the area Visuals, a wall of tiles of the open alarms
//! with a camera. Administrators make, change and delete them (`admin_only` by the path `viewitems`)
//! and choose the Milestone roles whose members see them, as for a dashboard (`dashboards.rs`);
//! administrators see every one. The page draws the wall from the alarm list and its changes
//! (`alarms.rs`) with the settings kept here; a view grants nothing.

use std::collections::HashMap;

use axum::extract::{Path, State};
use axum::{Extension, Json};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

use super::dashboards::{role_names, roles_of, seen_by, shared_with};
use super::{bad, conflict, kept, name_of, not_found, not_too_often, note, note_refused, ApiError, App, Me, Who, NAME_AT_MOST, OPEN_AGAIN, R};
use crate::models::{counted, cut, AlarmView};

const VIEWS_AT_MOST: usize = 200;
/// Alarm definitions one view chooses.
const DEFINITIONS_AT_MOST: usize = 500;
const ORDERS: [&str; 3] = ["free", "priority", "newest"];
const PLACINGS: [&str; 2] = ["calm", "instant"];
/// Tiles a side of the largest grid.
const GRIDS: std::ops::RangeInclusive<u64> = 2..=5;
/// Alarm views made, changed and deleted by one user in a minute.
const CHANGES_A_MINUTE: u32 = 30;
/// The list of the alarm views a user sees, by one user in a minute.
const SHOWN_A_MINUTE: u32 = 120;
const WHAT: &str = "This alarm view";

/// `GET /api/viewing/alarmviews`: the alarm views this user sees, with what the wall needs.
pub async fn seen(State(app): State<App>, Extension(me): Extension<Me>) -> R {
    not_too_often(&me.user, "alarm views shown", SHOWN_A_MINUTE)?;
    let roles = roles_of(&app, &me).await?;
    let items: Vec<Value> = app.store.alarm_views().into_iter()
        .filter(|v| roles.as_ref().is_none_or(|mine| v.roles.iter().any(|r| mine.contains(r))))
        .map(|v| json!({ "id": v.id, "name": v.name, "order": v.order, "placing": v.placing, "allDefinitions": v.all_definitions, "definitions": v.definitions, "grid": v.grid }))
        .collect();
    Ok(Json(json!({ "items": items })))
}

/// What a page sends of an alarm view; what it leaves out stays as it was.
#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Asked {
    name: Option<String>,
    roles: Option<Vec<String>>,
    order: Option<String>,
    placing: Option<String>,
    all_definitions: Option<bool>,
    definitions: Option<Vec<String>>,
    grid: Option<u64>,
    /// When it was last written as the page read it: a change of somebody else since is a conflict.
    modified: Option<DateTime<Utc>>,
}

/// One of `known`, or the refusal `said`.
fn one_of(asked: Option<String>, before: &str, known: &[&str], said: &str) -> Result<String, ApiError> {
    let value = asked.unwrap_or_else(|| before.to_string());
    if known.contains(&value.as_str()) { Ok(value) } else { Err(bad(said)) }
}

/// What was asked, checked, over what was there before.
fn shaped(asked: Asked, before: &AlarmView, names: &HashMap<String, String>) -> Result<AlarmView, ApiError> {
    let name = name_of(Some(asked.name.as_deref().unwrap_or(&before.name)), "An alarm view", NAME_AT_MOST)?;
    let roles = shared_with(asked.roles, &before.roles, names, "An alarm view", "alarm view")?;
    let order = one_of(asked.order, &before.order, &ORDERS, "This is not an order an alarm view knows.")?;
    let placing = one_of(asked.placing, &before.placing, &PLACINGS, "This is not a way new alarms can come in.")?;
    let grid = asked.grid.unwrap_or(before.grid);
    if !GRIDS.contains(&grid) {
        return Err(bad("The largest grid is 2, 3, 4 or 5."));
    }
    let all_definitions = asked.all_definitions.unwrap_or(before.all_definitions);
    let mut definitions: Vec<String> = vec![];
    if !all_definitions {
        let asked = asked.definitions.unwrap_or_else(|| before.definitions.clone());
        if asked.len() > DEFINITIONS_AT_MOST {
            return Err(bad(format!("An alarm view names at most {DEFINITIONS_AT_MOST} alarm definitions.")));
        }
        for d in asked {
            // An id that is gone from Milestone is kept: it matches no alarm.
            let id = Uuid::parse_str(d.trim()).map(|u| u.to_string()).map_err(|_| bad("An alarm definition is named by its id."))?;
            if !definitions.contains(&id) {
                definitions.push(id);
            }
        }
        if definitions.is_empty() {
            return Err(bad("Choose at least one alarm definition, or all of them."));
        }
    }
    Ok(AlarmView { id: before.id, name, roles, order, placing, all_definitions, definitions, grid, modified: before.modified })
}

fn order_words(order: &str) -> &str {
    match order {
        "free" => "free alarms first",
        "priority" => "priority first",
        _ => "newest first",
    }
}

fn placing_words(placing: &str) -> &str {
    if placing == "calm" { "new alarms wait while I work" } else { "new alarms come in at once" }
}

fn chosen(v: &AlarmView) -> String {
    if v.all_definitions { "all alarm definitions".into() } else { counted(v.definitions.len(), "alarm definition") }
}

/// An alarm view in words, for Activity.
fn words(v: &AlarmView, names: &HashMap<String, String>) -> String {
    format!("seen by {}; {}, {}, {}, grid up to {g}×{g}", seen_by(&v.roles, names), order_words(&v.order), placing_words(&v.placing), chosen(v), g = v.grid)
}

/// What a change changed, in words.
fn changes(before: &AlarmView, after: &AlarmView, names: &HashMap<String, String>) -> Vec<String> {
    let quoted = |v: &str| json!(cut(v, 200)).to_string();
    let mut parts = vec![];
    let mut said = |what: &str, old: &str, new: &str| parts.push(format!("{what}: {} -> {}", quoted(old), quoted(new)));
    if before.name != after.name {
        said("name", &before.name, &after.name);
    }
    if before.roles != after.roles {
        said("seen by", &seen_by(&before.roles, names), &seen_by(&after.roles, names));
    }
    if before.order != after.order {
        said("order", order_words(&before.order), order_words(&after.order));
    }
    if before.placing != after.placing {
        said("new alarms", placing_words(&before.placing), placing_words(&after.placing));
    }
    if before.grid != after.grid {
        said("largest grid", &before.grid.to_string(), &after.grid.to_string());
    }
    if before.all_definitions != after.all_definitions || before.definitions != after.definitions {
        let (old, new) = (chosen(before), chosen(after));
        if old == new {
            parts.push("alarm definitions: chosen anew".to_string());
        } else {
            said("alarm definitions", &old, &new);
        }
    }
    parts
}

fn name_taken(all: &[AlarmView], v: &AlarmView) -> Result<(), ApiError> {
    if all.iter().any(|x| x.id != v.id && x.name.eq_ignore_ascii_case(&v.name)) {
        return Err(conflict(format!("An alarm view named “{}” exists already.", v.name)));
    }
    Ok(())
}

/// `GET /api/viewitems/alarmviews`: every alarm view, with the names of Milestone's roles.
pub async fn list(State(app): State<App>, Extension(me): Extension<Me>) -> R {
    let names = role_names(&app, &me).await.unwrap_or_default();
    Ok(Json(json!({ "items": app.store.alarm_views(), "names": names })))
}

/// `GET /api/viewitems/alarmviews/{id}`: one alarm view, with the names of Milestone's roles.
pub async fn one(State(app): State<App>, Extension(me): Extension<Me>, Path(id): Path<Uuid>) -> R {
    let v = app.store.alarm_view(id).ok_or_else(|| not_found(WHAT))?;
    let names = role_names(&app, &me).await.unwrap_or_default();
    Ok(Json(json!({ "alarmView": v, "names": names })))
}

/// `POST /api/viewitems/alarmviews`: a new alarm view.
pub async fn create(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Json(asked): Json<Asked>) -> R {
    not_too_often(&me.user, "alarm view changes", CHANGES_A_MINUTE)?;
    let named = name_of(asked.name.as_deref(), "An alarm view", NAME_AT_MOST)?;
    let refused = |e: ApiError| { note_refused(&app, &who, "Alarm view created", &named, &e); e };
    let names = role_names(&app, &me).await.map_err(&refused)?;
    let mut v = shaped(asked, &AlarmView::default(), &names).map_err(&refused)?;
    let written = {
        let _editing = app.store.editing();
        let all = app.store.alarm_views();
        if all.len() >= VIEWS_AT_MOST {
            Err(conflict(format!("There are {VIEWS_AT_MOST} alarm views already, the most there may be.")))
        } else {
            name_taken(&all, &v).and_then(|()| kept(app.store.try_save_alarm_view(&mut v)))
        }
    };
    note(&app, &who, "Alarm view created", &format!("{}: {}", v.name, words(&v, &names)), &written);
    written?;
    Ok(Json(json!(v)))
}

/// `PUT /api/viewitems/alarmviews/{id}`: an alarm view changed.
pub async fn change(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Path(id): Path<Uuid>, Json(asked): Json<Asked>) -> R {
    not_too_often(&me.user, "alarm view changes", CHANGES_A_MINUTE)?;
    let before = app.store.alarm_view(id).ok_or_else(|| not_found(WHAT))?;
    let refused = |e: ApiError| { note_refused(&app, &who, "Alarm view changed", &before.name, &e); e };
    super::unchanged_since(asked.modified, before.modified, WHAT, OPEN_AGAIN).map_err(&refused)?;
    let names = role_names(&app, &me).await.map_err(&refused)?;
    let mut v = shaped(asked, &before, &names).map_err(&refused)?;
    let parts = changes(&before, &v, &names);
    if parts.is_empty() {
        return Ok(Json(json!(before)));
    }
    // Milestone was asked meanwhile: what is written goes by the views as they are now.
    let written = {
        let _editing = app.store.editing();
        let all = app.store.alarm_views();
        match all.iter().find(|x| x.id == id) {
            None => Err(not_found(WHAT)),
            Some(now) if now.modified != before.modified => Err(conflict(format!("{WHAT} was changed by somebody else meanwhile. {OPEN_AGAIN}"))),
            _ => name_taken(&all, &v).and_then(|()| kept(app.store.try_save_alarm_view(&mut v))),
        }
    };
    note(&app, &who, "Alarm view changed", &format!("{}: {}", before.name, cut(&parts.join("; "), 600)), &written);
    written?;
    Ok(Json(json!(v)))
}

/// `DELETE /api/viewitems/alarmviews/{id}`.
pub async fn remove(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Path(id): Path<Uuid>) -> R {
    not_too_often(&me.user, "alarm view changes", CHANGES_A_MINUTE)?;
    let (v, written) = {
        let _editing = app.store.editing();
        let v = app.store.alarm_view(id).ok_or_else(|| not_found(WHAT))?;
        (v, kept(app.store.try_delete_alarm_view(id)))
    };
    note(&app, &who, "Alarm view deleted", &v.name, &written);
    written?;
    super::done()
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROLE: &str = "eeeeeeee-0000-4000-8000-0000000000f1";
    const DEF: &str = "dddddddd-0000-4000-8000-000000000001";

    fn of(asked: Value) -> Result<AlarmView, String> {
        let names = HashMap::from([(ROLE.to_string(), "Guards".to_string())]);
        shaped(serde_json::from_value(asked).unwrap(), &AlarmView::default(), &names).map_err(|e| e.1["error"].as_str().unwrap_or("").to_string())
    }

    #[test]
    fn a_new_alarm_view_has_the_settings_the_owner_chose() {
        let v = of(json!({ "name": "Gates" })).unwrap();
        assert_eq!((v.order.as_str(), v.placing.as_str(), v.all_definitions, v.definitions.len(), v.grid), ("free", "calm", true, 0, 4));
        assert!(v.roles.is_empty());
    }

    #[test]
    fn an_alarm_view_takes_only_the_values_it_knows() {
        let refused = |asked: Value| of(asked).err().unwrap_or_default();
        assert_eq!(refused(json!({})), "An alarm view needs a name of up to 256 characters.");
        assert_eq!(refused(json!({ "name": "A", "order": "oldest" })), "This is not an order an alarm view knows.");
        assert_eq!(refused(json!({ "name": "A", "placing": "later" })), "This is not a way new alarms can come in.");
        for grid in [0, 1, 6, 100] {
            assert_eq!(refused(json!({ "name": "A", "grid": grid })), "The largest grid is 2, 3, 4 or 5.", "{grid}");
        }
        for grid in [2, 3, 4, 5] {
            assert_eq!(of(json!({ "name": "A", "grid": grid })).unwrap().grid, grid);
        }
        assert_eq!(refused(json!({ "name": "A", "roles": [Uuid::nil().to_string()] })), "A role of this alarm view is not known to Milestone. Choose it again.");
        assert_eq!(refused(json!({ "name": "A", "allDefinitions": false })), "Choose at least one alarm definition, or all of them.");
        assert_eq!(refused(json!({ "name": "A", "allDefinitions": false, "definitions": ["../x"] })), "An alarm definition is named by its id.");
        let many: Vec<String> = (0..501).map(|n| format!("dddddddd-0000-4000-8000-{n:012}")).collect();
        assert_eq!(refused(json!({ "name": "A", "allDefinitions": false, "definitions": many })), "An alarm view names at most 500 alarm definitions.");
        // Kept once, in small letters; with all of them nothing is kept.
        let v = of(json!({ "name": "A", "roles": [ROLE.to_uppercase()], "allDefinitions": false, "definitions": [DEF.to_uppercase(), DEF] })).unwrap();
        assert_eq!((v.roles, v.definitions), (vec![ROLE.to_string()], vec![DEF.to_string()]));
        assert!(of(json!({ "name": "A", "allDefinitions": true, "definitions": [DEF] })).unwrap().definitions.is_empty());
    }
}

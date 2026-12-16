//! Alarm definitions of Milestone (`alarmDefinitions`), read, made, changed, copied and deleted
//! with the signed-in user's own login. What may be written is a fixed list of keys, each value
//! checked by Milestone's own definitions; which event types a group has and which kinds may be
//! sources are asked of Milestone's template with a body that is never complete (no name), so it
//! makes nothing. Measured on 2026 R2: the lists come back as `mipItems` for user-defined events,
//! inputs and outputs, and every PATCH is refused until they are sent again with the real kind,
//! so every change carries all lists.

use std::collections::HashMap;

use axum::extract::{Path, Query, State};
use axum::http::{Method, StatusCode};
use axum::{Extension, Json};
use serde_json::{json, Map, Value};

use super::events::{guid, value_ok};
use super::rules::{data, event_types, failed_lately, items_known, keep, kept, kept_now, links_of, names_and_why, note_failed, plugin_things, reading_begins, real_kinds, shared, why_no_event, ITEM_KINDS, LIST_READS_A_MINUTE, ZERO};
use super::{bad, conflict, fail, not_found, note, note_refused, refused, said, shown, ApiError, App, Me, NAME_AT_MOST, R};
use crate::milestone::{Milestone, MsError};

/// Everything of an alarm definition this service writes. `autoClose` cannot be set (2026 R2).
const KEYS: &[&str] = &["name", "description", "enabled", "eventTypeGroup", "eventType", "sourceList", "enableRule", "timeProfile", "enableEventList", "disableEventList", "managementTimeoutTime",
    "managementTimeoutEventList", "relatedCameraList", "mapType", "relatedMap", "owner", "priority", "category", "triggerEventlist", "assignableToAdmins", "requireReasonOnClose", "requireCommentOnClose"];
const LISTS: &[&str] = &["sourceList", "enableEventList", "disableEventList", "managementTimeoutEventList", "relatedCameraList", "triggerEventlist"];
/// The time an operator has before the alarm's timeout events fire, as offered (Milestone takes any
/// `hh:mm:ss`; these are the choices of the page). A stored value that is none of them is kept.
pub(crate) const TIME_LIMITS: &[&str] = &["00:00:30", "00:01:00", "00:02:00", "00:05:00", "00:10:00", "00:15:00", "00:30:00", "01:00:00", "02:00:00", "04:00:00", "08:00:00", "24:00:00"];
/// Not in Milestone's template of a new one (measured on 2026 R2): set by a PATCH right after it was made.
const LATER: [&str; 3] = ["enabled", "requireReasonOnClose", "requireCommentOnClose"];

fn gone_as(e: MsError) -> ApiError {
    if e.status == Some(404) { not_found("This alarm definition") } else { e.into() }
}

/// The names of what the lists of alarm definitions name, and why one has none: `known` are the
/// names `items_known` gave with the real kinds, so those kinds are not read again.
async fn names_for(me: &Me, known: Map<String, Value>, links: &[Value]) -> (Map<String, Value>, Map<String, Value>) {
    let rest: Vec<Value> = links.iter().filter(|l| !ITEM_KINDS.iter().any(|(k, _)| l["type"] == *k)).cloned().collect();
    let (more, why) = names_and_why(me, &rest).await;
    let mut names = known;
    names.extend(more);
    (names, why)
}

/// Milestone's answer to a template that is not complete: the definitions of the next step.
async fn look_ahead(app: &App, me: &Me, client: &Milestone, body: Value) -> Result<Value, ApiError> {
    let answer = client.template("alarmDefinitions?definitions", body).await?;
    if let Some(made) = answer.get("result") {
        // A look-ahead never has a name, so Milestone cannot make anything of it. Should it ever,
        // what it made is deleted at once, with the login that made it (`client`: the service
        // account for the shared lists, `as=service` in the log line), in Activity under the user
        // whose request caused it: one ERROR line, one Activity entry.
        crate::error!("a look-ahead of an alarm definition was taken as complete by Milestone {}", crate::log::kv("answer", &answer.to_string()));
        let Some(id) = made["id"].as_str().and_then(|id| guid(id, "an alarm definition").ok()) else {
            app.store.audit(&me.user, "Alarm definition deleted", "Milestone made an alarm definition of a look-ahead and did not say which", false);
            return Err(fail(StatusCode::INTERNAL_SERVER_ERROR, "Milestone made an alarm definition of a look-ahead and did not say which. Look at the list of alarm definitions."));
        };
        let gone = client.call(Method::DELETE, &format!("alarmDefinitions/{id}"), None).await;
        let detail = match made["name"].as_str().map(str::trim).filter(|n| !n.is_empty()) {
            Some(name) => format!("{name} ({id}): Milestone made it of a look-ahead"),
            None => format!("{id}: Milestone made it of a look-ahead"),
        };
        note(app, &me.user, "Alarm definition deleted", &detail, &gone);
        return Err(fail(StatusCode::INTERNAL_SERVER_ERROR, match gone {
            Ok(_) => "Milestone made an alarm definition of a look-ahead; it was deleted again.".to_string(),
            Err(e) => format!("Milestone made an alarm definition of a look-ahead, and it could not be deleted: {}. Delete it in the list of alarm definitions.", said(&e)),
        }));
    }
    Ok(answer)
}

/// The look-aheads of the page (each a POST to Milestone), per user and minute.
const CHOICES_A_MINUTE: u32 = 120;
/// New, changed and copied alarm definitions, per user and minute: each sends a template and
/// several list readings besides its write.
const WRITES_A_MINUTE: u32 = 30;
/// One alarm definition opened (five list readings each), per user and minute.
const READS_A_MINUTE: u32 = 60;

/// The event types of a group, and the kinds that may be sources of a type: `{eventTypes, sourceTypes, allowAll}`.
async fn choices(app: &App, me: &Me, client: &Milestone, group: &str, kind: &str) -> Result<Value, ApiError> {
    let mut out = json!({ "eventTypes": [], "sourceTypes": [], "allowAll": false });
    if group.is_empty() || group == ZERO {
        return Ok(out);
    }
    let first = look_ahead(app, me, client, json!({ "eventTypeGroup": group })).await?;
    out["eventTypes"] = first["definitions"]["eventType"]["options"].clone();
    if !kind.is_empty() && kind != ZERO {
        let second = look_ahead(app, me, client, json!({ "eventTypeGroup": group, "eventType": kind })).await?;
        let def = &second["definitions"]["sourceList"];
        out["sourceTypes"] = match &def["type"] { Value::String(s) if !s.is_empty() => json!([s]), Value::Array(a) => json!(a), _ => json!([]) };
        out["allowAll"] = json!(def["allowAllItems"] == true);
    }
    Ok(out)
}

/// `GET /api/alarmdefs/choices?group=&type=`
pub async fn choices_route(State(app): State<App>, Extension(me): Extension<Me>, Query(q): Query<HashMap<String, String>>) -> R {
    super::not_too_often(&me.user, "alarm definition choices", CHOICES_A_MINUTE)?;
    let group = q.get("group").map(String::as_str).unwrap_or("");
    let kind = q.get("type").map(String::as_str).unwrap_or("");
    for id in [group, kind].into_iter().filter(|s| !s.is_empty()) {
        guid(id, "an event")?;
    }
    Ok(Json(choices(&app, &me, &me.client, group, kind).await?))
}

/// The owner as Milestone writes it: `{kind:"basic", name}` is "name ([basic]\name)", `{kind:
/// "windows", name, account}` is "name (DOMAIN\user)"; a text is taken as it is (the stored one).
fn owner_text(v: &Value) -> Result<Value, String> {
    let text = match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        Value::Object(o) => {
            let name = o.get("name").and_then(Value::as_str).unwrap_or("").trim();
            match o.get("kind").and_then(Value::as_str) {
                Some("basic") if !name.is_empty() => format!("{name} ([basic]\\{name})"),
                Some("windows") if !name.is_empty() => format!("{name} ({})", o.get("account").and_then(Value::as_str).unwrap_or(name)),
                _ => return Err("The owner must be a basic or a Windows user.".into()),
            }
        }
        _ => return Err("The owner must be a user.".into()),
    };
    if text.chars().count() > NAME_AT_MOST * 2 || text.chars().any(char::is_control) {
        return Err("The owner cannot be written.".into());
    }
    Ok(json!(text))
}

/// The values to write, checked: only `KEYS`, each by `defs`; the event type by its group, the
/// sources by the kinds the type allows, the time limit by the list, a comment on close only with a reason.
async fn checked(app: &App, me: &Me, asked: &Map<String, Value>, defs: &Value, before: &Value) -> Result<Map<String, Value>, ApiError> {
    let mut out = Map::new();
    for (key, v) in asked {
        if !KEYS.contains(&key.as_str()) {
            return Err(bad(format!("{key} cannot be changed here.")));
        }
        let v = if key == "owner" { owner_text(v).map_err(bad)? } else { v.clone() };
        match key.as_str() {
            "eventType" | "sourceList" | "owner" => {}
            "managementTimeoutTime" => {
                let t = v.as_str().unwrap_or("");
                if !TIME_LIMITS.contains(&t) && before.get(key) != Some(&v) {
                    return Err(bad("The time limit must be one of its choices."));
                }
            }
            // A value as it is (or as Milestone's template has it) is taken: `relatedMap` "" is none of its choices.
            _ if before.get(key) == Some(&v) => {}
            _ => {
                let def = defs.get(key).cloned().unwrap_or(Value::Null);
                // Not in the template of a new one (2026 R2), but switches of one that exists.
                let def = if LATER.contains(&key.as_str()) { json!({ "canSet": true, "valueType": "bool" }) } else { def };
                value_ok(key, &def, &v).map_err(bad)?;
            }
        }
        out.insert(key.clone(), v);
    }
    let after = |k: &str| out.get(k).or_else(|| before.get(k)).cloned().unwrap_or(Value::Null);
    if let Some(name) = out.get("name") {
        if name.as_str().is_none_or(|n| n.trim().is_empty()) {
            return Err(bad("A name is needed."));
        }
    }
    if after("requireCommentOnClose") == true && after("requireReasonOnClose") != true {
        return Err(bad("A comment on closing can be asked only together with a reason."));
    }
    // The trigger: asked of Milestone whenever a part of it is written.
    if out.contains_key("eventTypeGroup") || out.contains_key("eventType") || out.contains_key("sourceList") {
        let (group, kind) = (after("eventTypeGroup"), after("eventType"));
        let (group, kind) = (group.as_str().unwrap_or(""), kind.as_str().unwrap_or(""));
        guid(group, "an event group")?;
        guid(kind, "an event type")?;
        let can = choices(app, me, &me.client, group, kind).await?;
        if !can["eventTypes"].as_array().into_iter().flatten().any(|o| o["value"].as_str().is_some_and(|v| v.eq_ignore_ascii_case(kind))) {
            return Err(bad("This event is not one of its group."));
        }
        let sources = after("sourceList");
        let def = json!({ "canSet": true, "valueType": "pathList", "type": can["sourceTypes"], "allowAllItems": can["allowAll"] });
        value_ok("sourceList", &def, &sources).map_err(bad)?;
        if sources.as_array().is_none_or(Vec::is_empty) {
            return Err(bad("Choose at least one source."));
        }
    }
    Ok(out)
}

/// The event groups Milestone offers for an alarm definition and the priorities its template
/// names, by id in small letters: one look-ahead (it makes nothing: no name) with the service
/// account (`shared`), kept five minutes.
async fn groups_and_priorities(app: &App, me: &Me) -> Option<Value> {
    let client = shared(app, me);
    kept(&client, "alarmDefinitions.groups", async {
        let answer = look_ahead(app, me, &client, json!({})).await.ok()?;
        let named = |key: &str| -> Map<String, Value> {
            answer["definitions"][key]["options"].as_array().into_iter().flatten()
                .filter_map(|o| Some((o["value"].as_str()?.to_lowercase(), json!(o["displayName"].as_str().filter(|n| !n.trim().is_empty())?))))
                .collect()
        };
        Some(json!({ "groups": named("eventTypeGroup"), "priorities": named("priority") }))
    }).await
}

/// The events of one event group as Milestone offers them for an alarm definition, by id in small
/// letters: one look-ahead with the group and the service account (`shared`), kept five minutes;
/// one that failed is not asked again for a minute. Each look-ahead sent counts against the user's
/// "alarm definition choices"; over it, nothing is asked (None). Measured on 2026 R2: the event of
/// an external event ("External Events") is not in `eventTypes`.
async fn events_of_group(app: &App, me: &Me, group: &str) -> Option<Value> {
    let client = shared(app, me);
    let what = format!("alarmDefinitions.group.{group}");
    if let Some(v) = kept_now(&client, &what) {
        return Some(v);
    }
    if failed_lately(&client, &what) || super::not_too_often(&me.user, "alarm definition choices", CHOICES_A_MINUTE).is_err() {
        return None;
    }
    let began = reading_begins(&client);
    let Ok(can) = choices(app, me, &client, group, "").await else {
        note_failed(&client, &what);
        return None;
    };
    let out: Map<String, Value> = can["eventTypes"].as_array().into_iter().flatten()
        .filter_map(|o| Some((o["value"].as_str()?.to_lowercase(), json!(o["displayName"].as_str()?))))
        .collect();
    let out = Value::Object(out);
    keep(&client, &what, &out, began);
    Some(out)
}

/// At most this many event groups are asked for events that `eventTypes` does not list, per list.
const GROUPS_ASKED: usize = 8;

/// `GET /api/alarmdefs`: every alarm definition as stored (without `relations` and keys named like
/// a secret), its lists in their real kinds, with `names`: what the lists name, the priorities, the
/// event groups and the event types, by id in small letters. Everything comes from shared readings
/// (each kind once for all, the kept event types, groups and priorities), never one per item.
pub async fn list(State(app): State<App>, Extension(me): Extension<Me>) -> R {
    super::not_too_often(&me.user, "alarm definition lists", LIST_READS_A_MINUTE)?;
    let read = me.client.call(Method::GET, "alarmDefinitions?disabled", None).await?;
    let all = read["array"].as_array().cloned().unwrap_or_default();
    if all.is_empty() {
        return Ok(Json(json!({ "items": [], "names": {}, "why": {} })));
    }
    let ((kinds, known), types, offered, priorities) = tokio::join!(items_known(&me), event_types(&app, &me), groups_and_priorities(&app, &me), super::alarms::priority_names(&app, &me));
    let mut items = vec![];
    let mut links = vec![];
    for a in all {
        let mut item = a;
        if let Some(o) = item.as_object_mut() {
            o.remove("relations");
        }
        super::events::without_hidden(&mut item);
        for key in LISTS {
            if item.get(*key).is_some() {
                item[*key] = real_kinds(&item[*key], &kinds);
            }
        }
        if item["timeProfile"]["id"].as_str().is_some_and(|t| t != ZERO) {
            links.push(item["timeProfile"].clone());
        } else if item.get("timeProfile").is_some() {
            item["timeProfile"] = json!("");
        }
        links.extend(links_of(&item));
        items.push(item);
    }
    let (mut names, mut why) = names_for(&me, known, &links).await;
    if let Some(offered) = &offered {
        for key in ["groups", "priorities"] {
            for (id, name) in offered[key].as_object().into_iter().flatten() {
                names.insert(id.clone(), name.clone());
            }
        }
    }
    for (id, name) in priorities {
        names.insert(id, json!(name));
    }
    // An event `eventTypes` does not list is looked for among the events of its group; one that is
    // in neither is "Unknown event", when both could be read.
    let mut missing: Vec<(String, String, Value)> = vec![];
    for item in &items {
        let (Some(event), Some(group)) = (item["eventType"].as_str().filter(|e| uuid::Uuid::parse_str(e).is_ok()).map(str::to_lowercase), item["eventTypeGroup"].as_str().filter(|g| uuid::Uuid::parse_str(g).is_ok() && *g != ZERO).map(str::to_lowercase)) else { continue };
        match types.as_ref().and_then(|t| t.get(&event)) {
            Some(name) => { names.insert(event, name.clone()); }
            None => missing.push((event, group, item["sourceList"].clone())),
        }
    }
    let mut groups: Vec<String> = missing.iter().map(|(_, g, _)| g.clone()).collect();
    groups.sort();
    groups.dedup();
    groups.truncate(GROUPS_ASKED);
    let mut read_groups = HashMap::new();
    for group in groups {
        if let Some(events) = events_of_group(&app, &me, &group).await {
            read_groups.insert(group, events);
        }
    }
    let unknown = missing.iter().any(|(e, g, _)| !matches!(read_groups.get(g).map(|events| &events[e.as_str()]), Some(Value::String(_))));
    let things = if unknown && types.is_some() { plugin_things(&me).await } else { None };
    for (event, group, sources) in missing {
        match read_groups.get(&group).map(|events| events[event.as_str()].clone()) {
            Some(Value::String(name)) => { names.insert(event, json!(name)); }
            Some(_) if types.is_some() => {
                names.entry(event.clone()).or_insert_with(|| json!("Unknown event"));
                why.entry(event).or_insert_with(|| json!(why_no_event(things.as_ref(), &sources)));
            }
            _ => {}
        }
    }
    Ok(Json(json!({ "items": items, "names": names, "why": why })))
}

/// One with its lists in their real kinds, the names of what they name, its definitions and the
/// choices of its trigger.
pub async fn one(State(app): State<App>, Extension(me): Extension<Me>, Path(id): Path<String>) -> R {
    let id = guid(&id, "an alarm definition")?;
    super::not_too_often(&me.user, "alarm definitions opened", READS_A_MINUTE)?;
    let read = me.client.call(Method::GET, &format!("alarmDefinitions/{id}?definitions"), None).await.map_err(gone_as)?;
    let mut item = data(&read);
    let (kinds, known) = items_known(&me).await;
    let mut links = vec![];
    for key in LISTS {
        item[*key] = real_kinds(&item[*key], &kinds);
        links.extend(item[*key].as_array().cloned().unwrap_or_default());
    }
    if item["timeProfile"]["id"].as_str().is_some_and(|t| t != ZERO) {
        links.push(item["timeProfile"].clone());
    } else {
        item["timeProfile"] = json!("");
    }
    let ((mut names, mut why), can) = tokio::join!(names_for(&me, known, &links), choices(&app, &me, &me.client, item["eventTypeGroup"].as_str().unwrap_or(""), item["eventType"].as_str().unwrap_or("")));
    let can = can.unwrap_or(Value::Null);
    // An event its group does not offer (measured on 2026 R2: the events of some plug-ins) is named by
    // the kept event types, else said to be unknown, and why.
    if let Some(event) = item["eventType"].as_str().filter(|e| uuid::Uuid::parse_str(e).is_ok()).map(str::to_lowercase) {
        let offered = can["eventTypes"].as_array().into_iter().flatten().any(|o| o["value"].as_str().is_some_and(|v| v.eq_ignore_ascii_case(&event)));
        if !offered && !can.is_null() {
            match event_types(&app, &me).await.and_then(|t| t.get(&event).cloned()) {
                Some(name) => { names.insert(event, name); }
                None => {
                    let things = plugin_things(&me).await;
                    why.insert(event.clone(), json!(why_no_event(things.as_ref(), &item["sourceList"])));
                    names.insert(event, json!("Unknown event"));
                }
            }
        }
    }
    Ok(Json(json!({ "item": item, "definitions": read["definitions"], "names": names, "why": why, "choices": can, "timeLimits": TIME_LIMITS })))
}

/// What a new one needs: Milestone's template (it makes nothing: no name).
pub async fn template(State(app): State<App>, Extension(me): Extension<Me>) -> R {
    let answer = look_ahead(&app, &me, &me.client, json!({})).await?;
    Ok(Json(json!({ "params": answer["params"], "definitions": answer["definitions"], "timeLimits": TIME_LIMITS })))
}

async fn names_taken(me: &Me) -> Result<Vec<String>, ApiError> {
    let read = me.client.call(Method::GET, "alarmDefinitions?disabled", None).await?;
    Ok(read["array"].as_array().into_iter().flatten().filter_map(|a| a["name"].as_str().map(|n| n.trim().to_lowercase())).collect())
}

/// How a switch of `LATER` stands on a definition just made: as Milestone's answer has it, else as
/// measured on 2026 R2 (on, and a reason asked on closing, but no comment).
fn as_made(made: &Value, key: &str) -> Value {
    made.get(key).cloned().unwrap_or_else(|| json!(key != "requireCommentOnClose"))
}

/// Makes one from a whole body: what the template has goes with the POST, the switches it has
/// not (`LATER`) with a PATCH right after, where they differ from what Milestone made. Answers the
/// new id. One Activity entry (`action`) with the outcome of both. Milestone makes a new one
/// switched on (2026 R2; `enabled` in the POST was not taken): when the PATCH fails, the one made is
/// deleted again, and if that fails too the answer says that it exists, switched on, with its id.
async fn make(app: &App, me: &Me, body: Map<String, Value>, template: &Value, action: &str, detail: &str) -> Result<String, ApiError> {
    let (body, later): (Map<String, Value>, Map<String, Value>) = body.into_iter().partition(|(k, _)| template.get(k).is_some() || !LATER.contains(&k.as_str()));
    let made = match me.client.change_once(Method::POST, "alarmDefinitions", Value::Object(body.clone())).await {
        Ok(made) => made,
        Err(e) => {
            note_refused(app, &me.user, action, detail, &e);
            return Err(refused(e));
        }
    };
    let made = &made["result"];
    let name = body["name"].as_str().unwrap_or("").to_string();
    let Some(id) = made["id"].as_str().and_then(|id| guid(id, "an alarm definition").ok()) else {
        app.store.audit(&me.user, action, &format!("{detail}: Milestone made it and did not say which one"), false);
        return Err(fail(StatusCode::BAD_GATEWAY, format!("Milestone made the alarm definition “{name}” and did not say which. Look at the list of alarm definitions before you make it again.")));
    };
    let then: Map<String, Value> = later.into_iter().filter(|(k, v)| as_made(made, k) != *v).collect();
    if then.is_empty() {
        app.store.audit(&me.user, action, detail, true);
        return Ok(id);
    }
    let what: Vec<String> = then.iter().map(|(k, v)| format!("{k}: {} -> {}", shown(&as_made(made, k)), shown(v))).collect();
    let mut patch = then.clone();
    for key in LISTS {
        patch.insert((*key).into(), body.get(*key).cloned().unwrap_or(json!([])));
    }
    let Err(e) = me.client.call(Method::PATCH, &format!("alarmDefinitions/{id}"), Some(Value::Object(patch))).await else {
        app.store.audit(&me.user, action, &format!("{detail}; {}", what.join(", ")), true);
        return Ok(id);
    };
    let not_set = format!("Milestone made it switched on and did not take {}: {}", what.join(", "), said(&e));
    match me.client.call(Method::DELETE, &format!("alarmDefinitions/{id}"), None).await {
        Ok(_) => {
            app.store.audit(&me.user, action, &format!("{detail}: {not_set}; it was deleted again"), false);
            Err(fail(StatusCode::BAD_GATEWAY, format!("{not_set}. It was deleted again: nothing was made.")))
        }
        Err(gone) => {
            app.store.audit(&me.user, action, &format!("{detail}: {not_set}; it could not be deleted again ({}) and exists, switched on ({id})", said(&gone)), false);
            Err(ApiError(StatusCode::BAD_GATEWAY, json!({ "error": format!("{not_set}. It could not be deleted again: the alarm definition “{name}” exists, switched on."), "made": { "id": id, "name": name, "now": "switched on" } })))
        }
    }
}

/// `POST /api/alarmdefs {values}`: a new one.
pub async fn create(State(app): State<App>, Extension(me): Extension<Me>, Json(asked): Json<Value>) -> R {
    super::not_too_often(&me.user, "alarm definition changes", WRITES_A_MINUTE)?;
    let asked = asked["values"].as_object().cloned().ok_or_else(|| bad("The values are missing"))?;
    let tpl = look_ahead(&app, &me, &me.client, json!({})).await?;
    let mut values = checked(&app, &me, &asked, &tpl["definitions"], &tpl["params"]).await?;
    let name = values.get("name").and_then(Value::as_str).map(|n| n.trim().to_string()).ok_or_else(|| bad("A name is needed."))?;
    if names_taken(&me).await?.contains(&name.to_lowercase()) {
        return Err(conflict(format!("There is an alarm definition “{name}” already. Choose another name.")));
    }
    if !values.contains_key("sourceList") {
        return Err(bad("Choose the event and its sources."));
    }
    values.insert("name".into(), json!(name));
    let mut body = Map::new();
    for (k, v) in tpl["params"].as_object().into_iter().flatten() {
        if KEYS.contains(&k.as_str()) {
            body.insert(k.clone(), v.clone());
        }
    }
    body.extend(values);
    let id = make(&app, &me, body, &tpl["params"], "Alarm definition created", &name).await?;
    // What closing one of its alarms asks for is kept with the alarm book.
    super::forget_kept(me.client.base());
    Ok(Json(json!({ "ok": true, "id": id, "name": name })))
}

/// Reads one for a change: the item with its lists in their real kinds and its definitions. A
/// list that names something whose kind cannot be told is refused: it could not be written back.
async fn for_change(me: &Me, id: &str) -> Result<(Value, Value), ApiError> {
    let read = me.client.call(Method::GET, &format!("alarmDefinitions/{id}?definitions"), None).await.map_err(gone_as)?;
    let mut item = data(&read);
    let (kinds, _) = items_known(me).await;
    for key in LISTS {
        item[*key] = real_kinds(&item[*key], &kinds);
        if item[*key].as_array().into_iter().flatten().any(|l| l["type"] == "mipItems") {
            return Err(conflict("This alarm definition names something the service cannot place (a plug-in's item). Change it in the Management Client."));
        }
    }
    if item["timeProfile"]["id"].as_str().is_none_or(|t| t == ZERO) {
        item["timeProfile"] = json!("");
    }
    Ok((item, read["definitions"].clone()))
}

/// `PUT /api/alarmdefs/{id} {changes}`: the changes, with every list in its real kind.
pub async fn change(State(app): State<App>, Extension(me): Extension<Me>, Path(id): Path<String>, Json(asked): Json<Value>) -> R {
    let id = guid(&id, "an alarm definition")?;
    super::not_too_often(&me.user, "alarm definition changes", WRITES_A_MINUTE)?;
    let asked = asked["changes"].as_object().cloned().ok_or_else(|| bad("The changes are missing"))?;
    let (before, defs) = for_change(&me, &id).await?;
    let changes: Map<String, Value> = checked(&app, &me, &asked, &defs, &before).await?.into_iter().filter(|(k, v)| before.get(k) != Some(v)).collect();
    if changes.is_empty() {
        return Ok(Json(json!({ "ok": true })));
    }
    if let Some(name) = changes.get("name").and_then(Value::as_str) {
        let taken = names_taken(&me).await?;
        if name.trim().to_lowercase() != before["name"].as_str().unwrap_or("").trim().to_lowercase() && taken.contains(&name.trim().to_lowercase()) {
            return Err(conflict(format!("There is an alarm definition “{}” already. Choose another name.", name.trim())));
        }
    }
    let mut body = changes.clone();
    for key in LISTS {
        body.entry(*key).or_insert_with(|| before[*key].clone());
    }
    let name = before["name"].as_str().unwrap_or(&id).to_string();
    // A choice is written by its words ("High", "Event triggered"), not by its id.
    let word = |k: &str, v: &Value| super::events::chosen(&defs[k], v);
    let what: Vec<String> = changes.iter().map(|(k, v)| format!("{k}: {} -> {}", word(k, &before[k.as_str()]), word(k, v))).collect();
    let result = me.client.call(Method::PATCH, &format!("alarmDefinitions/{id}"), Some(Value::Object(body))).await;
    note(&app, &me.user, "Alarm definition changed", &format!("{name}: {}", what.join(", ")), &result);
    result.map_err(|e| if e.status == Some(404) { not_found("This alarm definition") } else { refused(e) })?;
    super::forget_kept(me.client.base());
    Ok(Json(json!({ "ok": true })))
}

/// `POST /api/alarmdefs/{id}/copy {name}`: the same under a new name that no other has.
pub async fn copy(State(app): State<App>, Extension(me): Extension<Me>, Path(id): Path<String>, Json(asked): Json<Value>) -> R {
    let id = guid(&id, "an alarm definition")?;
    super::not_too_often(&me.user, "alarm definition changes", WRITES_A_MINUTE)?;
    let name = asked["name"].as_str().map(str::trim).filter(|n| !n.is_empty()).ok_or_else(|| bad("A name is needed."))?.to_string();
    value_ok("name", &json!({ "canSet": true, "valueType": "string" }), &json!(name)).map_err(bad)?;
    if names_taken(&me).await?.contains(&name.to_lowercase()) {
        return Err(conflict(format!("There is an alarm definition “{name}” already. Choose another name.")));
    }
    let (item, _) = for_change(&me, &id).await?;
    let mut body = Map::new();
    for key in KEYS {
        if let Some(v) = item.get(*key) {
            body.insert((*key).into(), v.clone());
        }
    }
    body.insert("name".into(), json!(name));
    let from = item["name"].as_str().unwrap_or("").to_string();
    let tpl = look_ahead(&app, &me, &me.client, json!({})).await?;
    let new = make(&app, &me, body, &tpl["params"], "Alarm definition copied", &format!("{from} → {name}")).await?;
    super::forget_kept(me.client.base());
    Ok(Json(json!({ "ok": true, "id": new, "name": name })))
}

/// `DELETE /api/alarmdefs/{id}`
pub async fn remove(State(app): State<App>, Extension(me): Extension<Me>, Path(id): Path<String>) -> R {
    let id = guid(&id, "an alarm definition")?;
    let before = data(&me.client.call(Method::GET, &format!("alarmDefinitions/{id}"), None).await.map_err(gone_as)?);
    let name = before["name"].as_str().unwrap_or(&id).to_string();
    let result = me.client.call(Method::DELETE, &format!("alarmDefinitions/{id}"), None).await;
    note(&app, &me.user, "Alarm definition deleted", &name, &result);
    result.map_err(|e| if e.status == Some(404) { not_found("This alarm definition") } else { refused(e) })?;
    super::forget_kept(me.client.base());
    Ok(Json(json!({ "ok": true, "name": name })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_comment_on_closing_is_written_also_when_milestone_does_not_say_how_the_switch_stands() {
        let made = json!({ "id": "x", "enabled": false });
        assert_eq!(LATER.map(|k| as_made(&made, k)), [json!(false), json!(true), json!(false)]);
    }

    #[tokio::test]
    async fn a_generic_event_an_alarm_definition_names_by_its_shadow_id_is_named_and_not_called_deleted() {
        const SHADOW: &str = "eeeeeeee-0000-4000-8000-000000000002";
        let base = crate::recorders::tests::stand_in(|head, _| {
            if head.contains("/IDP/connect/token") {
                return (200, "{\"access_token\":\"t\",\"expires_in\":3600}".into());
            }
            let generic = head.starts_with("GET /api/rest/v1/genericEvents?");
            (200, json!({ "array": if generic { vec![json!({ "id": "eeeeeeee-0000-4000-8000-000000000001", "shadowId": SHADOW, "name": "Gate line" })] } else { vec![] } }).to_string())
        });
        let client = Milestone::for_user(&crate::models::ConnectionSettings { server_url: base, username: "anna".into(), password: Some("x".into()), ..Default::default() }).unwrap();
        let me = Me::new("anna".into(), "S-1".into(), true, std::sync::Arc::new(client));
        let (kinds, known) = items_known(&me).await;
        let sources = real_kinds(&json!([{ "type": "mipItems", "id": SHADOW }]), &kinds);
        assert_eq!(sources[0]["type"], "genericEvents");
        let (names, why) = names_for(&me, known, sources.as_array().unwrap()).await;
        assert_eq!((&names[SHADOW], why.len()), (&json!("Gate line"), 0));
    }

    #[test]
    fn the_owner_is_written_in_milestones_own_form() {
        assert_eq!(owner_text(&json!({ "kind": "basic", "name": "anna" })).unwrap(), json!("anna ([basic]\\anna)"));
        assert_eq!(owner_text(&json!({ "kind": "windows", "name": "Anna Berg", "account": "EXAMPLE\\aberg" })).unwrap(), json!("Anna Berg (EXAMPLE\\aberg)"));
        assert_eq!(owner_text(&Value::Null).unwrap(), json!(""));
        assert!(owner_text(&json!({ "kind": "role", "name": "x" })).is_err());
        assert!(owner_text(&json!("a\u{0}b")).is_err());
    }
}

//! The plain things under "Rules and events": user-defined events, time profiles, notification
//! profiles (Milestone's `mailNotificationProfiles`), analytics events and generic events. Each is
//! read, made, changed and deleted with the signed-in user's own login, so Milestone decides who
//! may. What may be written is what Milestone's own definitions call settable: on a new one the
//! template (`POST <kind>?definitions` with an empty body answers 400 with `params` and
//! `definitions` and makes nothing: measured on 2026 R2 for all five, a name is missing), on one
//! that exists its `?definitions`. Every value is checked by its definition (`value_ok`), which
//! rules and alarm definitions use too. A user-defined event is triggered through the events API.

use axum::extract::{Path, State};
use axum::http::{Method, StatusCode};
use axum::{Extension, Json};
use serde_json::{json, Map, Value};

use super::{bad, fail, not_found, not_too_often, refused, said, shown, ApiError, App, Me, R};
use crate::milestone::MsError;

/// One kind: its part of the address of this service, Milestone's resource, and its words.
pub(crate) struct Thing {
    pub key: &'static str,
    pub resource: &'static str,
    /// "user-defined event", in a sentence.
    pub word: &'static str,
    /// "User-defined event", at the start of an entry in Activity.
    pub audit: &'static str,
}

pub(crate) const THINGS: &[Thing] = &[
    Thing { key: "userevents", resource: "userDefinedEvents", word: "user-defined event", audit: "User-defined event" },
    Thing { key: "timeprofiles", resource: "timeProfiles", word: "time profile", audit: "Time profile" },
    Thing { key: "notificationprofiles", resource: "mailNotificationProfiles", word: "notification profile", audit: "Notification profile" },
    Thing { key: "analyticsevents", resource: "analyticsEvents", word: "analytics event", audit: "Analytics event" },
    Thing { key: "genericevents", resource: "genericEvents", word: "generic event", audit: "Generic event" },
];

/// The longest name, and the longest other text (a message of a notification profile).
pub(crate) const NAME_AT_MOST: usize = 256;
const TEXT_AT_MOST: usize = 4000;
/// The most entries of a list (recipients, devices).
pub(crate) const LIST_AT_MOST: usize = 500;
const TRIGGERS_A_MINUTE: u32 = 30;

fn thing(key: &str) -> Result<&'static Thing, ApiError> {
    THINGS.iter().find(|t| t.key == key).ok_or_else(|| fail(StatusCode::NOT_FOUND, "There is no such kind of thing"))
}

pub(crate) fn guid(id: &str, what: &str) -> Result<String, ApiError> {
    uuid::Uuid::parse_str(id).map(|u| u.to_string()).map_err(|_| bad(format!("This is not the id of {what}")))
}

/// A number of Milestone's definitions: they come as text in the language of the server ("0,01").
fn bound(def: &Value, key: &str) -> Option<f64> {
    match &def[key] {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().replace(',', ".").parse().ok(),
        _ => None,
    }
}

fn plain_text(text: &str, at_most: usize, what: &str) -> Result<(), String> {
    if text.chars().count() > at_most {
        return Err(format!("{what} is too long: at most {at_most} characters are taken."));
    }
    if text.chars().any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t')) {
        return Err(format!("{what} holds characters that cannot be written."));
    }
    Ok(())
}

fn is_guid(v: &Value) -> bool {
    v.as_str().is_some_and(|id| uuid::Uuid::parse_str(id).is_ok())
}

/// The kinds a link of a definition may name: `type` is one kind or a list of them.
fn link_kinds(def: &Value) -> Vec<&str> {
    match &def["type"] {
        Value::String(one) => vec![one.as_str()],
        Value::Array(list) => list.iter().filter_map(Value::as_str).collect(),
        _ => vec![],
    }
}

/// One link `{type, id}` of a kind the definition names. "All" of a kind is a link without an id
/// where the definition allows it (`allowAllItems`, measured on alarm definitions).
fn link_ok(def: &Value, v: &Value, what: &str) -> Result<(), String> {
    let o = v.as_object().ok_or_else(|| format!("{what} must name things by kind and id."))?;
    let kind = o.get("type").and_then(Value::as_str).unwrap_or("");
    let kinds = link_kinds(def);
    if !kinds.is_empty() && !kinds.contains(&kind) {
        return Err(format!("{what} cannot name {kind}."));
    }
    if o.keys().any(|k| k != "type" && k != "id") {
        return Err(format!("{what} must name things by kind and id."));
    }
    match o.get("id") {
        None if def["allowAllItems"] == true => Ok(()),
        Some(id) if is_guid(id) => Ok(()),
        _ => Err(format!("{what} names something that is not an id.")),
    }
}

/// Words of choices that Milestone names by an identifier ("EventTriggered" for when an alarm
/// definition is active, measured on 2026 R2). Kept in step with `CHOICE_WORDS` in `web\js\fields.js`.
const CHOICE_WORDS: &[(&str, &str)] = &[("TimeProfile", "Time profile"), ("EventTriggered", "Event triggered"), ("MonthlyRelative", "Monthly on a weekday"), ("WeekDay", "Weekday"), ("WeekendDay", "Weekend day")];

/// The words of a choice: Milestone's own name of it when that is words, else ours; a name in
/// CamelCase that no table knows is taken apart ("EarlyFireDetection" is "Early fire detection").
pub(crate) fn choice_words(text: &str) -> String {
    let t = text.trim();
    if let Some((_, w)) = CHOICE_WORDS.iter().find(|(k, _)| *k == t) {
        return (*w).to_string();
    }
    let camel = t.len() > 1 && t.bytes().all(|b| b.is_ascii_alphanumeric()) && t.bytes().skip(1).any(|b| b.is_ascii_uppercase()) && t.bytes().any(|b| b.is_ascii_lowercase());
    if !camel {
        return t.to_string();
    }
    let chars: Vec<char> = t.chars().collect();
    let mut words: Vec<String> = vec![];
    let mut now = String::new();
    for (i, c) in chars.iter().enumerate() {
        let next_lower = chars.get(i + 1).is_some_and(|n| n.is_ascii_lowercase());
        let before = if i > 0 { chars[i - 1] } else { ' ' };
        if c.is_ascii_uppercase() && !now.is_empty() && (before.is_ascii_lowercase() || before.is_ascii_digit() || (before.is_ascii_uppercase() && next_lower)) {
            words.push(std::mem::take(&mut now));
        }
        now.push(*c);
    }
    words.push(now);
    words.iter().enumerate().map(|(i, w)| if i > 0 && !w.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit()) { w.to_lowercase() } else { w.clone() }).collect::<Vec<_>>().join(" ")
}

/// A value as it is written into Activity: a choice by its words, anything else as it is.
pub(crate) fn chosen(def: &Value, v: &Value) -> String {
    def["options"].as_array().and_then(|o| o.iter().find(|x| x["value"] == *v)).and_then(|x| x["displayName"].as_str()).filter(|n| !n.trim().is_empty()).map(|n| shown(&json!(choice_words(n)))).unwrap_or_else(|| shown(v))
}

/// Whether `v` fits the definition Milestone gives for `key`: its type, its options, its bounds.
/// A definition that cannot be set, or one of a type this service does not know, takes nothing.
pub(crate) fn value_ok(key: &str, def: &Value, v: &Value) -> Result<(), String> {
    let what = key.rsplit('.').next().unwrap_or(key);
    if def["canSet"] != true {
        return Err(format!("{key} cannot be changed here."));
    }
    let options: Vec<&str> = def["options"].as_array().map(|o| o.iter().filter_map(|x| x["value"].as_str()).collect()).unwrap_or_default();
    match def["valueType"].as_str().unwrap_or("") {
        "bool" => v.as_bool().map(|_| ()).ok_or_else(|| format!("{what} must be on or off.")),
        "int" | "double" => {
            let n = if def["valueType"] == "int" { v.as_i64().map(|n| n as f64) } else { v.as_f64() };
            let n = n.ok_or_else(|| format!("{what} must be a {}number.", if def["valueType"] == "int" { "whole " } else { "" }))?;
            if bound(def, "MinValue").is_some_and(|low| n < low) || bound(def, "MaxValue").is_some_and(|high| n > high) {
                return Err(format!("{what} must be between {} and {}.", def["MinValue"].as_str().unwrap_or("-"), def["MaxValue"].as_str().unwrap_or("-")));
            }
            Ok(())
        }
        "enum" => {
            let text = v.as_str().ok_or_else(|| format!("{what} must be one of its choices."))?;
            if options.is_empty() || options.contains(&text) { Ok(()) } else { Err(format!("{what} must be one of its choices.")) }
        }
        // Several of the choices, joined by ";" ("Saturday;Sunday", "StartRecording;SetBookmark").
        "separator" => {
            let text = v.as_str().ok_or_else(|| format!("{what} must be a list of its choices."))?;
            plain_text(text, TEXT_AT_MOST, what)?;
            if options.is_empty() || text.is_empty() || text.split(';').all(|one| options.contains(&one)) { Ok(()) } else { Err(format!("{what} holds something that is not one of its choices.")) }
        }
        "time" => {
            let text = v.as_str().ok_or_else(|| format!("{what} must be a time of day."))?;
            let parts: Vec<&str> = text.split(':').collect();
            let fine = (2..=3).contains(&parts.len()) && parts.iter().all(|p| p.len() == 2 && p.bytes().all(|b| b.is_ascii_digit())) && parts[0] < "24" && parts[1] < "60" && parts.get(2).is_none_or(|s| *s < "60");
            if fine { Ok(()) } else { Err(format!("{what} must be a time of day.")) }
        }
        "path" => match v {
            Value::String(s) if s.is_empty() => Ok(()),
            _ => link_ok(def, v, what),
        },
        "pathList" => {
            let list = v.as_array().ok_or_else(|| format!("{what} must be a list."))?;
            if list.len() > LIST_AT_MOST {
                return Err(format!("{what} may name at most {LIST_AT_MOST} things."));
            }
            list.iter().try_for_each(|one| link_ok(def, one, what))
        }
        "array" => {
            let list = v.as_array().ok_or_else(|| format!("{what} must be a list."))?;
            if list.len() > LIST_AT_MOST {
                return Err(format!("{what} may hold at most {LIST_AT_MOST} entries."));
            }
            list.iter().try_for_each(|one| one.as_str().ok_or_else(|| format!("{what} must be a list of texts.")).and_then(|t| plain_text(t, NAME_AT_MOST, what)))
        }
        "string" => {
            let text = v.as_str().ok_or_else(|| format!("{what} must be a text."))?;
            // A text of two fixed words (the state of an output, measured: `{"On":"On","Off":"Off"}`).
            if def.get("On").is_some() && def.get("Off").is_some() {
                return if text == "On" || text == "Off" { Ok(()) } else { Err(format!("{what} must be On or Off.")) };
            }
            plain_text(text, if what == "name" { NAME_AT_MOST } else { TEXT_AT_MOST }, what)
        }
        other => Err(format!("{key} ({other}) cannot be changed here.")),
    }
}

/// The values to write: every key must be settable by `definitions`, every value fit it.
pub(crate) fn checked(asked: &Map<String, Value>, definitions: &Value) -> Result<Map<String, Value>, String> {
    let mut out = Map::new();
    for (key, v) in asked {
        let def = definitions.get(key).filter(|d| d["canSet"] == true).ok_or_else(|| format!("{key} cannot be changed here."))?;
        value_ok(key, def, v)?;
        out.insert(key.clone(), v.clone());
    }
    if let Some(name) = out.get("name") {
        if name.as_str().is_none_or(|n| n.trim().is_empty()) {
            return Err("A name is needed.".into());
        }
    }
    Ok(out)
}

/// The rules and alarm definitions that name an id anywhere in them, as `{kind, id, name}`. None
/// when they could not be read. Ids are compared in small letters.
pub(crate) async fn used_by(me: &Me, ids: &[String]) -> Option<Vec<Value>> {
    let ids: Vec<String> = ids.iter().filter(|i| !i.is_empty()).map(|i| i.to_lowercase()).collect();
    let (rules, defs) = tokio::join!(me.client.call(Method::GET, "rules?disabled", None), me.client.call(Method::GET, "alarmDefinitions?disabled", None));
    let mut out = vec![];
    for (kind, list) in [("rule", rules.ok()?), ("alarmDefinition", defs.ok()?)] {
        for item in list["array"].as_array().into_iter().flatten() {
            let own = item["id"].as_str().unwrap_or("").to_lowercase();
            let text = item.to_string().to_lowercase();
            if ids.iter().any(|id| *id != own && text.contains(id.as_str())) {
                out.push(json!({ "kind": kind, "id": item["id"], "name": item["name"] }));
            }
        }
    }
    Some(out)
}

/// The ids by which rules and alarm definitions name a thing: its own, and for a generic event
/// the one alarm definitions use (`shadowId`, OpenAPI of 2026 R2).
fn names_of(item: &Value) -> Vec<String> {
    ["id", "shadowId"].iter().filter_map(|k| item[*k].as_str().map(String::from)).collect()
}

fn listed(v: &Value) -> Vec<Value> {
    let mut items = v["array"].as_array().cloned().unwrap_or_default();
    items.iter_mut().for_each(without_hidden);
    items
}

/// A key named like a secret (a password, a token, an API, access or private key): its value
/// never leaves the service, and Activity says only that it changed. None of the kinds has one on
/// 2026 R2; a later version or a plug-in may add one (as the mobile server has two). The same
/// words as `secret_name`, so that a refusal that repeats the request is cleaned the same way.
pub(crate) fn hidden(key: &str) -> bool {
    crate::milestone::secret_name(key)
}

/// Takes out every key named like a secret, however deep.
pub(crate) fn without_hidden(v: &mut Value) {
    match v {
        Value::Object(o) => {
            o.retain(|k, _| !hidden(k));
            o.values_mut().for_each(without_hidden);
        }
        Value::Array(a) => a.iter_mut().for_each(without_hidden),
        _ => {}
    }
}

/// `key: old -> new` for Activity; a secret is `(changed)`.
fn change_said(key: &str, def: &Value, before: &Value, after: &Value) -> String {
    if hidden(key) { format!("{key}: (changed)") } else { format!("{key}: {} -> {}", chosen(def, before), chosen(def, after)) }
}

fn data(v: Value) -> Value {
    match v.get("data") {
        Some(d) if d.is_object() => d.clone(),
        _ => v,
    }
}

/// `GET /api/events/{kind}`: the list, switched-off ones too. User-defined events with the rules
/// and alarm definitions that use them.
pub async fn list(Extension(me): Extension<Me>, Path(kind): Path<String>) -> R {
    let t = thing(&kind)?;
    let path = if t.resource == "genericEvents" { "genericEvents?disabled".to_string() } else { t.resource.to_string() };
    let mut items = listed(&me.client.call(Method::GET, &path, None).await?);
    if t.key == "userevents" {
        // Who uses which event: one reading of the rules and definitions, matched per event.
        let (rules, defs) = tokio::join!(me.client.call(Method::GET, "rules?disabled", None), me.client.call(Method::GET, "alarmDefinitions?disabled", None));
        if let (Ok(rules), Ok(defs)) = (rules, defs) {
            let all: Vec<(&str, &Value, String)> = [("rule", &rules), ("alarmDefinition", &defs)].iter().flat_map(|(k, l)| l["array"].as_array().into_iter().flatten().map(move |i| (*k, i, i.to_string().to_lowercase()))).collect();
            for item in &mut items {
                let mine: Vec<String> = names_of(item).iter().map(|i| i.to_lowercase()).collect();
                let by: Vec<Value> = all.iter().filter(|(_, i, text)| mine.iter().any(|id| i["id"].as_str().is_none_or(|own| !own.eq_ignore_ascii_case(id)) && text.contains(id.as_str()))).map(|(k, i, _)| json!({ "kind": k, "id": i["id"], "name": i["name"] })).collect();
                item["usedBy"] = json!(by);
            }
        }
    }
    for item in &mut items {
        if let Some(o) = item.as_object_mut() {
            o.remove("relations");
        }
    }
    Ok(Json(json!({ "items": items })))
}

/// `GET /api/events/{kind}/template`: what a new one asks for, with its defaults and definitions.
/// The empty body makes nothing (a name is missing).
pub async fn template(Extension(me): Extension<Me>, Path(kind): Path<String>) -> R {
    let t = thing(&kind)?;
    let answer = me.client.template(&format!("{}?definitions", t.resource), json!({})).await?;
    if !answer["params"].is_object() {
        return Err(fail(StatusCode::BAD_GATEWAY, format!("Milestone did not say what a new {} needs", t.word)));
    }
    let (mut params, mut definitions) = (answer["params"].clone(), answer["definitions"].clone());
    without_hidden(&mut params);
    without_hidden(&mut definitions);
    Ok(Json(json!({ "params": params, "definitions": definitions })))
}

/// `GET /api/events/{kind}/{id}`: one, with its definitions and who uses it.
pub async fn one(Extension(me): Extension<Me>, Path((kind, id)): Path<(String, String)>) -> R {
    let t = thing(&kind)?;
    let id = guid(&id, &format!("a {}", t.word))?;
    let read = me.client.call(Method::GET, &format!("{}/{id}?definitions", t.resource), None).await.map_err(gone_as(t))?;
    let mut item = data(read.clone());
    let used = used_by(&me, &names_of(&item)).await;
    without_hidden(&mut item);
    let mut definitions = read["definitions"].clone();
    without_hidden(&mut definitions);
    Ok(Json(json!({ "item": item, "definitions": definitions, "usedBy": used })))
}

fn gone_as(t: &'static Thing) -> impl Fn(MsError) -> ApiError {
    move |e| if e.status == Some(404) { not_found(&format!("This {}", t.word)) } else { e.into() }
}

fn built_in(item: &Value) -> bool {
    item["subtype"].as_str().is_some_and(|s| s != "UserDefined")
}

/// `POST /api/events/{kind}` `{values}`: a new one, with the defaults of Milestone's template
/// under what was given. Audited with the outcome.
pub async fn create(State(app): State<App>, Extension(me): Extension<Me>, Path(kind): Path<String>, Json(asked): Json<Value>) -> R {
    let t = thing(&kind)?;
    let asked = asked["values"].as_object().cloned().ok_or_else(|| bad("The values are missing"))?;
    let tpl = me.client.template(&format!("{}?definitions", t.resource), json!({})).await?;
    let defs = &tpl["definitions"];
    let given = checked(&asked, defs).map_err(bad)?;
    let mut body = Map::new();
    for (k, v) in tpl["params"].as_object().into_iter().flatten() {
        if defs[k.as_str()]["canSet"] == true {
            body.insert(k.clone(), v.clone());
        }
    }
    body.extend(given);
    let name = body.get("name").and_then(Value::as_str).unwrap_or("").trim().to_string();
    if name.is_empty() {
        return Err(bad("A name is needed."));
    }
    // An empty text in a list is no entry: a notification profile is given its recipients.
    if let Some(Value::Array(list)) = body.get_mut("recipients") {
        list.retain(|r| r.as_str().is_some_and(|r| !r.trim().is_empty()));
    }
    let secrets: Vec<String> = body.iter().filter(|(k, _)| hidden(k)).filter_map(|(_, v)| v.as_str().filter(|v| !v.is_empty()).map(String::from)).collect();
    let sent = if secrets.is_empty() { me.client.change_once(Method::POST, t.resource, Value::Object(body)).await } else { me.client.call_once(Method::POST, t.resource, Value::Object(body)).await };
    let result = sent.map_err(|mut e| {
        secrets.iter().for_each(|secret| e.message = e.message.replace(secret.as_str(), "***"));
        e
    });
    app.store.audit(&me.user, &format!("{} created", t.audit), &match &result {
        Ok(_) => name.clone(),
        Err(e) => format!("{name} ({})", said(e)),
    }, result.is_ok());
    let made = result.map_err(refused)?;
    let id = made["result"]["id"].as_str().or(made["result"]["path"]["id"].as_str()).unwrap_or("").to_string();
    Ok(Json(json!({ "ok": true, "id": id, "name": name })))
}

/// `PUT /api/events/{kind}/{id}` `{changes}`: the values that changed, as its definitions allow.
pub async fn change(State(app): State<App>, Extension(me): Extension<Me>, Path((kind, id)): Path<(String, String)>, Json(asked): Json<Value>) -> R {
    let t = thing(&kind)?;
    let id = guid(&id, &format!("a {}", t.word))?;
    let asked = asked["changes"].as_object().cloned().ok_or_else(|| bad("The changes are missing"))?;
    let read = me.client.call(Method::GET, &format!("{}/{id}?definitions", t.resource), None).await.map_err(gone_as(t))?;
    let before = data(read.clone());
    if built_in(&before) {
        return Err(bad(format!("This {} is built into Milestone and cannot be changed", t.word)));
    }
    let changes = checked(&asked, &read["definitions"]).map_err(bad)?;
    let changes: Map<String, Value> = changes.into_iter().filter(|(k, v)| before.get(k) != Some(v)).collect();
    if changes.is_empty() {
        return Ok(Json(json!({ "ok": true })));
    }
    let name = before["name"].as_str().unwrap_or(&id).to_string();
    let defs = &read["definitions"];
    let what: Vec<String> = changes.iter().map(|(k, v)| change_said(k, &defs[k.as_str()], &before[k.as_str()], v)).collect();
    // Milestone may say a value it was sent back in its refusal: a secret is taken out of it.
    let secrets: Vec<String> = changes.iter().filter(|(k, _)| hidden(k)).filter_map(|(_, v)| v.as_str().filter(|v| !v.is_empty()).map(String::from)).collect();
    let path = format!("{}/{id}", t.resource);
    let sent = if secrets.is_empty() { me.client.call(Method::PATCH, &path, Some(Value::Object(changes.clone()))).await } else { me.client.call_once(Method::PATCH, &path, Value::Object(changes.clone())).await };
    let result = sent.map_err(|mut e| {
        secrets.iter().for_each(|secret| e.message = e.message.replace(secret.as_str(), "***"));
        e
    });
    let renamed = changes.contains_key("name") && changes.len() == 1;
    app.store.audit(&me.user, &format!("{} {}", t.audit, if renamed { "renamed" } else { "changed" }), &match &result {
        Ok(_) => format!("{name}: {}", what.join(", ")),
        Err(e) => format!("{name}: {} ({})", what.join(", "), said(e)),
    }, result.is_ok());
    result.map_err(|e| if e.status == Some(404) { not_found(&format!("This {}", t.word)) } else { refused(e) })?;
    Ok(Json(json!({ "ok": true })))
}

/// `DELETE /api/events/{kind}/{id}`: deleted; the entry names the rules and alarm definitions that
/// named it (Milestone allows it and leaves them without their event, measured on 2026 R2).
pub async fn remove(State(app): State<App>, Extension(me): Extension<Me>, Path((kind, id)): Path<(String, String)>) -> R {
    let t = thing(&kind)?;
    let id = guid(&id, &format!("a {}", t.word))?;
    let before = data(me.client.call(Method::GET, &format!("{}/{id}", t.resource), None).await.map_err(gone_as(t))?);
    if built_in(&before) {
        return Err(bad(format!("This {} is built into Milestone and cannot be deleted", t.word)));
    }
    let name = before["name"].as_str().unwrap_or(&id).to_string();
    let users = used_by(&me, &names_of(&before)).await.unwrap_or_default();
    let left = if users.is_empty() { String::new() } else { format!("; named by {}", users.iter().filter_map(|u| u["name"].as_str().map(|n| format!("“{n}”"))).collect::<Vec<_>>().join(", ")) };
    let result = me.client.call(Method::DELETE, &format!("{}/{id}", t.resource), None).await;
    app.store.audit(&me.user, &format!("{} deleted", t.audit), &match &result {
        Ok(_) => format!("{name}{left}"),
        Err(e) => format!("{name}{left} ({})", said(e)),
    }, result.is_ok());
    result.map_err(|e| if e.status == Some(404) { not_found(&format!("This {}", t.word)) } else { refused(e) })?;
    Ok(Json(json!({ "ok": true, "name": name })))
}

/// `POST /api/events/userevents/{id}/trigger`: Milestone's events API raises the event now
/// (`POST events {"type":<id>}`, 202, measured on 2026 R2). It needs the right to trigger it; a
/// new event is known to the event service only after a while (measured: more than 25 minutes).
pub async fn trigger(State(app): State<App>, Extension(me): Extension<Me>, Path(id): Path<String>) -> R {
    let id = guid(&id, "a user-defined event")?;
    not_too_often(&me.user, "user-defined events triggered", TRIGGERS_A_MINUTE)?;
    let t = &THINGS[0];
    let before = data(me.client.call(Method::GET, &format!("userDefinedEvents/{id}"), None).await.map_err(gone_as(t))?);
    let name = before["name"].as_str().unwrap_or(&id).to_string();
    let result = me.client.change_once(Method::POST, "events", json!({ "type": id })).await;
    app.store.audit(&me.user, "User-defined event triggered", &match &result {
        Ok(_) => name.clone(),
        Err(e) => format!("{name} ({})", said(e)),
    }, result.is_ok());
    result.map_err(|e| match e.status {
        Some(400) if e.message.to_lowercase().contains("unknown source") => bad("Milestone does not know this event yet: a new user-defined event is known to its event service only some time after it was made."),
        _ => refused(e),
    })?;
    Ok(Json(json!({ "ok": true, "name": name })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_value_is_taken_only_as_its_definition_says() {
        let int = json!({ "canSet": true, "valueType": "int", "MinValue": "0", "MaxValue": "999999" });
        assert!(value_ok("priority", &int, &json!(5)).is_ok());
        assert!(value_ok("priority", &int, &json!(-1)).is_err());
        assert!(value_ok("priority", &int, &json!("5")).is_err());
        // Bounds come in the language of the server.
        let rate = json!({ "canSet": true, "valueType": "double", "MinValue": "0,01", "MaxValue": "1000" });
        assert!(value_ok("Framerate", &rate, &json!(0.5)).is_ok() && value_ok("Framerate", &rate, &json!(0.001)).is_err());
        let choice = json!({ "canSet": true, "valueType": "enum", "options": [{ "value": "0" }, { "value": "1" }] });
        assert!(value_ok("expressionType", &choice, &json!("1")).is_ok() && value_ok("expressionType", &choice, &json!("7")).is_err());
        let days = json!({ "canSet": true, "valueType": "separator", "options": [{ "value": "Monday" }, { "value": "Sunday" }] });
        assert!(value_ok("daysOfWeek.Days", &days, &json!("Monday;Sunday")).is_ok() && value_ok("daysOfWeek.Days", &days, &json!("Monday;Funday")).is_err());
        let time = json!({ "canSet": true, "valueType": "time" });
        assert!(value_ok("t", &time, &json!("07:30:00")).is_ok() && value_ok("t", &time, &json!("7:30")).is_err() && value_ok("t", &time, &json!("25:00")).is_err());
        let devices = json!({ "canSet": true, "valueType": "pathList", "type": ["cameras", "cameraGroups"] });
        assert!(value_ok("DeviceIds", &devices, &json!([{ "type": "cameras", "id": "6c9d2cd8-35e4-44df-90e0-778a5b3e5375" }])).is_ok());
        assert!(value_ok("DeviceIds", &devices, &json!([{ "type": "outputs", "id": "6c9d2cd8-35e4-44df-90e0-778a5b3e5375" }])).is_err());
        assert!(value_ok("DeviceIds", &devices, &json!([{ "type": "cameras", "id": "../x" }])).is_err());
        assert!(value_ok("DeviceIds", &devices, &json!([{ "type": "cameras" }])).is_err());
        let all = json!({ "canSet": true, "valueType": "pathList", "type": ["cameras"], "allowAllItems": true });
        assert!(value_ok("sourceList", &all, &json!([{ "type": "cameras" }])).is_ok());
        let state = json!({ "canSet": true, "valueType": "string", "On": "On", "Off": "Off" });
        assert!(value_ok("State", &state, &json!("On")).is_ok() && value_ok("State", &state, &json!("Half")).is_err());
        assert!(value_ok("id", &json!({ "canSet": false, "valueType": "string" }), &json!("x")).is_err());
        assert!(value_ok("x", &json!({ "canSet": true, "valueType": "dateTime" }), &json!("2026-01-01")).is_err());
    }

    #[test]
    fn a_key_its_definitions_do_not_make_settable_is_refused() {
        let defs = json!({ "name": { "canSet": true, "valueType": "string" }, "lastModified": { "canSet": false, "valueType": "dateTime" } });
        assert!(checked(json!({ "name": "Gate" }).as_object().unwrap(), &defs).is_ok());
        assert_eq!(checked(json!({ "fooBar": 1 }).as_object().unwrap(), &defs).unwrap_err(), "fooBar cannot be changed here.");
        assert!(checked(json!({ "lastModified": "x" }).as_object().unwrap(), &defs).is_err());
        assert_eq!(checked(json!({ "name": "  " }).as_object().unwrap(), &defs).unwrap_err(), "A name is needed.");
    }

    #[test]
    fn a_choice_milestone_names_by_an_identifier_is_written_in_words() {
        assert_eq!(choice_words("EventTriggered"), "Event triggered");
        assert_eq!(choice_words("TimeProfile"), "Time profile");
        assert_eq!(choice_words("EarlyFireDetection"), "Early fire detection");
        assert_eq!(choice_words("HTTPRequestSent"), "HTTP request sent");
        for words in ["Always", "Smart Map", "Regular expression", "Devices - Predefined events", "H.264", "ICX"] {
            assert_eq!(choice_words(words), words);
        }
        let def = json!({ "options": [{ "value": "2", "displayName": "EventTriggered" }, { "value": "0", "displayName": "Always" }] });
        assert_eq!((chosen(&def, &json!("2")), chosen(&def, &json!("0")), chosen(&def, &json!("9"))), ("\"Event triggered\"".to_string(), "\"Always\"".to_string(), "\"9\"".to_string()));
    }
}

//! The archives of a recording storage: where recordings go when the storage, or the archive before,
//! no longer keeps them. Read and changed with the login of who is signed in. Measured on 2026 R2:
//! - The archives of a storage are a chain by their retention time: each keeps recordings longer than
//!   what stands before it. Milestone refuses another order, and deletes only the last one.
//! - The schedule is the object `archiveSchedule` (the OpenAPI calls it `archiveSchedules`, which is
//!   ignored without a word). A POST ignores it under either name and stores "every day at 00:00", so
//!   it is set with a PATCH right after and read back.
//!
//! Only the two daily forms of a schedule are written: what the numbers of the weekly and monthly ones
//! mean is neither documented nor measured. Such a schedule of Management Client is kept as it is.

use std::time::Duration;

use axum::extract::{Path, State};
use axum::http::{Method, StatusCode};
use axum::{Extension, Json};
use serde::Deserialize;
use serde_json::{json, Map, Value};

use super::devadmin::{follow, guid, lost};
use super::servers::{amount, get, megabytes, minutes, one, rows, shrinks, storage_path, text};
use super::{storagetasks, bad, conflict, done, fail, gone, item_changes, name_of, not_found, note, said, shown, ApiError, App, Me, Who, ARCHIVE, NAME_AT_MOST, R, STORAGE};
use crate::milestone::{Milestone, MsError};

const DAY: u64 = 86_400;

/// When recordings are moved into an archive: once a day, or every so many hours within a part of
/// the day. Times are seconds of the day, as Milestone keeps them.
#[derive(Deserialize, Clone, Copy, PartialEq, Debug)]
#[serde(untagged, deny_unknown_fields)]
enum Schedule {
    Once { at: u64 },
    Hours { every: u64, from: u64, to: u64 },
}

impl Schedule {
    /// As Milestone keeps it: all eight values, none left to what was there before.
    fn whole(self) -> Result<Value, String> {
        let (kind, hours, from, to) = match self {
            Schedule::Once { at } => ("Once", 0, at, DAY - 1),
            Schedule::Hours { every, from, to } => ("Hour", every, from, to),
        };
        if from >= DAY || to >= DAY {
            return Err("The times of the schedule must be times of a day.".into());
        }
        if kind == "Hour" && !(1..=23).contains(&hours) {
            return Err("The hours between two runs must be a whole number between 1 and 23.".into());
        }
        if to < from {
            return Err("The schedule cannot end before it begins.".into());
        }
        Ok(json!({ "frequencyType": "Daily", "frequencyInterval": 1, "frequencyRecurrenceFactor": 1, "frequencyRelativeInterval": "First",
            "frequencySubDayType": kind, "frequencySubDayInterval": hours, "activeStartTimeOfDay": from, "activeEndTimeOfDay": to }))
    }

    /// Nothing for a schedule this service does not write.
    fn read(v: &Value) -> Option<Schedule> {
        let number = |key: &str| amount(&v[key]).map(|n| n as u64);
        if v["frequencyType"] != "Daily" || number("frequencyInterval") != Some(1) {
            return None;
        }
        let (from, to) = (number("activeStartTimeOfDay")?, number("activeEndTimeOfDay")?);
        match v["frequencySubDayType"].as_str()? {
            "Once" => Some(Schedule::Once { at: from }),
            "Hour" => number("frequencySubDayInterval").filter(|n| *n > 0).map(|every| Schedule::Hours { every, from, to }),
            _ => None,
        }
    }
}

/// A schedule in words, for Activity.
fn when(v: &Value) -> String {
    let clock = |s: u64| format!("{:02}:{:02}", s / 3600, s % 3600 / 60);
    match Schedule::read(v) {
        Some(Schedule::Once { at }) => format!("every day at {}", clock(at)),
        Some(Schedule::Hours { every, from, to }) => format!("every {} from {} to {}", if every == 1 { "hour".to_string() } else { format!("{every} hours") }, clock(from), clock(to)),
        None => "a schedule of Management Client".into(),
    }
}

/// An archive as the page shows it. `schedule` is null when it is none of the two forms written here.
pub(super) fn view(a: &Value, info: &Value) -> Value {
    let schedule = match Schedule::read(&a["archiveSchedule"]) {
        Some(Schedule::Once { at }) => json!({ "at": at }),
        Some(Schedule::Hours { every, from, to }) => json!({ "every": every, "from": from, "to": to }),
        None => Value::Null,
    };
    json!({ "id": a["id"], "name": a["name"], "description": a["description"], "diskPath": a["diskPath"], "maxSize": a["maxSize"], "retainMinutes": a["retainMinutes"],
        "frames": if a["framerateReductionEnabled"] == true { a["targetFramerate"].clone() } else { Value::Null }, "schedule": schedule,
        "info": if info.is_null() { Value::Null } else { json!({ "usedSpace": info["usedSpace"], "lockedUsedSpace": info["lockedUsedSpace"], "isAvailable": info["isAvailable"] }) } })
}

/// The archives of the storage `id` in their order, each with how full it is (null: not known).
pub(super) async fn of_storage(client: &Milestone, id: &str) -> Result<Vec<Value>, MsError> {
    let mut list = rows(&get(client, format!("storages/{id}/archiveStorages")).await?).to_vec();
    in_order(&mut list);
    let infos = futures::future::join_all(list.iter().map(|a| get(client, format!("archiveStorageInformation/{}", text(a, "id"))))).await;
    Ok(list.iter().zip(infos).map(|(a, info)| view(a, &info.map(one).unwrap_or(Value::Null))).collect())
}

fn in_order(list: &mut [Value]) {
    list.sort_by(|a, b| amount(&a["retainMinutes"]).unwrap_or(0.0).total_cmp(&amount(&b["retainMinutes"]).unwrap_or(0.0)));
}

/// Whether an archive that keeps recordings for `keep` minutes fits into the chain: `before` is what
/// its recordings come from, `after` the next archive. Milestone refuses the rest too, without names.
fn fits(keep: f64, before: &Value, after: Option<&Value>) -> Result<(), String> {
    let told = |v: &Value, word: &str| format!("The retention time must be {word} than that of “{}” ({}).", text(v, "name"), minutes(amount(&v["retainMinutes"]).unwrap_or(0.0) as u64));
    if amount(&before["retainMinutes"]).is_some_and(|b| keep <= b) {
        return Err(told(before, "longer"));
    }
    match after {
        Some(a) if amount(&a["retainMinutes"]).is_some_and(|a| keep >= a) => Err(told(a, "shorter")),
        _ => Ok(()),
    }
}

/// What the page may change, as Milestone's properties, checked. `frames` is the number of pictures a
/// second that are kept, null for all of them.
fn changes(asked: &Value) -> Result<Map<String, Value>, String> {
    let (mut flat, mut schedule) = (Map::new(), None);
    for (key, value) in asked.as_object().ok_or("The changes must be an object")? {
        match key.as_str() {
            "name" | "description" | "maxSize" | "retainMinutes" => {
                flat.insert(key.clone(), value.clone());
            }
            "frames" => {
                flat.insert("framerateReductionEnabled".into(), json!(!value.is_null()));
                if !value.is_null() {
                    flat.insert("targetFramerate".into(), value.clone());
                }
            }
            "schedule" => schedule = Some(serde_json::from_value::<Schedule>(value.clone()).map_err(|_| "The schedule is a time of the day, or a number of hours with a first and a last time.")?.whole()?),
            _ => return Err(format!("{key} cannot be changed here")),
        }
    }
    let mut out = item_changes(&ARCHIVE, &Value::Object(flat))?;
    if let Some(schedule) = schedule {
        out.insert("archiveSchedule".into(), schedule);
    }
    Ok(out)
}

/// Whether Milestone has a value as it was sent: 5 and 5.0 are the same, and what it adds to an object does not count.
fn kept_as(sent: &Value, now: &Value) -> bool {
    match sent {
        Value::Object(o) => o.iter().all(|(k, v)| kept_as(v, &now[k])),
        Value::Number(_) => amount(sent).zip(amount(now)).is_some_and(|(a, b)| (a - b).abs() < 1e-9),
        _ => sent == now,
    }
}

/// How an archive property is called in a sentence.
fn word(key: &str) -> &'static str {
    match key {
        "name" => "name",
        "description" => "description",
        "maxSize" => "largest size",
        "retainMinutes" => "retention time",
        "archiveSchedule" => "schedule",
        _ => "frame rate",
    }
}

/// Changes an archive and reads it again: Milestone ignores without a word what it does not know.
async fn write(client: &Milestone, id: &str, sent: &Map<String, Value>) -> Result<(), ApiError> {
    client.update_item(ARCHIVE.resource, id, Value::Object(sent.clone())).await.map_err(lost(ARCHIVE.this))?;
    let now = client.item(ARCHIVE.resource, id).await.map_err(|e| fail(StatusCode::BAD_GATEWAY, format!("Milestone took the change, but the archive could not be read again to check it: {}", said(&e))))?;
    let mut other: Vec<&str> = sent.iter().filter(|(k, v)| !kept_as(v, &now[k.as_str()])).map(|(k, _)| word(k)).collect();
    other.dedup();
    if other.is_empty() { Ok(()) } else { Err(fail(StatusCode::BAD_GATEWAY, format!("Milestone took the change but did not keep it: the {} is not what was sent.", other.join(" and the ")))) }
}

/// What reducing the frame rate costs; nothing when no more pictures are left out than now.
fn fewer_pictures(now: &Value, sent: &Map<String, Value>) -> Option<String> {
    let value = |key: &str| sent.get(key).unwrap_or(&now[key]).clone();
    if value("framerateReductionEnabled") != true {
        return None;
    }
    let new = value("targetFramerate");
    let less = now["framerateReductionEnabled"] != true || amount(&new).zip(amount(&now["targetFramerate"])).is_none_or(|(new, old)| new < old);
    less.then(|| format!("Recordings moved into the archive from then on keep {} pictures a second. The pictures left out cannot be brought back.", amount(&new).unwrap_or(0.0)))
}

/// 409 with the consequence: the page asks, and sends the same again with `"confirm": true`.
pub(super) fn ask_first(what: String) -> ApiError {
    ApiError(StatusCode::CONFLICT, json!({ "error": what, "needsConfirm": true }))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NewArchive {
    name: String,
    disk_path: String,
    /// In megabytes.
    max_size: Value,
    retain_minutes: Value,
    #[serde(default)]
    frames: Value,
    schedule: Value,
    #[serde(default)]
    confirm: bool,
}

/// `POST /api/storages/{id}/archives`: a new archive at its place in the chain. When its schedule does
/// not take, the archive stands all the same: `made` says so.
pub async fn add(State(app): State<App>, Extension(me): Extension<Me>, Extension(Who(who)): Extension<Who>, Path(id): Path<String>, Json(req): Json<NewArchive>) -> R {
    let id = guid(&id, STORAGE.this)?;
    let name = name_of(Some(&req.name), "An archive", NAME_AT_MOST)?;
    let path = storage_path(&req.disk_path).map_err(bad)?;
    let mut body = changes(&json!({ "name": name, "description": "", "maxSize": req.max_size, "retainMinutes": req.retain_minutes, "frames": req.frames, "schedule": req.schedule })).map_err(bad)?;
    let client = &*me.client;
    let (storage, siblings) = tokio::join!(client.item(STORAGE.resource, &id), get(client, format!("storages/{id}/archiveStorages")));
    let (storage, siblings) = (storage.map_err(gone(STORAGE.this))?, siblings.map_err(gone(STORAGE.this))?);
    let _changing = storagetasks::changing(&app, client, &text(&storage, "id"))?;
    let keep = amount(&body["retainMinutes"]).unwrap_or(0.0);
    fits(keep, &storage, None).map_err(bad)?;
    if let Some(same) = rows(&siblings).iter().find(|a| amount(&a["retainMinutes"]) == Some(keep)) {
        return Err(bad(format!("“{}” keeps recordings for {} already. Two archives of a storage cannot have the same retention time.", text(same, "name"), minutes(keep as u64))));
    }
    if let Some(what) = fewer_pictures(&Value::Null, &body).filter(|_| !req.confirm) {
        return Err(ask_first(what));
    }
    let frames = body.get("targetFramerate").and_then(amount).map(|f| format!(", {f} pictures a second")).unwrap_or_default();
    let schedule = body.remove("archiveSchedule").unwrap_or(Value::Null);
    body.insert("diskPath".into(), json!(path));
    let detail = format!("{} / {name} at {path}, up to {}, keeps {}, {}{frames}", text(&storage, "name"), megabytes(amount(&body["maxSize"]).unwrap_or(0.0) as u64), minutes(keep as u64), when(&schedule));
    let made = match client.call(Method::POST, &format!("storages/{id}/archiveStorages"), Some(Value::Object(body))).await {
        Ok(started) => follow(&app.store, client, app.conn.client().as_deref(), &started, Duration::from_secs(60), "Adding the archive", (&who, &name)).await,
        Err(e) => Err(lost(STORAGE.this)(e)),
    };
    let made = made.and_then(|m| {
        let new = m["id"].as_str().or(m["path"]["id"].as_str().filter(|_| m["path"]["type"] == ARCHIVE.resource)).unwrap_or("");
        guid(new, "The archive").map_err(|_| fail(StatusCode::BAD_GATEWAY, "Milestone added the archive without saying its id, so its schedule was not set."))
    });
    let result = match made {
        Ok(new) => write(client, &new, &Map::from_iter([("archiveSchedule".to_string(), schedule)])).await.map(|()| new.clone()).map_err(|e| {
            let why = e.1["error"].as_str().unwrap_or("").to_string();
            ApiError(StatusCode::BAD_GATEWAY, json!({ "error": format!("The archive “{name}” exists now, but its schedule was not set: {why}"), "made": { "id": new, "name": name } }))
        }),
        Err(e) => Err(e),
    };
    // Whatever came of it: an archive may be there.
    app.conn.invalidate();
    note(&app, &who, "Archive added", &detail, &result);
    Ok(Json(json!({ "ok": true, "id": result? })))
}

/// The archive `id` with its storage and all archives of that in their order.
async fn chain(client: &Milestone, id: &str) -> Result<(Value, Value, Vec<Value>), ApiError> {
    let archive = client.item(ARCHIVE.resource, id).await.map_err(gone(ARCHIVE.this))?;
    let parent = guid(archive["relations"]["parent"]["id"].as_str().unwrap_or(""), STORAGE.this).map_err(|_| fail(StatusCode::BAD_GATEWAY, "Milestone did not say which storage this archive belongs to."))?;
    let (storage, siblings) = tokio::join!(client.item(STORAGE.resource, &parent), get(client, format!("storages/{parent}/archiveStorages")));
    let mut list = rows(&siblings.map_err(gone(ARCHIVE.this))?).to_vec();
    in_order(&mut list);
    Ok((archive, storage.map_err(gone(STORAGE.this))?, list))
}

/// Where the archive `id` stands in its chain: what is before it (the storage, or an archive) and what is after it.
fn neighbours<'a>(id: &str, storage: &'a Value, list: &'a [Value]) -> Result<(&'a Value, Option<&'a Value>), ApiError> {
    let at = list.iter().position(|a| text(a, "id").eq_ignore_ascii_case(id)).ok_or_else(|| not_found(ARCHIVE.this))?;
    Ok((if at == 0 { storage } else { &list[at - 1] }, list.get(at + 1)))
}

/// `PUT /api/archives/{id}`: name, description, largest size (MB), retention (minutes), `frames` and
/// `schedule`. What costs recordings is refused with `needsConfirm` and taken with `"confirm": true`.
pub async fn update(State(app): State<App>, Extension(me): Extension<Me>, Extension(Who(who)): Extension<Who>, Path(id): Path<String>, Json(mut asked): Json<Value>) -> R {
    let id = guid(&id, ARCHIVE.this)?;
    let confirmed = asked.as_object_mut().and_then(|o| o.remove("confirm")) == Some(json!(true));
    let mut sent = changes(&asked).map_err(bad)?;
    let client = &*me.client;
    let (now, storage, list) = chain(client, &id).await?;
    let _changing = storagetasks::changing(&app, client, &text(&storage, "id"))?;
    sent.retain(|k, v| !kept_as(v, &now[k.as_str()]));
    if sent.is_empty() {
        return done();
    }
    if let Some(keep) = sent.get("retainMinutes").and_then(amount) {
        let (before, after) = neighbours(&id, &storage, &list)?;
        fits(keep, before, after).map_err(bad)?;
    }
    let costs: Vec<String> = [shrinks(&now, &Value::Object(sent.clone())), fewer_pictures(&now, &sent)].into_iter().flatten().collect();
    if !costs.is_empty() && !confirmed {
        return Err(ask_first(costs.join(" ")));
    }
    let what: Vec<String> = sent.iter().map(|(k, v)| if k == "archiveSchedule" { format!("schedule: {} -> {}", when(&now[k]), when(v)) } else { format!("{k}: {} -> {}", shown(&now[k]), shown(v)) }).collect();
    let result = write(client, &id, &sent).await;
    app.conn.invalidate();
    note(&app, &who, ARCHIVE.audit, &format!("{} / {}: {}", text(&storage, "name"), text(&now, "name"), what.join(", ")), &result);
    result?;
    done()
}

/// What deleting the last archive costs. `before` is where its recordings came from.
fn costs_to_delete(info: &Value, before: &Value) -> String {
    let holds = match (info["anyTablesWithData"].as_str(), amount(&info["usedSpace"])) {
        (Some("DoesNotContainData"), _) => "The archive holds no recordings.".to_string(),
        (Some("ContainsData"), Some(used)) if used >= 1.0 => format!("The archive holds {} of recordings. They cannot be brought back.", megabytes(used as u64)),
        (Some("ContainsData"), _) => "The archive holds recordings. They cannot be brought back.".into(),
        _ => "Milestone does not say whether the archive holds recordings. They could not be brought back.".into(),
    };
    format!("{holds} From then on recordings are deleted when “{}” no longer keeps them.", text(before, "name"))
}

/// Whether the body of a DELETE says `{"confirm": true}`. No body, or anything else, is no yes.
pub(super) fn sure(body: &[u8]) -> bool {
    serde_json::from_slice::<Value>(body).is_ok_and(|v| v["confirm"] == true)
}

/// `DELETE /api/archives/{id}`: the last archive of its storage, after `"confirm": true`.
pub async fn remove(State(app): State<App>, Extension(me): Extension<Me>, Extension(Who(who)): Extension<Who>, Path(id): Path<String>, body: axum::body::Bytes) -> R {
    let id = guid(&id, ARCHIVE.this)?;
    let client = &*me.client;
    let (now, storage, list) = chain(client, &id).await?;
    let _changing = storagetasks::changing(&app, client, &text(&storage, "id"))?;
    let (before, after) = neighbours(&id, &storage, &list)?;
    if after.is_some() {
        return Err(conflict(format!("Only the last archive of a storage can be deleted. Delete “{}” first.", list.last().map(|a| text(a, "name")).unwrap_or_default())));
    }
    if !sure(&body) {
        let info = get(client, format!("archiveStorageInformation/{id}")).await.map(one).unwrap_or(Value::Null);
        return Err(ask_first(costs_to_delete(&info, before)));
    }
    let result = match client.call(Method::DELETE, &format!("storages/{}/archiveStorages/{id}", text(&storage, "id")), None).await {
        Ok(started) => follow(&app.store, client, app.conn.client().as_deref(), &started, Duration::from_secs(60), "Deleting the archive", (&who, &text(&now, "name"))).await.map(|_| ()),
        Err(e) => Err(lost(ARCHIVE.this)(e)),
    };
    app.conn.invalidate();
    note(&app, &who, "Archive deleted", &format!("{} / {} at {}", text(&storage, "name"), text(&now, "name"), text(&now, "diskPath")), &result);
    result?;
    done()
}

/// The question before a storage with archives is removed, and what Activity says of them: they go with it
/// (measured on 2026 R2, without a word from Milestone). Nothing when it has none; archives that cannot be
/// read are asked about too.
pub(super) async fn go_along(client: &Milestone, storage: &Value) -> Option<(String, String)> {
    let name = text(storage, "name");
    match get(client, format!("storages/{}/archiveStorages", text(storage, "id"))).await {
        Ok(list) if rows(&list).is_empty() => None,
        Ok(list) => {
            let names = rows(&list).iter().map(|a| format!("“{}”", text(a, "name"))).collect::<Vec<_>>().join(", ");
            Some((format!("The archives of “{name}” are deleted with it: {names}. The recordings in all of them cannot be brought back."), format!("; with its archives {names}")))
        }
        Err(_) => Some((format!("It could not be read whether “{name}” has archives. They would be deleted with it, and the recordings in all of them cannot be brought back."), "; whether it had archives could not be read".into())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_schedule_is_one_of_two_forms_and_comes_back_as_it_was_written() {
        for asked in [json!({ "at": 3600 }), json!({ "every": 4, "from": 0, "to": 86399 })] {
            let whole = changes(&json!({ "schedule": asked })).unwrap()["archiveSchedule"].clone();
            assert_eq!(whole.as_object().unwrap().len(), 8, "every value is sent");
            assert_eq!(view(&json!({ "archiveSchedule": whole }), &Value::Null)["schedule"], asked);
        }
        for wrong in [json!({ "at": 86400 }), json!({ "at": -1 }), json!({ "at": 0, "every": 4 }), json!({ "every": 0, "from": 0, "to": 1 }), json!({ "every": 24, "from": 0, "to": 1 }), json!({ "every": 4, "from": 2, "to": 1 }), json!({ "every": 4 }), json!({ "frequencyType": "Weekly" }), json!("daily"), Value::Null] {
            assert!(changes(&json!({ "schedule": wrong })).is_err(), "{wrong}");
        }
    }

    #[test]
    fn a_schedule_of_management_client_this_service_does_not_write_is_shown_as_unknown_never_as_another() {
        let daily = Schedule::Once { at: 0 }.whole().unwrap();
        for (key, value) in [("frequencyType", json!("Weekly")), ("frequencyType", json!("MonthlyRelative")), ("frequencyInterval", json!(3)), ("frequencySubDayType", json!("Unknown"))] {
            let mut other = daily.clone();
            other[key] = value;
            assert_eq!((view(&json!({ "archiveSchedule": other }), &Value::Null)["schedule"].clone(), when(&other).as_str()), (Value::Null, "a schedule of Management Client"), "{key}");
        }
        assert_eq!(when(&Value::Null), "a schedule of Management Client");
    }

    #[test]
    fn an_archive_says_how_much_of_it_is_under_evidence_lock() {
        let info = json!({ "usedSpace": 2048, "lockedUsedSpace": 512, "isAvailable": true });
        assert_eq!(view(&json!({}), &info)["info"], info);
    }

    #[test]
    fn only_more_pictures_than_now_are_no_loss() {
        let now = json!({ "framerateReductionEnabled": true, "targetFramerate": 5 });
        let asks = |now: &Value, frames: Value| fewer_pictures(now, &changes(&json!({ "frames": frames })).unwrap()).is_some();
        assert_eq!((asks(&now, json!(4)), asks(&now, json!(5)), asks(&now, json!(8)), asks(&now, Value::Null)), (true, false, false, false));
        assert!(asks(&json!({ "framerateReductionEnabled": false, "targetFramerate": 5 }), json!(8)), "it was not reduced at all");
        assert!(asks(&json!({ "framerateReductionEnabled": true }), json!(8)), "what it is now is not known");
        assert!(fewer_pictures(&now, &changes(&json!({ "name": "x" })).unwrap()).is_none());
        for wrong in [json!(0), json!(101), json!("5")] {
            assert!(changes(&json!({ "frames": wrong })).is_err(), "{wrong}");
        }
    }

    #[test]
    fn deleting_an_archive_says_what_it_holds_and_never_that_it_is_empty_on_a_guess() {
        let before = json!({ "name": "Main" });
        assert!(costs_to_delete(&json!({ "anyTablesWithData": "DoesNotContainData", "usedSpace": 0 }), &before).starts_with("The archive holds no recordings. From then on"));
        for info in [Value::Null, json!({ "anyTablesWithData": "Unknown", "usedSpace": -1 })] {
            assert!(costs_to_delete(&info, &before).starts_with("Milestone does not say whether"), "{info}");
        }
    }
}

//! Evidence locks of cameras (6.13): read for the timelines of the Archive, set, changed and lifted there.
//! Milestone keeps them on the management server as "marked data" of type 2 and offers them through
//! its `ServerCommandService` only (`MarkedDataSearch`, `MarkedDataGetNewReference`,
//! `MarkedDataCreate`, `MarkedDataUpdate`, `MarkedDataGet`, `MarkedDataDelete`; documented to be used for evidence
//! locks), so every call goes out with the user's own token of `Login`: Milestone applies the user's
//! rights and the evidence lock profile of their role, and the service checks the three rights of
//! each camera (Read, Create and extend, Delete and reduce evidence locks) before it asks.

use std::collections::HashMap;

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::{Extension, Json};
use chrono::{DateTime, Utc};
use roxmltree::Node;
use serde::Deserialize;
use serde_json::{json, Value};

use super::viewing::{camera_id, cameras_asked, may};
use super::{bad, fail, not_found, not_too_often, note, ApiError, App, Me, Who, R};
use crate::milestone::{MsError, Visible};
use crate::recorders::{child, first, parse, server_command, text, xml_escape};

const READS_A_MINUTE: u32 = 120;
/// Readings of every lock of the cameras played (`all`), by one user in a minute: the page asks when the cameras change.
const ALL_READS_A_MINUTE: u32 = 20;
const CHANGES_A_MINUTE: u32 = 30;
/// At most this many evidence locks are read for one timeline.
const READ_AT_MOST: u32 = 500;
/// Pages of `READ_AT_MOST` read at most for one timeline: the newest 5000 locks of its cameras.
const PAGES_AT_MOST: u32 = 10;
/// The longest a timeline asks about, and the longest an evidence lock set here spans.
const RANGE_AT_MOST_MS: i64 = 400 * 86_400_000;
const SPAN_AT_MOST_MS: i64 = 31 * 86_400_000;
/// At most this many cameras in one evidence lock, as in an export.
const CAMERAS_AT_MOST: usize = 16;
const HEADER_AT_MOST: usize = 100;
const DESCRIPTION_AT_MOST: usize = 2000;
/// A moment before this (2000-01-01) is no moment of a recording.
const EARLIEST_MS: i64 = 946_684_800_000;
/// Milestone's "never expires" (`DateTime.MaxValue`, as its own sample sends it).
const NEVER: &str = "9999-12-31T23:59:59.9999999Z";
/// Marked data of this type is an evidence lock (Milestone's sample: "2 is used for evidence locks").
const EVIDENCE_LOCK: u8 = 2;
const ARRAYS: &str = "http://schemas.microsoft.com/2003/10/Serialization/Arrays";
const NO_ADD: &str = "You may not lock evidence of this camera.";
const NO_DELETE: &str = "You may not lift the evidence locks of this camera.";
/// What `outcome` says when Milestone's status is `Unauthorized`.
const NOT_ALLOWED: &str = "you may not do this";
const NO_SHORTEN: &str = "Milestone does not allow you to shorten this evidence lock.";

/// One evidence lock as the page gets it; times in milliseconds, `until` null when it never ends.
#[derive(Debug, PartialEq)]
struct Lock {
    id: String,
    cameras: Vec<String>,
    header: String,
    description: String,
    reference: String,
    begin: i64,
    end: i64,
    created: Option<i64>,
    until: Option<i64>,
    user: String,
}

impl Lock {
    fn json(&self) -> Value {
        json!({ "id": self.id, "cameras": self.cameras, "header": self.header, "description": self.description, "reference": self.reference,
            "begin": self.begin, "end": self.end, "created": self.created, "until": self.until, "user": self.user })
    }
}

/// What may be sent to set one; any other key is refused. `until`: when the lock ends, null for never.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Asked {
    cameras: Vec<String>,
    header: String,
    #[serde(default)]
    description: String,
    begin: i64,
    end: i64,
    #[serde(default)]
    until: Option<i64>,
}

/// What may be sent to change one: everything but its cameras, whole.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Change {
    header: String,
    #[serde(default)]
    description: String,
    begin: i64,
    end: i64,
    #[serde(default)]
    until: Option<i64>,
}

fn stamp(ms: i64) -> String {
    DateTime::<Utc>::from_timestamp_millis(ms).map(|t| t.format("%Y-%m-%dT%H:%M:%S%.3fZ").to_string()).unwrap_or_default()
}

fn millis(text: &str) -> Option<i64> {
    let text = text.trim();
    DateTime::parse_from_rfc3339(text).ok().map(|t| t.timestamp_millis()).or_else(|| text.parse::<chrono::NaiveDateTime>().ok().map(|t| t.and_utc().timestamp_millis()))
}

/// One `MarkedData` element; none without an id, a camera or its times.
fn lock_of(n: Node) -> Option<Lock> {
    let get = |key: &str| child(n, key).unwrap_or_default();
    let id = uuid::Uuid::parse_str(&get("Id")).ok()?.to_string();
    let cameras: Vec<String> = n
        .children()
        .find(|c| c.is_element() && c.tag_name().name() == "DeviceIds")
        .map(|d| d.children().filter(|g| g.is_element()).filter_map(|g| uuid::Uuid::parse_str(&text(g)).ok().map(|u| u.to_string())).collect())
        .unwrap_or_default();
    if cameras.is_empty() {
        return None;
    }
    let kept = n.children().find(|c| c.is_element() && c.tag_name().name() == "RetentionOption").and_then(|o| child(o, "RetentionOptionType")).unwrap_or_default();
    // A lock that never ends says so by its kind, or by an end in the year 9999.
    let until = millis(&get("RetentionExpire")).filter(|ms| kept != "Indefinite" && get("UseRetention") != "false" && *ms < 253_000_000_000_000);
    Some(Lock { id, cameras, header: get("Header"), description: get("Description"), reference: get("Reference"), begin: millis(&get("StartTime"))?, end: millis(&get("EndTime"))?, created: millis(&get("Created")).filter(|ms| *ms >= EARLIEST_MS), until, user: get("User") })
}

/// The evidence locks of a reply, in the order Milestone gave them.
fn locks_of(reply: &str) -> Vec<Lock> {
    let Some(doc) = parse(reply) else { return Vec::new() };
    doc.descendants().filter(|n| n.is_element() && matches!(n.tag_name().name(), "MarkedData" | "MarkedDataGetResult")).filter_map(lock_of).collect()
}

/// What a `MarkedDataResult` says: Ok, or the sentence of its status and of the cameras it failed for.
fn outcome(reply: &str) -> Result<(), String> {
    let doc = parse(reply).ok_or("Milestone's answer could not be read")?;
    let status = first(doc.root(), "Status").map(text).unwrap_or_default();
    if status == "Success" {
        return Ok(());
    }
    let devices: Vec<String> = doc.descendants().filter(|n| n.is_element() && n.tag_name().name() == "FaultDevice").filter_map(|n| child(n, "Message")).filter(|m| !m.is_empty()).collect();
    let why = match status.as_str() {
        "FeatureNotLicensed" => "the licence of this system has no evidence locks".to_string(),
        "Unauthorized" => NOT_ALLOWED.to_string(),
        "MarkedDataNotFound" => "the evidence lock is gone".to_string(),
        "RecorderNotFound" => "the recording server of a camera was not found".to_string(),
        "ManagementServerUnavailable" => "the management server is not available".to_string(),
        "PartlySuccess" => "it was done for some cameras only".to_string(),
        "" => "it did not say what came of it".to_string(),
        other => format!("it answered {other}"),
    };
    Err(if devices.is_empty() { why } else { format!("{why} ({})", devices.join("; ")) })
}

/// The answer to a change Milestone did not make: 403 when it says the user may not, else 502.
fn not_done(what: &str, why: String) -> ApiError {
    let status = if why.starts_with(NOT_ALLOWED) { StatusCode::FORBIDDEN } else { StatusCode::BAD_GATEWAY };
    fail(status, format!("Milestone did not {what}: {why}."))
}

/// Whether the user has this right on the camera: an administrator always.
fn right(seen: &Option<std::sync::Arc<Visible>>, camera: &str, of: fn(&Visible) -> &std::collections::HashSet<String>) -> bool {
    may(seen, camera, |s| &s.cameras) && may(seen, camera, |s| &s.locks) && may(seen, camera, of)
}

/// The token of `Login` of this user, for the calls of this module.
async fn token(me: &Me) -> Result<String, ApiError> {
    me.vms_token(false).await.map_err(|said| super::refused(MsError::new(&said)))
}

fn guids(ids: &[String]) -> String {
    ids.iter().map(|id| format!("<guid xmlns=\"{ARRAYS}\">{}</guid>", xml_escape(id))).collect()
}

async fn camera_names(me: &Me, cameras: &[String]) -> String {
    let names = futures::future::join_all(cameras.iter().map(|c| async move { me.client.item("cameras", c).await.ok().and_then(|x| x["name"].as_str().map(str::to_string)).unwrap_or_else(|| c.clone()) })).await;
    names.join(", ")
}

/// The words of how long a lock is kept, for Activity.
fn kept_words(until: Option<i64>) -> String {
    match until {
        None => "kept until it is lifted".to_string(),
        Some(ms) => format!("kept until {}", crate::models::moment(ms)),
    }
}

/// The cameras, texts and times of an evidence lock, checked.
fn checked(asked: &Asked, now: i64) -> Result<(Vec<String>, String, String), ApiError> {
    if asked.cameras.is_empty() || asked.cameras.len() > CAMERAS_AT_MOST {
        return Err(bad(format!("An evidence lock holds 1 to {CAMERAS_AT_MOST} cameras")));
    }
    let mut cameras = Vec::new();
    for c in &asked.cameras {
        let id = camera_id(c)?;
        if !cameras.contains(&id) {
            cameras.push(id);
        }
    }
    let (header, description) = checked_words(&asked.header, &asked.description, asked.begin, asked.end, asked.until, now)?;
    Ok((cameras, header, description))
}

/// The texts and times of an evidence lock, checked: the header and description trimmed.
fn checked_words(header: &str, description: &str, begin: i64, end: i64, until: Option<i64>, now: i64) -> Result<(String, String), ApiError> {
    let header = header.trim();
    if header.is_empty() {
        return Err(bad("An evidence lock needs a header"));
    }
    if header.chars().count() > HEADER_AT_MOST || description.chars().count() > DESCRIPTION_AT_MOST {
        return Err(bad(format!("A header has at most {HEADER_AT_MOST} characters, a description {DESCRIPTION_AT_MOST}")));
    }
    if !(EARLIEST_MS..=now).contains(&begin) || !(EARLIEST_MS..=now + 86_400_000).contains(&end) || end <= begin || end - begin > SPAN_AT_MOST_MS {
        return Err(bad("An evidence lock must begin in the past and end after it begins, within 31 days"));
    }
    if until.is_some_and(|u| u <= now || u > now + 100 * 366 * 86_400_000) {
        return Err(bad("An evidence lock is kept until a day after today"));
    }
    Ok((header.to_string(), description.trim().to_string()))
}

/// `GET /api/locks?cameras=id,id&from=ms&to=ms`: the evidence locks of these cameras that touch the
/// range, at most 500, and what the user may do with those of each camera (`may: {<camera>: {add,
/// delete}}`). A camera whose locks the user may not see is left out of both; a lock is shown on the
/// rows of the cameras the user may see, with `edit`: whether the user may change it.
pub async fn list(State(app): State<App>, Extension(me): Extension<Me>, Query(q): Query<HashMap<String, String>>) -> R {
    let ids = cameras_asked(q.get("cameras").map_or("", String::as_str))?;
    let number = |key: &str| q.get(key).and_then(|v| v.parse::<i64>().ok());
    // `all`: every lock of these cameras, whenever it is (the button that lists them, 4.5); else those that touch a range.
    let (from, to) = if q.contains_key("all") {
        (i64::MIN, i64::MAX)
    } else {
        let (Some(from), Some(to)) = (number("from"), number("to")) else { return Err(bad("Evidence locks are read between two times")) };
        if to <= from || to - from > RANGE_AT_MOST_MS || from < EARLIEST_MS {
            return Err(bad("These are not the times of a timeline"));
        }
        (from, to)
    };
    // Every lock reads up to `PAGES_AT_MOST` pages at Milestone: a count of its own, lower than that of a timeline's part.
    if q.contains_key("all") {
        not_too_often(&me.user, "every evidence lock read", ALL_READS_A_MINUTE)?;
    } else {
        not_too_often(&me.user, "evidence locks read", READS_A_MINUTE)?;
    }
    let seen = me.sees(&app, false).await;
    let readable: Vec<String> = ids.into_iter().filter(|id| right(&seen, id, |s| &s.locks)).collect();
    let rights: serde_json::Map<String, Value> = readable.iter().map(|id| (id.clone(), json!({ "add": right(&seen, id, |s| &s.lock_add), "delete": right(&seen, id, |s| &s.lock_delete) }))).collect();
    if readable.is_empty() {
        return Ok(Json(json!({ "locks": [], "may": rights })));
    }
    // The locks of these cameras, newest first, page by page, until a page is not full or its last lock begins so long
    // before the range that no later one can reach into it (a lock made here spans 31 days at most; one longer, made
    // elsewhere and beginning before that, is not looked for). Those that do not touch the range are left out here.
    // The time filters of the search are left empty: what they compare was not measured.
    let min = "0001-01-01T00:00:00";
    let token = token(&me).await?;
    let mut all: Vec<Lock> = vec![];
    let mut cut = true;
    for page in 0..PAGES_AT_MOST {
        let inner = format!(
            "<deviceIds>{}</deviceIds><createdFromTime>{min}</createdFromTime><createdToTime>{min}</createdToTime><markedDataFromTime>{min}</markedDataFromTime><markedDataToTime>{min}</markedDataToTime><tagTimeFromTime>{min}</tagTimeFromTime><tagTimeToTime>{min}</tagTimeToTime><retentionExpireFrom>{min}</retentionExpireFrom><retentionExpireTo>{min}</retentionExpireTo><pageIndex>{page}</pageIndex><pageSize>{READ_AT_MOST}</pageSize><sortOrder>StartTime</sortOrder><sortAscending>false</sortAscending>",
            guids(&readable)
        );
        let reply = server_command(&me.client, "MarkedDataSearch", &token, &inner, true).await.map_err(super::refused)?;
        let read = locks_of(&reply);
        let full = read.len() >= READ_AT_MOST as usize;
        let behind = read.last().is_some_and(|l| l.begin < from.saturating_sub(SPAN_AT_MOST_MS));
        all.extend(read);
        if !full || behind {
            cut = false;
            break;
        }
    }
    let found: Vec<Value> = all
        .into_iter()
        .filter(|l| l.end >= from && l.begin <= to)
        .filter_map(|mut l| {
            // Asked before the cameras not shown are left out: a change needs the right on every camera of the lock.
            let edit = l.cameras.iter().all(|c| right(&seen, c, |s| &s.lock_add));
            l.cameras.retain(|c| readable.contains(c));
            (!l.cameras.is_empty()).then(|| {
                let mut shown = l.json();
                shown["edit"] = json!(edit);
                shown
            })
        })
        .collect();
    Ok(Json(json!({ "locks": found, "may": rights, "cut": cut })))
}

/// The parameters of `MarkedDataCreate` and `MarkedDataUpdate` after the token: Milestone's reference gives both the same.
fn marked_data(l: &Lock) -> String {
    let (expire, kind) = match l.until {
        None => (NEVER.to_string(), "Indefinite"),
        Some(ms) => (stamp(ms), "UserDefined"),
    };
    format!(
        "<markedDataId>{}</markedDataId><deviceIds>{}</deviceIds><timeStart>{}</timeStart><timeTag>{}</timeTag><timeEnd>{}</timeEnd><reference>{}</reference><header>{}</header><description>{}</description><markedDataType>{EVIDENCE_LOCK}</markedDataType><useRetention>true</useRetention><retentionExpire>{expire}</retentionExpire><retentionOption><RetentionOptionType>{kind}</RetentionOptionType><RetentionUnits>-1</RetentionUnits></retentionOption>",
        xml_escape(&l.id),
        guids(&l.cameras),
        stamp(l.begin),
        stamp(l.begin),
        stamp(l.end),
        xml_escape(&l.reference),
        xml_escape(&l.header),
        xml_escape(&l.description)
    )
}

/// `POST /api/locks`: a new evidence lock, `{cameras, header, description, begin, end, until}`.
pub async fn create(State(app): State<App>, Extension(me): Extension<Me>, Extension(Who(who)): Extension<Who>, Json(asked): Json<Asked>) -> R {
    let (cameras, header, description) = checked(&asked, Utc::now().timestamp_millis())?;
    // Counted before the rights are read afresh: a refused loop must cost Milestone nothing.
    not_too_often(&me.user, "evidence lock changes", CHANGES_A_MINUTE)?;
    let seen = me.sees(&app, true).await;
    if cameras.iter().any(|c| !right(&seen, c, |s| &s.lock_add)) {
        return Err(fail(StatusCode::FORBIDDEN, NO_ADD));
    }
    let names = camera_names(&me, &cameras).await;
    let made = async {
        let token = token(&me).await?;
        // Milestone numbers evidence locks; the number is asked for first, as its clients do.
        let numbered = server_command(&me.client, "MarkedDataGetNewReference", &token, &format!("<deviceId>{}</deviceId><live>false</live>", guids(&cameras)), false).await.map_err(super::refused)?;
        let reference = parse(&numbered).and_then(|d| first(d.root(), "Reference").map(text)).unwrap_or_default();
        let new = Lock { id: uuid::Uuid::new_v4().to_string(), cameras: cameras.clone(), header: header.clone(), description, reference, begin: asked.begin, end: asked.end, created: None, until: asked.until, user: String::new() };
        let inner = marked_data(&new);
        let reply = server_command(&me.client, "MarkedDataCreate", &token, &inner, false).await.map_err(super::refused)?;
        outcome(&reply).map_err(|why| not_done("lock the evidence", why))?;
        locks_of(&reply).into_iter().next().ok_or_else(|| super::refused(MsError::new("Milestone did not say which evidence lock it made")))
    }
    .await;
    note(&app, &who, "Evidence lock set", &format!("{names}: “{header}”, {} to {}; {}", crate::models::moment(asked.begin), crate::models::moment(asked.end), kept_words(asked.until)), &made);
    Ok(Json(json!({ "ok": true, "lock": made?.json() })))
}

/// The lock as it is, read with the user's own login, their token and what they may see; a lock none of whose cameras' locks
/// they may see is as one that is gone.
async fn current(app: &App, me: &Me, id: &str) -> Result<(String, Lock, Option<std::sync::Arc<Visible>>), ApiError> {
    let token = token(me).await?;
    let reply = server_command(&me.client, "MarkedDataGet", &token, &format!("<markedDataId>{id}</markedDataId>"), true).await.map_err(super::refused)?;
    let old = locks_of(&reply).into_iter().next().ok_or_else(|| not_found("This evidence lock"))?;
    let seen = me.sees(app, true).await;
    if !old.cameras.iter().any(|c| right(&seen, c, |s| &s.locks)) {
        return Err(not_found("This evidence lock"));
    }
    Ok((token, old, seen))
}

fn lock_id(id: &str) -> Result<String, ApiError> {
    Ok(uuid::Uuid::parse_str(id.trim()).map_err(|_| bad("This is not the id of an evidence lock"))?.to_string())
}

/// `PUT /api/locks/{id}`: header, description, times and how long it is kept, `{header, description, begin, end, until}`; the
/// cameras and the number stay. It needs the right to lock evidence on every camera of the lock. Whether the change may
/// shorten it is Milestone's to say.
pub async fn change(State(app): State<App>, Extension(me): Extension<Me>, Extension(Who(who)): Extension<Who>, Path(id): Path<String>, Json(asked): Json<Change>) -> R {
    let id = lock_id(&id)?;
    let (header, description) = checked_words(&asked.header, &asked.description, asked.begin, asked.end, asked.until, Utc::now().timestamp_millis())?;
    not_too_often(&me.user, "evidence lock changes", CHANGES_A_MINUTE)?;
    let (token, old, seen) = current(&app, &me, &id).await?;
    if old.cameras.iter().any(|c| !right(&seen, c, |s| &s.lock_add)) {
        return Err(fail(StatusCode::FORBIDDEN, NO_ADD));
    }
    let quoted = |words: &str| super::shown(&json!(words));
    let mut words = Vec::new();
    if old.header != header {
        words.push(format!("header: {} -> {}", quoted(&old.header), quoted(&header)));
    }
    if old.description != description {
        words.push(format!("description: {} -> {}", quoted(&old.description), quoted(&description)));
    }
    if (old.begin, old.end) != (asked.begin, asked.end) {
        words.push(format!("time: {} to {} -> {} to {}", crate::models::moment(old.begin), crate::models::moment(old.end), crate::models::moment(asked.begin), crate::models::moment(asked.end)));
    }
    if old.until != asked.until {
        words.push(format!("retention: {} -> {}", quoted(&kept_words(old.until)), quoted(&kept_words(asked.until))));
    }
    if words.is_empty() {
        return Ok(Json(json!({ "ok": true })));
    }
    let names = camera_names(&me, &old.cameras).await;
    let was = old.header.clone();
    // An earlier end, a later begin or kept shorter: what takes the right to delete and reduce.
    let shortens = asked.end < old.end || asked.begin > old.begin || asked.until.is_some_and(|new| old.until.is_none_or(|had| new < had));
    // The lock goes out whole, what was not changed as it was read. [D] Never run against a Milestone system.
    let new = Lock { header, description, begin: asked.begin, end: asked.end, until: asked.until, ..old };
    let changed = async {
        let inner = marked_data(&new);
        let reply = server_command(&me.client, "MarkedDataUpdate", &token, &inner, false).await.map_err(super::refused)?;
        outcome(&reply).map_err(|why| if shortens && why.starts_with(NOT_ALLOWED) { fail(StatusCode::FORBIDDEN, NO_SHORTEN) } else { not_done("change the evidence lock", why) })
    }
    .await;
    note(&app, &who, "Evidence lock changed", &format!("{names}: “{was}”; {}", words.join(", ")), &changed);
    changed?;
    Ok(Json(json!({ "ok": true })))
}

/// `DELETE /api/locks/{id}`: the lock is lifted; it needs the right on every camera it holds.
pub async fn remove(State(app): State<App>, Extension(me): Extension<Me>, Extension(Who(who)): Extension<Who>, Path(id): Path<String>) -> R {
    let id = lock_id(&id)?;
    not_too_often(&me.user, "evidence lock changes", CHANGES_A_MINUTE)?;
    let (token, old, seen) = current(&app, &me, &id).await?;
    if old.cameras.iter().any(|c| !right(&seen, c, |s| &s.lock_delete)) {
        return Err(fail(StatusCode::FORBIDDEN, NO_DELETE));
    }
    let names = camera_names(&me, &old.cameras).await;
    let lifted = async {
        let reply = server_command(&me.client, "MarkedDataDelete", &token, &format!("<markedDataIds>{}</markedDataIds>", guids(std::slice::from_ref(&old.id))), false).await.map_err(super::refused)?;
        outcome(&reply).map_err(|why| not_done("lift the evidence lock", why))
    }
    .await;
    note(&app, &who, "Evidence lock lifted", &format!("{names}: “{}”, {} to {}", old.header, crate::models::moment(old.begin), crate::models::moment(old.end)), &lifted);
    lifted?;
    Ok(Json(json!({ "ok": true })))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The shape of `MarkedData` as the description of the service names it, with ids and texts invented.
    const FOUND: &str = "<s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\"><s:Body><MarkedDataSearchResponse xmlns=\"http://videoos.net/2/XProtectCSServerCommand\"><MarkedDataSearchResult xmlns:i=\"http://www.w3.org/2001/XMLSchema-instance\"><MarkedData><Created>2026-12-17T20:00:00.5Z</Created><Description>Gate &lt;b&gt;open&lt;/b&gt;</Description><DeviceIds xmlns:a=\"http://schemas.microsoft.com/2003/10/Serialization/Arrays\"><a:guid>0c1d2e3f-4a5b-4c6d-8e7f-a0b1c2d3e4f5</a:guid><a:guid>0c1d2e3f-4a5b-4c6d-8e7f-a0b1c2d3e4f6</a:guid></DeviceIds><EndTime>2026-12-17T19:40:00Z</EndTime><Header>Case 12</Header><Id>1a2b3c4d-5e6f-4a7b-8c9d-0e1f2a3b4c5d</Id><Reference>no.000012</Reference><RetentionExpire>9999-12-31T23:59:59.9999999</RetentionExpire><RetentionOption><RetentionOptionType>Indefinite</RetentionOptionType><RetentionUnits>-1</RetentionUnits></RetentionOption><StartTime>2026-12-17T19:30:00Z</StartTime><TagTime>2026-12-17T19:30:00Z</TagTime><UseRetention>true</UseRetention><User>[BASIC]\\anna</User></MarkedData><MarkedData><Id>1a2b3c4d-5e6f-4a7b-8c9d-0e1f2a3b4c5e</Id><DeviceIds/><StartTime>2026-12-17T19:30:00Z</StartTime><EndTime>2026-12-17T19:40:00Z</EndTime></MarkedData><MarkedData><DeviceIds xmlns:a=\"http://schemas.microsoft.com/2003/10/Serialization/Arrays\"><a:guid>0c1d2e3f-4a5b-4c6d-8e7f-a0b1c2d3e4f5</a:guid></DeviceIds><EndTime>2026-12-18T10:00:00Z</EndTime><Header>Short</Header><Id>1a2b3c4d-5e6f-4a7b-8c9d-0e1f2a3b4c5f</Id><RetentionExpire>2027-01-17T00:00:00Z</RetentionExpire><RetentionOption><RetentionOptionType>UserDefined</RetentionOptionType><RetentionUnits>-1</RetentionUnits></RetentionOption><StartTime>2026-12-18T09:00:00Z</StartTime><UseRetention>true</UseRetention></MarkedData></MarkedDataSearchResult></MarkedDataSearchResponse></s:Body></s:Envelope>";

    #[test]
    fn an_evidence_lock_is_read_whole_with_its_cameras_and_one_without_cameras_is_left_out() {
        let found = locks_of(FOUND);
        assert_eq!(found.len(), 2);
        let l = &found[0];
        assert_eq!((l.header.as_str(), l.description.as_str(), l.reference.as_str(), l.user.as_str()), ("Case 12", "Gate <b>open</b>", "no.000012", "[BASIC]\\anna"));
        assert_eq!(l.cameras, vec!["0c1d2e3f-4a5b-4c6d-8e7f-a0b1c2d3e4f5", "0c1d2e3f-4a5b-4c6d-8e7f-a0b1c2d3e4f6"]);
        assert_eq!((l.end - l.begin, l.until), (600_000, None));
        assert_eq!(stamp(l.begin), "2026-12-17T19:30:00.000Z");
        assert_eq!(found[1].until, millis("2027-01-17T00:00:00Z"));
    }

    #[test]
    fn what_milestone_answers_to_a_change_of_an_evidence_lock_is_said_in_words() {
        let reply = |status: &str, faults: &str| format!("<Envelope><Body><R><Status>{status}</Status><FaultDevices>{faults}</FaultDevices></R></Body></Envelope>");
        assert_eq!(outcome(&reply("Success", "")), Ok(()));
        assert_eq!(outcome(&reply("FeatureNotLicensed", "")), Err("the licence of this system has no evidence locks".into()));
        assert_eq!(outcome(&reply("Failed", "<FaultDevice><DeviceId>x</DeviceId><Message>No recordings</Message></FaultDevice>")), Err("it answered Failed (No recordings)".into()));
    }

    #[test]
    fn an_evidence_lock_needs_cameras_a_header_a_span_in_the_past_and_an_end_to_come() {
        let now = 1_797_500_000_000;
        let cam = "0c1d2e3f-4a5b-4c6d-8e7f-a0b1c2d3e4f5".to_string();
        let asked = |cameras: Vec<String>, header: &str, begin: i64, end: i64, until: Option<i64>| Asked { cameras, header: header.into(), description: String::new(), begin, end, until };
        assert!(checked(&asked(vec![cam.clone()], "Case", now - 600_000, now - 60_000, None), now).is_ok());
        assert_eq!(checked(&asked(vec![cam.clone(), cam.clone()], "Case", now - 600_000, now, Some(now + 86_400_000)), now).unwrap().0.len(), 1);
        assert!(checked(&asked(vec![], "Case", now - 600_000, now, None), now).is_err());
        assert!(checked(&asked(vec!["x".into()], "Case", now - 600_000, now, None), now).is_err());
        assert!(checked(&asked(vec![cam.clone(); CAMERAS_AT_MOST + 1], "Case", now - 600_000, now, None), now).is_err());
        assert!(checked(&asked(vec![cam.clone()], " ", now - 600_000, now, None), now).is_err());
        assert!(checked(&asked(vec![cam.clone()], "Case", now + 1, now + 2, None), now).is_err());
        assert!(checked(&asked(vec![cam.clone()], "Case", now - 60_000, now - 600_000, None), now).is_err());
        assert!(checked(&asked(vec![cam.clone()], "Case", now - SPAN_AT_MOST_MS - 1, now, None), now).is_err());
        assert!(checked(&asked(vec![cam.clone()], "Case", now - 600_000, now, Some(now - 1)), now).is_err());
    }
}

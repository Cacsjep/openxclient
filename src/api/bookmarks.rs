//! Bookmarks of cameras (6.13): read for the timelines of the Archive, added, changed and deleted
//! there. Milestone keeps them on the management server and offers them through its
//! `ServerCommandService` only (Config REST has none), so every call goes out with the user's own
//! token of `Login`: Milestone applies the user's rights, and the service checks the four rights
//! of the camera (Read, Create, Edit, Delete bookmarks) before it asks.

use std::collections::HashMap;

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::{Extension, Json};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::{json, Value};

use super::viewing::{camera_id, cameras_asked, may};
use super::{bad, fail, not_found, not_too_often, note, ApiError, App, Me, Who, R};
use crate::milestone::{MsError, Visible};
use crate::recorders::{child, first, parse, server_command, xml_escape};

const READS_A_MINUTE: u32 = 120;
const CHANGES_A_MINUTE: u32 = 30;
/// At most this many bookmarks are read for one timeline.
const READ_AT_MOST: u32 = 1000;
/// The longest a timeline asks about, and the longest a bookmark spans.
const RANGE_AT_MOST_MS: i64 = 400 * 86_400_000;
const SPAN_AT_MOST_MS: i64 = 86_400_000;
const HEADER_AT_MOST: usize = 100;
const DESCRIPTION_AT_MOST: usize = 2000;
/// A moment before this (2000-01-01) is no moment of a recording.
const EARLIEST_MS: i64 = 946_684_800_000;
/// Said alike of a bookmark that is gone and of one the user may not see: who has a link learns nothing from it.
const NOT_YOURS: &str = "This bookmark is gone, or not yours to see.";
const NO_ADD: &str = "You may not add bookmarks to this camera.";
const NO_EDIT: &str = "You may not change the bookmarks of this camera.";
const NO_DELETE: &str = "You may not delete the bookmarks of this camera.";

/// One bookmark as the page gets it; times in milliseconds.
#[derive(Debug, PartialEq, Clone)]
struct Bookmark {
    id: String,
    camera: String,
    header: String,
    description: String,
    reference: String,
    begin: i64,
    at: i64,
    end: i64,
    user: String,
}

impl Bookmark {
    fn json(&self) -> Value {
        json!({ "id": self.id, "camera": self.camera, "header": self.header, "description": self.description, "reference": self.reference, "begin": self.begin, "at": self.at, "end": self.end, "user": self.user })
    }
}

/// What may be written; any other key is refused.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Asked {
    camera: Option<String>,
    header: String,
    #[serde(default)]
    description: String,
    begin: i64,
    at: i64,
    end: i64,
}

fn stamp(ms: i64) -> String {
    DateTime::<Utc>::from_timestamp_millis(ms).map(|t| t.format("%Y-%m-%dT%H:%M:%S%.3fZ").to_string()).unwrap_or_default()
}

fn millis(text: &str) -> Option<i64> {
    DateTime::parse_from_rfc3339(text.trim()).ok().map(|t| t.timestamp_millis())
}

/// The bookmarks of a reply, in the order Milestone gave them. One without an id, a camera or its
/// times is left out.
fn bookmarks_of(reply: &str) -> Vec<Bookmark> {
    let Some(doc) = parse(reply) else { return Vec::new() };
    doc.descendants()
        .filter(|n| n.is_element() && matches!(n.tag_name().name(), "Bookmark" | "BookmarkGetResult" | "BookmarkCreateResult" | "BookmarkUpdateResult"))
        .filter_map(|n| {
            let text = |key: &str| child(n, key).unwrap_or_default();
            let id = uuid::Uuid::parse_str(&text("Id")).ok()?.to_string();
            let camera = uuid::Uuid::parse_str(&text("DeviceId")).ok()?.to_string();
            Some(Bookmark { id, camera, header: text("Header"), description: text("Description"), reference: text("Reference"), begin: millis(&text("TimeBegin"))?, at: millis(&text("TimeTrigged"))?, end: millis(&text("TimeEnd"))?, user: text("User") })
        })
        .collect()
}

/// Whether the user has this right on the camera: an administrator always.
fn right(seen: &Option<std::sync::Arc<Visible>>, camera: &str, of: fn(&Visible) -> &std::collections::HashSet<String>) -> bool {
    may(seen, camera, |s| &s.cameras) && may(seen, camera, of)
}

fn refused_by_milestone(e: MsError) -> ApiError {
    if e.status == Some(404) {
        not_found("This bookmark")
    } else {
        super::refused(e)
    }
}

fn not_yours() -> ApiError {
    fail(StatusCode::NOT_FOUND, NOT_YOURS)
}

/// A failed reading of one bookmark. What Milestone answered may tell "not there" from "not allowed", so any answer
/// of its is `NOT_YOURS` (its words are in the log); only that it could not be asked is said as it is.
fn unread(e: MsError) -> ApiError {
    match e.status {
        Some(status) if !e.bad_login && !matches!(status, 401 | 502..=504) => not_yours(),
        _ => super::refused(e),
    }
}

/// The token of `Login` of this user, for the calls of this module.
async fn token(me: &Me) -> Result<String, ApiError> {
    me.vms_token(false).await.map_err(|said| super::refused(MsError::new(&said)))
}

/// The times and texts of a bookmark, checked.
fn checked(asked: &Asked) -> Result<(String, String), ApiError> {
    let header = asked.header.trim();
    if header.is_empty() {
        return Err(bad("A bookmark needs a header"));
    }
    if header.chars().count() > HEADER_AT_MOST || asked.description.chars().count() > DESCRIPTION_AT_MOST {
        return Err(bad(format!("A header has at most {HEADER_AT_MOST} characters, a description {DESCRIPTION_AT_MOST}")));
    }
    let latest = Utc::now().timestamp_millis() + 86_400_000;
    let (b, a, e) = (asked.begin, asked.at, asked.end);
    if !(EARLIEST_MS..=latest).contains(&b) || !(EARLIEST_MS..=latest).contains(&e) || b > a || a > e || e - b > SPAN_AT_MOST_MS {
        return Err(bad("A bookmark begins before its moment and ends after it, within a day"));
    }
    Ok((header.to_string(), asked.description.trim().to_string()))
}

async fn camera_name(me: &Me, camera: &str) -> String {
    me.client.item("cameras", camera).await.ok().and_then(|c| c["name"].as_str().map(str::to_string)).unwrap_or_else(|| camera.to_string())
}

/// `GET /api/bookmarks?cameras=id,id&from=ms&to=ms`: the bookmarks of these cameras that touch
/// the range, at most 1000, and what the user may do with those of each camera
/// (`may: {<camera>: {add, edit, delete}}`). A camera whose bookmarks the user may not see is
/// left out; when that leaves none the list is empty and nothing is asked of Milestone.
pub async fn list(State(app): State<App>, Extension(me): Extension<Me>, Query(q): Query<HashMap<String, String>>) -> R {
    let ids = cameras_asked(q.get("cameras").map_or("", String::as_str))?;
    let number = |key: &str| q.get(key).and_then(|v| v.parse::<i64>().ok());
    let (Some(from), Some(to)) = (number("from"), number("to")) else { return Err(bad("Bookmarks are read between two times")) };
    if to <= from || to - from > RANGE_AT_MOST_MS || from < EARLIEST_MS {
        return Err(bad("These are not the times of a timeline"));
    }
    not_too_often(&me.user, "bookmarks read", READS_A_MINUTE)?;
    let seen = me.sees(&app, false).await;
    let readable: Vec<String> = ids.into_iter().filter(|id| right(&seen, id, |s| &s.bookmarks)).collect();
    let rights: serde_json::Map<String, Value> = readable
        .iter()
        .map(|id| (id.clone(), json!({ "add": right(&seen, id, |s| &s.bookmark_add), "edit": right(&seen, id, |s| &s.bookmark_edit), "delete": right(&seen, id, |s| &s.bookmark_delete) })))
        .collect();
    if readable.is_empty() {
        return Ok(Json(json!({ "bookmarks": [], "may": rights })));
    }
    // A bookmark that began before the range and reaches into it is found from a day earlier. Asked from the end
    // backwards (a negative limit), so that the newest in sight come first when there are more than are read at once.
    let token = token(&me).await?;
    let reply = server_command(&me.client, "BookmarkSearchTime2", &token, &search(&readable, from, to), true).await.map_err(super::refused)?;
    let (found, cut) = in_range(bookmarks_of(&reply), &readable, from, to);
    Ok(Json(json!({ "bookmarks": found.iter().map(Bookmark::json).collect::<Vec<_>>(), "may": rights, "cut": cut })))
}

/// The body of `BookmarkSearchTime2` for a range: from its end back to a day before its begin (a negative limit), so
/// that the newest in sight come first when there are more than are read at once.
fn search(cameras: &[String], from: i64, to: i64) -> String {
    let start = from - SPAN_AT_MOST_MS;
    let ids_xml: String = cameras.iter().map(|id| format!("<guid xmlns=\"http://schemas.microsoft.com/2003/10/Serialization/Arrays\">{}</guid>", xml_escape(id))).collect();
    format!(
        "<time>{}</time><timeLimit><MicroSeconds>{}</MicroSeconds></timeLimit><countLimit>{READ_AT_MOST}</countLimit><deviceTypes><MediaDeviceType>Camera</MediaDeviceType></deviceTypes><optDeviceIds>{ids_xml}</optDeviceIds>",
        stamp(to),
        (start - to).saturating_mul(1000)
    )
}

/// The bookmarks of the cameras that touch the range, and whether Milestone handed out as many as were asked for
/// (then older ones may be missing). Counted before anything is left out, so a full answer is always said.
fn in_range(all: Vec<Bookmark>, cameras: &[String], from: i64, to: i64) -> (Vec<Bookmark>, bool) {
    let cut = all.len() >= READ_AT_MOST as usize;
    (all.into_iter().filter(|b| cameras.contains(&b.camera) && b.end >= from && b.begin <= to).collect(), cut)
}

/// `POST /api/bookmarks`: a new bookmark on a camera, `{camera, header, description, begin, at, end}`.
pub async fn create(State(app): State<App>, Extension(me): Extension<Me>, Extension(Who(who)): Extension<Who>, Json(asked): Json<Asked>) -> R {
    let camera = camera_id(asked.camera.as_deref().unwrap_or(""))?;
    let (header, description) = checked(&asked)?;
    // Counted before the rights are read afresh: a refused loop must cost Milestone nothing.
    not_too_often(&me.user, "bookmark changes", CHANGES_A_MINUTE)?;
    let seen = me.sees(&app, true).await;
    if !right(&seen, &camera, |s| &s.bookmarks) || !right(&seen, &camera, |s| &s.bookmark_add) {
        return Err(fail(StatusCode::FORBIDDEN, NO_ADD));
    }
    let name = camera_name(&me, &camera).await;
    let made = async {
        let token = token(&me).await?;
        // Milestone numbers bookmarks ("no.000184"); the number is asked for first, as its clients do.
        let numbered = server_command(&me.client, "BookmarkGetNewReference", &token, &format!("<deviceId>{camera}</deviceId><live>false</live>"), false).await.map_err(super::refused)?;
        let reference = parse(&numbered).and_then(|d| first(d.root(), "Reference").map(crate::recorders::text)).unwrap_or_default();
        let inner = format!(
            "<deviceId>{camera}</deviceId><timeBegin>{}</timeBegin><timeTrigged>{}</timeTrigged><timeEnd>{}</timeEnd><reference>{}</reference><header>{}</header><description>{}</description>",
            stamp(asked.begin),
            stamp(asked.at),
            stamp(asked.end),
            xml_escape(&reference),
            xml_escape(&header),
            xml_escape(&description)
        );
        let reply = server_command(&me.client, "BookmarkCreate", &token, &inner, false).await.map_err(super::refused)?;
        bookmarks_of(&reply).into_iter().next().ok_or_else(|| super::refused(MsError::new("Milestone did not say which bookmark it made")))
    }
    .await;
    note(&app, &who, "Bookmark added", &format!("{name}: “{header}”, {} to {}", crate::models::moment(asked.begin), crate::models::moment(asked.end)), &made);
    Ok(Json(json!({ "ok": true, "bookmark": made?.json() })))
}

/// `GET /api/bookmarks/{id}`: one bookmark, for a link to it. Who may not see it gets what a bookmark that is gone gets.
pub async fn one(State(app): State<App>, Extension(me): Extension<Me>, Path(id): Path<String>) -> R {
    not_too_often(&me.user, "bookmarks read", READS_A_MINUTE)?;
    let (found, _, _) = current(&app, &me, &id).await?;
    Ok(Json(json!({ "bookmark": found.json() })))
}

/// The bookmark as Milestone has it now, and the camera's name; `NOT_YOURS` when the user may not see it. The rights
/// are read first, so that the time the answer takes does not tell the two apart either.
async fn current(app: &App, me: &Me, id: &str) -> Result<(Bookmark, String, Option<std::sync::Arc<Visible>>), ApiError> {
    let id = uuid::Uuid::parse_str(id.trim()).map_err(|_| bad("This is not the id of a bookmark"))?.to_string();
    let seen = me.sees(app, true).await;
    let token = token(me).await?;
    let reply = server_command(&me.client, "BookmarkGet", &token, &format!("<bookmarkId>{id}</bookmarkId>"), true).await.map_err(unread)?;
    let found = bookmarks_of(&reply).into_iter().next().ok_or_else(not_yours)?;
    if !right(&seen, &found.camera, |s| &s.bookmarks) {
        return Err(not_yours());
    }
    let name = camera_name(me, &found.camera).await;
    Ok((found, name, seen))
}

/// `PUT /api/bookmarks/{id}`: header, description and times; the camera and number stay.
pub async fn change(State(app): State<App>, Extension(me): Extension<Me>, Extension(Who(who)): Extension<Who>, Path(id): Path<String>, Json(asked): Json<Asked>) -> R {
    let (header, description) = checked(&asked)?;
    not_too_often(&me.user, "bookmark changes", CHANGES_A_MINUTE)?;
    let (old, name, seen) = current(&app, &me, &id).await?;
    if asked.camera.as_deref().is_some_and(|c| camera_id(c).ok().as_deref() != Some(old.camera.as_str())) {
        return Err(bad("A bookmark stays on its camera"));
    }
    if !right(&seen, &old.camera, |s| &s.bookmark_edit) {
        return Err(fail(StatusCode::FORBIDDEN, NO_EDIT));
    }
    let mut words = Vec::new();
    if old.header != header {
        words.push(format!("header: {} -> {}", super::shown(&json!(old.header)), super::shown(&json!(header))));
    }
    if old.description != description {
        words.push(format!("description: {} -> {}", super::shown(&json!(old.description)), super::shown(&json!(description))));
    }
    if (old.begin, old.at, old.end) != (asked.begin, asked.at, asked.end) {
        words.push(format!("time: {} to {} -> {} to {}", crate::models::moment(old.begin), crate::models::moment(old.end), crate::models::moment(asked.begin), crate::models::moment(asked.end)));
    }
    if words.is_empty() {
        return Ok(Json(json!({ "ok": true, "bookmark": old.json() })));
    }
    let changed = async {
        let token = token(&me).await?;
        let inner = format!(
            "<bookmarkId>{}</bookmarkId><deviceId>{}</deviceId><timeBegin>{}</timeBegin><timeTrigged>{}</timeTrigged><timeEnd>{}</timeEnd><reference>{}</reference><header>{}</header><description>{}</description>",
            old.id,
            old.camera,
            stamp(asked.begin),
            stamp(asked.at),
            stamp(asked.end),
            xml_escape(&old.reference),
            xml_escape(&header),
            xml_escape(&description)
        );
        let reply = server_command(&me.client, "BookmarkUpdate", &token, &inner, false).await.map_err(refused_by_milestone)?;
        Ok::<_, ApiError>(bookmarks_of(&reply).into_iter().next())
    }
    .await;
    note(&app, &who, "Bookmark changed", &format!("{name}: “{}”; {}", old.header, words.join(", ")), &changed);
    let now = changed?.map(|b| b.json()).unwrap_or_else(|| json!({ "id": old.id, "camera": old.camera, "header": header, "description": description, "reference": old.reference, "begin": asked.begin, "at": asked.at, "end": asked.end, "user": old.user }));
    Ok(Json(json!({ "ok": true, "bookmark": now })))
}

/// `DELETE /api/bookmarks/{id}`.
pub async fn remove(State(app): State<App>, Extension(me): Extension<Me>, Extension(Who(who)): Extension<Who>, Path(id): Path<String>) -> R {
    not_too_often(&me.user, "bookmark changes", CHANGES_A_MINUTE)?;
    let (old, name, seen) = current(&app, &me, &id).await?;
    if !right(&seen, &old.camera, |s| &s.bookmark_delete) {
        return Err(fail(StatusCode::FORBIDDEN, NO_DELETE));
    }
    let deleted = async {
        let token = token(&me).await?;
        server_command(&me.client, "BookmarkDelete", &token, &format!("<bookmarkId>{}</bookmarkId>", old.id), false).await.map_err(refused_by_milestone)
    }
    .await;
    note(&app, &who, "Bookmark deleted", &format!("{name}: “{}”, {} to {}", old.header, crate::models::moment(old.begin), crate::models::moment(old.end)), &deleted);
    deleted?;
    Ok(Json(json!({ "ok": true })))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// As measured on 2026 R2 (a bookmark a rule set), with an id and texts invented.
    pub(crate) const FOUND: &str = "<s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\"><s:Body><BookmarkSearchTime2Response xmlns=\"http://videoos.net/2/XProtectCSServerCommand\"><BookmarkSearchTime2Result xmlns:i=\"http://www.w3.org/2001/XMLSchema-instance\"><Bookmark><Description>Gate &lt;b&gt;open&lt;/b&gt;</Description><DeviceId>0c1d2e3f-4a5b-4c6d-8e7f-a0b1c2d3e4f5</DeviceId><Header>Night shift</Header><Id>1a2b3c4d-5e6f-4a7b-8c9d-0e1f2a3b4c5d</Id><Reference>no.000181</Reference><TimeBegin>2026-12-17T19:36:48.3289052Z</TimeBegin><TimeEnd>2026-12-17T19:37:28.3289052Z</TimeEnd><TimeTrigged>2026-12-17T19:36:58.3289052Z</TimeTrigged><User>NT AUTHORITY\\NETWORK SERVICE</User></Bookmark><Bookmark><Id>broken</Id></Bookmark></BookmarkSearchTime2Result></BookmarkSearchTime2Response></s:Body></s:Envelope>";

    #[test]
    fn bookmarks_are_searched_from_the_end_of_the_range_back_to_a_day_before_its_begin() {
        let (from, to) = (1_797_535_000_000i64, 1_797_537_000_000i64);
        let body = search(&["0c1d2e3f-4a5b-4c6d-8e7f-a0b1c2d3e4f5".to_string()], from, to);
        assert!(body.contains(&format!("<time>{}</time>", stamp(to))), "{body}");
        assert!(body.contains(&format!("<MicroSeconds>{}</MicroSeconds>", -(to - from + SPAN_AT_MOST_MS) * 1000)), "{body}");
        assert!(body.contains(&format!("<countLimit>{READ_AT_MOST}</countLimit>")), "{body}");
    }

    #[test]
    fn a_full_answer_says_cut_also_when_bookmarks_outside_the_range_are_left_out() {
        let one = bookmarks_of(FOUND).remove(0);
        let camera = one.camera.clone();
        let (from, to) = (one.begin, one.end);
        let (found, cut) = in_range(vec![one], std::slice::from_ref(&camera), from, to);
        assert_eq!((found.len(), cut), (1, false));
        let early = |b: &Bookmark| { let mut b = b.clone(); b.begin -= 10 * 86_400_000; b.at = b.begin; b.end = b.begin + 1000; b };
        let all: Vec<Bookmark> = (0..READ_AT_MOST).map(|_| early(&found[0])).collect();
        let (found, cut) = in_range(all, &[camera], from, to);
        assert_eq!((found.len(), cut), (0, true));
    }

    #[test]
    fn a_bookmark_is_read_whole_and_one_without_an_id_or_times_is_left_out() {
        let found = bookmarks_of(FOUND);
        assert_eq!(found.len(), 1);
        let b = &found[0];
        assert_eq!((b.header.as_str(), b.description.as_str(), b.reference.as_str()), ("Night shift", "Gate <b>open</b>", "no.000181"));
        assert_eq!((b.at - b.begin, b.end - b.at), (10_000, 30_000));
        assert_eq!(b.user, "NT AUTHORITY\\NETWORK SERVICE");
        assert_eq!(stamp(b.begin), "2026-12-17T19:36:48.328Z");
    }

    #[test]
    fn a_bookmark_needs_a_header_and_its_moment_inside_a_span_of_at_most_a_day() {
        let at = Utc::now().timestamp_millis() - 60_000;
        let asked = |header: &str, begin: i64, end: i64| Asked { camera: None, header: header.into(), description: String::new(), begin, at, end };
        assert!(checked(&asked("Gate", at - 10_000, at + 30_000)).is_ok());
        assert!(checked(&asked("  ", at - 10_000, at + 30_000)).is_err());
        assert!(checked(&asked(&"x".repeat(HEADER_AT_MOST + 1), at - 10_000, at + 30_000)).is_err());
        assert!(checked(&asked("Gate", at + 1, at + 30_000)).is_err());
        assert!(checked(&asked("Gate", at - 10_000, at - 1)).is_err());
        assert!(checked(&asked("Gate", at - SPAN_AT_MOST_MS, at + 1)).is_err());
        assert!(checked(&asked("Gate", 0, at)).is_err());
    }
}

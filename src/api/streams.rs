//! The video streams of a camera as one list: which are in use, and what each is used for.
//!
//! The page sends the whole list it wants (`PUT /api/cameras/{id}/streams`) with the streams it
//! started from. It is checked as a whole, because Milestone checks little of it and repairs some
//! of the rest without a word; then the new ones are added, what differs is written with one
//! `PATCH`, the ones left out are removed, and the list is read back and compared.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::{Extension, Json};
use serde::Deserialize;
use serde_json::{json, Map, Value};

use super::devadmin::lost;
use super::{bad, conflict, done, fail, gone, item_id, name_of, note, App, Me, Who, CAMERA, R};
use crate::milestone::{Milestone, MsError};

const NAME: usize = 200;
/// Milestone's id of the primary recording, the same on every camera of the test system. Where a
/// camera offers no such track, the first one it offers is taken for it.
const PRIMARY: &str = "16ce3aa1-5f93-458a-abe5-5c95d9ed1372";

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Stream {
    stream_reference_id: String,
    name: String,
    live_mode: String,
    live_default: bool,
    record_to: String,
    default_playback: bool,
    #[serde(default)]
    use_edge: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct List {
    streams: Vec<Stream>,
    /// The streams in use when the page read them.
    was: Vec<String>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Asked {
    r#use: List,
}

fn same(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

impl Stream {
    fn of(v: &Value) -> Stream {
        let text = |k: &str| v[k].as_str().unwrap_or("").to_string();
        let on = |k: &str| v[k] == true;
        Stream { stream_reference_id: text("streamReferenceId"), name: text("name"), live_mode: text("liveMode"), live_default: on("liveDefault"), record_to: text("recordTo"), default_playback: on("defaultPlayback"), use_edge: on("useEdge") }
    }
    /// A stream that was just added, before it is given a use.
    fn unused(&self) -> Stream {
        // Milestone refuses a stream that is neither live nor recorded (measured on 2026 R2).
        let live_mode = if self.live_mode == "Never" { "WhenNeeded".into() } else { self.live_mode.clone() };
        Stream { live_mode, live_default: false, record_to: String::new(), default_playback: false, use_edge: false, ..self.clone() }
    }
    /// What differs from `old`, in Milestone's keys.
    fn changes(&self, old: &Stream) -> Map<String, Value> {
        let mut out = Map::new();
        let mut put = |key: &str, differs: bool, value: Value| if differs { out.insert(key.into(), value); };
        put("name", self.name != old.name, json!(self.name));
        put("liveMode", self.live_mode != old.live_mode, json!(self.live_mode));
        put("liveDefault", self.live_default != old.live_default, json!(self.live_default));
        put("recordTo", !same(&self.record_to, &old.record_to), json!(self.record_to));
        put("defaultPlayback", self.default_playback != old.default_playback, json!(self.default_playback));
        put("useEdge", self.use_edge != old.use_edge, json!(self.use_edge));
        out
    }
    fn equals(&self, other: &Stream) -> bool {
        same(&self.stream_reference_id, &other.stream_reference_id) && self.changes(other).is_empty()
    }
}

fn find<'a>(list: &'a [Stream], reference: &str) -> Option<&'a Stream> {
    list.iter().find(|s| same(&s.stream_reference_id, reference))
}

fn primary_of(tracks: &[String]) -> &str {
    tracks.iter().find(|t| same(t, PRIMARY)).or(tracks.first()).map(String::as_str).unwrap_or(PRIMARY)
}

/// Why these uses do not go together, or nothing.
fn clash(list: &[Stream], primary: &str) -> Option<&'static str> {
    let recorded: Vec<&Stream> = list.iter().filter(|s| !s.record_to.is_empty()).collect();
    let on_primary = recorded.iter().filter(|s| same(&s.record_to, primary)).count();
    let twice = recorded.iter().enumerate().any(|(i, s)| recorded[..i].iter().any(|o| same(&o.record_to, &s.record_to)));
    if list.is_empty() {
        Some("A camera needs one stream.")
    } else if list.iter().filter(|s| s.live_default).count() != 1 {
        Some("One stream must be the default for live, and only one.")
    } else if list.iter().any(|s| s.live_default && s.live_mode == "Never") {
        Some("The default for live cannot be a stream that is never shown live.")
    } else if list.iter().any(|s| s.live_mode == "Never" && s.record_to.is_empty()) {
        Some("A stream must be live or recorded. Remove it when it is neither.")
    } else if twice {
        Some("Two streams cannot be recorded to the same recording.")
    } else if on_primary == 0 {
        Some("One stream must be the primary recording.")
    } else if recorded.iter().filter(|s| s.default_playback).count() != 1 || list.iter().any(|s| s.default_playback && s.record_to.is_empty()) {
        Some("One recorded stream must be the default for playback, and only one.")
    } else if list.iter().any(|s| s.use_edge && s.record_to.is_empty()) {
        Some("Only a recorded stream can have its gaps filled from the camera.")
    } else {
        None
    }
}

/// The wanted list, checked against what the camera offers. A clash that is there already is no
/// reason to refuse a change of something else.
fn checked(asked: List, now: &[Stream], offered: &[(String, String)], tracks: &[String]) -> Result<Vec<Stream>, super::ApiError> {
    if asked.streams.len() > offered.len().max(now.len()) {
        return Err(bad("The camera does not offer so many streams."));
    }
    if asked.was.len() != now.len() || asked.was.iter().any(|r| find(now, r).is_none()) {
        return Err(conflict("The streams of this camera were changed by somebody else meanwhile. Discard your changes and make them again."));
    }
    let mut list: Vec<Stream> = vec![];
    for mut s in asked.streams {
        if find(now, &s.stream_reference_id).is_none() && !offered.iter().any(|(r, _)| same(r, &s.stream_reference_id)) {
            return Err(bad("The camera does not offer this stream."));
        }
        if find(&list, &s.stream_reference_id).is_some() {
            return Err(bad("A stream can be in use once only."));
        }
        s.name = name_of(Some(&s.name), "A stream", NAME)?;
        if !matches!(s.live_mode.as_str(), "Always" | "Never" | "WhenNeeded") {
            return Err(bad("A stream is live always, when needed or never."));
        }
        if !s.record_to.is_empty() && !tracks.iter().any(|t| same(t, &s.record_to)) && !now.iter().any(|o| same(&o.record_to, &s.record_to)) {
            return Err(bad("The camera has no such recording."));
        }
        list.push(s);
    }
    let primary = primary_of(tracks);
    match clash(&list, primary) {
        Some(why) if clash(now, primary) != Some(why) => Err(bad(why)),
        _ => Ok(list),
    }
}

/// What changes, in words for Activity.
fn words(now: &[Stream], list: &[Stream], primary: &str) -> Vec<String> {
    let track = |t: &str| if t.is_empty() { "none" } else if same(t, primary) { "primary" } else { "secondary" };
    let mut out = vec![];
    for s in list {
        let fresh = s.unused();
        let old = match find(now, &s.stream_reference_id) {
            Some(old) => old,
            None => {
                out.push(format!("{} added", s.name));
                &fresh
            }
        };
        for (key, value) in s.changes(old) {
            out.push(match key.as_str() {
                "name" => format!("{}: name: {:?} -> {:?}", old.name, old.name, s.name),
                "liveMode" => format!("{}: liveMode: {:?} -> {:?}", s.name, old.live_mode, s.live_mode),
                "recordTo" => format!("{}: recording: {} -> {}", s.name, track(&old.record_to), track(&s.record_to)),
                _ => format!("{}: {key}: {} -> {value}", s.name, value != true),
            });
        }
    }
    out.extend(now.iter().filter(|s| find(list, &s.stream_reference_id).is_none()).map(|s| format!("{} removed", s.name)));
    out
}

/// The body of the one `PATCH`: the nth entry is the nth stream in use. A stream that is about to
/// be removed gives up what it was used for, so that Milestone has no default to pass on by itself.
fn entries(used: &[Stream], list: &[Stream]) -> Vec<Value> {
    let mut out: Vec<Value> = used.iter().map(|old| {
        let to = find(list, &old.stream_reference_id).cloned().unwrap_or_else(|| old.unused());
        Value::Object(to.changes(old))
    }).collect();
    while out.last().is_some_and(|v| v.as_object().is_some_and(Map::is_empty)) {
        out.pop();
    }
    out
}

fn read(used: &[Value]) -> Vec<Stream> {
    used.iter().map(Stream::of).collect()
}

async fn write(client: &Milestone, id: &str, now: &[Stream], list: &[Stream]) -> Result<(), MsError> {
    let new: Vec<&Stream> = list.iter().filter(|s| find(now, &s.stream_reference_id).is_none()).collect();
    let mut added = vec![];
    let result = async {
        for s in &new {
            client.add_stream(id, &s.stream_reference_id, &s.name).await?;
            added.push(s.stream_reference_id.as_str());
        }
        // Milestone gives a new stream uses of its own choice: what it has now is what is compared with.
        let used = if new.is_empty() { now.to_vec() } else { read(&client.camera_streams(id).await?.used) };
        let changes = entries(&used, list);
        if !changes.is_empty() {
            client.update_part("cameras", id, "streams", json!({ "stream": changes })).await?;
        }
        Ok(())
    }
    .await;
    if let Err(e) = result {
        for reference in added {
            let _ = client.remove_stream(id, reference).await; // as it was before; the refusal is what is told
        }
        return Err(e);
    }
    for s in now.iter().filter(|s| find(list, &s.stream_reference_id).is_none()) {
        client.remove_stream(id, &s.stream_reference_id).await?;
    }
    Ok(())
}

/// `PUT /api/cameras/{id}/streams` with `{ "use": { "streams": […], "was": [ids] } }`.
pub async fn change(State(app): State<App>, Extension(me): Extension<Me>, Extension(Who(who)): Extension<Who>, Path(id): Path<String>, Json(asked): Json<Asked>) -> R {
    let id = item_id(&CAMERA, &id)?;
    let client = me.client.clone();
    let had = client.camera_streams(&id).await.map_err(gone(CAMERA.this))?;
    let now = read(&had.used);
    let list = checked(asked.r#use, &now, &had.offered, &had.tracks)?;
    let what = words(&now, &list, primary_of(&had.tracks));
    if what.is_empty() {
        return done();
    }
    let name = match me.camera_name(&app, &id).await {
        Some(name) => name,
        // The status was not read yet (right after a start): Milestone is asked, as this user.
        None => client.item("cameras", &id).await.ok().and_then(|c| c["name"].as_str().map(String::from)).unwrap_or_else(|| id.clone()),
    };
    let result = match write(&client, &id, &now, &list).await {
        Err(e) => Err(lost(CAMERA.this)(e)),
        // Milestone may answer yes and store something else: what it has is what counts.
        Ok(()) => match client.camera_streams(&id).await.map(|had| read(&had.used)) {
            Ok(has) if has.len() == list.len() && list.iter().all(|s| find(&has, &s.stream_reference_id).is_some_and(|h| h.equals(s))) => Ok(()),
            Ok(_) => Err(fail(StatusCode::BAD_GATEWAY, "Milestone took the streams but keeps them differently. The page shows what it has now.")),
            Err(e) => Err(e.into()),
        },
    };
    note(&app, &who, CAMERA.audit, &format!("{name}, streams: {}", what.join(", ")), &result);
    result?;
    done()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recorders::tests::stand_in;
    use std::sync::{Arc, Mutex};

    const SECOND: &str = "84fff8b9-8cd1-46b2-a451-c4a87d4cbbb0";
    fn stream(n: usize, live: bool, record: &str, play: bool) -> Stream {
        Stream { stream_reference_id: format!("ref-{n}"), name: format!("Stream {n}"), live_mode: "WhenNeeded".into(), live_default: live, record_to: record.into(), default_playback: play, use_edge: false }
    }
    fn ask(streams: Vec<Stream>, was: &[&str]) -> List {
        List { streams, was: was.iter().map(|s| s.to_string()).collect() }
    }
    fn client(base: String) -> Milestone {
        Milestone::new(&crate::models::ConnectionSettings { server_url: base, username: "service".into(), password: Some("x".into()), ..Default::default() }).unwrap()
    }
    fn offered() -> Vec<(String, String)> {
        (1..=4).map(|n| (format!("ref-{n}"), format!("Stream {n}"))).collect()
    }
    fn refused(asked: List, now: &[Stream]) -> String {
        match checked(asked, now, &offered(), &[PRIMARY.into(), SECOND.into()]) {
            Ok(_) => "taken".into(),
            Err(e) => e.1["error"].as_str().unwrap_or("").to_string(),
        }
    }

    #[test]
    fn uses_of_streams_that_do_not_go_together_are_refused() {
        let now = [stream(1, true, PRIMARY, true)];
        let two = |a: Stream, b: Stream| refused(ask(vec![a, b], &["REF-1"]), &now);
        assert_eq!(two(stream(1, true, PRIMARY, true), stream(2, false, SECOND, false)), "taken");
        assert!(refused(ask(vec![], &["ref-1"]), &now).contains("needs one stream"));
        assert!(two(stream(1, true, PRIMARY, true), stream(2, true, "", false)).contains("default for live"));
        assert!(two(stream(1, false, PRIMARY, true), stream(2, false, "", false)).contains("default for live"));
        assert!(two(stream(1, true, PRIMARY, true), stream(2, false, PRIMARY, false)).contains("same recording"));
        assert!(two(stream(1, true, "", false), stream(2, false, SECOND, true)).contains("primary recording"));
        assert!(two(stream(1, true, PRIMARY, false), stream(2, false, "", true)).contains("default for playback"));
        assert!(two(stream(1, true, PRIMARY, true), Stream { use_edge: true, ..stream(2, false, "", false) }).contains("gaps"));
        assert!(refused(ask(vec![Stream { live_mode: "Never".into(), ..stream(1, true, PRIMARY, true) }], &["ref-1"]), &now).contains("never shown live"));
        assert!(two(stream(1, true, PRIMARY, true), Stream { live_mode: "Never".into(), ..stream(2, false, "", false) }).contains("live or recorded"));
        assert!(refused(ask(vec![Stream { live_mode: "x".into(), ..stream(1, true, PRIMARY, true) }], &["ref-1"]), &now).contains("always"));
        assert!(refused(ask(vec![Stream { record_to: "x".into(), ..stream(1, true, "", true) }], &["ref-1"]), &now).contains("no such recording"));
        assert!(two(stream(1, true, PRIMARY, true), stream(1, false, "", false)).contains("once only"));
        assert!(two(stream(1, true, PRIMARY, true), stream(9, false, "", false)).contains("does not offer"));
        assert!(refused(ask(vec![stream(1, true, PRIMARY, true)], &["ref-2"]), &now).contains("somebody else"));
    }

    #[test]
    fn a_clash_that_is_there_already_does_not_hold_up_another_change() {
        let now = [stream(1, true, "", false)]; // a camera nobody records
        let renamed = Stream { name: "Front".into(), ..now[0].clone() };
        assert_eq!(refused(ask(vec![renamed], &["ref-1"]), &now), "taken");
        let none = Stream { live_default: false, ..now[0].clone() };
        assert!(refused(ask(vec![none], &["ref-1"]), &now).contains("default for live"));
    }

    /// Milestone's streams of one camera as measured: "AddStream" takes the first unused one, a
    /// `PATCH` goes by the place in the list.
    fn milestone(used: Vec<Stream>, log: Arc<Mutex<Vec<String>>>) -> String {
        let json_of = |s: &Stream| json!({ "streamReferenceId": s.stream_reference_id, "name": s.name, "liveMode": s.live_mode, "liveDefault": s.live_default, "recordTo": s.record_to, "defaultPlayback": s.default_playback, "useEdge": s.use_edge });
        let used = Mutex::new(used.iter().map(json_of).collect::<Vec<Value>>());
        stand_in(move |head, body| {
            let line = head.lines().next().unwrap_or("").to_string();
            let mut used = used.lock().unwrap();
            if line.contains("connect/token") {
                return (200, json!({ "access_token": "t", "expires_in": 3600 }).to_string());
            }
            let sent: Value = serde_json::from_str(body).unwrap_or(Value::Null);
            if line.starts_with("GET") {
                let options: Vec<Value> = offered().iter().map(|(r, t)| json!({ "value": r, "displayName": t })).collect();
                return (200, json!({ "array": [{ "stream": *used }], "definitions": [{ "stream": [{ "streamReferenceId": { "options": options }, "recordTo": { "options": [{ "value": "" }, { "value": PRIMARY }, { "value": SECOND }] } }] }] }).to_string());
            }
            log.lock().unwrap().push(format!("{} {sent}", if line.contains("AddStream") { "add" } else if line.contains("RemoveStream") { "remove" } else { "patch" }));
            if line.contains("AddStream") {
                let (reference, name) = offered().into_iter().find(|(r, _)| !used.iter().any(|s| s["streamReferenceId"] == r.as_str())).unwrap();
                used.push(json_of(&Stream { stream_reference_id: reference.clone(), name, ..stream(0, false, "", false) }));
                return (200, json!({ "result": { "state": "Success", "streamReferenceId": reference, "stream": *used } }).to_string());
            }
            if line.contains("RemoveStream") {
                used.retain(|s| s["streamReferenceId"] != sent["itemSelection"]);
                return (200, json!({ "result": { "state": "Success" } }).to_string());
            }
            for (i, entry) in sent["stream"].as_array().unwrap().iter().enumerate() {
                for (k, v) in entry.as_object().unwrap() {
                    if v == "refuse" {
                        return (400, json!({ "error": { "details": [{ "errorText": "No" }] } }).to_string());
                    }
                    used[i][k] = v.clone();
                }
            }
            (200, "{}".into())
        })
    }

    #[tokio::test]
    async fn streams_are_added_then_written_in_one_go_and_the_others_taken_out() {
        let now = vec![stream(1, true, PRIMARY, true), stream(2, false, "", false)];
        let log = Arc::new(Mutex::new(vec![]));
        let client = client(milestone(now.clone(), log.clone()));
        // Stream 1 goes, stream 4 comes and takes over everything; Milestone adds stream 3, which is pointed at 4.
        let list = vec![stream(2, false, SECOND, false), stream(4, true, PRIMARY, true)];
        write(&client, "c", &now, &list).await.unwrap();
        let has = read(&client.camera_streams("c").await.unwrap().used);
        assert_eq!(has, list);
        let log = log.lock().unwrap();
        assert_eq!(log.iter().map(|l| l.split(' ').next().unwrap()).collect::<Vec<_>>(), ["add", "patch", "patch", "remove"], "{log:?}");
        assert!(log[2].contains("\"liveDefault\":false") && log[2].contains("\"recordTo\":\"\""), "the one that goes gives up its uses first: {}", log[2]);
    }

    #[tokio::test]
    async fn a_refused_change_takes_the_added_stream_out_again() {
        let now = vec![stream(1, true, PRIMARY, true)];
        let log = Arc::new(Mutex::new(vec![]));
        let client = client(milestone(now.clone(), log.clone()));
        let list = vec![Stream { name: "refuse".into(), ..now[0].clone() }, stream(2, false, "", false)];
        assert!(write(&client, "c", &now, &list).await.is_err());
        assert_eq!(read(&client.camera_streams("c").await.unwrap().used), now);
    }

    #[test]
    fn activity_says_what_became_of_each_stream() {
        let now = [stream(1, true, PRIMARY, true), stream(2, false, SECOND, false)];
        let list = [Stream { name: "Front".into(), live_mode: "Always".into(), ..now[0].clone() }, stream(3, false, SECOND, false)];
        assert_eq!(words(&now, &list, PRIMARY), ["Stream 1: name: \"Stream 1\" -> \"Front\"", "Front: liveMode: \"WhenNeeded\" -> \"Always\"", "Stream 3 added", "Stream 3: recording: none -> secondary", "Stream 2 removed"]);
    }

    #[tokio::test]
    async fn one_of_many_cameras_is_read_without_what_their_page_does_not_show() {
        let asked = Arc::new(Mutex::new(vec![]));
        let log = asked.clone();
        let base = stand_in(move |head, _| {
            let path = head.split_whitespace().nth(1).unwrap_or("").to_string();
            if path.contains("connect/token") {
                return (200, json!({ "access_token": "t", "expires_in": 3600 }).to_string());
            }
            log.lock().unwrap().push(path);
            (200, json!({ "data": { "name": "Gate", "relations": { "parent": { "type": "hardware", "id": "hw" } }, "recordingStorage": { "type": "storages", "id": "st" } } }).to_string())
        });
        let client = client(base);
        client.camera_details("cam", true).await.unwrap();
        let few = std::mem::take(&mut *asked.lock().unwrap());
        assert_eq!(few.len(), 6, "{few:?}");
        assert!(!few.iter().any(|p| ["storages", "privacyProtections", "hardwareDeviceEvents", "microphones"].iter().any(|part| p.contains(part))), "{few:?}");
        client.camera_details("cam", false).await.unwrap();
        assert!(asked.lock().unwrap().iter().any(|p| p.contains("storages/st")));
    }
}

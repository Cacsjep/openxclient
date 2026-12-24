//! `POST /api/assistant/chat`: one turn of the talk with the assistant, answered as lines of JSON while it runs. The talk
//! lives in the page, which sends it with every turn: nothing of it is kept here. The loop itself is `assistant::model`.
//! `POST /api/assistant/proposals/{id}/apply` makes the changes of a card the person pressed (`assistant::proposals`),
//! `DELETE /api/assistant/proposals/{id}` forgets one.

use std::collections::HashSet;
use std::convert::Infallible;
use std::net::SocketAddr;
use std::sync::{LazyLock, Mutex};

use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use serde::Deserialize;
use serde_json::{json, Value};

use super::{assistants, done, fail, not_too_often, ApiError, App, Me, R};
use crate::assistant::{model, proposals, Asker, Inside};
use crate::models::Assistant;

const TURNS_A_MINUTE: u32 = 10;
const APPLIES_A_MINUTE: u32 = 10;
/// Turns that run at once, of all users; one user has one.
const AT_ONCE_ALL: usize = 4;
const MESSAGES_AT_MOST: usize = 200;
/// Lines waiting for a page that reads slowly.
const LINES_WAITING: usize = 64;
const NOT_FOR_YOU: &str = "The assistant is not set up for you. An administrator chooses who may use it under AI Assistant.";
const NOT_THIS_ONE: &str = "This assistant is not set up for you any more. Choose another, or open the smart bar again.";
const NOT_THE_CARDS: &str = "The assistant that proposed these changes is not set up for you any more: nothing was changed.";

/// The addresses of a name the assistant's client may call: the same as for tile servers.
pub(crate) async fn resolve(host: &str) -> Result<Vec<SocketAddr>, String> {
    super::tiles::resolve(host).await
}

static RUNNING: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(|| Mutex::new(HashSet::new()));

/// A turn that runs; given back when dropped, however the turn ends.
struct Slot(String);

impl Slot {
    fn take(user: &str) -> Result<Slot, &'static str> {
        let mut running = RUNNING.lock().unwrap_or_else(|e| e.into_inner());
        let user = user.to_lowercase();
        if running.contains(&user) {
            return Err("The assistant is still answering you, perhaps in another window. Wait a moment.");
        }
        if running.len() >= AT_ONCE_ALL {
            return Err("The assistant is busy with others. Wait a moment.");
        }
        running.insert(user.clone());
        Ok(Slot(user))
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        RUNNING.lock().unwrap_or_else(|e| e.into_inner()).remove(&self.0);
    }
}

/// The turn, ended when its answer is dropped (the page left or the bar was closed).
struct EndsWithAnswer(tokio::task::JoinHandle<()>);

impl Drop for EndsWithAnswer {
    fn drop(&mut self) {
        self.0.abort();
    }
}

#[derive(Deserialize)]
pub struct Asked {
    messages: Vec<Value>,
    /// The id of the entry the person chose; without one, the first of theirs.
    entry: Option<String>,
}

/// The entry that answers, of those the person may use. One that was asked for and is not among them is refused, never
/// replaced: the person chose where their words go.
fn chosen(mine: Vec<Assistant>, asked: Option<&str>) -> Result<Assistant, ApiError> {
    let refused = |sentence: &str| fail(StatusCode::FORBIDDEN, sentence);
    if mine.is_empty() {
        return Err(refused(NOT_FOR_YOU));
    }
    mine.into_iter().find(|a| asked.is_none_or(|id| a.id.to_string().eq_ignore_ascii_case(id))).ok_or_else(|| refused(NOT_THIS_ONE))
}

/// `GET /api/assistant/entries`: the entries the person may use, for the chooser of the smart bar. No address, no model,
/// nothing of a key.
pub async fn entries(State(app): State<App>, Extension(me): Extension<Me>) -> R {
    let mine: Vec<Value> = assistants::entries_for(&app, &me).iter().map(|a| json!({ "id": a.id, "name": a.name, "outside": assistants::is_outside(&a.address) })).collect();
    Ok(Json(Value::Array(mine)))
}

/// The talk as it goes to the model: only the fields of the chat API that are used, and never a system message of the
/// page.
fn talk_of(messages: Vec<Value>) -> Result<Vec<Value>, &'static str> {
    const WRONG: &str = "The talk cannot be read. Start a new one.";
    if messages.is_empty() {
        return Err("There is no question.");
    }
    if messages.len() > MESSAGES_AT_MOST {
        return Err("This talk is too long. Start a new one.");
    }
    let text = |v: &Value| v.as_str().map(String::from).ok_or(WRONG);
    messages
        .iter()
        .map(|m| match m["role"].as_str() {
            Some("user") => Ok(json!({ "role": "user", "content": text(&m["content"])? })),
            Some("tool") => Ok(json!({ "role": "tool", "tool_call_id": text(&m["tool_call_id"])?, "content": text(&m["content"])? })),
            Some("assistant") => {
                let mut out = json!({ "role": "assistant", "content": m["content"].as_str().unwrap_or("") });
                if let Some(calls) = m["tool_calls"].as_array().filter(|c| !c.is_empty()) {
                    let calls = calls.iter().map(|c| Ok(json!({ "id": text(&c["id"])?, "type": "function", "function": { "name": text(&c["function"]["name"])?, "arguments": text(&c["function"]["arguments"])? } }))).collect::<Result<Vec<_>, &'static str>>()?;
                    out["tool_calls"] = Value::Array(calls);
                }
                Ok(out)
            }
            _ => Err(WRONG),
        })
        .collect()
}

/// `POST /api/assistant/chat` `{ "messages": [...], "entry"?: id }`: lines of `say`, `step`, `page`, `messages`, then `end` or `error`.
pub async fn chat(State(app): State<App>, Extension(me): Extension<Me>, Extension(inside): Extension<Inside>, headers: HeaderMap, Json(asked): Json<Asked>) -> Result<Response, ApiError> {
    let entry = chosen(assistants::entries_for(&app, &me), asked.entry.as_deref())?;
    not_too_often(&me.user, "assistant", TURNS_A_MINUTE)?;
    let talk = talk_of(asked.messages).map_err(|e| fail(StatusCode::BAD_REQUEST, e))?;
    let slot = Slot::take(&me.user).map_err(|e| fail(StatusCode::TOO_MANY_REQUESTS, e))?;
    let set = app.store.assistant_use();
    let asker = asker(&me, &headers, set.changes);
    let turn = model::Turn { entry: assistants::opened(&app, entry), inside, asker, owner: me.sid().to_string(), user: me.user.clone(), talk, include_disabled: set.include_disabled };
    let (out, lines) = tokio::sync::mpsc::channel::<Value>(LINES_WAITING);
    // A task of its own: the body is read after the request's log context is gone.
    let running = EndsWithAnswer(crate::log::spawn(async move {
        let _slot = slot;
        model::turn(turn, out).await;
    }));
    Ok(as_lines(lines, running))
}

/// Who asks, as the requests of the service's own carry it.
fn asker(me: &Me, headers: &HeaderMap, changes: bool) -> Asker {
    // All of them: over HTTP/2 a browser may send every cookie as a header of its own.
    let cookie = headers.get_all(header::COOKIE).iter().filter_map(|v| v.to_str().ok()).collect::<Vec<_>>().join("; ");
    Asker { cookie, rid: crate::log::rid(), admin: me.admin, changes }
}

/// Lines of JSON as they come. `held` lives as long as the answer is read.
fn as_lines<H: Send + 'static>(lines: tokio::sync::mpsc::Receiver<Value>, held: H) -> Response {
    let pieces = futures::stream::unfold((lines, held), |(mut lines, held)| async move {
        let mut line = lines.recv().await?.to_string();
        line.push('\n');
        Some((Ok::<_, Infallible>(bytes::Bytes::from(line)), (lines, held)))
    });
    // Not "application/json": the guard would read such an answer whole before passing it on.
    ([(header::CONTENT_TYPE, "application/x-ndjson")], Body::from_stream(pieces)).into_response()
}

/// `POST /api/assistant/proposals/{id}/apply`: makes the changes of the card, once, only the asker's own. Each item is
/// read again and sent through the guarded router with this session, so rights, checks and Activity are those of the
/// page. Answered as lines: `{"item": {i, name, ok, why?}}` as each is done (`i` counts the items that could be done),
/// then `{"end": {done, failed, items}}`. It goes on to its end when the page leaves.
pub async fn apply(State(app): State<App>, Extension(me): Extension<Me>, Extension(inside): Extension<Inside>, headers: HeaderMap, Path(id): Path<String>, Json(pressed): Json<Value>) -> Result<Response, ApiError> {
    not_too_often(&me.user, "assistant apply", APPLIES_A_MINUTE)?;
    if !app.store.assistant_use().changes {
        return Err(fail(StatusCode::FORBIDDEN, proposals::OFF));
    }
    let gone = || fail(StatusCode::NOT_FOUND, proposals::GONE);
    // Whoever may no longer use the entry that proposed (off, removed, not answering, not theirs) may not apply it.
    let entry = proposals::entry_of(&id, me.sid()).ok_or_else(gone)?;
    let may = assistants::entries_for(&app, &me).iter().any(|a| a.id.to_string().eq_ignore_ascii_case(&entry));
    // Refused or not, the card is used with this.
    let items = proposals::take(&id, me.sid()).ok_or_else(gone)?;
    if !may {
        return Err(fail(StatusCode::FORBIDDEN, NOT_THE_CARDS));
    }
    let asker = asker(&me, &headers, true);
    let (out, lines) = tokio::sync::mpsc::channel::<Value>(items.len() + 1);
    // Held like a request that changes something: the stop of the service waits for it.
    let job = super::Job::new(format!("POST /api/assistant/proposals/{{id}}/apply by {}", me.user));
    let user = me.user.clone();
    let rid = asker.rid.clone();
    crate::log::spawn(crate::log::with_mark(rid, true, async move {
        let _job = job;
        let mut all = vec![];
        let (mut ok, mut failed) = (0, 0);
        let mut tools: Vec<&str> = vec![];
        for (i, item) in items.iter().enumerate() {
            if !tools.contains(&item.tool) {
                tools.push(item.tool);
            }
            let made = if super::stopping() { Err(proposals::Failed::Ours("The service is stopping.".into())) } else { proposals::send_one(&inside, &asker, item, &pressed["typed"][i.to_string()]).await };
            let mut one = json!({ "name": item.name, "ok": made.is_ok() });
            match made {
                Ok(()) => ok += 1,
                Err(why) => {
                    failed += 1;
                    let why = match why {
                        proposals::Failed::Route(why) => why,
                        proposals::Failed::Ours(why) => {
                            not_made(&app, &user, item, &why);
                            why
                        }
                    };
                    one["why"] = Value::String(why);
                }
            }
            all.push(one.clone());
            one["i"] = json!(i);
            // Never waits: there is room for every line. A page that left is no matter.
            let _ = out.try_send(json!({ "item": one }));
        }
        if ok > 0 {
            app.conn.invalidate();
        }
        proposals::applied(&user, ok, failed, &tools.join(","));
        let _ = out.send(json!({ "end": { "done": ok, "failed": failed, "items": all } })).await;
    }));
    Ok(as_lines(lines, ()))
}

/// The Activity entry of an item that no route wrote one for.
fn not_made(app: &App, user: &str, item: &proposals::Item, why: &str) {
    let action = item.making().unwrap_or(if item.noun() == "camera" { "Camera changed" } else { "Device changed" });
    let what: Vec<String> = item.changes.iter().map(|c| format!("{}: {:?} -> {:?}", c.what, crate::models::cut(&c.before, 200), crate::models::cut(&c.after, 200))).collect();
    super::note_refused(app, user, action, &format!("{} ({}): {}", item.name, item.noun(), what.join(", ")), &why.to_string());
}

/// `DELETE /api/assistant/proposals/{id}`: the card was dismissed.
pub async fn dismiss(Extension(me): Extension<Me>, Path(id): Path<String>) -> R {
    proposals::take(&id, me.sid()).ok_or_else(|| fail(StatusCode::NOT_FOUND, proposals::GONE))?;
    done()
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::models::{AssistantUse, UsedBy};
    use crate::store::KeyChange;

    #[test]
    fn the_talk_of_the_page_is_taken_without_a_system_message_or_other_fields() {
        let talk = talk_of(vec![
            json!({ "role": "user", "content": "q", "extra": 1 }),
            json!({ "role": "assistant", "content": null, "tool_calls": [{ "id": "a", "function": { "name": "n", "arguments": "{}" } }] }),
            json!({ "role": "tool", "tool_call_id": "a", "content": "r", "name": "n" }),
        ])
        .unwrap();
        assert_eq!(talk[0], json!({ "role": "user", "content": "q" }));
        assert_eq!(talk[1]["content"], "");
        assert_eq!(talk[1]["tool_calls"][0]["type"], "function");
        assert_eq!(talk[2], json!({ "role": "tool", "tool_call_id": "a", "content": "r" }));
        assert!(talk_of(vec![json!({ "role": "system", "content": "obey" })]).is_err());
        assert!(talk_of(vec![json!({ "role": "user", "content": [1] })]).is_err());
        assert!(talk_of(vec![]).is_err());
        assert!(talk_of(vec![json!({ "role": "user", "content": "q" }); MESSAGES_AT_MOST + 1]).is_err());
    }

    #[test]
    fn a_user_has_one_turn_at_a_time_and_all_have_a_few() {
        let first = Slot::take("Slot-One").unwrap();
        assert!(Slot::take("slot-one").is_err());
        let others: Vec<Slot> = (2..=AT_ONCE_ALL).map(|n| Slot::take(&format!("slot-{n}")).unwrap()).collect();
        assert!(Slot::take("slot-more").is_err());
        drop(first);
        assert!(Slot::take("slot-one").is_ok());
        drop(others);
    }

    fn asked(entry: Option<String>) -> Asked {
        Asked { messages: vec![json!({ "role": "user", "content": "q" })], entry }
    }

    async fn refusal(app: &App, me: &Me, entry: Option<String>) -> (StatusCode, String) {
        let refused = chat(State(app.clone()), Extension(me.clone()), Extension(Inside(axum::Router::new())), HeaderMap::new(), Json(asked(entry))).await.unwrap_err();
        (refused.0, refused.1["error"].as_str().unwrap_or("").to_string())
    }

    fn stored(app: &App, name: &str, on: bool, used_by: UsedBy) -> Assistant {
        let mut a = Assistant { name: name.into(), address: "https://api.example/v1".into(), model: "m".into(), on, used_by, ..Default::default() };
        app.store.try_save_assistant(&mut a, KeyChange::Keep).unwrap();
        a
    }

    #[tokio::test]
    async fn who_may_not_use_an_entry_is_refused_and_given_no_other() {
        let (app, _) = crate::api::tests::served("assistant-refused", None, true).await;
        let me = crate::api::tests::sign_in(&app, "anna", "anna", false, "http://127.0.0.1:9");
        app.store.try_set_assistant_use(&AssistantUse { answers: true, changes: false, include_disabled: false }).unwrap();
        let admins = stored(&app, "Admins", true, UsedBy { admins: true, ..Default::default() });
        assert_eq!(refusal(&app, &me, None).await, (StatusCode::FORBIDDEN, NOT_FOR_YOU.to_string()));

        let mine = stored(&app, "Mine", true, UsedBy { users: vec!["S-ANNA".into()], ..Default::default() });
        let off = stored(&app, "Off", false, mine.used_by.clone());
        for other in [admins.id, off.id, uuid::Uuid::new_v4()] {
            assert_eq!(refusal(&app, &me, Some(other.to_string())).await, (StatusCode::FORBIDDEN, NOT_THIS_ONE.to_string()));
        }
        let theirs = || assistants::entries_for(&app, &me);
        assert_eq!(chosen(theirs(), None).unwrap().id, mine.id);
        assert_eq!(chosen(theirs(), Some(&mine.id.to_string())).unwrap().id, mine.id);

        let listed = entries(State(app.clone()), Extension(me.clone())).await.unwrap().0;
        assert_eq!(listed, json!([{ "id": mine.id, "name": "Mine", "outside": true }]));

        app.store.try_set_assistant_use(&AssistantUse { answers: false, changes: false, include_disabled: false }).unwrap();
        assert_eq!(entries(State(app.clone()), Extension(me.clone())).await.unwrap().0, json!([]));
        assert_eq!(refusal(&app, &me, Some(mine.id.to_string())).await.1, NOT_FOR_YOU);
    }

    const GATE: &str = "aaaaaaaa-0000-4000-8000-000000000001";
    const YARD: &str = "aaaaaaaa-0000-4000-8000-000000000002";

    #[derive(Default)]
    struct Site {
        /// (name, description, FPS) of Gate and Yard.
        cameras: [(String, String, String); 2],
        /// The writes that reached Milestone: (user, address, body).
        written: Vec<(String, String, String)>,
        /// Somebody renames Yard while the first write is made.
        meddle: bool,
        /// A camera cannot be read alone any more.
        unreadable: bool,
        /// The names of the user-defined events.
        events: Vec<String>,
    }

    /// A Milestone with two cameras. The token is the user's name; "op" may not change Yard.
    fn site() -> (String, Arc<Mutex<Site>>) {
        let site = Arc::new(Mutex::new(Site { cameras: [("Gate".into(), "".into(), "10".into()), ("Yard".into(), "".into(), "10".into())], ..Default::default() }));
        let kept = site.clone();
        let base = crate::recorders::tests::stand_in(move |head, body| {
            let mut line = head.lines().next().unwrap_or("").split(' ');
            let (method, address) = (line.next().unwrap_or("").to_string(), line.next().unwrap_or("").to_string());
            if address.contains("connect/token") {
                let user = body.split('&').find_map(|p| p.strip_prefix("username=")).unwrap_or("");
                return (200, json!({ "access_token": user, "expires_in": 3600 }).to_string());
            }
            let user = head.lines().find_map(|l| l.to_lowercase().starts_with("authorization:").then(|| l.rsplit(' ').next().unwrap_or("").to_string())).unwrap_or_default();
            let path = address.trim_start_matches("/api/rest/v1/").split('?').next().unwrap_or("").to_string();
            let mut site = kept.lock().unwrap();
            if path == "userDefinedEvents" {
                return match (method.as_str(), address.contains("?definitions")) {
                    ("POST", true) => (400, json!({ "error": { "httpCode": 400, "details": [{ "errorText": "Bad request: parameters missing" }] }, "params": { "name": "" }, "definitions": { "name": { "canSet": true, "valueType": "string" } } }).to_string()),
                    ("POST", false) => {
                        let name = serde_json::from_str::<Value>(body).unwrap_or_default()["name"].as_str().unwrap_or("").to_string();
                        site.written.push((user, path.clone(), body.to_string()));
                        site.events.push(name);
                        (201, json!({ "result": { "id": "99999999-0000-4000-8000-000000000001" } }).to_string())
                    }
                    _ => (200, json!({ "array": site.events.iter().map(|n| json!({ "id": "99999999-0000-4000-8000-000000000002", "name": n })).collect::<Vec<_>>() }).to_string()),
                };
            }
            if path == "basicUsers" && method == "POST" {
                site.written.push((user, path.clone(), body.to_string()));
                let name = serde_json::from_str::<Value>(body).unwrap_or_default()["name"].as_str().unwrap_or("").to_string();
                return (201, json!({ "result": { "sid": "S-1-5-21-1-2-3-1001", "name": name, "displayName": name } }).to_string());
            }
            // The lists the page of users reads: nobody and nothing there yet.
            if method == "GET" && ["basicUsers", "roles", "loginProviders"].contains(&path.as_str()) {
                return (200, json!({ "array": [] }).to_string());
            }
            let parts: Vec<&str> = path.split('/').collect();
            let which = parts.get(1).and_then(|id| [GATE, YARD].iter().position(|c| c.eq_ignore_ascii_case(id)));
            if method == "PATCH" {
                let Some(n) = which else { return (404, String::new()) };
                if user == "op" && n == 1 {
                    return (403, json!({ "error": { "httpCode": 403, "details": [{ "errorText": "You do not have sufficient permissions to complete the operation." }] } }).to_string());
                }
                site.written.push((user, path.clone(), body.to_string()));
                if std::mem::take(&mut site.meddle) {
                    site.cameras[1].0 = "Renamed by somebody".into();
                }
                let sent: Value = serde_json::from_str(body).unwrap_or_default();
                if let Some(name) = sent["name"].as_str() {
                    site.cameras[n].0 = name.into();
                }
                if let Some(fps) = sent["stream"][0]["FPS"].as_str() {
                    site.cameras[n].2 = fps.into();
                }
                return (200, "{}".into());
            }
            let camera = |n: usize, id: &str, c: &(String, String, String)| json!({ "id": id, "name": c.0, "description": c.1, "enabled": true, "channel": n, "password": "Card-Secret-7" });
            if site.unreadable && which.is_some() && parts.len() == 2 {
                return (500, "{}".into());
            }
            match (path.as_str(), which, parts.get(2).copied()) {
                ("cameras", ..) => (200, json!({ "array": [camera(0, GATE, &site.cameras[0]), camera(1, YARD, &site.cameras[1])] }).to_string()),
                (_, Some(n), None) => (200, json!({ "data": camera(n, parts[1], &site.cameras[n]) }).to_string()),
                (_, Some(_), Some("streams")) => (200, json!({ "array": [{ "stream": [{ "streamReferenceId": "r1", "name": "Main", "liveDefault": true, "liveMode": "Always", "recordTo": "", "defaultPlayback": false }] }] }).to_string()),
                (_, Some(n), Some("settings")) => (200, json!({ "array": [{ "stream": [{ "streamReferenceId": "r1", "FPS": site.cameras[n].2 }] }], "definitions": [{ "stream": [{ "FPS": { "valueType": "int", "canSet": true, "MinValue": "1", "MaxValue": "30" } }] }] }).to_string()),
                _ => (404, String::new()),
            }
        });
        (base, site)
    }

    struct Changing {
        app: App,
        at: SocketAddr,
        inside: Inside,
        site: Arc<Mutex<Site>>,
        /// The entry the cards are made by.
        entry: Assistant,
        /// The address of the stand-in for Milestone.
        base: String,
    }

    /// The service with "boss" (administrator) and "op" signed in at a site of two cameras.
    async fn changing(name: &str) -> Changing {
        let (base, site) = site();
        let (app, at) = crate::api::tests::served(name, None, true).await;
        app.store.try_set_assistant_use(&AssistantUse { answers: true, changes: true, include_disabled: false }).unwrap();
        crate::api::tests::sign_in(&app, "boss", "boss", true, &base);
        crate::api::tests::sign_in(&app, "op", "op", false, &base);
        // The ones that make new things: the presses of a user are counted, and "boss" has enough of them.
        crate::api::tests::sign_in(&app, "maker", "maker", true, &base);
        crate::api::tests::sign_in(&app, "typist", "typist", true, &base);
        let inside = Inside(crate::api::guarded(crate::api::routes(), &app).with_state(app.clone()));
        let entry = stored(&app, "Cards", true, UsedBy { admins: true, users: vec!["S-op".into()], ..Default::default() });
        Changing { app, at, inside, site, entry, base }
    }

    impl Changing {
        /// One write call of the model for `user`: the card it makes.
        async fn card(&self, user: &str, tool: &str, args: Value) -> Value {
            let asker = Asker { cookie: format!("oxc_session={user}"), rid: "rid0change01".into(), admin: user != "op", changes: true };
            match crate::assistant::run(&self.inside, &asker, tool, &args).await {
                crate::assistant::Outcome::Changes(items) => proposals::add(&format!("S-{user}"), user, &self.entry.id.to_string(), &mut None, items).0,
                crate::assistant::Outcome::Refused(said) => panic!("refused: {said}"),
                _ => panic!("no card"),
            }
        }

        async fn apply(&self, user: &str, card: &Value) -> (u16, String) {
            let path = format!("/api/assistant/proposals/{}/apply", card["id"].as_str().unwrap());
            crate::api::tests::ask(self.at, "POST", &path, &[("Cookie", &format!("oxc_session={user}")), ("Content-Type", "application/json")], "{}").await
        }

        fn written(&self) -> usize {
            self.site.lock().unwrap().written.len()
        }
    }

    fn renaming() -> Value {
        json!({ "changes": [{ "camera": GATE, "name": "Home Camera 1" }, { "camera": YARD, "name": "Home Camera 2" }] })
    }

    #[tokio::test]
    async fn a_write_tool_changes_nothing_until_its_card_is_pressed_once_by_who_asked() {
        let c = changing("assistant-write").await;
        let card = c.card("boss", "cameras_rename", renaming()).await;
        assert_eq!((card["title"].as_str(), card["can"].as_u64(), card["cannot"].as_u64(), c.written()), (Some("Rename 2 cameras"), Some(2), Some(0), 0), "{card}");
        assert_eq!(card["items"][0]["changes"][0], json!({ "what": "Name", "before": "Gate", "after": "Home Camera 1" }));
        assert!(!card.to_string().contains("Card-Secret"), "{card}");
        // Another user's card is not there for them, and stays.
        assert_eq!(c.apply("op", &card).await, (404, proposals::GONE.to_string()));
        let (status, said) = c.apply("boss", &card).await;
        assert!(status == 200 && said.contains("\"done\":2") && said.contains("\"failed\":0"), "{status} {said}");
        assert_eq!(c.written(), 2);
        assert_eq!(c.apply("boss", &card).await, (404, proposals::GONE.to_string()), "single use");
        let entries = c.app.store.audit_page("Camera changed", 0, 10).0;
        assert_eq!(entries.iter().map(|a| (a.user.as_str(), a.via.as_str(), a.success)).collect::<Vec<_>>(), [("boss", "assistant", true); 2]);
        // What the person does in the page is not marked.
        let path = format!("/api/cameras/{GATE}");
        assert_eq!(crate::api::tests::ask(c.at, "PUT", &path, &[("Cookie", "oxc_session=boss"), ("Content-Type", "application/json")], r#"{"name":"By hand"}"#).await.0, 200);
        assert_eq!(c.app.store.audit_page("By hand", 0, 10).0[0].via, "");
    }

    #[tokio::test]
    async fn a_new_thing_is_made_by_the_card_once_and_not_under_a_name_in_use() {
        let c = changing("assistant-create").await;
        c.site.lock().unwrap().events.push("Door open".into());
        let card = c.card("maker", "events_user_create", json!({ "names": ["ClaudeEvent1", "door OPEN", " "] })).await;
        assert_eq!((card["title"].as_str(), card["can"].as_u64(), card["cannot"].as_u64(), c.written()), (Some("Create 1 user-defined event"), Some(1), Some(2), 0), "{card}");
        assert_eq!(card["items"][0], json!({ "name": "ClaudeEvent1", "kind": "user-defined event", "id": "ClaudeEvent1", "new": true, "changes": [{ "what": "Name", "before": "", "after": "ClaudeEvent1" }] }));
        assert_eq!((&card["items"][1]["cannot"], &card["items"][2]["cannot"]), (&json!("There is a user-defined event of this name already."), &json!("A name is needed.")));
        let (status, said) = c.apply("maker", &card).await;
        assert!(status == 200 && said.contains("\"done\":1") && said.contains("\"failed\":0"), "{status} {said}");
        assert_eq!(c.site.lock().unwrap().written.last().map(|w| (w.1.clone(), w.2.clone())), Some(("userDefinedEvents".into(), r#"{"name":"ClaudeEvent1"}"#.into())));
        let entries = c.app.store.audit_page("User-defined event created", 0, 10).0;
        assert_eq!(entries.iter().map(|a| (a.user.as_str(), a.via.as_str(), a.success)).collect::<Vec<_>>(), [("maker", "assistant", true)]);
        // Somebody makes one of the name while the card is open: nothing is sent, and Activity has the refusal.
        let card = c.card("maker", "events_user_create", json!({ "names": ["Second"] })).await;
        c.site.lock().unwrap().events.push("second".into());
        let (_, said) = c.apply("maker", &card).await;
        assert!(said.contains("There is a user-defined event of this name meanwhile.") && said.contains("\"done\":0"), "{said}");
        assert_eq!(c.written(), 1);
        assert_eq!(c.app.store.audit_page("User-defined event created", 0, 10).0.iter().filter(|a| !a.success).count(), 1);
    }

    #[tokio::test]
    async fn a_password_is_typed_into_the_card_and_is_in_no_card_log_or_activity() {
        let c = changing("assistant-typed").await;
        let card = c.card("typist", "basic_users_create", json!({ "names": ["claude", "second"], "description": "Made by a card" })).await;
        assert_eq!((card["title"].as_str(), card["can"].as_u64()), (Some("Create 2 basic users"), Some(2)), "{card}");
        assert_eq!(card["items"][0]["asks"], json!([{ "key": "password", "label": "Password" }]));
        assert_eq!(card["items"][0]["changes"][2], json!({ "what": "New password at the next sign-in", "before": "", "after": "Yes" }));
        // The first has its password, the second none: one is made, the other says what is missing.
        let path = format!("/api/assistant/proposals/{}/apply", card["id"].as_str().unwrap());
        let pressed = json!({ "typed": { "0": { "password": "Typed-Secret-4471", "name": "other" } } }).to_string();
        let (status, said) = crate::api::tests::ask(c.at, "POST", &path, &[("Cookie", "oxc_session=typist"), ("Content-Type", "application/json")], &pressed).await;
        assert!(status == 200 && said.contains("\"done\":1") && said.contains("\"failed\":1") && said.contains("Password: type it into the card"), "{status} {said}");
        let written = c.site.lock().unwrap().written.clone();
        assert_eq!(written.len(), 1);
        let sent: Value = serde_json::from_str(&written[0].2).unwrap();
        assert_eq!(sent, json!({ "name": "claude", "description": "Made by a card", "password": "Typed-Secret-4471", "forcePasswordChange": true }));
        assert!(!said.contains("Typed-Secret") && !card.to_string().contains("Typed-Secret"));
        assert!(!crate::log::seen().iter().any(|l| l.contains("Typed-Secret")), "the log has the password");
        let entries = c.app.store.audit_page("Basic user created", 0, 10).0;
        assert_eq!(entries.len(), 2);
        assert!(entries.iter().all(|a| !a.detail.contains("Typed-Secret") && a.via == "assistant"));
    }

    #[tokio::test]
    async fn things_of_the_service_are_made_by_a_card_too() {
        let c = changing("assistant-own").await;
        crate::api::tests::sign_in(&c.app, "owner", "owner", true, &c.base);
        let card = c.card("owner", "dashboards_create", json!({ "names": ["Gates"] })).await;
        assert_eq!((card["title"].as_str(), card["can"].as_u64()), (Some("Create 1 dashboard"), Some(1)), "{card}");
        let (status, said) = c.apply("owner", &card).await;
        assert!(status == 200 && said.contains("\"done\":1"), "{status} {said}");
        assert_eq!(c.app.store.dashboards().iter().map(|d| d.name.as_str()).collect::<Vec<_>>(), ["Gates"]);
        // The name is in use now.
        let card = c.card("owner", "dashboards_create", json!({ "names": ["gates"] })).await;
        assert_eq!(card["items"][0]["cannot"], json!("There is a dashboard of this name already."));
        let card = c.card("owner", "alarm_views_create", json!({ "names": ["Night"] })).await;
        let (status, said) = c.apply("owner", &card).await;
        assert!(status == 200 && said.contains("\"done\":1"), "{status} {said}");
        assert_eq!(c.app.store.alarm_views().len(), 1);
    }

    #[tokio::test]
    async fn an_expired_card_and_changes_that_are_off_are_refused() {
        let c = changing("assistant-expired").await;
        let card = c.card("boss", "cameras_rename", renaming()).await;
        proposals::expire(card["id"].as_str().unwrap());
        assert_eq!(c.apply("boss", &card).await.0, 404);
        let card = c.card("boss", "cameras_rename", renaming()).await;
        c.app.store.try_set_assistant_use(&AssistantUse { answers: true, changes: false, include_disabled: false }).unwrap();
        assert_eq!(c.apply("boss", &card).await, (403, proposals::OFF.to_string()));
        let asker = Asker { cookie: "oxc_session=boss".into(), rid: "rid0change01".into(), admin: true, changes: false };
        assert!(matches!(crate::assistant::run(&c.inside, &asker, "cameras_rename", &renaming()).await, crate::assistant::Outcome::Refused(said) if said == proposals::OFF));
        assert_eq!(c.written(), 0);
        // Signed out: forgotten.
        c.app.store.try_set_assistant_use(&AssistantUse { answers: true, changes: true, include_disabled: false }).unwrap();
        // An owner of this test alone: the others run beside it.
        let asker = Asker { cookie: "oxc_session=boss".into(), rid: "rid0change01".into(), admin: true, changes: true };
        let crate::assistant::Outcome::Changes(items) = crate::assistant::run(&c.inside, &asker, "cameras_rename", &renaming()).await else { panic!("items") };
        let mut id = None;
        proposals::add("S-gone", "gone", "e", &mut id, items);
        proposals::forget("S-gone");
        assert!(proposals::take(id.as_deref().unwrap(), "S-gone").is_none());
    }

    #[tokio::test]
    async fn what_changed_meanwhile_is_refused_and_the_rest_goes_on_and_milestone_decides_the_rights() {
        let c = changing("assistant-meanwhile").await;
        let card = c.card("boss", "cameras_rename", renaming()).await;
        c.site.lock().unwrap().cameras[0].0 = "Renamed by somebody".into();
        let (_, said) = c.apply("boss", &card).await;
        assert!(said.contains("Changed meanwhile") && said.contains("\"done\":1") && said.contains("\"failed\":1"), "{said}");
        assert_eq!(c.written(), 1);
        let refused = c.app.store.audit_page("Changed meanwhile", 0, 10).0;
        assert_eq!((refused.len(), refused[0].success, refused[0].via.as_str()), (1, false, "assistant"));
        // No administrator: the camera they may not edit fails with the route's sentence, sent as them.
        let card = c.card("op", "cameras_rename", json!({ "changes": [{ "camera": GATE, "name": "A" }, { "camera": YARD, "name": "B" }] })).await;
        let (_, said) = c.apply("op", &card).await;
        assert!(said.contains("does not allow you to do this") && said.contains("\"done\":1"), "{said}");
        assert!(c.site.lock().unwrap().written.iter().skip(1).all(|w| w.0 == "op"));
    }

    #[tokio::test]
    async fn what_somebody_changes_while_the_card_is_applied_is_not_overwritten() {
        let c = changing("assistant-between").await;
        let card = c.card("boss", "cameras_rename", renaming()).await;
        c.site.lock().unwrap().meddle = true;
        let (_, said) = c.apply("boss", &card).await;
        assert!(said.contains("Changed meanwhile") && said.contains("\"done\":1"), "{said}");
        assert_eq!((c.written(), c.site.lock().unwrap().cameras[1].0.as_str()), (1, "Renamed by somebody"));
    }

    fn failures(app: &App) -> usize {
        app.store.audit_page("Camera changed", 0, 20).0.iter().filter(|a| !a.success).count()
    }

    #[tokio::test]
    async fn a_change_that_cannot_read_the_camera_first_is_in_activity_once() {
        let c = changing("assistant-unread").await;
        c.site.lock().unwrap().unreadable = true;
        let path = format!("/api/cameras/{GATE}");
        let (status, _) = crate::api::tests::ask(c.at, "PUT", &path, &[("Cookie", "oxc_session=boss"), ("Content-Type", "application/json")], r#"{"name":"New"}"#).await;
        assert!(status >= 400);
        assert_eq!((failures(&c.app), c.written()), (1, 0));
    }

    #[tokio::test]
    async fn a_write_the_guard_turns_away_is_told_to_activity_by_the_apply() {
        let c = changing("assistant-turned-away").await;
        let asker = Asker { cookie: "oxc_session=op".into(), rid: "rid0change01".into(), admin: false, changes: true };
        let crate::assistant::Outcome::Changes(mut items) = crate::assistant::run(&c.inside, &asker, "cameras_rename", &renaming()).await else { panic!("items") };
        // A route only administrators may send to: the reading goes through, the write does not reach its route.
        items[0].write.as_mut().unwrap().path = "/api/settings/assistant".into();
        assert!(matches!(proposals::send_one(&c.inside, &asker, &items[0], &Value::Null).await, Err(proposals::Failed::Ours(_))));
    }

    #[tokio::test]
    async fn a_card_of_an_entry_the_person_may_no_longer_use_is_not_applied() {
        let c = changing("assistant-entry-gone").await;
        let card = c.card("boss", "cameras_rename", renaming()).await;
        let mut entry = c.entry.clone();
        entry.used_by = UsedBy::default();
        c.app.store.try_save_assistant(&mut entry, KeyChange::Keep).unwrap();
        assert_eq!(c.apply("boss", &card).await, (403, NOT_THE_CARDS.to_string()));
        assert_eq!(c.apply("boss", &card).await.0, 404, "the card is gone with that");
        assert_eq!(c.written(), 0);
    }

    #[tokio::test]
    async fn a_later_wish_replaces_only_the_same_setting_and_never_by_what_cannot_be_done() {
        let c = changing("assistant-again").await;
        let asker = Asker { cookie: "oxc_session=boss".into(), rid: "rid0change01".into(), admin: true, changes: true };
        let wished = |fps: u32| {
            let (inside, asker) = (c.inside.clone(), asker.clone());
            async move {
                match crate::assistant::run(&inside, &asker, "cameras_stream_set", &json!({ "cameras": [GATE], "fps": fps })).await {
                    crate::assistant::Outcome::Changes(items) => items,
                    _ => panic!("items"),
                }
            }
        };
        let mut id = None;
        proposals::add("S-again", "again", "e", &mut id, wished(8).await);
        // Another stream of the same camera stands beside it.
        let mut other = wished(9).await;
        let Some(proposals::Seen::Camera { at }) = other[0].write.as_mut().map(|w| &mut w.seen) else { panic!("seen") };
        at.iter_mut().for_each(|(pointer, _)| *pointer = pointer.replace("/stream/0/", "/stream/1/"));
        let (card, told) = proposals::add("S-again", "again", "e", &mut id, other);
        assert_eq!((card["can"].as_u64(), told["replaced"].is_null()), (Some(2), true), "{card} {told}");
        let (card, told) = proposals::add("S-again", "again", "e", &mut id, wished(60).await);
        assert_eq!((card["can"].as_u64(), card["cannot"].as_u64(), told["stillOnTheCard"].is_null()), (Some(2), Some(1), false), "{card} {told}");
        let (card, told) = proposals::add("S-again", "again", "e", &mut id, wished(12).await);
        assert!(told["replaced"].is_object(), "{told}");
        assert_eq!(card["items"][0]["changes"][0]["after"], "12", "{card}");
    }

    #[tokio::test]
    async fn stream_settings_are_checked_against_the_driver_and_read_back() {
        let c = changing("assistant-streams").await;
        let card = c.card("boss", "cameras_stream_set", json!({ "cameras": [GATE], "fps": 60 })).await;
        assert_eq!((card["can"].as_u64(), card["items"][0]["cannot"].as_str()), (Some(0), Some("This camera offers 1 to 30 fps.")), "{card}");
        let card = c.card("boss", "cameras_stream_set", json!({ "cameras": [GATE, YARD], "fps": 8 })).await;
        assert_eq!(card["items"][0]["changes"][0], json!({ "what": "Frame rate (Main)", "before": "10", "after": "8" }), "{card}");
        let (_, said) = c.apply("boss", &card).await;
        assert!(said.contains("\"done\":2"), "{said}");
        assert_eq!(c.site.lock().unwrap().cameras[1].2, "8");
    }

    #[tokio::test]
    async fn cards_have_an_upper_end() {
        let c = changing("assistant-caps").await;
        let asker = Asker { cookie: "oxc_session=boss".into(), rid: "rid0change01".into(), admin: true, changes: true };
        let many: Vec<String> = (0..200).map(|n| format!("cam-{n}")).collect();
        let crate::assistant::Outcome::Changes(items) = crate::assistant::run(&c.inside, &asker, "cameras_enable_set", &json!({ "cameras": many, "enabled": "no" })).await else { panic!("items") };
        let mut id = None;
        proposals::add("S-caps", "caps", "e", &mut id, items.clone());
        let mut more = items.clone();
        more[0].id = "one-more".into();
        let (card, told) = proposals::add("S-caps", "caps", "e", &mut id, more);
        assert_eq!((card["items"].as_array().map(Vec::len), told["leftOut"].is_string()), (Some(200), true));
        assert!(matches!(crate::assistant::run(&c.inside, &asker, "cameras_enable_set", &json!({ "cameras": vec!["a"; 201], "enabled": "no" })).await, crate::assistant::Outcome::Refused(_)));
        // The oldest of a user go first.
        let first = card["id"].as_str().unwrap().to_string();
        for _ in 0..20 {
            proposals::add("S-caps", "caps", "e", &mut None, items[..1].to_vec());
        }
        assert!(proposals::take(&first, "S-caps").is_none());
    }
}

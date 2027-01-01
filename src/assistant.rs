//! The assistant: what a language model may do here, and how one of its calls is carried out. A tool is a route
//! of the service, sent through the guarded router with the session of the person who asks, never a call of a
//! handler: who may what (`admin_only`, the rights of Milestone, the limits) is decided where it is for the page.
//! The catalogue is in `assistant\tools.rs`, the talk with the model in `assistant\model.rs`.

use std::convert::Infallible;

use axum::extract::Request;
use axum::http::{header, Method};
use axum::response::Response;
use serde_json::{json, Map, Value};

mod claude;
pub mod model;
pub mod proposals;
pub mod tools;

pub use tools::{tool, AREAS};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Class {
    /// Answers a question and changes nothing.
    Read,
    /// Run by the open page: changes only what this browser shows.
    Page,
    /// A change: never made for the model. It becomes items of a proposal (`proposals`), sent when the person presses
    /// the card.
    Write,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Place {
    Path,
    Query,
    Body,
}

#[derive(Clone, Copy, Debug)]
pub enum Kind {
    /// A string, at most 500 characters.
    Text,
    /// A GUID (or a SID for users): only [0-9A-Za-z-], at most 200.
    Id,
    /// An integer.
    Whole,
    /// One of these words.
    OneOf(&'static [&'static str]),
    /// A list of at most 64 strings (Query: joined with commas).
    Texts,
    /// A list of at most 64 ids (Query: joined with commas).
    Ids,
    /// A time as RFC 3339 text, handed on as text.
    Moment,
    /// Named groups of rows: at most 12 of `{title, note?, rows, open?}`, at most 64 rows in all.
    Groups,
    /// 2 to 6 of `{label, value, tone?}`.
    Figures,
    /// A number.
    Number,
    /// A list of 1 to 200 ids: what one write is for.
    Targets,
    /// A list of 1 to 200 of `{id, value}`, the two keys named here: a new value for each thing.
    Changes { id: &'static str, value: &'static str },
}

#[derive(Clone, Copy, Debug)]
pub struct Param {
    pub name: &'static str,
    pub place: Place,
    pub kind: Kind,
    pub needed: bool,
    pub about: &'static str,
}

#[derive(Clone, Copy, Debug)]
pub struct Tool {
    /// The name in the catalogue, e.g. "camera_get".
    pub name: &'static str,
    pub area: &'static str,
    /// For the model: what it answers and when to use it.
    pub about: &'static str,
    /// For the person, the grey line of a step: past tense, no full stop.
    pub says: &'static str,
    pub class: Class,
    /// "GET" for a read, "PUT" for a write; "" for a page tool.
    pub method: &'static str,
    /// The template of `routes()`; "" for a page tool.
    pub path: &'static str,
    pub takes: &'static [Param],
    /// Keys taken out of the answer, at any depth, before a model sees it (besides the general ones).
    pub hide: &'static [&'static str],
    /// Offered in every request; the others once their area was opened.
    pub core: bool,
}

/// A route that is no tool, and why: (method, template as in `routes()`, why).
pub type NotTool = (&'static str, &'static str, &'static str);

/// The tools of a request to the model: the core ones and those of the areas opened so far. A route that is
/// for administrators only is not offered to others: the guard would refuse it anyway. Write tools only while
/// `changes` are proposed.
pub fn offered(areas_open: &[String], admin: bool, changes: bool) -> Vec<&'static Tool> {
    tools::all()
        .filter(|t| t.core || areas_open.iter().any(|a| a == t.area))
        .filter(|t| changes || t.class != Class::Write)
        .filter(|t| admin || t.path.is_empty() || !crate::api::admin_only(&Method::GET, t.path))
        .collect()
}

fn schema(kind: Kind) -> Value {
    match kind {
        Kind::Text => json!({ "type": "string", "maxLength": TEXT_AT_MOST }),
        Kind::Id => json!({ "type": "string", "maxLength": ID_AT_MOST }),
        Kind::Whole => json!({ "type": "integer" }),
        Kind::OneOf(words) => json!({ "type": "string", "enum": words }),
        Kind::Texts => json!({ "type": "array", "items": { "type": "string", "maxLength": TEXT_AT_MOST }, "maxItems": LIST_AT_MOST }),
        Kind::Ids => json!({ "type": "array", "items": { "type": "string", "maxLength": ID_AT_MOST }, "maxItems": LIST_AT_MOST }),
        Kind::Moment => json!({ "type": "string", "format": "date-time" }),
        Kind::Groups => json!({ "type": "array", "maxItems": GROUPS_AT_MOST, "items": { "type": "object", "additionalProperties": false, "required": ["title", "rows"], "properties": {
            "title": { "type": "string", "maxLength": TITLE_AT_MOST },
            "note": { "type": "string", "maxLength": NOTE_AT_MOST },
            "rows": { "type": "array", "items": { "type": "string", "maxLength": TEXT_AT_MOST }, "maxItems": LIST_AT_MOST },
            "open": { "type": "boolean" },
        } } }),
        Kind::Figures => json!({ "type": "array", "minItems": FIGURES.start(), "maxItems": FIGURES.end(), "items": { "type": "object", "additionalProperties": false, "required": ["label", "value"], "properties": {
            "label": { "type": "string", "maxLength": LABEL_AT_MOST },
            "value": { "type": "number" },
            "tone": { "type": "string", "enum": TONES },
        } } }),
        Kind::Number => json!({ "type": "number" }),
        Kind::Targets => json!({ "type": "array", "minItems": 1, "maxItems": proposals::ITEMS_AT_MOST, "items": { "type": "string", "maxLength": ID_AT_MOST } }),
        Kind::Changes { id, value } => {
            let mut one = json!({ "type": "object", "additionalProperties": false, "required": [id, value], "properties": {} });
            one["properties"][id] = json!({ "type": "string", "maxLength": ID_AT_MOST });
            one["properties"][value] = json!({ "type": "string", "maxLength": TEXT_AT_MOST });
            json!({ "type": "array", "minItems": 1, "maxItems": proposals::ITEMS_AT_MOST, "items": one })
        }
    }
}

fn function(name: &str, about: &str, takes: &[Param]) -> Value {
    let properties: Map<String, Value> = takes.iter().map(|p| {
        let mut one = schema(p.kind);
        one["description"] = p.about.into();
        (p.name.to_string(), one)
    }).collect();
    let needed: Vec<&str> = takes.iter().filter(|p| p.needed).map(|p| p.name).collect();
    json!({ "type": "function", "function": { "name": name, "description": about, "parameters": { "type": "object", "properties": properties, "required": needed, "additionalProperties": false } } })
}

/// The field `tools` of a chat request. `tools_open` comes first: it has no route, the loop answers it.
pub fn as_openai(tools: &[&'static Tool]) -> Value {
    let names: Vec<&str> = AREAS.iter().map(|(name, _)| *name).collect();
    let areas: Vec<String> = AREAS.iter().map(|(name, about)| format!("{name}: {about}")).collect();
    let open = json!({ "type": "function", "function": {
        "name": "tools_open",
        "description": format!("Offers the tools of one more area from the next step on. Call it first whenever the tools at hand cannot answer or do what is asked, before you say that you cannot. Areas: {}", areas.join(" ")),
        "parameters": { "type": "object", "properties": { "area": { "type": "string", "enum": names } }, "required": ["area"], "additionalProperties": false },
    } });
    std::iter::once(open).chain(tools.iter().map(|t| function(t.name, t.about, t.takes))).collect()
}

/// The guarded router without the fallback of the page. It is put on the requests of the served router, so a
/// request sent through it carries none: a tool can never reach the loop of the assistant again.
#[derive(Clone)]
pub struct Inside(pub axum::Router);

/// Put on every request the service sends itself for the assistant, never by a browser: what Activity writes for it
/// is marked "through the assistant" (4.4).
#[derive(Clone, Copy)]
pub struct Through;

/// Who asks: the `Cookie` header of their request, the request id of the turn, whether they administer, and whether
/// changes may be proposed (the setting).
#[derive(Clone)]
pub struct Asker {
    pub cookie: String,
    pub rid: String,
    pub admin: bool,
    pub changes: bool,
}

pub enum Outcome {
    /// What the route answered, with the hidden keys out.
    Answer(Value),
    /// `{"tool": name, "args": {...}}`, checked, for the page to run.
    Page(Value),
    /// A sentence: unknown tool, bad argument, what the route's `error` said, too large.
    Refused(String),
    /// What a write tool stands for. Nothing was changed.
    Changes(Vec<proposals::Item>),
}

const TEXT_AT_MOST: usize = 500;
const ID_AT_MOST: usize = 200;
const LIST_AT_MOST: usize = 64;
const GROUPS_AT_MOST: usize = 12;
const TITLE_AT_MOST: usize = 100;
const NOTE_AT_MOST: usize = 200;
const FIGURES: std::ops::RangeInclusive<usize> = 2..=6;
const LABEL_AT_MOST: usize = 40;
const TONES: [&str; 4] = ["good", "warn", "bad", "info"];
/// The largest answer of a route that is read at all.
const ANSWER_AT_MOST: usize = 256 * 1024;
/// The same for what the service reads itself for a proposal and no model sees: a list of devices of a large site.
const OWN_AT_MOST: usize = 8 * 1024 * 1024;
/// Added to a 404 of a tool that takes an id: a small model passes the name.
const NOT_AN_ID: &str = "Nothing has this id: if you passed a name, look its id up with things_find and call again. Do not tell the person that it no longer exists.";
const NOT_A_ROLE: &str = "No role has this id or this whole name. Look it up with things_find (kinds: role), which also finds a name typed slightly wrong, and call again with the id. Do not tell the person that it no longer exists.";
const TOO_MUCH: &str = "The answer is too much, ask for less: one thing, a smaller part or a filter.";

/// Carries out one call of the model. What the model sent is outside text: checked against what the tool
/// takes before anything is built of it.
pub async fn run(inside: &Inside, asker: &Asker, name: &str, args: &Value) -> Outcome {
    let Some(tool) = tool(name) else { return Outcome::Refused(format!("There is no tool {}.", crate::models::cut(name, 80))) };
    let args = match checked(tool, args) {
        Ok(args) => args,
        Err(said) => return Outcome::Refused(said),
    };
    // A model that was offered nothing of another kind can still name it: a guard sees to the rights, not to this.
    if tool.class == Class::Page {
        let args = match by_name(inside, asker, tool.name, args).await {
            Ok(args) => args,
            Err(said) => return Outcome::Refused(said),
        };
        if let Some(said) = not_there(inside, asker, tool.name, &args).await {
            return Outcome::Refused(said);
        }
        return Outcome::Page(json!({ "tool": tool.name, "args": args }));
    }
    if tool.class == Class::Write {
        if !asker.changes {
            return Outcome::Refused(proposals::OFF.into());
        }
        return match proposals::plan(inside, asker, tool, &args).await {
            Ok(items) => Outcome::Changes(items),
            Err(said) => Outcome::Refused(said),
        };
    }
    let request = match request(tool, asker, &args) {
        Ok(request) => request,
        Err(said) => return Outcome::Refused(said),
    };
    match call(inside.0.clone(), request).await {
        Ok(response) => answer(tool, response).await,
        Err(never) => match never {},
    }
}

/// The page tools that show a thing by its id: (tool, argument, what it is, the page's own list of what the person can
/// be shown, the key of the things in it).
const SHOWN: &[(&str, &str, &str, &str, &str)] = &[
    ("page_camera_open", "cameras", "camera", "/api/viewing/cameras", "cameras"),
    ("page_group_open", "group", "camera group", "/api/viewing/cameras", "groups"),
    ("page_view_open", "view", "view", "/api/viewing/xprotect", "views"),
    ("page_dashboard_open", "dashboard", "dashboard", "/api/viewing/dashboards", "items"),
    ("page_map_open", "map", "map", "/api/viewing/maps", "items"),
];

/// The things of XRules that `page_config_open` opens: (kind, what it is, the route that lists them, the key of the things
/// in it). Theirs are administrators only, and unlike the others refused to everyone else.
const OF_XRULES: &[(&str, &str, &str, &str)] = &[
    ("xrule", "rule of XRules", "/api/xrules", "rules"),
    ("datapoint", "data point", "/api/points", "points"),
    ("connector", "connector", "/api/connectors", "connectors"),
];

/// Whether a text has the shape of an id (of Milestone or of ours) or of a SID: such a one is never looked up as a name.
fn like_an_id(text: &str) -> bool {
    let guid = text.len() == 36 && text.bytes().enumerate().all(|(i, b)| if matches!(i, 8 | 13 | 18 | 23) { b == b'-' } else { b.is_ascii_hexdigit() });
    guid || text.starts_with("S-1-")
}

/// The arguments of a page tool with a whole name made the id of the one thing called so: a small model passes the
/// name. The search of the page is asked, so nobody is shown what they may not see. A name nothing or more than one
/// thing has stays as it is where the tool refuses what is not there (`not_there`), and is refused here otherwise.
async fn by_name(inside: &Inside, asker: &Asker, name: &str, mut args: Map<String, Value>) -> Result<Map<String, Value>, String> {
    let (argument, kind) = match SHOWN.iter().find(|s| s.0 == name) {
        Some((_, argument, ..)) => (*argument, name.trim_start_matches("page_").trim_end_matches("_open").to_string()),
        None if name == "page_config_open" => match args.get("kind").and_then(Value::as_str) {
            Some(kind) if kind != "page" => ("id", kind.to_string()),
            _ => return Ok(args),
        },
        None => return Ok(args),
    };
    let checked_later = name != "page_config_open" || OF_XRULES.iter().any(|x| x.0 == kind);
    let Some(given) = args.get_mut(argument) else { return Ok(args) };
    let texts: Vec<&mut Value> = match given {
        Value::Array(list) => list.iter_mut().collect(),
        one => vec![one],
    };
    for value in texts {
        let Some(text) = value.as_str().map(|t| t.trim().to_string()) else { continue };
        if like_an_id(&text) || (name == "page_group_open" && text == "all") {
            continue;
        }
        let path = format!("/api/find?q={}&kinds={kind}&limit=50&disabled=no", crate::api::encoded(&text));
        let found = send(inside, asker, "GET", &path, None).await.ok();
        let under = |key: &str| -> Vec<&Value> { found.iter().flat_map(|f| f[key].as_array().into_iter().flatten()).collect() };
        let fit = under("things");
        // The same words in the same order: a small model leaves out the brackets of a name.
        let words = |name: &str| name.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ");
        let called: Vec<&Value> = fit.iter().copied().filter(|t| t["name"].as_str().is_some_and(|n| words(n) == words(&text))).collect();
        // The one called so; else the only one that holds the words; else the only one called nearly so.
        let among = [called, fit, under("similar")].into_iter().find(|few| !few.is_empty()).unwrap_or_default();
        match among.as_slice() {
            [one] if one["id"].is_string() => *value = one["id"].clone(),
            [] if checked_later || found.is_none() => {}
            [] | [_] => return Err(format!("Nothing was shown: there is no {kind} called {text}. Look it up with things_find.")),
            several => return Err(format!("Nothing was shown: {} fit {text}: {}. Call again with the id of the one the person named, or ask them which one.", several.len(), named(several))),
        }
    }
    Ok(args)
}

/// The first few of what a search found, each with its id, for a model to choose from.
fn named(things: &[&Value]) -> String {
    let mut said: Vec<String> = things.iter().take(8).map(|t| format!("{} ({})", crate::models::cut(t["name"].as_str().unwrap_or(""), 80), t["id"].as_str().unwrap_or(""))).collect();
    if things.len() > said.len() {
        said.push("and more".into());
    }
    said.join("; ")
}

/// Why the page could not show what a page tool names: the page does not answer the model, which would be told that it
/// is done. None when everything is there, and when the list could not be read: not known is no reason to refuse.
async fn not_there(inside: &Inside, asker: &Asker, name: &str, args: &Map<String, Value>) -> Option<String> {
    let (argument, what, list, key) = match SHOWN.iter().find(|s| s.0 == name) {
        Some((_, argument, what, list, key)) => (*argument, *what, *list, *key),
        None if name == "page_config_open" => {
            let (_, what, list, key) = OF_XRULES.iter().find(|x| args.get("kind").and_then(Value::as_str) == Some(x.0))?;
            if !asker.admin {
                return Some("Nothing was shown: XRules are for administrators.".into());
            }
            ("id", *what, *list, *key)
        }
        None => return None,
    };
    let ids: Vec<&str> = match args.get(argument)? {
        Value::Array(ids) => ids.iter().filter_map(Value::as_str).collect(),
        id => id.as_str().into_iter().collect(),
    };
    if name == "page_group_open" && ids == ["all"] {
        return None;
    }
    let there = send(inside, asker, "GET", list, None).await.ok().filter(|there| key != "groups" || there["groupsUnread"] != true)?;
    let missing: Vec<&str> = ids.into_iter().filter(|id| !holds(&there, key, id)).collect();
    (!missing.is_empty()).then(|| format!("Nothing was shown: there is no {what} to show with the id {}. Look the id up by name.", missing.join(", ")))
}

/// Whether a thing of this id is under `key`, here or in a group below.
fn holds(at: &Value, key: &str, id: &str) -> bool {
    let list = |key: &str| at[key].as_array().into_iter().flatten();
    list(key).any(|x| x["id"].as_str().is_some_and(|i| i.eq_ignore_ascii_case(id))) || list("groups").any(|g| holds(g, key, id))
}

/// The router as the service it is (`tower::Service`, which axum names only as the bound of its `ServiceExt`).
/// A router is always ready, so it is not asked first.
async fn call<S>(mut service: S, request: Request) -> Result<Response, Infallible>
where
    S: axum::ServiceExt<Request, Response = Response, Error = Infallible>,
{
    service.call(request).await
}

/// One request of the service's own to a route, as the page would send it, and what it answered: the JSON, or the
/// sentence of its refusal.
pub(crate) async fn send(inside: &Inside, asker: &Asker, method: &str, path: &str, body: Option<&Value>) -> Result<Value, String> {
    send_or_turned_away(inside, asker, method, path, body).await.map_err(|no| no.said)
}

/// Why a request of the service's own gave nothing.
pub(crate) struct No {
    pub said: String,
    /// The guard refused it: the route never ran, so it wrote nothing into Activity.
    pub turned_away: bool,
}

/// `send`, saying also whether the route ran at all.
pub(crate) async fn send_or_turned_away(inside: &Inside, asker: &Asker, method: &str, path: &str, body: Option<&Value>) -> Result<Value, No> {
    let ran = |said: String| No { said, turned_away: false };
    let mut request = Request::builder().method(method).uri(path).header(header::COOKIE, asker.cookie.as_str()).header("x-request-id", asker.rid.as_str()).extension(Through);
    let body = match body {
        Some(body) => {
            request = request.header(header::CONTENT_TYPE, "application/json");
            axum::body::Body::from(body.to_string())
        }
        None => axum::body::Body::empty(),
    };
    let request = request.body(body).map_err(|_| No { said: "This request cannot be made.".to_string(), turned_away: true })?;
    let response = match call(inside.0.clone(), request).await {
        Ok(response) => response,
        Err(never) => match never {},
    };
    let status = response.status();
    let turned_away = response.extensions().get::<crate::api::NotRun>().is_some();
    let body = axum::body::to_bytes(response.into_body(), OWN_AT_MOST).await.map_err(|_| ran(TOO_MUCH.to_string()))?;
    let value = serde_json::from_slice::<Value>(&body).unwrap_or(Value::Null);
    if status.is_success() {
        return Ok(value);
    }
    let said = value["error"].as_str().map_or_else(|| format!("The request failed with status {}.", status.as_u16()), sentence);
    Err(No { said, turned_away })
}

/// The sentence of a refusal as a model or a card gets it: scrubbed like a line of the log, and capped.
fn sentence(said: &str) -> String {
    crate::models::cut(&crate::log::scrub(said), 1000).to_string()
}

fn is_id(text: &str) -> bool {
    !text.is_empty() && text.len() <= ID_AT_MOST && text.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

fn is_text(value: &Value) -> bool {
    value.as_str().is_some_and(|t| t.chars().count() <= TEXT_AT_MOST)
}

fn fits(kind: Kind, value: &Value) -> bool {
    let list = |each: fn(&Value) -> bool| value.as_array().is_some_and(|a| a.len() <= LIST_AT_MOST && a.iter().all(each));
    match kind {
        Kind::Text => is_text(value),
        Kind::Id => value.as_str().is_some_and(is_id),
        Kind::Whole => value.is_i64() || value.is_u64(),
        Kind::OneOf(words) => value.as_str().is_some_and(|t| words.contains(&t)),
        Kind::Texts => list(is_text),
        Kind::Ids => list(|v| v.as_str().is_some_and(is_id)),
        Kind::Moment => value.as_str().is_some_and(|t| chrono::DateTime::parse_from_rfc3339(t).is_ok()),
        Kind::Groups => value.as_array().is_some_and(|a| a.len() <= GROUPS_AT_MOST && a.iter().all(is_group)),
        Kind::Figures => value.as_array().is_some_and(|a| FIGURES.contains(&a.len()) && a.iter().all(is_figure)),
        Kind::Number => value.is_number(),
        Kind::Targets => value.as_array().is_some_and(|a| (1..=proposals::ITEMS_AT_MOST).contains(&a.len()) && a.iter().all(|v| v.as_str().is_some_and(is_id))),
        Kind::Changes { id, value: new } => value.as_array().is_some_and(|a| {
            (1..=proposals::ITEMS_AT_MOST).contains(&a.len()) && a.iter().all(|one| only(one, &[id, new]).is_some() && one[id].as_str().is_some_and(is_id) && is_text(&one[new]))
        }),
    }
}

/// An object with no other keys than these.
fn only<'a>(value: &'a Value, keys: &[&str]) -> Option<&'a Map<String, Value>> {
    value.as_object().filter(|o| o.keys().all(|k| keys.contains(&k.as_str())))
}

fn short(value: &Value, most: usize) -> bool {
    value.as_str().is_some_and(|t| !t.is_empty() && t.chars().count() <= most)
}

fn is_group(value: &Value) -> bool {
    only(value, &["title", "note", "rows", "open"]).is_some_and(|_| {
        let (note, open) = (&value["note"], &value["open"]);
        short(&value["title"], TITLE_AT_MOST)
            && (note.is_null() || note.as_str().is_some_and(|t| t.chars().count() <= NOTE_AT_MOST))
            && (open.is_null() || open.is_boolean())
            && fits(Kind::Texts, &value["rows"])
    })
}

fn is_figure(value: &Value) -> bool {
    only(value, &["label", "value", "tone"]).is_some_and(|_| {
        let tone = &value["tone"];
        short(&value["label"], LABEL_AT_MOST) && value["value"].is_number() && (tone.is_null() || tone.as_str().is_some_and(|t| TONES.contains(&t)))
    })
}

/// What a value of this kind looks like, for the sentence that refuses another one.
fn wanted(kind: Kind) -> String {
    match kind {
        Kind::Text => format!("a text of at most {TEXT_AT_MOST} characters"),
        Kind::Id => "an id".into(),
        Kind::Whole => "a whole number".into(),
        Kind::OneOf(words) => format!("one of: {}", words.join(", ")),
        Kind::Texts => format!("a list of at most {LIST_AT_MOST} texts"),
        Kind::Ids => format!("a list of at most {LIST_AT_MOST} ids"),
        Kind::Moment => "a time like 2026-01-31T14:00:00Z".into(),
        Kind::Groups => format!("a list of at most {GROUPS_AT_MOST} groups, each with a title (at most {TITLE_AT_MOST} characters), rows (at most {LIST_AT_MOST} texts) and, if wanted, a note (at most {NOTE_AT_MOST} characters) and open (true or false)"),
        Kind::Number => "a number".into(),
        Kind::Targets => format!("a list of 1 to {} ids", proposals::ITEMS_AT_MOST),
        Kind::Changes { id, value } => format!("a list of 1 to {} of {{{id}: an id, {value}: a text}}", proposals::ITEMS_AT_MOST),
        Kind::Figures => format!("a list of {} to {} figures, each with a label (at most {LABEL_AT_MOST} characters), a value that is a number and, if wanted, a tone: {}", FIGURES.start(), FIGURES.end(), TONES.join(", ")),
    }
}

/// The arguments of a call against what the tool takes. A null is taken as not given.
fn checked(tool: &Tool, args: &Value) -> Result<Map<String, Value>, String> {
    let rows;
    let args = if tool.name == "page_rows_show" {
        rows = rows_as_texts(args.clone());
        &rows
    } else {
        args
    };
    let none = Map::new();
    let given = match args {
        Value::Null => &none,
        Value::Object(o) => o,
        _ => return Err("The arguments must be an object.".into()),
    };
    let takes = |name: &str| tool.takes.iter().any(|p| p.name == name);
    // How many is `limit` of one tool and `take` of another: a small model mixes them up, and writes the number as a text.
    let other = |name: &'static str| match name {
        "limit" => "take",
        "take" => "limit",
        _ => "",
    };
    if let Some(unknown) = given.keys().find(|k| !takes(k) && !tool.takes.iter().any(|p| other(p.name) == k.as_str() && !given.contains_key(p.name))) {
        return Err(format!("{} takes no argument {}.", tool.name, crate::models::cut(unknown, 80)));
    }
    let mut checked = Map::new();
    for p in tool.takes {
        let said = given.get(p.name).or_else(|| given.get(other(p.name)).filter(|_| !takes(other(p.name)))).filter(|v| !v.is_null());
        let as_number = said.filter(|_| matches!(p.kind, Kind::Whole)).and_then(Value::as_str).and_then(|t| t.trim().parse::<u64>().ok()).map(Value::from);
        match as_number.as_ref().or(said) {
            Some(value) if fits(p.kind, value) => {
                checked.insert(p.name.to_string(), value.clone());
            }
            Some(_) => return Err(format!("The argument {} must be {}.", p.name, wanted(p.kind))),
            None if p.needed => return Err(format!("{} needs the argument {}.", tool.name, p.name)),
            None => {}
        }
    }
    if tool.name == "page_rows_show" {
        rows_within(&checked)?;
    }
    Ok(checked)
}

/// The rows of `page_rows_show` with each row a text: a small model writes a row as {kind, id, note} at times.
fn rows_as_texts(mut args: Value) -> Value {
    let texts = |rows: Option<&mut Value>| {
        for row in rows.and_then(Value::as_array_mut).into_iter().flatten() {
            if let (Some(kind), Some(id)) = (row["kind"].as_str(), row["id"].as_str()) {
                *row = Value::String(match row["note"].as_str() {
                    Some(note) => format!("{kind}:{id}|{note}"),
                    None => format!("{kind}:{id}"),
                });
            }
        }
    };
    texts(args.get_mut("items"));
    for group in args.get_mut("groups").and_then(Value::as_array_mut).into_iter().flatten() {
        texts(group.get_mut("rows"));
    }
    args
}

/// Rows come flat, in groups or both: something must come, and the cap counts them together.
fn rows_within(args: &Map<String, Value>) -> Result<(), String> {
    let count = |v: Option<&Value>| v.and_then(Value::as_array).map_or(0, Vec::len);
    let groups = args.get("groups").and_then(Value::as_array);
    if count(args.get("items")) == 0 && groups.is_none_or(Vec::is_empty) {
        return Err("page_rows_show needs items or groups.".into());
    }
    let all = count(args.get("items")) + groups.into_iter().flatten().map(|g| count(g.get("rows"))).sum::<usize>();
    if all > LIST_AT_MOST {
        return Err(format!("page_rows_show takes at most {LIST_AT_MOST} rows in all."));
    }
    Ok(())
}

/// A value as it stands in an address: a list joined with commas. None for an empty list.
fn in_address(value: &Value) -> Result<Option<String>, String> {
    Ok(match value {
        Value::String(s) => Some(s.clone()),
        Value::Array(a) => {
            let each: Vec<&str> = a.iter().filter_map(Value::as_str).collect();
            if each.iter().any(|t| t.contains(',')) {
                return Err("A text of this list cannot hold a comma.".into());
            }
            (!each.is_empty()).then(|| each.join(","))
        }
        other => Some(other.to_string()),
    })
}

/// The request of a read, as the page would send it: the person's cookie, and no `Origin` (no browser sends it).
fn request(tool: &Tool, asker: &Asker, args: &Map<String, Value>) -> Result<Request, String> {
    let mut path = tool.path.to_string();
    let mut query: Vec<String> = vec![];
    let mut body = Map::new();
    for p in tool.takes {
        let Some(value) = args.get(p.name) else { continue };
        match p.place {
            Place::Path => {
                let text = in_address(value)?.unwrap_or_default();
                if text.is_empty() || text == "." || text.contains("..") || text.contains(['/', '%', '\\']) {
                    return Err(format!("The argument {} is not valid.", p.name));
                }
                path = path.replace(&format!("{{{}}}", p.name), &crate::api::encoded(&text));
            }
            Place::Query => {
                if let Some(text) = in_address(value)? {
                    query.push(format!("{}={}", p.name, crate::api::encoded(&text)));
                }
            }
            Place::Body => {
                body.insert(p.name.to_string(), value.clone());
            }
        }
    }
    if path.contains('{') {
        return Err(format!("{} lacks a part of its address.", tool.name));
    }
    if !query.is_empty() {
        path = format!("{path}?{}", query.join("&"));
    }
    let mut request = Request::builder().method(tool.method).uri(path).header(header::COOKIE, asker.cookie.as_str()).header("x-request-id", asker.rid.as_str()).extension(Through);
    let body = if tool.takes.iter().any(|p| p.place == Place::Body) {
        request = request.header(header::CONTENT_TYPE, "application/json");
        axum::body::Body::from(Value::Object(body).to_string())
    } else {
        axum::body::Body::empty()
    };
    request.body(body).map_err(|_| "This request cannot be made of these arguments.".to_string())
}

/// What a model may see of what a route answered.
async fn answer(tool: &Tool, response: Response) -> Outcome {
    let status = response.status();
    let json = response.headers().get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).is_some_and(|t| t.starts_with("application/json"));
    // A file or a stream is not even read.
    if status.is_success() && !json && response.headers().contains_key(header::CONTENT_TYPE) {
        return Outcome::Refused("This answer is a file, not something a model can read.".into());
    }
    let Ok(body) = axum::body::to_bytes(response.into_body(), ANSWER_AT_MOST).await else { return Outcome::Refused(TOO_MUCH.into()) };
    let value = serde_json::from_slice::<Value>(&body).ok();
    if !status.is_success() {
        let said = value.as_ref().and_then(|v| v["error"].as_str()).map(sentence).unwrap_or_else(|| format!("The request failed with status {}.", status.as_u16()));
        // "No longer exists" was said to the person of a name given as an id, as if the thing were gone.
        let by_id = status == axum::http::StatusCode::NOT_FOUND && tool.takes.iter().any(|p| matches!(p.kind, Kind::Id | Kind::Ids));
        if status == axum::http::StatusCode::NOT_FOUND && tool.name == "role_members_list" {
            return Outcome::Refused(NOT_A_ROLE.into());
        }
        return Outcome::Refused(if by_id { format!("{said}. {NOT_AN_ID}") } else { said });
    }
    match value {
        Some(mut value) => {
            hide(&mut value, tool.hide);
            if tool.name == "things_find" {
                noted(&mut value);
            } else {
                counted(&mut value);
            }
            if tool.name == "xrules_list" {
                in_a_line(&mut value);
            }
            if tool.name == "system_status_get" {
                in_use(&mut value);
            }
            if tool.name == "points_list" {
                without_error_texts(&mut value);
            }
            if matches!(tool.name, "viewing_map_get" | "map_get") {
                without_corners(&mut value);
            }
            Outcome::Answer(value)
        }
        None if body.is_empty() => Outcome::Answer(Value::Null),
        None => Outcome::Refused("This answer is not something a model can read.".into()),
    }
}

/// What a search says besides the things, as a sentence at its start: a small model does not read a flag at the end of
/// a long answer.
fn noted(answer: &mut Value) {
    let count = |key: &str| answer[key].as_array().map_or(0, Vec::len);
    let note = if answer["several"] == true {
        format!("{} fit and none is called exactly so. Do not pick one: ask the person which one they mean, naming them, or answer for all of them.", answer["total"].as_u64().unwrap_or(0))
    } else if count("things") > 0 {
        return;
    } else if count("similar") == 1 {
        "Nothing has this name. `similar` holds the one that is called nearly so: it was most likely meant with a typing mistake, go on with it and say its right name.".to_string()
    } else if count("similar") > 1 {
        "Nothing has this name. `similar` holds those called nearly so: ask the person which one they mean, naming them.".to_string()
    } else if let Some(off) = answer["switchedOff"].as_u64() {
        format!("Nothing that is switched on has this name, {off} switched-off have: call again with disabled: \"yes\" if one of them may be meant.")
    } else if answer["total"] == 0 {
        "Nothing has this name and nothing is called nearly so. Do not search again and do not answer for another thing in its place: tell the person that there is none with this name.".to_string()
    } else {
        return;
    };
    if let Some(found) = answer.as_object_mut() {
        let rest = std::mem::take(found);
        found.insert("note".into(), Value::String(note));
        found.extend(rest);
    }
}

/// How many cameras are in use, said before the counts of the system status: a small model answered "how many cameras"
/// with the count that holds the switched-off ones.
fn in_use(answer: &mut Value) {
    let (Some(on), Some(off)) = (answer["counts"]["enabled"].as_u64(), answer["counts"]["disabled"].as_u64()) else { return };
    // Not read yet: no figure to lead with.
    if answer["ready"] != true || on + off == 0 {
        return;
    }
    if let Some(found) = answer.as_object_mut() {
        let rest = std::mem::take(found);
        found.insert("note".into(), Value::String(format!("{on} cameras are in use: that is how many cameras there are. {off} more are switched off and not counted unless the person asks about those.")));
        found.extend(rest);
    }
}

/// How many a list holds, said before it (`count`): a small model counts a long list wrong. Only where the answer is
/// one whole list.
fn counted(answer: &mut Value) {
    let Some(found) = answer.as_object_mut() else { return };
    if found.contains_key("count") || found.contains_key("total") || found.get("more").is_some_and(|m| m == true) {
        return;
    }
    let mut lists = found.values().filter_map(Value::as_array);
    let (Some(list), None) = (lists.next(), lists.next()) else { return };
    let count = list.len();
    let rest = std::mem::take(found);
    found.insert("count".into(), Value::from(count));
    found.extend(rest);
}

/// "Last error" of a connector as `points_list` gives it says what failed in words that may hold a topic:
/// `connectors_list` gives the errors without it.
fn without_error_texts(answer: &mut Value) {
    for point in answer.get_mut("points").and_then(Value::as_array_mut).into_iter().flatten() {
        if point["source"]["what"] == "error" {
            if let Some(point) = point.as_object_mut() {
                point.remove("text");
            }
        }
    }
}

/// Whether no model sees the value under this key, whatever the tool.
fn secret(key: &str) -> bool {
    if crate::milestone::secret_name(key) {
        return true;
    }
    let key = key.to_ascii_lowercase();
    matches!(key.as_str(), "key" | "slc") || ["password", "pwd", "passphrase", "secret", "token", "apikey", "api_key", "credential", "credentials", "licensecode", "licencecode", "privatekey"].iter().any(|end| key.ends_with(end))
}

/// A map as a model gets it, without where the corners of its areas are: they are called `points`, as the data points
/// placed on the map are, which stay (so no key to hide at any depth).
fn without_corners(answer: &mut Value) {
    // As a viewer reads a map, and as an administrator does.
    for areas in ["/items/areas", "/map/items/areas"] {
        for area in answer.pointer_mut(areas).and_then(Value::as_array_mut).into_iter().flatten() {
            if let Some(area) = area.as_object_mut() {
                area.remove("points");
            }
        }
    }
}

/// The rules of XRules as a model gets them: each with the kinds of its nodes in one line, without
/// their places, wires and settings.
fn in_a_line(answer: &mut Value) {
    for rule in answer.get_mut("rules").and_then(Value::as_array_mut).into_iter().flatten() {
        let kinds: Vec<&str> = rule["nodes"].as_array().into_iter().flatten().filter_map(|node| node["kind"].as_str()).collect();
        let short = json!({ "id": rule["id"], "name": rule["name"], "enabled": rule["enabled"], "nodes": kinds.join(", ") });
        *rule = short;
    }
}

/// Takes the secrets and the tool's hidden keys out, however deep. A text that is kept goes
/// through the scrubber of the log as well: what must never be written (a token, what follows
/// `Bearer`, a private key, a licence code, `password=…` inside a sentence) is not sent either.
fn hide(value: &mut Value, also: &[&str]) {
    match value {
        Value::Object(o) => {
            o.retain(|k, _| !secret(k) && !also.iter().any(|h| h.eq_ignore_ascii_case(k)));
            o.values_mut().for_each(|v| hide(v, also));
        }
        Value::Array(a) => a.iter_mut().for_each(|v| hide(v, also)),
        Value::String(text) => {
            if let std::borrow::Cow::Owned(clean) = crate::log::scrub(text) {
                *text = clean;
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn param(name: &'static str, place: Place, kind: Kind, needed: bool) -> Param {
        Param { name, place, kind, needed, about: "a value" }
    }

    static TRIED: Tool = Tool {
        name: "tried",
        area: "system",
        about: "A tool of the test.",
        says: "Tried",
        class: Class::Read,
        method: "GET",
        path: "/api/things/{id}/{part}",
        takes: &[
            param("id", Place::Path, Kind::Id, true),
            param("part", Place::Path, Kind::Text, true),
            param("q", Place::Query, Kind::Text, false),
            param("ids", Place::Query, Kind::Ids, false),
            param("limit", Place::Query, Kind::Whole, false),
            param("at", Place::Query, Kind::Moment, false),
            param("how", Place::Query, Kind::OneOf(&["one", "all"]), false),
        ],
        hide: &["userName"],
        core: false,
    };

    fn asker() -> Asker {
        Asker { cookie: "oxc_session=x".into(), rid: "rid0assist01".into(), admin: true, changes: false }
    }

    fn built(args: Value) -> Result<Request, String> {
        request(&TRIED, &asker(), &checked(&TRIED, &args)?)
    }

    #[test]
    fn the_arguments_are_checked_and_stand_in_the_address_encoded() {
        let request = built(json!({ "id": "S-1-5-21", "part": "a b?c#d", "q": "x&y=1", "ids": ["a", "b"], "limit": 5, "at": "2026-01-31T14:00:00+01:00", "how": "all", })).unwrap();
        assert_eq!(request.uri().to_string(), "/api/things/S-1-5-21/a%20b%3Fc%23d?q=x%26y%3D1&ids=a%2Cb&limit=5&at=2026-01-31T14%3A00%3A00%2B01%3A00&how=all");
        let header = |name: &str| request.headers().get(name).and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
        assert_eq!((request.method().as_str(), header("cookie"), header("x-request-id"), header("origin")), ("GET", "oxc_session=x".to_string(), "rid0assist01".to_string(), String::new()));
        // A null and an empty list are not given.
        assert_eq!(built(json!({ "id": "a", "part": "b", "q": null, "ids": [] })).unwrap().uri().to_string(), "/api/things/a/b");
    }

    #[test]
    fn a_bad_argument_is_refused_before_anything_is_built_of_it() {
        for part in ["", ".", "..", "a/b", "a%2F", "a\\b", "x..y"] {
            assert!(built(json!({ "id": "a", "part": part })).is_err(), "{part:?}");
        }
        let with = |name: &str, value: Value| {
            let mut args = json!({ "id": "a", "part": "b" });
            args[name] = value;
            built(args).map(|_| ())
        };
        for (name, value) in [("id", json!("../roles")), ("id", json!("a b")), ("id", json!(7)), ("q", json!("x".repeat(501))), ("ids", json!(vec!["a"; 65])), ("ids", json!(["a,b"])), ("limit", json!("five")), ("limit", json!(1.5)), ("at", json!("yesterday")), ("how", json!("some")), ("confirm", json!(true))] {
            assert!(with(name, value.clone()).is_err(), "{name} {value}");
        }
        // A whole number written as a text is taken, and `take` for `limit`: small models send both.
        for (name, value) in [("limit", json!("5")), ("take", json!(5)), ("take", json!(" 5 "))] {
            assert!(with(name, value.clone()).is_ok(), "{name} {value}");
        }
        assert!(built(json!({ "id": "a", "part": "b", "limit": 5, "take": 5 })).is_err());
        assert_eq!(built(json!({ "id": "a" })).unwrap_err(), "tried needs the argument part.");
        assert_eq!(built(json!([1])).unwrap_err(), "The arguments must be an object.");
    }

    #[test]
    fn rows_come_flat_or_in_groups_within_their_caps() {
        let rows = tool("page_rows_show").unwrap();
        let ok = |args: Value| checked(rows, &args).is_ok();
        let group = |n: usize| json!({ "title": "AV1", "note": "one device", "open": true, "rows": vec!["camera:a"; n] });
        assert!(ok(json!({ "items": ["camera:a"] })) && ok(json!({ "groups": [group(1)] })) && ok(json!({ "items": ["camera:a"], "groups": [group(63)] })));
        assert!(ok(json!({ "groups": [{ "title": "t", "rows": [], "note": null, "open": null }] })));
        assert!(!ok(json!({})) && !ok(json!({ "items": [] })) && !ok(json!({ "groups": [] })));
        assert!(!ok(json!({ "items": ["camera:a"], "groups": [group(64)] })) && !ok(json!({ "groups": vec![group(1); 13] })));
        for bad in [json!({ "rows": [] }), json!({ "title": "", "rows": [] }), json!({ "title": "x".repeat(101), "rows": [] }), json!({ "title": "t" }), json!({ "title": "t", "rows": [1] }), json!({ "title": "t", "rows": [], "note": "x".repeat(201) }), json!({ "title": "t", "rows": [], "open": "yes" }), json!({ "title": "t", "rows": [], "href": "x" }), json!("t")] {
            assert!(!ok(json!({ "groups": [bad.clone()] })), "{bad}");
        }
    }

    #[test]
    fn figures_are_two_to_six_numbers_with_a_known_tone() {
        let figures = tool("page_figures_show").unwrap();
        assert!(figures.core && figures.class == Class::Page);
        let ok = |list: Value| checked(figures, &json!({ "title": "Codecs", "figures": list })).is_ok();
        let one = json!({ "label": "H.264", "value": 26, "tone": "good" });
        assert!(ok(json!([one, { "label": "Other", "value": -1.5, "tone": null }])) && ok(json!(vec![one.clone(); 6])));
        assert!(!ok(json!([one])) && !ok(json!(vec![one.clone(); 7])) && checked(figures, &json!({})).is_err());
        for bad in [json!({ "label": "a", "value": "26" }), json!({ "label": "", "value": 1 }), json!({ "label": "x".repeat(41), "value": 1 }), json!({ "label": "a", "value": 1, "tone": "red" }), json!({ "label": "a", "value": 1, "url": "x" }), json!(3)] {
            assert!(!ok(json!([one, bad.clone()])), "{bad}");
        }
    }

    #[test]
    fn the_rules_of_xrules_are_given_to_a_model_as_one_line_each() {
        let mut value = json!({ "rules": [{ "id": "r", "name": "Gate", "enabled": true, "modified": "x",
            "nodes": [{ "id": "a", "x": 1, "y": 2, "kind": "event" }, { "id": "p", "x": 3, "y": 4, "kind": "point" }], "wires": [{ "from": "a", "to": "p", "slot": 0 }] }] });
        in_a_line(&mut value);
        assert_eq!(value, json!({ "rules": [{ "id": "r", "name": "Gate", "enabled": true, "nodes": "event, point" }] }));
    }

    #[test]
    fn a_model_gets_no_picked_value_of_a_run_of_xrules() {
        // What started the run is ids and labels of nodes, which other tools give too.
        let cause = json!({ "kind": "event", "at": 1, "id": "e", "event": "t", "sourceKind": "cameras", "source": "c" });
        let mut value = json!({ "rows": [{ "outcome": "Ran: 1 action ok", "detail": { "passed": ["h"], "values": ["temp = 21"], "actions": [], "cause": cause.clone() } }] });
        hide(&mut value, super::tools::tool("xrules_log").unwrap().hide);
        assert_eq!(value, json!({ "rows": [{ "outcome": "Ran: 1 action ok", "detail": { "passed": ["h"], "actions": [], "cause": cause } }] }));
    }

    #[test]
    fn a_model_gets_the_data_points_of_a_map_and_no_corner_of_its_areas() {
        let items = json!({ "areas": [{ "name": "Yard", "points": [[0.1, 0.2]] }], "points": [{ "id": "p1", "point": "d1" }] });
        let shown = json!({ "areas": [{ "name": "Yard" }], "points": [{ "id": "p1", "point": "d1" }] });
        for (mut read, want) in [(json!({ "items": items }), json!({ "items": shown })), (json!({ "map": { "items": items } }), json!({ "map": { "items": shown } }))] {
            without_corners(&mut read);
            assert_eq!(read, want);
        }
    }

    #[test]
    fn secrets_and_hidden_keys_are_taken_out_however_deep() {
        let mut value = json!({ "name": "Gate", "key": "1", "monkey": 2, "keySet": true, "passwordLastModified": "x", "a": [{ "Password": "1", "SystemInfoPassword": "2", "clientSecret": "3", "accessToken": "4", "ApiKey": "5", "licenseCode": "6", "USERNAME": "7", "kept": 8 }] });
        hide(&mut value, TRIED.hide);
        assert_eq!(value, json!({ "name": "Gate", "monkey": 2, "keySet": true, "passwordLastModified": "x", "a": [{ "kept": 8 }] }));
    }

    /// Planted secrets, by the name of their key and inside texts: none of them may be left in
    /// what a model is given.
    #[test]
    fn no_planted_secret_is_left_in_what_a_model_sees() {
        let planted = ["PLANTED-one", "PLANTED-two", "PLANTED-three", "PLANTED-four", "PLANTED-five", "PLANTED-six", "PLANTED-seven", "PLANTED-eight"];
        let mut value = json!({
            "name": "Gate",
            "hardware": { "userName": "kept-by-the-general-rule", "Password": planted[0], "settings": [{ "rtspPassword": planted[1], "apiKey": planted[2], "privateKey": planted[3] }] },
            "detail": format!("Request failed: Authorization: Bearer {} was refused", planted[4]),
            "lines": [format!("GET https://vms.example/x?password={}&a=1", planted[5]), format!("{{\"clientSecret\": \"{}\"}}", planted[6])],
            "slc": planted[7],
        });
        hide(&mut value, &[]);
        let left = value.to_string();
        for secret in planted {
            assert!(!left.contains(secret), "{secret} is left in {left}");
        }
        assert!(left.contains("Gate") && left.contains("Request failed") && left.contains("a=1"), "{left}");
    }

    #[test]
    fn a_key_that_only_holds_the_word_of_a_secret_is_taken_out() {
        let mut value = json!({ "name": "Gate", "accessKey": "PLANTED-a", "private_key": "PLANTED-b", "snmpCommunity": "PLANTED-c", "passwordHash": "PLANTED-d", "tokenValue": "PLANTED-e", "passwordLastModified": "x" });
        hide(&mut value, &[]);
        assert_eq!(value, json!({ "name": "Gate", "passwordLastModified": "x" }));
    }

    #[tokio::test]
    async fn the_sentence_of_a_refusal_is_scrubbed_before_a_model_or_a_card_gets_it() {
        let refused = || (axum::http::StatusCode::BAD_GATEWAY, axum::Json(json!({ "error": "GET https://vms.example/x?password=PLANTED-f failed" })));
        let inside = Inside(axum::Router::new().route("/api/x", axum::routing::get(move || async move { refused() })));
        let said = send(&inside, &asker(), "GET", "/api/x", None).await.unwrap_err();
        assert!(said.contains("failed") && !said.contains("PLANTED"), "{said}");
        let response = axum::response::IntoResponse::into_response(refused());
        assert!(matches!(answer(&TRIED, response).await, Outcome::Refused(said) if said.contains("failed") && !said.contains("PLANTED")));
    }

    #[test]
    fn the_tools_of_a_request_are_json_schema_with_the_opening_of_areas_first() {
        let all: Vec<&'static Tool> = tools::all().collect();
        let made = as_openai(&all);
        let made = made.as_array().unwrap();
        assert_eq!(made.len(), all.len() + 1);
        assert_eq!(made[0]["function"]["name"], "tools_open");
        assert_eq!(made[0]["function"]["parameters"]["properties"]["area"]["enum"].as_array().unwrap().len(), AREAS.len());
        for one in made {
            let parameters = &one["function"]["parameters"];
            assert_eq!((one["type"].as_str(), parameters["type"].as_str()), (Some("function"), Some("object")), "{one}");
            let properties = parameters["properties"].as_object().unwrap();
            assert!(properties.values().all(|p| p["type"].is_string()), "{one}");
            assert!(parameters["required"].as_array().unwrap().iter().all(|n| properties.contains_key(n.as_str().unwrap_or(""))), "{one}");
        }
        let tried = function(TRIED.name, TRIED.about, TRIED.takes);
        let properties = &tried["function"]["parameters"]["properties"];
        assert_eq!((&properties["how"]["enum"], properties["ids"]["items"]["type"].as_str(), properties["at"]["format"].as_str()), (&json!(["one", "all"]), Some("string"), Some("date-time")));
        assert_eq!(tried["function"]["parameters"]["required"], json!(["id", "part"]));
    }

    #[test]
    fn who_is_no_administrator_is_offered_nothing_of_the_administrators() {
        let every: Vec<String> = AREAS.iter().map(|(name, _)| name.to_string()).collect();
        assert!(offered(&every, false, true).iter().all(|t| t.path.is_empty() || !crate::api::admin_only(&Method::GET, t.path)));
        assert_eq!(offered(&every, true, true).len(), tools::all().count());
        assert!(offered(&[], true, true).iter().all(|t| t.core));
        assert!(offered(&every, true, false).iter().all(|t| t.class != Class::Write));
    }

    #[tokio::test]
    async fn a_page_tool_is_handed_to_the_page_and_an_unknown_one_refused() {
        let inside = Inside(axum::Router::new());
        match run(&inside, &asker(), "page_theme_set", &json!({ "theme": "dark" })).await {
            Outcome::Page(said) => assert_eq!(said, json!({ "tool": "page_theme_set", "args": { "theme": "dark" } })),
            _ => panic!("for the page"),
        }
        let renaming = json!({ "changes": [{ "camera": "a", "name": "b" }] });
        assert!(matches!(run(&inside, &asker(), "cameras_rename", &renaming).await, Outcome::Refused(said) if said == proposals::OFF));
        assert!(matches!(run(&inside, &asker(), "page_theme_set", &json!({ "theme": "pink" })).await, Outcome::Refused(_)));
        assert!(matches!(run(&inside, &asker(), "hardware_delete", &json!({})).await, Outcome::Refused(said) if said == "There is no tool hardware_delete."));
        // A part of the name in the plural or the singular is the tool meant, when only one is.
        assert_eq!(tool("alarms_definitions_list").map(|t| t.name), Some("alarm_definitions_list"));
        assert_eq!(tool("thing_find").map(|t| t.name), Some("things_find"));
        assert!(tool("alarm_definitions").is_none() && tool("definitions_alarm_list").is_none());
    }

    #[tokio::test]
    async fn a_page_tool_that_names_what_the_page_cannot_show_is_refused() {
        use axum::routing::get;
        let cameras = json!({ "cameras": [{ "id": "c1" }], "groups": [{ "id": "g1", "groups": [{ "id": "g2", "groups": [] }] }] });
        let views = json!({ "groups": [{ "id": "f1", "views": [], "groups": [{ "id": "f2", "views": [{ "id": "v1" }] }] }] });
        let inside = Inside(axum::Router::new()
            .route("/api/viewing/cameras", get(move || async move { axum::Json(cameras) }))
            .route("/api/viewing/xprotect", get(move || async move { axum::Json(views) }))
            .route("/api/viewing/maps", get(|| async { axum::Json(json!({ "items": [{ "id": "m1" }] })) })));
        let refused = |name: &'static str, args: Value| {
            let inside = inside.clone();
            async move {
                match run(&inside, &asker(), name, &args).await {
                    Outcome::Refused(said) => Some(said),
                    Outcome::Page(_) => None,
                    _ => panic!("{name}"),
                }
            }
        };
        // `C1` in capitals is the same id; a group and a view are found in the folders below.
        for (name, args) in [("page_camera_open", json!({ "cameras": ["C1"] })), ("page_group_open", json!({ "group": "all" })), ("page_group_open", json!({ "group": "g2" })), ("page_view_open", json!({ "view": "v1" })), ("page_map_open", json!({ "map": "m1" }))] {
            assert_eq!(refused(name, args).await, None, "{name}");
        }
        assert_eq!(refused("page_camera_open", json!({ "cameras": ["c1", "h1"] })).await.unwrap(), "Nothing was shown: there is no camera to show with the id h1. Look the id up by name.");
        for (name, args) in [("page_group_open", json!({ "group": "c1" })), ("page_view_open", json!({ "view": "f2" })), ("page_map_open", json!({ "map": "m2" }))] {
            assert!(refused(name, args).await.is_some(), "{name}");
        }
        // The list of dashboards cannot be read here: not known is no reason to refuse.
        assert_eq!(refused("page_dashboard_open", json!({ "dashboard": "d1" })).await, None);
    }

    #[tokio::test]
    async fn only_an_administrator_opens_a_thing_of_xrules_and_only_one_that_is_there() {
        use axum::routing::get;
        let inside = Inside(axum::Router::new()
            .route("/api/xrules", get(|| async { axum::Json(json!({ "rules": [{ "id": "r1" }] })) }))
            .route("/api/points", get(|| async { axum::Json(json!({ "points": [{ "id": "p1" }] })) }))
            .route("/api/connectors", get(|| async { axum::Json(json!({ "connectors": [{ "id": "c1" }] })) })));
        for (kind, id) in [("xrule", "r1"), ("datapoint", "p1"), ("connector", "c1")] {
            let open = |id: &str| json!({ "kind": kind, "id": id });
            assert!(matches!(run(&inside, &asker(), "page_config_open", &open(id)).await, Outcome::Page(_)), "{kind}");
            assert!(matches!(run(&inside, &asker(), "page_config_open", &open("x9")).await, Outcome::Refused(_)), "{kind}");
            let plain = Asker { admin: false, ..asker() };
            assert!(matches!(run(&inside, &plain, "page_config_open", &open(id)).await, Outcome::Refused(_)), "{kind}");
        }
    }

    #[test]
    fn a_model_gets_no_address_no_sign_in_and_no_topic_of_a_connector() {
        let mut value = json!({ "connectors": [{ "name": "Broker", "kind": "mqtt", "host": "192.0.2.9", "port": 8883, "user": "u", "secret": { "set": true }, "statusTopic": "site/state", "tls": true,
            "rules": ["Gate"], "state": { "ok": false, "said": "The broker could not be reached", "time": 1 }, "errors": [{ "doing": "listen", "of": "site/door", "said": "The broker refused the topic", "times": 2 }] }] });
        hide(&mut value, super::tools::tool("connectors_list").unwrap().hide);
        assert_eq!(value, json!({ "connectors": [{ "name": "Broker", "kind": "mqtt", "tls": true, "rules": ["Gate"], "state": { "ok": false, "said": "The broker could not be reached", "time": 1 },
            "errors": [{ "doing": "listen", "said": "The broker refused the topic", "times": 2 }] }] }));
        let mut mail = json!({ "connectors": [{ "name": "Mail", "kind": "email", "host": "192.0.2.9", "port": 587, "security": "starttls", "user": "u", "secret": { "set": true }, "from": "vms@vms.example", "fromName": "Gate", "perHour": 60 }] });
        hide(&mut mail, super::tools::tool("connectors_list").unwrap().hide);
        assert_eq!(mail, json!({ "connectors": [{ "name": "Mail", "kind": "email", "security": "starttls", "perHour": 60 }] }));
        let mut plant = json!({ "connectors": [{ "name": "Plant", "kind": "opcUa", "address": "opc.tcp://192.0.2.9:4840", "security": "sign", "user": "u", "secret": { "set": true } }] });
        hide(&mut plant, super::tools::tool("connectors_list").unwrap().hide);
        assert_eq!(plant, json!({ "connectors": [{ "name": "Plant", "kind": "opcUa", "security": "sign" }] }));
        let mut agent = json!({ "connectors": [{ "name": "Switch", "kind": "snmp", "host": "192.0.2.9", "port": 161, "version": "2c", "secret": { "set": true }, "trapPort": 162 }] });
        hide(&mut agent, super::tools::tool("connectors_list").unwrap().hide);
        assert_eq!(agent, json!({ "connectors": [{ "name": "Switch", "kind": "snmp", "version": "2c" }] }));
        let mut item = json!({ "points": [{ "name": "Load", "snmp": { "oid": "1.3.6.1.4.1.9999.1.0", "every": 30 } }] });
        hide(&mut item, super::tools::tool("points_list").unwrap().hide);
        assert_eq!(item, json!({ "points": [{ "name": "Load", "snmp": { "every": 30 } }] }));
        let mut value = json!({ "points": [{ "name": "Door", "mqtt": { "topic": "site/door", "path": "open" } }, { "name": "Last error", "source": { "what": "error" }, "text": "Listen “site/door”: refused" }, { "name": "Note", "text": "shut" }] });
        hide(&mut value, super::tools::tool("points_list").unwrap().hide);
        without_error_texts(&mut value);
        assert_eq!(value, json!({ "points": [{ "name": "Door", "mqtt": { "path": "open" } }, { "name": "Last error", "source": { "what": "error" } }, { "name": "Note", "text": "shut" }] }));
    }

    #[tokio::test]
    async fn a_camera_group_is_not_refused_while_the_groups_could_not_be_read() {
        let unread = json!({ "cameras": [], "groups": [], "groupsUnread": true });
        let inside = Inside(axum::Router::new().route("/api/viewing/cameras", axum::routing::get(move || async move { axum::Json(unread) })));
        assert!(matches!(run(&inside, &asker(), "page_group_open", &json!({ "group": "g1" })).await, Outcome::Page(_)));
    }

    #[tokio::test]
    async fn a_page_tool_takes_the_whole_name_of_the_one_thing_called_so() {
        const YARD: &str = "11111111-1111-1111-1111-111111111111";
        // The search: what holds the words, and for "yrad" the one called nearly so.
        let found = |axum::extract::Query(q): axum::extract::Query<std::collections::HashMap<String, String>>| async move {
            let asked = q.get("q").map(|q| q.to_lowercase()).unwrap_or_default();
            let all = [json!({ "kind": "map", "id": YARD, "name": "Yard " }), json!({ "kind": "map", "id": "m2", "name": "Yard north" })];
            let things: Vec<&Value> = all.iter().filter(|t| t["name"].as_str().is_some_and(|n| n.to_lowercase().contains(&asked))).collect();
            let similar: &[Value] = if asked == "yrad" { &all[..1] } else { &[] };
            axum::Json(json!({ "things": things, "similar": similar }))
        };
        let maps = || async { axum::Json(json!({ "items": [{ "id": YARD, "name": "Yard " }, { "id": "m2", "name": "Yard north" }] })) };
        let inside = Inside(axum::Router::new().route("/api/find", axum::routing::get(found)).route("/api/viewing/maps", axum::routing::get(maps)));
        match run(&inside, &asker(), "page_map_open", &json!({ "map": "yard" })).await {
            Outcome::Page(page) => assert_eq!(page["args"]["map"], json!(YARD)),
            _ => panic!("the map was not shown"),
        }
        // The only one that holds the words, and the only one called nearly so.
        for (said, id) in [("north", "m2"), (" Yrad", YARD)] {
            match run(&inside, &asker(), "page_map_open", &json!({ "map": said })).await {
                Outcome::Page(page) => assert_eq!(page["args"]["map"], json!(id), "{said}"),
                _ => panic!("the map {said} was not shown"),
            }
        }
        // Several hold the words and none is called so: they are named with their ids. Nothing does: the tool refuses
        // what is not there, and where it has no list of its own this does.
        match run(&inside, &asker(), "page_map_open", &json!({ "map": "Yar" })).await {
            Outcome::Refused(said) => assert_eq!(said, format!("Nothing was shown: 2 fit Yar: Yard  ({YARD}); Yard north (m2). Call again with the id of the one the person named, or ask them which one.")),
            _ => panic!("one of two was picked"),
        }
        assert!(matches!(run(&inside, &asker(), "page_map_open", &json!({ "map": "Harbour" })).await, Outcome::Refused(_)));
        match run(&inside, &asker(), "page_config_open", &json!({ "kind": "role", "id": "Guards" })).await {
            Outcome::Refused(said) => assert_eq!(said, "Nothing was shown: there is no role called Guards. Look it up with things_find."),
            _ => panic!("a role nobody has was opened"),
        }
    }

    #[test]
    fn a_search_says_first_what_to_do_and_a_list_how_many_it_holds() {
        let note = |mut answer: Value| {
            noted(&mut answer);
            (answer.as_object().and_then(|o| o.keys().next().cloned()), answer["note"].as_str().map(|n| n.chars().take(22).collect::<String>()))
        };
        let thing = json!({ "id": "a" });
        assert_eq!(note(json!({ "things": [thing, thing], "total": 9, "several": true })), (Some("note".into()), Some("9 fit and none is call".into())));
        assert_eq!(note(json!({ "things": [], "similar": [thing] })).1.unwrap(), "Nothing has this name.");
        assert!(note(json!({ "things": [], "similar": [thing, thing] })).1.unwrap().starts_with("Nothing has this name"));
        assert_eq!(note(json!({ "things": [], "switchedOff": 3 })).1.unwrap(), "Nothing that is switch");
        assert_eq!(note(json!({ "things": [thing], "switchedOff": 3 })).1, None);
        assert_eq!(note(json!({ "things": [] })).1, None);
        assert_eq!(note(json!({ "things": [], "more": false, "total": 0 })).1.unwrap(), "Nothing has this name ");
        // Not read yet: no figure is put first.
        let mut early = json!({ "ready": false, "counts": { "enabled": 0, "disabled": 0 } });
        in_use(&mut early);
        assert!(early["note"].is_null());
        let rows = rows_as_texts(json!({ "items": [{ "kind": "user", "id": "S-1-5", "note": "Ann" }, "camera:c1", { "id": "x" }], "groups": [{ "title": "t", "rows": [{ "kind": "page", "id": "idp" }] }] }));
        assert_eq!(rows, json!({ "items": ["user:S-1-5|Ann", "camera:c1", { "id": "x" }], "groups": [{ "title": "t", "rows": ["page:idp"] }] }));
        let mut status = json!({ "at": "t", "ready": true, "counts": { "cameras": 169, "enabled": 13, "disabled": 156 } });
        in_use(&mut status);
        assert!(status.as_object().unwrap().keys().next().unwrap() == "note" && status["note"].as_str().unwrap().starts_with("13 cameras are in use"));
        let count = |mut answer: Value| {
            counted(&mut answer);
            answer["count"].clone()
        };
        assert_eq!(count(json!({ "items": [1, 2, 3] })), json!(3));
        // Not where it is a part, counted already, or more than one list.
        for answer in [json!({ "items": [1], "more": true }), json!({ "items": [1], "total": 7 }), json!({ "a": [1], "b": [2] }), json!([1, 2])] {
            assert_eq!(count(answer), Value::Null);
        }
        assert_eq!(count(json!({ "items": [1], "count": 9 })), json!(9));
    }

    #[tokio::test]
    async fn a_name_given_as_an_id_is_not_said_to_be_gone() {
        let gone = || async { (axum::http::StatusCode::NOT_FOUND, axum::Json(json!({ "error": "The role no longer exists" }))) };
        let inside = Inside(axum::Router::new().route("/api/users/{sid}/roles", axum::routing::get(gone)).route("/api/licenses", axum::routing::get(gone)));
        let said = |name: &'static str, args: Value| {
            let inside = inside.clone();
            async move {
                match run(&inside, &asker(), name, &args).await {
                    Outcome::Refused(said) => said,
                    _ => panic!("{name} was not refused"),
                }
            }
        };
        assert_eq!(said("user_roles_list", json!({ "sid": "Anna" })).await, format!("The role no longer exists. {NOT_AN_ID}"));
        // A tool that takes no id says what the route said.
        assert_eq!(said("license_get", json!({})).await, "The role no longer exists");
    }
}

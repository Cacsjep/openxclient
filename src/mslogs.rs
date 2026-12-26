//! Reads the audit log, the system log and the rule log of XProtect, live, through the API Gateway of the
//! management server: {server}/API/logs/v1/{audit|system|rule}/select/logsql/... (VictoriaLogs behind
//! it, from XProtect 2026 R1 on), with the same token as the configuration API.
//!
//! Milestone writes every request that comes this way into its own audit log ("User accessed
//! logs"). So nothing here asks more often than it must: no retries, but one after a 401.
//! The page never sends LogsQL: it sends search text and filter values, the query is built here.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{LazyLock, Mutex};
use std::time::Instant;

use chrono::{DateTime, Duration, SecondsFormat, Utc};
use serde::Serialize;
use serde_json::Value;
use tokio::sync::Semaphore;

use crate::milestone::{Milestone, MsError};

/// Log calls have two slots of their own and never take one of the configuration API.
const MAX_PARALLEL: usize = 2;
static SLOTS: Semaphore = Semaphore::const_new(MAX_PARALLEL);

pub const DEFAULT_TAKE: u32 = 100;
pub const MAX_TAKE: u32 = 500;
pub const MAX_DAYS: i64 = 31;
pub const MAX_OFFSET: u64 = 50_000;
pub const MAX_SEARCH: usize = 200;
const MAX_FILTER_FIELDS: usize = 20;
const MAX_FILTER_VALUES: usize = 20;
const MAX_FIELD_NAME: usize = 100;
const MAX_FILTER_VALUE: usize = 300;
/// How many values of a field the filter lists get.
const FACET_VALUES: usize = 200;
/// How many field names of a log are remembered for the search.
const MAX_SEEN: usize = 60;

type Res<T> = Result<T, MsError>;

/// One log record: field name to value, as Milestone wrote it.
pub type Row = BTreeMap<String, String>;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Audit,
    System,
    Rule,
}

impl Kind {
    pub fn parse(text: &str) -> Option<Kind> {
        match text {
            "audit" => Some(Kind::Audit),
            "system" => Some(Kind::System),
            "rule" => Some(Kind::Rule),
            _ => None,
        }
    }

    fn path(self) -> &'static str {
        match self {
            Kind::Audit => "audit",
            Kind::System => "system",
            Kind::Rule => "rule",
        }
    }

    /// "Audit log", as the page calls it.
    pub fn title(self) -> &'static str {
        match self {
            Kind::Audit => "Audit log",
            Kind::System => "System log",
            Kind::Rule => "Rule log",
        }
    }

    fn name(self) -> &'static str {
        match self {
            Kind::Audit => "audit log",
            Kind::System => "system log",
            Kind::Rule => "rule log",
        }
    }
}

// ---------- the fields of a record. The names are the English ones; a server in another
// language writes its own names, which are brought back to English as they are read
// (see `mslog_names`), and put into its own words again when it is asked.

use crate::mslog_names as names;

/// A record with the English field names. A field that is there under both names keeps the English one.
pub fn english_row(row: Row) -> Row {
    let mut out = Row::new();
    let mut late = vec![];
    for (k, v) in row {
        let e = names::english(&k);
        if e == k { out.insert(k, v); } else { late.push((e.to_string(), v)); }
    }
    for (k, v) in late {
        out.entry(k).or_insert(v);
    }
    if let Some(v) = out.get_mut(names::ACCESS_FIELD) {
        *v = names::access_english(v).to_string();
    }
    out
}

/// Every name this server was seen to write a field under: a server whose language changed writes some records in one
/// language and some in the other. The English name when it was seen under none.
fn server_names(seen: &BTreeSet<String>, english: &str) -> Vec<String> {
    let all: Vec<String> = seen.iter().filter(|n| names::english(n) == english).cloned().collect();
    if all.is_empty() { vec![english.to_string()] } else { all }
}

/// The chosen filters in the words of the server. For whether access was granted, every
/// language is asked for, since the language of the server is not known. A field the server writes under one name goes
/// as JSON (`extra_filters`); one it writes under several must match under any of them, which JSON cannot say (its
/// fields are all required): that is a LogsQL filter, each name and value through `quote`, for the end of the query.
fn server_filters(seen: &BTreeSet<String>, filters: &BTreeMap<String, Vec<String>>) -> (BTreeMap<String, Vec<String>>, String) {
    let mut json = BTreeMap::new();
    let mut either = vec![];
    for (field, values) in filters {
        let values: Vec<String> = if field == names::ACCESS_FIELD { values.iter().flat_map(|v| names::access_variants(v)).collect() } else { values.clone() };
        let named = server_names(seen, field);
        if let [one] = named.as_slice() {
            json.insert(one.clone(), values);
            continue;
        }
        let list = values.iter().map(|v| quote(v)).collect::<Vec<_>>().join(", ");
        either.push(format!("({})", named.iter().map(|n| format!("{}:in({list})", quote(n))).collect::<Vec<_>>().join(" or ")));
    }
    (json, either.join(" "))
}

/// The query with the filters `server_filters` could not send as JSON.
fn and_also(query: String, either: &str) -> String {
    if either.is_empty() { query } else { format!("{query} {either}") }
}

pub const TIME: &str = "_time";

/// The columns in the order they are shown. Only those that the rows have are shown.
pub const COLUMN_ORDER: [&str; 15] = [
    TIME, "severity", "Description", "Event type", "Audit type", "Access granted", "User name", "Location IP address",
    "Source type", "Resource type", "Resource name", "Rule name", "Service name", "service.name", "Log entry ID",
];

/// The fields the search text is looked for in.
pub const SEARCH_FIELDS: [&str; 6] = ["Description", "Resource name", "User name", "Event type", "Rule name", "Log entry ID"];

const HIDDEN: [&str; 8] = ["Resource ID", "Event type ID", "OriginalTimestamp", "Log type", "FilterLogType", "trace_id", "span_id", "service.instance.id"];

/// Technical fields: never a column or a filter, only in the details of one record.
pub fn hidden(field: &str) -> bool {
    field.is_empty() || field.starts_with('_') || field.starts_with("telemetry.") || field.starts_with("scope.") || HIDDEN.contains(&field)
}

fn rank(field: &str) -> usize {
    COLUMN_ORDER.iter().position(|c| *c == field).unwrap_or(usize::MAX)
}

/// The columns for these rows: the time, the known fields in their order, then every other
/// field that is not hidden, by name. A field without a value in any row is left out.
pub fn columns(rows: &[Row]) -> Vec<String> {
    let present: BTreeSet<&str> = rows.iter().flat_map(|r| r.iter()).filter(|(_, v)| !v.is_empty()).map(|(k, _)| k.as_str()).collect();
    let mut others: Vec<&str> = present.iter().copied().filter(|f| !hidden(f) && rank(f) == usize::MAX).collect();
    others.sort_by_key(|f| f.to_lowercase());
    COLUMN_ORDER.iter().copied().filter(|f| present.contains(f)).chain(others).map(String::from).collect()
}

// ---------- LogsQL. What a user typed never gets into a query without quotes.

/// A LogsQL string in double quotes. Backslash and quote are escaped, control characters as in Go.
pub fn quote(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\x{:02x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Escapes what means something in an RE2 expression, so the text is matched as it is.
/// Spaces and letters are never escaped: RE2 refuses that.
pub fn regex_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 8);
    for c in text.chars() {
        if "\\.+*?()|[]{}^$".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// The text anywhere in one of the fields, whatever the case. An empty text matches everything ("*").
pub fn search_query<S: AsRef<str>>(text: &str, fields: &[S]) -> String {
    let text = text.trim();
    if text.is_empty() || fields.is_empty() {
        return "*".into();
    }
    let pattern = quote(&format!("(?i){}", regex_escape(text)));
    let parts: Vec<String> = fields.iter().map(|f| format!("{}:~{pattern}", quote(f.as_ref()))).collect();
    if parts.len() == 1 { parts[0].clone() } else { format!("({})", parts.join(" OR ")) }
}

/// The fields a search looks in: the known English ones, the message, and every field these
/// logs were seen to have under a name that is not known here. A server in another language
/// writes "Beschreibung" for "Description", so its own names must be searched too. A field
/// that no record has costs the server nothing.
pub fn search_fields(seen: &BTreeSet<String>) -> Vec<String> {
    let mut fields: Vec<String> = SEARCH_FIELDS.iter().map(|f| f.to_string()).collect();
    fields.push("_msg".into());
    // What this server calls the fields to search in, and every field it has that is not known here.
    let own = |f: &&String| {
        let english = names::english(f);
        if english != f.as_str() { SEARCH_FIELDS.contains(&english) } else { !hidden(f) && rank(f) == usize::MAX }
    };
    fields.extend(seen.iter().filter(own).cloned());
    fields
}

/// The field names seen in the answers so far, per server and log.
static SEEN: LazyLock<Mutex<HashMap<String, BTreeSet<String>>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

fn seen(key: &str) -> BTreeSet<String> {
    SEEN.lock().unwrap().get(key).cloned().unwrap_or_default()
}

fn note_fields(key: &str, rows: &[Row]) {
    let mut all = SEEN.lock().unwrap();
    let known = all.entry(key.to_string()).or_default();
    for name in rows.iter().flat_map(|r| r.iter()).filter(|(k, v)| !v.is_empty() && !hidden(names::english(k))).map(|(k, _)| k) {
        if known.len() >= MAX_SEEN {
            break;
        }
        if !known.contains(name) {
            known.insert(name.clone());
        }
    }
}

// ---------- what is asked for, with its bounds

/// One request of the page, checked. The bounds are kept here, whatever the page sends.
#[derive(Debug, Clone, PartialEq)]
pub struct Ask {
    pub from: DateTime<Utc>,
    pub to: DateTime<Utc>,
    pub search: String,
    pub filters: BTreeMap<String, Vec<String>>,
    pub page: u32,
    pub take: u32,
    pub oldest_first: bool,
}

impl Ask {
    /// Reads `from`, `to` (ISO times; without them the last 24 hours), `q`, `filters` (JSON:
    /// field to values), `page` (from 0), `take` and `order` ("new" or "old"). The error is a sentence.
    pub fn parse(q: &HashMap<String, String>, now: DateTime<Utc>) -> Result<Ask, String> {
        let time = |key: &str| match q.get(key).map(|t| t.trim()).filter(|t| !t.is_empty()) {
            None => Ok(None),
            Some(t) => DateTime::parse_from_rfc3339(t).map(|d| Some(d.with_timezone(&Utc))).map_err(|_| "The time range is not valid".to_string()),
        };
        let to = time("to")?.unwrap_or(now);
        let from = time("from")?.unwrap_or(to - Duration::hours(24));
        if from >= to {
            return Err("The time range ends before it starts".into());
        }
        if to - from > Duration::days(MAX_DAYS) {
            return Err(format!("The time range can be {MAX_DAYS} days at most. Choose a shorter one."));
        }
        let search = q.get("q").map(|t| t.trim().to_string()).unwrap_or_default();
        if search.chars().count() > MAX_SEARCH {
            return Err(format!("The search text can be {MAX_SEARCH} characters at most"));
        }
        let take = q.get("take").and_then(|t| t.parse().ok()).unwrap_or(DEFAULT_TAKE).clamp(1, MAX_TAKE);
        let page: u32 = q.get("page").and_then(|t| t.parse().ok()).unwrap_or(0);
        if u64::from(page) * u64::from(take) > MAX_OFFSET {
            return Err("Only the first 50,000 entries can be paged through. Narrow the time range or the search to see the others.".into());
        }
        let filters = parse_filters(q.get("filters").map(String::as_str).unwrap_or(""))?;
        Ok(Ask { from, to, search, filters, page, take, oldest_first: q.get("order").is_some_and(|o| o == "old") })
    }

    fn offset(&self) -> u64 {
        u64::from(self.page) * u64::from(self.take)
    }
}

/// Whether a text can be the name of a field to filter by: one the filter lists could have
/// offered. Words as Milestone names its fields ("Location IP address", "service.name", in any
/// language), never a technical field, and nothing that means something in a query: the names
/// go to Milestone as keys of a JSON object and never into the LogsQL text, and still none is
/// taken that could be read as more than a name.
fn field_name(field: &str) -> bool {
    !field.trim().is_empty() && field.trim() == field && field.chars().count() <= MAX_FIELD_NAME && !hidden(names::english(field))
        && field.chars().all(|c| c.is_alphanumeric() || matches!(c, ' ' | '.' | '_' | '-' | '/' | '(' | ')' | '\'' | '’'))
}

/// `{"field": ["a", "b"]}` or `{"field": "a"}`. Only field names and values that can be real ones are taken.
fn parse_filters(text: &str) -> Result<BTreeMap<String, Vec<String>>, String> {
    if text.trim().is_empty() {
        return Ok(BTreeMap::new());
    }
    let wrong = || "The filters are not valid".to_string();
    let Ok(Value::Object(given)) = serde_json::from_str::<Value>(text) else { return Err(wrong()) };
    let mut filters = BTreeMap::new();
    for (field, values) in given {
        if !field_name(&field) {
            return Err(wrong());
        }
        let list = match values {
            Value::String(one) => vec![one],
            Value::Array(many) => many.into_iter().map(|v| v.as_str().map(String::from).ok_or_else(wrong)).collect::<Result<_, _>>()?,
            _ => return Err(wrong()),
        };
        let mut list: Vec<String> = list.into_iter().filter(|v| !v.is_empty()).collect();
        list.dedup();
        if list.iter().any(|v| v.chars().count() > MAX_FILTER_VALUE || v.chars().any(char::is_control)) {
            return Err(wrong());
        }
        if list.len() > MAX_FILTER_VALUES {
            return Err(format!("A filter can have {MAX_FILTER_VALUES} values at most"));
        }
        if !list.is_empty() {
            filters.insert(field, list);
        }
    }
    if filters.len() > MAX_FILTER_FIELDS {
        return Err(format!("There can be {MAX_FILTER_FIELDS} filters at most"));
    }
    Ok(filters)
}

fn rfc3339(t: DateTime<Utc>) -> String {
    t.to_rfc3339_opts(SecondsFormat::Millis, true)
}

/// The form every call starts with: the query, the time range and the chosen filter values.
fn form(query: String, ask: &Ask, filtered: bool) -> Vec<(&'static str, String)> {
    let mut form = vec![("query", query), ("start", rfc3339(ask.from)), ("end", rfc3339(ask.to))];
    if filtered && !ask.filters.is_empty() {
        form.push(("extra_filters", serde_json::to_string(&ask.filters).unwrap_or_default()));
    }
    form
}

/// The form for one page of rows. The newest come with limit and offset; the oldest need a
/// sort in the query, because limit and offset always pick the newest.
fn rows_form(query: &str, ask: &Ask) -> Vec<(&'static str, String)> {
    if ask.oldest_first {
        return form(format!("{query} | sort by (_time) offset {} limit {}", ask.offset(), ask.take), ask, true);
    }
    let mut form = form(query.to_string(), ask, true);
    form.push(("limit", ask.take.to_string()));
    if ask.offset() > 0 {
        form.push(("offset", ask.offset().to_string()));
    }
    form
}

// ---------- the answers

/// The answer of a query with the English field names.
pub fn parse_rows(body: &str) -> Vec<Row> {
    parse_raw(body).into_iter().map(english_row).collect()
}

/// The answer of a query: one JSON object per line, with the field names as the server writes
/// them. Values that are not text are written as text.
fn parse_raw(body: &str) -> Vec<Row> {
    body.lines()
        .filter_map(|line| match serde_json::from_str::<Value>(line.trim()) {
            Ok(Value::Object(fields)) => Some(fields.into_iter().map(|(k, v)| (k, match v { Value::String(s) => s, Value::Null => String::new(), other => other.to_string() })).collect()),
            _ => None,
        })
        .collect()
}

/// Milestone gives the rows of one answer in no order: by time, newest first unless asked otherwise.
pub fn sort_rows(rows: &mut [Row], oldest_first: bool) {
    let raw = |r: &Row| r.get(TIME).cloned().unwrap_or_default();
    rows.sort_by_cached_key(|r| (DateTime::parse_from_rfc3339(&raw(r)).ok().map(|t| t.with_timezone(&Utc)), raw(r)));
    if !oldest_first {
        rows.reverse();
    }
}

#[derive(Serialize, Debug, PartialEq)]
pub struct FacetValue {
    pub value: String,
    pub hits: u64,
}

/// The values of one field with how many records have each, for a filter list.
#[derive(Serialize, Debug, PartialEq)]
pub struct Facet {
    pub field: String,
    pub values: Vec<FacetValue>,
}

/// `{ facets: [{ field_name, values: [{ field_value, hits }] }] }`, without the hidden fields and
/// without the description (as good as every record has its own). Known fields come first.
pub fn parse_facets(body: &str) -> Vec<Facet> {
    let root: Value = serde_json::from_str(body).unwrap_or(Value::Null);
    let text = |v: &Value| v.as_str().map(String::from).unwrap_or_else(|| if v.is_null() { String::new() } else { v.to_string() });
    let mut facets: Vec<Facet> = root["facets"]
        .as_array()
        .map(|a| a.as_slice())
        .unwrap_or(&[])
        .iter()
        .map(|f| {
            let mut values: Vec<FacetValue> = f["values"].as_array().map(|a| a.as_slice()).unwrap_or(&[]).iter().map(|v| FacetValue { value: text(&v["field_value"]), hits: v["hits"].as_u64().unwrap_or(0) }).collect();
            values.sort_by_key(|v| std::cmp::Reverse(v.hits));
            values.truncate(FACET_VALUES);
            let field = names::english(&text(&f["field_name"])).to_string();
            if field == names::ACCESS_FIELD {
                for v in values.iter_mut() {
                    v.value = names::access_english(&v.value).to_string();
                }
            }
            Facet { field, values }
        })
        .filter(|f| !hidden(&f.field) && f.field != "Description")
        .collect();
    // A field the server writes under two names (its language changed) is one field here, its counts added up.
    let mut merged: Vec<Facet> = vec![];
    for f in facets.drain(..) {
        match merged.iter_mut().find(|m| m.field == f.field) {
            Some(m) => {
                for v in f.values {
                    match m.values.iter_mut().find(|x| x.value == v.value) {
                        Some(x) => x.hits = x.hits.saturating_add(v.hits),
                        None => m.values.push(v),
                    }
                }
                m.values.sort_by_key(|v| std::cmp::Reverse(v.hits));
                m.values.truncate(FACET_VALUES);
            }
            None => merged.push(f),
        }
    }
    let mut facets = merged;
    facets.sort_by_key(|f| (rank(&f.field), f.field.to_lowercase()));
    facets
}

// ---------- transport

/// What went wrong, as a sentence for the page. Nothing is tried again after these.
fn describe(kind: Kind, status: u16, body: &str) -> MsError {
    let name = kind.name();
    let message = match status {
        401 => format!("Milestone did not accept your login for the {name}. Sign in again."),
        403 => format!("Milestone does not allow you to read the {name}."),
        404 => format!("The {name} is not available on this Milestone version: it has no log route. That needs XProtect 2026 R1 or newer with the API Gateway."),
        502..=504 => format!("The log service of Milestone is not running ({status})."),
        _ => {
            let said: String = body.trim().chars().take(300).collect();
            format!("Milestone could not read the {name} ({status}){}{said}", if said.is_empty() { "" } else { ": " })
        }
    };
    MsError { message, status: Some(status), bad_login: false }
}

fn failed(ms: &Milestone, e: &reqwest::Error) -> MsError {
    if e.is_timeout() {
        return MsError::new("Milestone took too long to answer. Narrow the time range or the search.");
    }
    ms.unreachable(e)
}

/// One call, written into the log of the service with how long it took. Never with what was searched for.
async fn post(ms: &Milestone, kind: Kind, endpoint: &str, form: &[(&'static str, String)]) -> Res<String> {
    let asked = Instant::now();
    let _slot = SLOTS.acquire().await.map_err(|_| MsError::new("The connection was closed"))?;
    let waited = asked.elapsed().as_millis();
    let started = Instant::now();
    let result = post_now(ms, kind, endpoint, form).await;
    let ms_taken = started.elapsed().as_millis();
    let what = format!("POST logs/{}/{endpoint} status={} ms={ms_taken} wait_ms={waited} {}", kind.path(), match &result {
        Ok(_) => "200".to_string(),
        Err(e) => e.status.map_or("-".to_string(), |s| s.to_string()),
    }, ms.tag());
    match &result {
        Ok(_) if ms_taken >= 3000 => crate::warn!("{what} slow=true"),
        Ok(_) => crate::info!("{what}"),
        // What Milestone does not allow this login, or does not take, is an answer and not a fault of anything.
        Err(e) if matches!(e.status, Some(400..=499)) => crate::warn!("{what} {}", crate::log::kv("said", &e.message)),
        Err(e) => crate::error!("{what} {}", crate::log::kv("said", &e.message)),
    }
    result
}

async fn post_now(ms: &Milestone, kind: Kind, endpoint: &str, form: &[(&'static str, String)]) -> Res<String> {
    let url = format!("{}/API/logs/v1/{}/select/logsql/{endpoint}", ms.base(), kind.path());
    let mut fresh_token = false;
    loop {
        let token = ms.token(fresh_token).await?;
        let resp = ms.http().post(&url).bearer_auth(token).form(form).send().await.map_err(|e| failed(ms, &e))?;
        let status = resp.status().as_u16();
        let text = resp.text().await.map_err(|e| failed(ms, &e))?;
        if (200..300).contains(&status) {
            return Ok(text);
        }
        // A token that ran out is asked for again, once. Everything else is told as it is.
        if status == 401 && !fresh_token {
            fresh_token = true;
            continue;
        }
        return Err(describe(kind, status, &text));
    }
}

fn key(ms: &Milestone, kind: Kind) -> String {
    format!("{}|{}", ms.base(), kind.path())
}

/// The query for the search text. Before the first search in a log whose field names are not
/// known yet, a few records are read to learn them (see `search_fields`).
async fn query_for(ms: &Milestone, kind: Kind, ask: &Ask) -> Res<String> {
    if ask.search.is_empty() {
        return Ok("*".into());
    }
    let key = key(ms, kind);
    if seen(&key).is_empty() {
        let mut first = form("*".into(), ask, false);
        first.push(("limit", "50".into()));
        note_fields(&key, &parse_raw(&post(ms, kind, "query", &first).await?));
    }
    Ok(search_query(&ask.search, &search_fields(&seen(&key))))
}

/// One page of a log, in order, with the columns to show. `total` only when it was asked for:
/// counting is a second request.
pub struct Page {
    pub rows: Vec<Row>,
    pub total: Option<u64>,
    pub columns: Vec<String>,
}

pub async fn read(ms: &Milestone, kind: Kind, ask: &Ask, count: bool) -> Res<Page> {
    let (filters, either) = server_filters(&seen(&key(ms, kind)), &ask.filters);
    let query = and_also(query_for(ms, kind, ask).await?, &either);
    let ask = &Ask { filters, ..ask.clone() };
    let rows = async { post(ms, kind, "query", &rows_form(&query, ask)).await.map(|body| parse_raw(&body)) };
    let total = async {
        if !count {
            return Ok(None);
        }
        let body = post(ms, kind, "query", &form(format!("{query} | stats count() as c"), ask, true)).await?;
        Ok(Some(parse_rows(&body).first().and_then(|r| r.get("c")).and_then(|c| c.parse().ok()).unwrap_or(0)))
    };
    let (rows, total) = tokio::join!(rows, total);
    let (rows, total) = (rows?, total?);
    note_fields(&key(ms, kind), &rows);
    let mut rows: Vec<Row> = rows.into_iter().map(english_row).collect();
    sort_rows(&mut rows, ask.oldest_first);
    Ok(Page { columns: columns(&rows), rows, total })
}

/// The values to filter by, for what the range, the search and the chosen filters leave.
pub async fn facets(ms: &Milestone, kind: Kind, ask: &Ask) -> Res<Vec<Facet>> {
    let (filters, either) = server_filters(&seen(&key(ms, kind)), &ask.filters);
    let query = and_also(query_for(ms, kind, ask).await?, &either);
    let ask = &Ask { filters, ..ask.clone() };
    let mut form = form(query, ask, true);
    form.extend([("limit", FACET_VALUES.to_string()), ("max_values_per_field", "1000000".into()), ("max_value_len", "300".into()), ("keep_const_fields", "1".into())]);
    let body = post(ms, kind, "facets", &form).await?;
    // The names this server uses are kept, so that a chosen filter can be asked for in its words.
    let raw: Vec<Row> = serde_json::from_str::<Value>(&body).ok().and_then(|v| v["facets"].as_array().cloned()).unwrap_or_default().iter().filter_map(|f| f["field_name"].as_str().map(|n| Row::from([(n.to_string(), "x".to_string())]))).collect();
    note_fields(&key(ms, kind), &raw);
    Ok(parse_facets(&body))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_server_in_another_language_is_read_and_asked_in_its_words() {
        let rows = parse_rows("{\"_time\":\"2026-01-01T00:00:00Z\",\"Beschreibung\":\"Anmeldung\",\"Benutzername\":\"anna\",\"Zutritt gewährt\":\"Verweigert\",\"Ressourcen-ID\":\"7\"}");
        let english = |k: &str| rows[0].get(k).map(String::as_str);
        assert_eq!(english("Description"), Some("Anmeldung"));
        assert_eq!(english("User name"), Some("anna"));
        assert_eq!(english("Access granted"), Some("Denied"));
        assert_eq!(english("Resource ID"), Some("7"));
        assert_eq!(columns(&rows), ["_time", "Description", "Access granted", "User name"]);

        let seen: BTreeSet<String> = ["Beschreibung", "Benutzername", "severity"].iter().map(|s| s.to_string()).collect();
        assert_eq!(server_names(&seen, "User name"), ["Benutzername"]);
        assert_eq!(server_names(&seen, "Event type"), ["Event type"]);
        let (asked, either) = server_filters(&seen, &BTreeMap::from([("User name".to_string(), vec!["anna".to_string()]), ("Access granted".to_string(), vec!["Denied".to_string()])]));
        assert_eq!((asked["Benutzername"].as_slice(), either.as_str()), (["anna".to_string()].as_slice(), ""));
        assert!(asked["Access granted"].contains(&"Verweigert".to_string()) && asked["Access granted"].contains(&"Denied".to_string()));
        let fields = search_fields(&seen);
        assert!(fields.contains(&"Beschreibung".to_string()) && fields.contains(&"Benutzername".to_string()) && fields.contains(&"Description".to_string()));
    }

    #[test]
    fn a_field_written_under_two_names_is_one_filter_that_matches_either() {
        let seen: BTreeSet<String> = ["Benutzername", "User name", "severity"].iter().map(|s| s.to_string()).collect();
        let (json, either) = server_filters(&seen, &BTreeMap::from([("User name".to_string(), vec!["anna".to_string(), "b\"o".to_string()]), ("severity".to_string(), vec!["Error".to_string()])]));
        assert_eq!(json, BTreeMap::from([("severity".to_string(), vec!["Error".to_string()])]));
        assert_eq!(either, r#"("Benutzername":in("anna", "b\"o") or "User name":in("anna", "b\"o"))"#, "names and values quoted");
        assert_eq!(and_also("*".into(), &either), format!("* {either}"));
        assert_eq!(and_also("*".into(), ""), "*");

        let body = r#"{"facets":[{"field_name":"User name","values":[{"field_value":"anna","hits":3},{"field_value":"bob","hits":1}]},{"field_name":"Benutzername","values":[{"field_value":"anna","hits":2},{"field_value":"cy","hits":9}]}]}"#;
        let facets = parse_facets(body);
        assert_eq!(facets.len(), 1, "one entry, not two");
        assert_eq!(facets[0].values.iter().map(|v| (v.value.as_str(), v.hits)).collect::<Vec<_>>(), [("cy", 9), ("anna", 5), ("bob", 1)]);
    }

    fn row(pairs: &[(&str, &str)]) -> Row {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    fn asked(pairs: &[(&str, &str)]) -> Result<Ask, String> {
        let q: HashMap<String, String> = pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        Ask::parse(&q, DateTime::parse_from_rfc3339("2026-12-10T12:00:00Z").unwrap().with_timezone(&Utc))
    }

    #[test]
    fn quote_escapes_what_would_end_the_string() {
        assert_eq!(quote("plain text"), "\"plain text\"");
        assert_eq!(quote("a\"b\\c"), "\"a\\\"b\\\\c\"");
        assert_eq!(quote("line\nfeed\r\ttab"), "\"line\\nfeed\\r\\ttab\"");
        assert_eq!(quote("bell\u{7}"), "\"bell\\x07\"");
        assert_eq!(quote("Größe"), "\"Größe\"");
    }

    #[test]
    fn regex_escape_keeps_letters_and_spaces() {
        assert_eq!(regex_escape("a.b*c"), "a\\.b\\*c");
        assert_eq!(regex_escape("(x|y) [z] {1} ^$ + ? \\"), "\\(x\\|y\\) \\[z\\] \\{1\\} \\^\\$ \\+ \\? \\\\");
        assert_eq!(regex_escape("Camera 1 - Tür"), "Camera 1 - Tür");
    }

    #[test]
    fn search_query_is_quoted_and_or_combined() {
        assert_eq!(search_query("  ", &SEARCH_FIELDS), "*");
        assert_eq!(search_query("cam", &["Description"]), "\"Description\":~\"(?i)cam\"");
        assert_eq!(search_query(" a.b ", &["Description", "User name"]), "(\"Description\":~\"(?i)a\\\\.b\" OR \"User name\":~\"(?i)a\\\\.b\")");
        // Nothing a user types can leave the quotes or add a pipe.
        let sly = search_query("x\" | delete \"", &["Description"]);
        assert_eq!(sly, "\"Description\":~\"(?i)x\\\" \\\\| delete \\\"\"");
    }

    #[test]
    fn search_also_looks_in_names_of_another_language() {
        let english: BTreeSet<String> = ["Description", "User name", "severity", "Event type"].iter().map(|f| f.to_string()).collect();
        assert_eq!(search_fields(&english), ["Description", "Resource name", "User name", "Event type", "Rule name", "Log entry ID", "_msg"]);
        let german: BTreeSet<String> = ["Beschreibung", "Benutzername", "severity", "trace_id"].iter().map(|f| f.to_string()).collect();
        let fields = search_fields(&german);
        assert!(fields.contains(&"Beschreibung".to_string()) && fields.contains(&"Benutzername".to_string()) && fields.contains(&"Description".to_string()));
        assert!(!fields.contains(&"severity".to_string()) && !fields.contains(&"trace_id".to_string()));
    }

    #[test]
    fn rows_are_read_line_by_line_and_sorted_by_time() {
        let body = "{\"_time\":\"2026-12-10T10:00:00Z\",\"Description\":\"b\",\"n\":3}\n\nnot json\n{\"_time\":\"2026-12-10T10:00:00.5Z\",\"Description\":\"c\"}\r\n{\"_time\":\"2026-12-10T09:59:59.999999Z\",\"Description\":\"a\",\"x\":null}\n";
        let mut rows = parse_rows(body);
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0]["n"], "3");
        assert_eq!(rows[2]["x"], "");
        let order = |rows: &[Row]| rows.iter().map(|r| r["Description"].clone()).collect::<String>();
        sort_rows(&mut rows, false);
        assert_eq!(order(&rows), "cba");
        sort_rows(&mut rows, true);
        assert_eq!(order(&rows), "abc");
    }

    #[test]
    fn columns_follow_the_data() {
        let rows = vec![
            row(&[("_time", "t"), ("User name", "anna"), ("severity", "Info"), ("trace_id", "1"), ("_msg", "m"), ("scope.name", "s"), ("telemetry.sdk", "x"), ("Resource ID", "r"), ("Zebra", "z")]),
            row(&[("_time", "t"), ("Description", "d"), ("alpha", "a"), ("Rule name", ""), ("service.name", "ms")]),
        ];
        assert_eq!(columns(&rows), ["_time", "severity", "Description", "User name", "service.name", "alpha", "Zebra"]);
        // A server in another language: its names are the columns, the time stays first.
        let german = vec![row(&[("_time", "t"), ("Beschreibung", "d"), ("Benutzername", "anna"), ("severity", "Info")])];
        assert_eq!(columns(&german), ["_time", "severity", "Benutzername", "Beschreibung"]);
        assert!(columns(&[]).is_empty());
    }

    #[test]
    fn the_bounds_are_kept() {
        let a = asked(&[]).unwrap();
        assert_eq!((a.take, a.page, a.oldest_first, a.search.as_str()), (DEFAULT_TAKE, 0, false, ""));
        assert_eq!(a.to - a.from, Duration::hours(24));
        assert_eq!(asked(&[("take", "9999")]).unwrap().take, MAX_TAKE);
        assert_eq!(asked(&[("take", "0")]).unwrap().take, 1);
        assert!(asked(&[("order", "old")]).unwrap().oldest_first);

        assert!(asked(&[("from", "2026-11-09T12:00:00Z"), ("to", "2026-12-10T12:00:00Z")]).is_ok()); // 31 days
        assert!(asked(&[("from", "2026-11-09T11:59:59Z"), ("to", "2026-12-10T12:00:00Z")]).unwrap_err().contains("31 days"));
        assert!(asked(&[("from", "2026-12-10T13:00:00+01:00")]).is_err()); // ends when it starts
        assert!(asked(&[("from", "yesterday")]).is_err());

        assert!(asked(&[("page", "100"), ("take", "500")]).is_ok()); // offset 50,000
        assert!(asked(&[("page", "101"), ("take", "500")]).unwrap_err().contains("Narrow"));
        assert!(asked(&[("page", "501")]).unwrap_err().contains("50,000"));

        assert!(asked(&[("q", &"x".repeat(200))]).is_ok());
        assert!(asked(&[("q", &"x".repeat(201))]).is_err());
        assert_eq!(asked(&[("q", "  door  ")]).unwrap().search, "door");
    }

    #[test]
    fn filters_take_only_sane_names_and_values() {
        let f = |json: &str| asked(&[("filters", json)]).map(|a| a.filters);
        assert_eq!(f("{\"severity\":[\"Error\",\"Warn\"],\"User name\":\"anna\",\"Empty\":[]}").unwrap(), BTreeMap::from([("User name".to_string(), vec!["anna".to_string()]), ("severity".to_string(), vec!["Error".to_string(), "Warn".to_string()])]));
        assert!(f("").unwrap().is_empty());
        assert!(f("[1]").is_err());
        assert!(f("{\"severity\":[1]}").is_err());
        assert!(f("{\"severity\":{\"a\":1}}").is_err());
        assert!(f("{\"a\\nb\":[\"x\"]}").is_err());
        assert!(f("{\"_stream\":[\"x\"]}").is_err());
        assert!(f(&format!("{{\"{}\":[\"x\"]}}", "n".repeat(101))).is_err());
        // A name is words: nothing technical, and nothing that means something in a query.
        for name in ["trace_id", "Resource ID", "telemetry.sdk.name", "scope.name", " severity", "severity ", "a:b", "a|b", "a\\\"b", "a\\\\b", "a{b}", "a=b", "a*", "a,b", "a\\tb", "sev\\u0000erity", "a\\u2028b", "a`b", "a~b", "a!b", "a<b"] {
            assert!(f(&format!("{{\"{name}\":[\"x\"]}}")).is_err(), "{name}");
        }
        for name in ["Location IP address", "service.name", "Benutzername", "Zutritt gewährt", "Type d’événement", "Log entry ID", "CPU (percent)", "a/b", "Rule-name_2"] {
            assert!(f(&format!("{{\"{name}\":[\"x\"]}}")).is_ok(), "{name}");
        }
        // The names and the values travel as JSON beside the query, never inside it: a value keeps whatever was typed.
        let sly = asked(&[("filters", "{\"User name\":[\"x\\\" | delete *\"]}")]).unwrap();
        let sent = rows_form("*", &sly);
        assert_eq!(sent[0], ("query", "*".to_string()));
        assert_eq!(sent.iter().find(|(k, _)| *k == "extra_filters").map(|(_, v)| serde_json::from_str::<Value>(v).unwrap()), Some(serde_json::json!({ "User name": ["x\" | delete *"] })));
        let values = |n: usize| format!("{{\"severity\":[{}]}}", (0..n).map(|i| format!("\"v{i}\"")).collect::<Vec<_>>().join(","));
        assert!(f(&values(20)).is_ok());
        assert!(f(&values(21)).unwrap_err().contains("20 values"));
    }

    #[test]
    fn the_forms_are_what_the_gateway_takes() {
        let ask = asked(&[("from", "2026-12-10T10:00:00+01:00"), ("to", "2026-12-10T11:00:00.250Z"), ("page", "2"), ("take", "50"), ("filters", "{\"severity\":[\"Error\"]}")]).unwrap();
        let newest = rows_form("*", &ask);
        assert_eq!(newest, [("query", "*".to_string()), ("start", "2026-12-10T09:00:00.000Z".into()), ("end", "2026-12-10T11:00:00.250Z".into()), ("extra_filters", "{\"severity\":[\"Error\"]}".into()), ("limit", "50".into()), ("offset", "100".into())]);
        let oldest = rows_form("*", &Ask { oldest_first: true, filters: BTreeMap::new(), ..ask });
        assert_eq!(oldest, [("query", "* | sort by (_time) offset 100 limit 50".to_string()), ("start", "2026-12-10T09:00:00.000Z".into()), ("end", "2026-12-10T11:00:00.250Z".into())]);
    }

    #[test]
    fn facets_leave_out_hidden_fields() {
        let body = r#"{"facets":[
            {"field_name":"trace_id","values":[{"field_value":"1","hits":1}]},
            {"field_name":"Zone","values":[{"field_value":"a","hits":1}]},
            {"field_name":"Description","values":[{"field_value":"long","hits":1}]},
            {"field_name":"User name","values":[{"field_value":"ben","hits":2},{"field_value":"anna","hits":7}]},
            {"field_name":"severity","values":[{"field_value":"Info","hits":"x"}]},
            {"field_name":"_stream","values":[]}]}"#;
        let facets = parse_facets(body);
        assert_eq!(facets.iter().map(|f| f.field.as_str()).collect::<Vec<_>>(), ["severity", "User name", "Zone"]);
        assert_eq!(facets[1].values, [FacetValue { value: "anna".into(), hits: 7 }, FacetValue { value: "ben".into(), hits: 2 }]);
        assert!(parse_facets("not json").is_empty());
    }

    #[test]
    fn failures_are_sentences() {
        assert!(describe(Kind::Audit, 403, "").message.contains("does not allow you to read the audit log"));
        assert!(describe(Kind::System, 404, "<html>").message.contains("not available on this Milestone version"));
        assert!(describe(Kind::System, 503, "").message.contains("not running"));
        assert_eq!(describe(Kind::Audit, 400, " bad query ").message, "Milestone could not read the audit log (400): bad query");
        assert_eq!(describe(Kind::Audit, 418, "").status, Some(418));
        assert_eq!(Kind::parse("audit"), Some(Kind::Audit));
        assert_eq!(Kind::parse("rule"), Some(Kind::Rule));
        assert_eq!(Kind::parse("rules"), None);
        assert!(describe(Kind::Rule, 403, "").message.contains("does not allow you to read the rule log"));
    }
}

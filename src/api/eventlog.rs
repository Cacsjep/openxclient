//! Milestone's event log: the events the Event Server stored (Events REST API, `GET events`), for
//! administrators (`admin_only`), read with their own login. A page of a range with a search of the
//! message and the filters Event (an event type) and Device (a source); the values to filter by,
//! counted in the newest events of the range; and the same as CSV.
//!
//! Milestone keeps only the events of types whose retention an administrator set above 0 days (in
//! the Management Client, Tools > Options > Alarms and Events); it does not say which, and gives no
//! total (6.14).

use super::*;
use serde_json::Map;
use super::logcsv::{file, in_pieces, local, thousands};

const DEFAULT_TAKE: u32 = 100;
const TAKE_AT_MOST: u32 = 500;
/// Milestone's largest page (`size`, 1 to 2000).
const READ_AT_MOST: u32 = 2000;
const DAYS_AT_MOST: i64 = 31;
const OFFSET_AT_MOST: u64 = 50_000;
const SEARCH_AT_MOST: usize = 200;
/// The rows of a CSV file: ten pages of Milestone.
const FILE_AT_MOST: u32 = 20_000;
const VALUES_A_MINUTE: u32 = 60;

/// One request of the page, checked.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Ask {
    from: chrono::DateTime<chrono::Utc>,
    to: chrono::DateTime<chrono::Utc>,
    search: String,
    /// The id of an event type, in small letters.
    event: Option<String>,
    /// A source as Milestone writes it: `cameras/<id>`.
    source: Option<String>,
    page: u32,
    take: u32,
    oldest_first: bool,
}

/// `cameras/<id>`, `recordingServers/<id>`: a kind of letters and an id.
fn source_ok(text: &str) -> Option<String> {
    let (kind, id) = text.split_once('/')?;
    let id = uuid::Uuid::parse_str(id).ok()?;
    (!kind.is_empty() && kind.len() <= 40 && kind.chars().all(|c| c.is_ascii_alphanumeric())).then(|| format!("{kind}/{id}"))
}

impl Ask {
    /// `from`, `to` (ISO; without them the last 24 hours), `q`, `event`, `source`, `page`, `take`, `order` ("new" or "old").
    pub(crate) fn parse(q: &HashMap<String, String>, now: chrono::DateTime<chrono::Utc>) -> Result<Ask, String> {
        let time = |key: &str| match q.get(key).map(|t| t.trim()).filter(|t| !t.is_empty()) {
            None => Ok(None),
            Some(t) => chrono::DateTime::parse_from_rfc3339(t).map(|d| Some(d.with_timezone(&chrono::Utc))).map_err(|_| "The time range is not valid".to_string()),
        };
        let to = time("to")?.unwrap_or(now);
        let from = time("from")?.unwrap_or(to - chrono::Duration::hours(24));
        if from >= to {
            return Err("The time range ends before it starts".into());
        }
        if to - from > chrono::Duration::days(DAYS_AT_MOST) {
            return Err(format!("The time range can be {DAYS_AT_MOST} days at most. Choose a shorter one."));
        }
        let search = q.get("q").map(|t| t.trim().to_string()).unwrap_or_default();
        if search.chars().count() > SEARCH_AT_MOST || search.chars().any(char::is_control) {
            return Err(format!("The search text can be {SEARCH_AT_MOST} characters of one line at most"));
        }
        let given = |key: &str| q.get(key).map(|t| t.trim()).filter(|t| !t.is_empty());
        let event = given("event").map(|e| uuid::Uuid::parse_str(e).map(|u| u.to_string()).map_err(|_| "This is not the id of an event".to_string())).transpose()?;
        let source = given("source").map(|s| source_ok(s).ok_or_else(|| "This is not a device of Milestone".to_string())).transpose()?;
        let take = q.get("take").and_then(|t| t.parse().ok()).unwrap_or(DEFAULT_TAKE).clamp(1, TAKE_AT_MOST);
        let page: u32 = q.get("page").and_then(|t| t.parse().ok()).unwrap_or(0);
        if u64::from(page) * u64::from(take) > OFFSET_AT_MOST {
            return Err("Only the first 50,000 events can be paged through. Narrow the time range, the search or the filters to see the others.".into());
        }
        Ok(Ask { from, to, search, event, source, page, take, oldest_first: q.get("order").is_some_and(|o| o == "old") })
    }

    /// The address of one page of Milestone: `size` events from `page`. Values are quoted as
    /// Milestone takes them, an apostrophe doubled (measured on 2026 R2).
    fn address(&self, page: u32, size: u32, filtered: bool) -> String {
        let quoted = |v: &str| format!("'{}'", v.replace('\'', "''"));
        let time = |t: chrono::DateTime<chrono::Utc>| quoted(&t.to_rfc3339_opts(chrono::SecondsFormat::Millis, true));
        let mut out = format!("events?time={}&page={page}&size={size}&orderBy={}", enc(&format!("gt:{},lt:{}", time(self.from), time(self.to))), if self.oldest_first { "asc:time" } else { "desc:time" });
        if !self.search.is_empty() {
            out.push_str(&format!("&message={}", enc(&format!("contains:{}", quoted(&self.search)))));
        }
        if filtered {
            if let Some(e) = &self.event {
                out.push_str(&format!("&type={}", enc(&format!("equals:{}", quoted(e)))));
            }
            if let Some(s) = &self.source {
                out.push_str(&format!("&source.id={}", enc(&format!("equals:{}", quoted(s)))));
            }
        }
        out
    }
}

/// A value of a query, every byte but letters, digits and `-._~` written as `%XX`.
fn enc(text: &str) -> String {
    text.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

/// The kind of a source in words: the resource Milestone names it by.
fn kind_word(source: &str) -> String {
    let kind = source.split('/').next().unwrap_or_default();
    match kind {
        "cameras" => "Camera",
        "microphones" => "Microphone",
        "speakers" => "Speaker",
        "metadata" => "Metadata",
        "inputEvents" => "Input",
        "outputs" => "Output",
        "hardware" => "Hardware",
        "recordingServers" => "Recording server",
        "userDefinedEvents" => "User-defined event",
        "genericEvents" => "Generic event",
        "analyticsEvents" => "Analytics event",
        "alarms" => "Alarm",
        "sites" => "Site",
        "mipKinds" | "mipItems" => "Plug-in",
        other => return other.to_string(),
    }
    .to_string()
}

/// One event as the page shows it.
fn row(e: &Value, names: &Map<String, Value>) -> Value {
    let text = |k: &str| e[k].as_str().unwrap_or_default().to_string();
    let event = text("type").to_lowercase();
    let source = text("source");
    json!({
        "time": text("time"),
        "event": names.get(&event).and_then(Value::as_str).unwrap_or(if event.is_empty() { "" } else { "Unknown event" }),
        "eventId": event,
        "device": e["sourceName"].as_str().filter(|n| !n.is_empty()).unwrap_or("Unknown"),
        "kind": kind_word(&source),
        "source": source,
        "message": text("message"),
        "number": e["localId"].as_u64(),
        "id": text("id"),
    })
}

/// One page of Milestone, and whether there is a next one.
async fn read_page(me: &Me, address: &str) -> Result<(Vec<Value>, bool), MsError> {
    let v = me.client.call(Method::GET, address, None).await?;
    Ok((v["array"].as_array().cloned().unwrap_or_default(), v["_links"]["next"].as_str().is_some_and(|n| !n.is_empty())))
}

/// What was looked for, for Activity: the range, the search and the filters in words.
fn look(ask: &Ask, rows: &[Value], names: &Map<String, Value>) -> String {
    let at = |t: chrono::DateTime<chrono::Utc>| crate::models::moment(t.timestamp_millis());
    let mut detail = format!("Event log, {} to {}", at(ask.from), at(ask.to));
    if !ask.search.is_empty() {
        detail.push_str(&format!(", search '{}'", ask.search));
    }
    if let Some(e) = &ask.event {
        detail.push_str(&format!(", event: {}", names.get(e).and_then(Value::as_str).unwrap_or("Unknown event")));
    }
    if let Some(s) = &ask.source {
        let name = rows.iter().find(|r| r["source"].as_str() == Some(s.as_str())).and_then(|r| r["device"].as_str()).map(String::from);
        detail.push_str(&format!(", device: {}", name.unwrap_or_else(|| kind_word(s))));
    }
    detail
}

async fn names(app: &App, me: &Me) -> Map<String, Value> {
    rules::event_types(app, me).await.unwrap_or_default()
}

/// `GET /api/milestone/events`: one page. With `count=true` (the range, the search or a filter
/// changed) the look is written into Activity, as for Milestone's other logs.
pub(super) async fn page(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Query(q): Query<HashMap<String, String>>) -> R {
    let ask = Ask::parse(&q, chrono::Utc::now()).map_err(bad)?;
    let fresh = q.get("count").is_some_and(|c| c == "true" || c == "1");
    let address = ask.address(ask.page, ask.take, true);
    let (read, names) = tokio::join!(read_page(&me, &address), names(&app, &me));
    let rows: Vec<Value> = read.as_ref().map(|(events, _)| events.iter().map(|e| row(e, &names)).collect()).unwrap_or_default();
    if fresh {
        let mut detail = look(&ask, &rows, &names);
        if let Err(e) = &read {
            detail.push_str(&format!(". {}", e.message));
        }
        app.store.audit(&who, "Milestone log read", &detail, read.is_ok());
    }
    let (_, more) = read.map_err(log_failed)?;
    Ok(Json(json!({ "rows": rows, "more": more, "page": ask.page, "take": ask.take })))
}

/// `GET /api/milestone/events/values`: the events and devices to filter by, counted in the newest
/// 2000 events of the range with the search (not the filters: a filter offers what else there is).
/// `whole`: the range has no more than these, so the counts are those of the range.
pub(super) async fn values(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Query(q): Query<HashMap<String, String>>) -> R {
    let ask = Ask { oldest_first: false, ..Ask::parse(&q, chrono::Utc::now()).map_err(bad)? };
    not_too_often(&who, "event log values", VALUES_A_MINUTE)?;
    let address = ask.address(0, READ_AT_MOST, false);
    let (read, names) = tokio::join!(read_page(&me, &address), names(&app, &me));
    let (events, more) = read.map_err(log_failed)?;
    let mut by_event: HashMap<String, (String, u64)> = HashMap::new();
    let mut by_device: HashMap<String, (String, String, u64)> = HashMap::new();
    for e in &events {
        let r = row(e, &names);
        let id = r["eventId"].as_str().unwrap_or_default().to_string();
        if !id.is_empty() {
            by_event.entry(id).or_insert_with(|| (r["event"].as_str().unwrap_or_default().to_string(), 0)).1 += 1;
        }
        if let Some(source) = r["source"].as_str().and_then(source_ok) {
            by_device.entry(source).or_insert_with(|| (r["device"].as_str().unwrap_or_default().to_string(), r["kind"].as_str().unwrap_or_default().to_string(), 0)).2 += 1;
        }
    }
    let events: Vec<Value> = by_event.into_iter().map(|(id, (name, hits))| json!({ "value": id, "label": name, "hits": hits })).collect();
    let devices: Vec<Value> = by_device.into_iter().map(|(id, (name, kind, hits))| json!({ "value": id, "label": name, "kind": kind, "hits": hits })).collect();
    Ok(Json(json!({ "events": events, "devices": devices, "whole": !more })))
}

/// `GET /api/milestone/events/csv`: the events of the range with the search and the filters, in the
/// order of the page, up to 20,000 (ten pages of Milestone; an event that two pages both hold is
/// written once).
pub(super) async fn csv(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Query(q): Query<HashMap<String, String>>) -> Result<Response, ApiError> {
    let ask = Ask::parse(&q, chrono::Utc::now()).map_err(bad)?;
    not_too_often(&who, "logs as CSV", 6)?;
    let names = names(&app, &me).await;
    let (mut rows, mut seen, mut more) = (Vec::new(), std::collections::HashSet::new(), true);
    let mut page = 0;
    while more && (rows.len() as u32) < FILE_AT_MOST {
        match read_page(&me, &ask.address(page, READ_AT_MOST, true)).await {
            Ok((events, next)) => {
                more = next && !events.is_empty();
                rows.extend(events.iter().filter(|e| seen.insert(e["id"].as_str().unwrap_or_default().to_string())).map(|e| row(e, &names)));
            }
            Err(e) => {
                note_refused(&app, &who, "Milestone log downloaded", &look(&ask, &rows, &names), &e.message);
                return Err(log_failed(e));
            }
        }
        page += 1;
    }
    rows.truncate(FILE_AT_MOST as usize);
    let looked = look(&ask, &rows, &names);
    app.store.audit(&who, "Milestone log downloaded", &format!("{looked}; {} entries as CSV", thousands(rows.len() as u64)), true);
    let said = more.then(|| format!("Only the {} {} events are in this file. Narrow the time range, the search or the filters to get the others.", if ask.oldest_first { "oldest" } else { "newest" }, thousands(rows.len() as u64)));
    let cell = |r: &Value, k: &str| r[k].as_str().map(String::from).or_else(|| r[k].as_u64().map(|n| n.to_string())).unwrap_or_default();
    Ok(file("milestone-event-log", &["Time", "Event", "Device", "Kind", "Message", "Number"], in_pieces(rows, move |r| vec![local(&cell(&r, "time")), cell(&r, "event"), cell(&r, "device"), cell(&r, "kind"), cell(&r, "message"), cell(&r, "number")]), said))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asked(pairs: &[(&str, &str)]) -> Result<Ask, String> {
        let now = chrono::DateTime::parse_from_rfc3339("2026-12-17T12:00:00Z").unwrap().with_timezone(&chrono::Utc);
        Ask::parse(&pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(), now)
    }

    #[test]
    fn a_search_and_the_filters_reach_milestone_quoted_and_nothing_else_does() {
        let ask = asked(&[("q", "it's, 'x'"), ("event", "6EB95DD6-7CCC-4BCE-99F8-AF0D0B582D77"), ("source", "cameras/0b4e2a51-6a01-4e8f-9b0a-3b7c4f1e2d90"), ("order", "old")]).unwrap();
        let address = ask.address(2, 100, true);
        let go = reqwest::Url::parse(&format!("https://vms.example/{address}")).unwrap();
        let decoded: String = go.query_pairs().map(|(k, v)| format!("{k}={v}\n")).collect();
        assert_eq!(decoded, "time=gt:'2026-12-16T12:00:00.000Z',lt:'2026-12-17T12:00:00.000Z'\npage=2\nsize=100\norderBy=asc:time\nmessage=contains:'it''s, ''x'''\ntype=equals:'6eb95dd6-7ccc-4bce-99f8-af0d0b582d77'\nsource.id=equals:'cameras/0b4e2a51-6a01-4e8f-9b0a-3b7c4f1e2d90'\n");
        assert!(!ask.address(0, 2000, false).contains("type=") && !ask.address(0, 2000, false).contains("source.id"));
        // What could be more than a value is refused.
        assert!(asked(&[("event", "x' or 1")]).is_err());
        assert!(asked(&[("source", "cameras/0b4e2a51-6a01-4e8f-9b0a-3b7c4f1e2d90'&type=x")]).is_err());
        assert!(asked(&[("source", "ca meras/0b4e2a51-6a01-4e8f-9b0a-3b7c4f1e2d90")]).is_err());
        assert!(asked(&[("q", "a\nb")]).is_err());
        assert!(asked(&[("from", "2026-11-01T00:00:00Z")]).is_err());
        assert!(asked(&[("page", "600"), ("take", "100")]).is_err());
    }

    #[test]
    fn an_event_is_shown_with_the_names_of_its_type_and_its_device() {
        let names = json!({ "6eb95dd6-7ccc-4bce-99f8-af0d0b582d77": "Motion Started" });
        let e = json!({ "type": "6EB95DD6-7CCC-4BCE-99F8-AF0D0B582D77", "source": "cameras/0b4e2a51-6a01-4e8f-9b0a-3b7c4f1e2d90", "sourceName": "Gate", "message": "Motion Started", "time": "2026-12-17T10:00:00.1234567Z", "localId": 42, "id": "a" });
        let r = row(&e, names.as_object().unwrap());
        assert_eq!((r["event"].as_str(), r["device"].as_str(), r["kind"].as_str(), r["number"].as_u64()), (Some("Motion Started"), Some("Gate"), Some("Camera"), Some(42)));
        assert_eq!(row(&json!({ "type": "1dd4f1ab-3cda-4f5c-93d7-b0c78d2bc6ad", "source": "plugins/x" }), &Map::new())["event"], "Unknown event");
    }
}

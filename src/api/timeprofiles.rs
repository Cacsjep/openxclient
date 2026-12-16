//! The calendar of a time profile of the kind Calendar: single appointments and series, added and
//! removed with the signed-in user's own login through Milestone's tasks of the profile. Measured
//! on 2026 R2: `AddAppointment`, `AddRecurringAppointment`, `RemoveAppointment` and
//! `RemoveRecurringAppointment` answer at once (`state` "Success", no task record); a body that
//! lacks keys is not refused but filled with defaults (start now, end now), so this service always
//! sends every key, checked. Times are the management server's wall clock: a time with an offset
//! is turned into it, and every time reads back without an offset; so they are sent without one.
//! The appointments have no ids of their own: the selection a remove takes is offered only by the
//! template of the remove task (`POST timeProfiles/<id>?task=Remove…&definitions` with an empty
//! selection answers 400 "Invalid selection" with the options), an appointment is
//! "<ticks of its start>-<place, from 1>" and a series its `appointmentRootId`, which Milestone
//! makes anew at every save of the profile. So a remove reads the profile and the template right
//! before, finds the entry the page showed by its values and takes the selection the template
//! offers for it. A change is an add followed by a remove (an add that fails loses nothing).
//! Exceptions of one occurrence of a series are SOAP only and left out.

use axum::extract::{Path, State};
use axum::http::{Method, StatusCode};
use axum::{Extension, Json};
use chrono::{NaiveDate, NaiveDateTime, NaiveTime};
use serde_json::{json, Map, Value};

use super::devadmin::follow;
use super::events::guid;
use super::{bad, conflict, not_found, not_too_often, note, note_refused, refused, ApiError, App, Me, Why, R};
use crate::milestone::MsError;

const CHANGES_A_MINUTE: u32 = 30;
const SUBJECT_AT_MOST: usize = 256;
/// An entry of the calendar as the page sends it back, in bytes.
const ENTRY_AT_MOST: usize = 8 * 1024;
pub(crate) const ONE: &str = "timeProfileAppointmentRoot";
pub(crate) const SERIES: &str = "timeProfileAppointmentRecur";
const FREQUENCIES: &[&str] = &["Daily", "Weekly", "Monthly", "Yearly"];
const OCCURRENCES: &[&str] = &["None", "First", "Second", "Third", "Fourth", "Last"];
const PATTERNS: &[&str] = &["Explicit", "Calculated"];
const LIMITS: &[&str] = &["NoLimit", "LimitByNumberOfOccurrences", "LimitByDate"];
const DAYS: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
const MONTHS: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
/// What tells a series apart besides the id Milestone makes anew at every save.
const SERIES_KEYS: &[&str] = &["subject", "startDateTime", "endDateTime", "recurrenceOccurrenceStartTime", "recurrenceOccurrenceDuration", "recurrencePatternType", "recurrencePatternFrequency", "recurrencePatternInterval", "recurrencePatternDaysOfWeek", "recurrencePatternDayOfMonth", "recurrencePatternMonthOfYear", "recurrencePatternOccurrenceOfDayInMonth", "recurrenceRangeStartDate", "recurrenceRangeEndDate", "recurrenceRangeLimit", "recurrenceRangeMaxOccurrences"];
const ONE_KEYS: &[&str] = &["subject", "startDateTime", "endDateTime", "allDayEvent"];

fn text<'a>(o: &'a Map<String, Value>, key: &str) -> Result<&'a str, String> {
    o.get(key).and_then(Value::as_str).ok_or_else(|| format!("{key} is missing."))
}
fn number(o: &Map<String, Value>, key: &str, low: i64, high: i64, what: &str) -> Result<i64, String> {
    let n = o.get(key).and_then(Value::as_i64).ok_or_else(|| format!("{what} must be a whole number."))?;
    if n < low || n > high {
        return Err(format!("{what} must be between {low} and {high}."));
    }
    Ok(n)
}
fn one_of<'a>(o: &'a Map<String, Value>, key: &str, choices: &[&str], what: &str) -> Result<&'a str, String> {
    let v = text(o, key)?;
    if choices.contains(&v) { Ok(v) } else { Err(format!("{what} must be one of its choices.")) }
}
fn subject(o: &Map<String, Value>) -> Result<String, String> {
    let s = text(o, "subject").map_err(|_| "A subject is needed.".to_string())?.trim().to_string();
    if s.is_empty() {
        return Err("A subject is needed.".into());
    }
    if s.chars().count() > SUBJECT_AT_MOST {
        return Err(format!("The subject is too long: at most {SUBJECT_AT_MOST} characters are taken."));
    }
    if s.chars().any(char::is_control) {
        return Err("The subject holds characters that cannot be written.".into());
    }
    Ok(s)
}
/// A moment of the management server's wall clock, "2026-12-17T10:00:00", without an offset.
fn wall(o: &Map<String, Value>, key: &str, what: &str) -> Result<NaiveDateTime, String> {
    let t = text(o, key).map_err(|_| format!("{what} is missing."))?;
    let at = NaiveDateTime::parse_from_str(t, "%Y-%m-%dT%H:%M:%S").map_err(|_| format!("{what} must be a date and a time."))?;
    if !(2000..=2199).contains(&chrono::Datelike::year(&at)) {
        return Err(format!("{what} must lie between the years 2000 and 2199."));
    }
    Ok(at)
}
fn day(o: &Map<String, Value>, key: &str, what: &str) -> Result<NaiveDate, String> {
    Ok(wall(o, key, what)?.date())
}
fn clock(t: &str, what: &str) -> Result<NaiveTime, String> {
    NaiveTime::parse_from_str(t, "%H:%M:%S").or_else(|_| NaiveTime::parse_from_str(t, "%H:%M")).map_err(|_| format!("{what} must be a time of day."))
}
const STAMP: &str = "%Y-%m-%dT%H:%M:%S";

/// The body of `AddAppointment`: every key, checked. An appointment of whole days starts at the
/// first day's midnight and ends at the midnight after its last day.
pub(crate) fn appointment(asked: &Value) -> Result<Map<String, Value>, String> {
    let o = asked.as_object().ok_or("The appointment is missing.")?;
    if let Some(k) = o.keys().find(|k| !ONE_KEYS.contains(&k.as_str())) {
        return Err(format!("{k} cannot be set here."));
    }
    let subject = subject(o)?;
    let all_day = o.get("allDayEvent").map(|v| v.as_bool().ok_or("All day must be on or off.")).transpose()?.unwrap_or(false);
    let (mut start, mut end) = (wall(o, "startDateTime", "The start")?, wall(o, "endDateTime", "The end")?);
    if all_day {
        start = start.date().and_time(NaiveTime::MIN);
        end = end.date().and_time(NaiveTime::MIN);
        if end <= start {
            end = start + chrono::Duration::days(1);
        }
    }
    if end <= start {
        return Err("The end must come after the start.".into());
    }
    if end - start > chrono::Duration::days(366) {
        return Err("An appointment lasts at most a year.".into());
    }
    let mut b = Map::new();
    b.insert("allDayEvent".into(), json!(all_day));
    b.insert("startDateTime".into(), json!(start.format(STAMP).to_string()));
    b.insert("endDateTime".into(), json!(end.format(STAMP).to_string()));
    b.insert("subject".into(), json!(subject));
    Ok(b)
}

/// The body of `AddRecurringAppointment`: every key Milestone takes, checked, the ones a frequency
/// does not use set to what Milestone itself writes for them.
pub(crate) fn series(asked: &Value) -> Result<Map<String, Value>, String> {
    let o = asked.as_object().ok_or("The series is missing.")?;
    if let Some(k) = o.keys().find(|k| !SERIES_KEYS.contains(&k.as_str()) || k.as_str() == "startDateTime" || k.as_str() == "endDateTime") {
        return Err(format!("{k} cannot be set here."));
    }
    let subject = subject(o)?;
    let frequency = one_of(o, "recurrencePatternFrequency", FREQUENCIES, "How often")?;
    let interval = number(o, "recurrencePatternInterval", 1, 999, "Every")?;
    let start = clock(text(o, "recurrenceOccurrenceStartTime").map_err(|_| "The start time is missing.".to_string())?, "The start time")?;
    let duration = clock(text(o, "recurrenceOccurrenceDuration").map_err(|_| "The duration is missing.".to_string())?, "The duration")?;
    if duration == NaiveTime::MIN {
        return Err("The duration must be longer than nothing.".into());
    }
    let mut pattern = o.get("recurrencePatternType").and_then(Value::as_str).unwrap_or("Explicit");
    if !PATTERNS.contains(&pattern) {
        return Err("How the days are counted must be one of its choices.".into());
    }
    let (mut days, mut month_day, mut month, mut occurrence) = (127, 1, 1, "None");
    match frequency {
        "Daily" => pattern = "Explicit",
        "Weekly" => {
            pattern = "Explicit";
            days = number(o, "recurrencePatternDaysOfWeek", 1, 127, "The days of the week")?;
        }
        _ => {
            if frequency == "Yearly" {
                month = number(o, "recurrencePatternMonthOfYear", 1, 12, "The month")?;
            }
            if pattern == "Calculated" {
                days = number(o, "recurrencePatternDaysOfWeek", 1, 127, "The days of the week")?;
                occurrence = one_of(o, "recurrencePatternOccurrenceOfDayInMonth", OCCURRENCES, "Which of them")?;
                if occurrence == "None" {
                    return Err("Choose which of the days in the month.".into());
                }
            } else {
                month_day = number(o, "recurrencePatternDayOfMonth", 1, 31, "The day of the month")?;
            }
        }
    }
    let from = day(o, "recurrenceRangeStartDate", "The first day")?;
    let limit = one_of(o, "recurrenceRangeLimit", LIMITS, "How the series ends")?;
    let (mut until, mut count) = (from, 10);
    match limit {
        "LimitByDate" => {
            until = day(o, "recurrenceRangeEndDate", "The last day")?;
            if until < from {
                return Err("The last day must not come before the first.".into());
            }
        }
        // Milestone refuses an end before the start even when the series has no end (measured).
        "LimitByNumberOfOccurrences" => count = number(o, "recurrenceRangeMaxOccurrences", 1, 999, "The number of times")?,
        _ => {}
    }
    let mut b = Map::new();
    b.insert("subject".into(), json!(subject));
    b.insert("recurrenceOccurrenceStartTime".into(), json!(start.format("%H:%M:00").to_string()));
    b.insert("recurrenceOccurrenceDuration".into(), json!(duration.format("%H:%M:00").to_string()));
    b.insert("recurrencePatternFrequency".into(), json!(frequency));
    b.insert("recurrencePatternInterval".into(), json!(interval));
    b.insert("recurrencePatternDaysOfWeek".into(), json!(days));
    b.insert("recurrencePatternDayOfMonth".into(), json!(month_day));
    b.insert("recurrencePatternMonthOfYear".into(), json!(month));
    b.insert("recurrencePatternOccurrenceOfDayInMonth".into(), json!(occurrence));
    b.insert("recurrencePatternType".into(), json!(pattern));
    b.insert("recurrenceRangeStartDate".into(), json!(from.and_time(NaiveTime::MIN).format(STAMP).to_string()));
    b.insert("recurrenceRangeEndDate".into(), json!(until.and_time(NaiveTime::MIN).format(STAMP).to_string()));
    b.insert("recurrenceRangeLimit".into(), json!(limit));
    b.insert("recurrenceRangeMaxOccurrences".into(), json!(count));
    Ok(b)
}

fn stamp(v: &Value) -> String {
    v.as_str().map(|t| t.replacen('T', " ", 1)).map(|t| t.strip_suffix(":00").map(String::from).unwrap_or(t)).unwrap_or_default()
}
fn hm(v: &Value) -> String {
    v.as_str().map(|t| t.get(..5).unwrap_or(t).to_string()).unwrap_or_default()
}

/// An appointment in words, for Activity: “Maintenance”, 2026-12-17 10:00 to 2026-12-17 11:00.
pub(crate) fn appointment_words(a: &Value) -> String {
    let s = a["subject"].as_str().unwrap_or("");
    if a["allDayEvent"] == true {
        let first = stamp(&a["startDateTime"]).get(..10).unwrap_or("").to_string();
        let last = a["endDateTime"].as_str().and_then(|t| NaiveDateTime::parse_from_str(t, STAMP).ok()).map(|e| (e - chrono::Duration::seconds(1)).format("%Y-%m-%d").to_string()).unwrap_or_default();
        return if first == last { format!("the appointment “{s}”, all day {first}") } else { format!("the appointment “{s}”, all day {first} to {last}") };
    }
    format!("the appointment “{s}”, {} to {}", stamp(&a["startDateTime"]), stamp(&a["endDateTime"]))
}

fn days_words(mask: i64) -> String {
    let names: Vec<&str> = (0..7).map(|i| (i + 1) % 7).filter(|i| mask & (1 << i) != 0).map(|i| DAYS[i]).collect();
    match names.len() {
        0 => String::new(),
        1 => names[0].to_string(),
        n => format!("{} and {}", names[..n - 1].join(", "), names[n - 1]),
    }
}

/// A series in words, for Activity: the series “Office”, every week on Monday and Friday, 08:00 for 01:00, from 2026-12-17, without end.
pub(crate) fn series_words(a: &Value) -> String {
    let s = a["subject"].as_str().unwrap_or("");
    let every = a["recurrencePatternInterval"].as_i64().unwrap_or(1);
    let unit = match a["recurrencePatternFrequency"].as_str().unwrap_or("") {
        "Daily" => "day",
        "Weekly" => "week",
        "Monthly" => "month",
        _ => "year",
    };
    let mut how = if every == 1 { format!("every {unit}") } else { format!("every {every} {unit}s") };
    let days = a["recurrencePatternDaysOfWeek"].as_i64().unwrap_or(0);
    let month = a["recurrencePatternMonthOfYear"].as_i64().unwrap_or(1).clamp(1, 12) as usize;
    let calculated = a["recurrencePatternType"] == "Calculated";
    match unit {
        "week" => how.push_str(&format!(" on {}", days_words(days))),
        "month" | "year" => {
            let in_month = if unit == "year" { format!(" of {}", MONTHS[month - 1]) } else { String::new() };
            if calculated {
                how.push_str(&format!(" on the {} {}{in_month}", a["recurrencePatternOccurrenceOfDayInMonth"].as_str().unwrap_or("").to_lowercase(), days_words(days)));
            } else {
                how.push_str(&format!(" on day {}{in_month}", a["recurrencePatternDayOfMonth"].as_i64().unwrap_or(1)));
            }
        }
        _ => {}
    }
    let from = stamp(&a["recurrenceRangeStartDate"]).get(..10).unwrap_or("").to_string();
    let end = match a["recurrenceRangeLimit"].as_str().unwrap_or("") {
        "LimitByDate" => format!("until {}", stamp(&a["recurrenceRangeEndDate"]).get(..10).unwrap_or("")),
        "LimitByNumberOfOccurrences" => format!("{} times", a["recurrenceRangeMaxOccurrences"].as_i64().unwrap_or(0)),
        _ => "without end".to_string(),
    };
    format!("the series “{s}”, {how}, {} for {}, from {from}, {end}", hm(&a["recurrenceOccurrenceStartTime"]), hm(&a["recurrenceOccurrenceDuration"]))
}

/// Whether an entry as read now is the one the page showed: the same values in every key that
/// tells it apart.
fn same(keys: &[&str], now: &Value, shown: &Value) -> bool {
    keys.iter().all(|k| now[*k] == shown[*k])
}

fn changed_meanwhile() -> ApiError {
    conflict("This was changed meanwhile. The page shows the calendar as it is now.")
}

/// The selection the remove task offers for the entry the page showed, read right before.
async fn selection(me: &Me, id: &str, list: &str, shown: &Value) -> Result<(String, Value), ApiError> {
    let item = me.client.call(Method::GET, &format!("timeProfiles/{id}"), None).await.map_err(gone)?;
    let entries = item["data"][list].as_array().cloned().unwrap_or_default();
    let keys = if list == ONE { ONE_KEYS } else { SERIES_KEYS };
    let at = entries.iter().position(|e| same(keys, e, shown)).ok_or_else(changed_meanwhile)?;
    let task = if list == ONE { "RemoveAppointment" } else { "RemoveRecurringAppointment" };
    let tpl = me.client.template(&format!("timeProfiles/{id}?task={task}&definitions"), json!({ "itemSelection": "" })).await?;
    let options = tpl["definitions"]["itemSelection"]["options"].as_array().cloned().unwrap_or_default();
    let entry = &entries[at];
    let name = entry["subject"].as_str().unwrap_or("");
    let picked = if list == ONE {
        // "<ticks of the start>-<place, from 1>": the ticks must be this entry's start, the place
        // its own and the name its own, wherever the template puts the option.
        let Some(ticks) = entry["startDateTime"].as_str().and_then(ticks_of) else {
            return Err(changed_meanwhile());
        };
        let value = format!("{ticks}-{}", at + 1);
        options.iter().find(|o| o["displayName"].as_str() == Some(name) && o["value"].as_str() == Some(value.as_str()))
    } else {
        options.iter().find(|o| o["value"].is_string() && o["value"] == entry["appointmentRootId"])
    };
    let value = picked.and_then(|o| o["value"].as_str()).ok_or_else(|| conflict("Milestone does not offer to remove this. The page shows the calendar as it is now."))?;
    Ok((value.to_string(), entry.clone()))
}

/// A wall-clock time as stored ("2026-12-17T10:00:00") in .NET ticks: 100 ns since 0001-01-01.
fn ticks_of(t: &str) -> Option<i128> {
    let at = NaiveDateTime::parse_from_str(t, STAMP).or_else(|_| NaiveDateTime::parse_from_str(t, "%Y-%m-%dT%H:%M:%S%.f")).ok()?;
    let since = at - NaiveDate::from_ymd_opt(1, 1, 1)?.and_time(NaiveTime::MIN);
    Some(since.num_seconds() as i128 * 10_000_000 + (since.subsec_nanos() / 100) as i128)
}

fn gone(e: MsError) -> ApiError {
    if e.status == Some(404) { not_found("This time profile") } else { e.into() }
}

/// Sends a task of the profile with a whole, checked body, and follows it should Milestone make a
/// task record of it (none was made on 2026 R2) so that the record is cleaned up.
async fn task(app: &App, me: &Me, id: &str, name: &str, task: &str, body: Value, what: &str) -> Result<(), ApiError> {
    let started = me.client.change_once(Method::POST, &format!("timeProfiles/{id}?task={task}"), body).await.map_err(|e| if e.status == Some(404) { not_found("This time profile") } else { refused(e) })?;
    follow(&app.store, &me.client, app.conn.client().as_deref(), &started, std::time::Duration::from_secs(60), what, (&me.user, name)).await.map(|_| ())
}

/// `POST /api/events/timeprofiles/{id}/calendar` `{add?: {one|series: {...}}, remove?: {one|series: <entry as read>}}`:
/// adds, removes, or changes (adds the new one, then removes the old one). One entry in Activity
/// per outcome, "Time profile changed", saying what was added and removed.
pub async fn calendar(State(app): State<App>, Extension(me): Extension<Me>, Path(id): Path<String>, Json(asked): Json<Value>) -> R {
    let id = guid(&id, "a time profile")?;
    let add = match (asked["add"].get("one"), asked["add"].get("series")) {
        (Some(a), None) => Some((false, appointment(a).map_err(bad)?)),
        (None, Some(s)) => Some((true, series(s).map_err(bad)?)),
        (None, None) if asked["add"].is_null() => None,
        _ => return Err(bad("Add one appointment or one series")),
    };
    let remove = match (asked["remove"].get("one"), asked["remove"].get("series")) {
        (Some(a), None) if a.is_object() => Some((ONE, a.clone())),
        (None, Some(s)) if s.is_object() => Some((SERIES, s.clone())),
        (None, None) if asked["remove"].is_null() => None,
        _ => return Err(bad("Remove one appointment or one series")),
    };
    // Its words go into Activity also when it is not found, so it is no longer than an entry can be.
    if remove.as_ref().is_some_and(|(_, shown)| shown.to_string().len() > ENTRY_AT_MOST) {
        return Err(bad("Remove one appointment or one series"));
    }
    if add.is_none() && remove.is_none() {
        return Err(bad("Nothing to add or remove"));
    }
    not_too_often(&me.user, "time profile changes", CHANGES_A_MINUTE)?;
    // What was asked, in words, for an entry of a refusal before anything was sent.
    let asked_words = || {
        let mut said = vec![];
        if let Some((recurring, body)) = &add {
            let body = Value::Object(body.clone());
            said.push(format!("not added {}", if *recurring { series_words(&body) } else { appointment_words(&body) }));
        }
        if let Some((list, shown)) = &remove {
            said.push(format!("not removed {}", if *list == ONE { appointment_words(shown) } else { series_words(shown) }));
        }
        said.join("; ")
    };
    let before = match me.client.call(Method::GET, &format!("timeProfiles/{id}"), None).await.map_err(gone) {
        Ok(b) => b,
        Err(e) => {
            note_refused(&app, &me.user, "Time profile changed", &format!("{id}: {}", asked_words()), &e);
            return Err(e);
        }
    };
    let before = &before["data"];
    let name = before["name"].as_str().unwrap_or(&id).to_string();
    if before["timeProfileType"] != "Calendar" {
        let e = bad("Only a time profile of the kind Calendar has appointments");
        note_refused(&app, &me.user, "Time profile changed", &format!("{name}: {}", asked_words()), &e);
        return Err(e);
    }
    // A change whose old entry is gone already adds nothing: the new one would stand beside
    // whatever somebody else made of the old one.
    if let (Some(_), Some((list, shown))) = (&add, &remove) {
        let keys = if *list == ONE { ONE_KEYS } else { SERIES_KEYS };
        if !before[*list].as_array().is_some_and(|all| all.iter().any(|e| same(keys, e, shown))) {
            let e = changed_meanwhile();
            note_refused(&app, &me.user, "Time profile changed", &format!("{name}: {}", asked_words()), &e);
            return Err(e);
        }
    }
    let mut done: Vec<String> = vec![];
    let mut failed: Option<(String, ApiError)> = None;
    if let Some((recurring, body)) = add {
        let words = if recurring { series_words(&Value::Object(body.clone())) } else { appointment_words(&Value::Object(body.clone())) };
        let what = if recurring { "Adding the series" } else { "Adding the appointment" };
        match task(&app, &me, &id, &name, if recurring { "AddRecurringAppointment" } else { "AddAppointment" }, Value::Object(body), what).await {
            Ok(()) => done.push(format!("added {words}")),
            Err(e) => failed = Some((format!("not added {words}"), e)),
        }
    }
    if let (Some((list, shown)), None) = (remove, &failed) {
        let fallback = if list == ONE { appointment_words(&shown) } else { series_words(&shown) };
        let result = match selection(&me, &id, list, &shown).await {
            Ok((value, entry)) => {
                let words = if list == ONE { appointment_words(&entry) } else { series_words(&entry) };
                let what = if list == ONE { "Removing the appointment" } else { "Removing the series" };
                task(&app, &me, &id, &name, if list == ONE { "RemoveAppointment" } else { "RemoveRecurringAppointment" }, json!({ "itemSelection": value }), what).await.map(|_| words.clone()).map_err(|e| (words, e))
            }
            Err(e) => Err((fallback, e)),
        };
        match result {
            Ok(words) => done.push(format!("removed {words}")),
            Err((words, e)) => failed = Some((format!("not removed {words}"), e)),
        }
    }
    let added = !done.is_empty();
    let result = match failed {
        None => Ok(()),
        Some((what, e)) => {
            done.push(what);
            Err(e)
        }
    };
    note(&app, &me.user, "Time profile changed", &format!("{name}: {}", done.join("; ")), &result);
    match result {
        Ok(()) => Ok(Json(json!({ "ok": true }))),
        // The new one stands and the old one too: said, so that nobody adds it a second time, and
        // the page reads the calendar again (`both`).
        Err(e) if added => Err(ApiError(StatusCode::BAD_GATEWAY, json!({ "error": format!("The new one was added, but the old one could not be removed: {}. Both are in the calendar now; remove the one that is not wanted.", e.why().trim_end_matches('.')), "both": true }))),
        Err(e) => Err(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_appointment_is_sent_whole_on_the_wall_clock_and_checked() {
        let a = appointment(&json!({ "subject": " Maintenance ", "startDateTime": "2026-12-17T10:00:00", "endDateTime": "2026-12-17T11:00:00" })).unwrap();
        assert_eq!(Value::Object(a), json!({ "allDayEvent": false, "startDateTime": "2026-12-17T10:00:00", "endDateTime": "2026-12-17T11:00:00", "subject": "Maintenance" }));
        // Whole days run from midnight to the midnight after the last day.
        let a = appointment(&json!({ "subject": "Holiday", "allDayEvent": true, "startDateTime": "2026-12-24T13:00:00", "endDateTime": "2026-12-26T09:00:00" })).unwrap();
        assert_eq!((&a["startDateTime"], &a["endDateTime"]), (&json!("2026-12-24T00:00:00"), &json!("2026-12-26T00:00:00")));
        let one = appointment(&json!({ "subject": "Holiday", "allDayEvent": true, "startDateTime": "2026-12-24T00:00:00", "endDateTime": "2026-12-24T00:00:00" })).unwrap();
        assert_eq!(one["endDateTime"], json!("2026-12-25T00:00:00"));
        assert_eq!(appointment_words(&Value::Object(one)), "the appointment “Holiday”, all day 2026-12-24");
        for (wrong, said) in [
            (json!({ "subject": "x", "startDateTime": "2026-12-17T11:00:00", "endDateTime": "2026-12-17T10:00:00" }), "The end must come after the start."),
            (json!({ "subject": "x", "startDateTime": "2026-12-17T10:00:00+01:00", "endDateTime": "2026-12-17T11:00:00" }), "The start must be a date and a time."),
            (json!({ "subject": " ", "startDateTime": "2026-12-17T10:00:00", "endDateTime": "2026-12-17T11:00:00" }), "A subject is needed."),
            (json!({ "subject": "x", "startDateTime": "2026-12-17T10:00:00" }), "The end is missing."),
            (json!({ "subject": "x", "startDateTime": "2026-12-17T10:00:00", "endDateTime": "2026-12-17T11:00:00", "originalStartDateTime": "x" }), "originalStartDateTime cannot be set here."),
        ] {
            assert_eq!(appointment(&wrong).unwrap_err(), said);
        }
    }

    #[test]
    fn a_wall_clock_time_is_written_in_dotnet_ticks() {
        assert_eq!(ticks_of("0001-01-01T00:00:00"), Some(0));
        // DateTime(2026, 12, 17, 10, 0, 0).Ticks
        assert_eq!(ticks_of("2026-12-17T10:00:00"), Some(639_330_984_000_000_000));
        assert_eq!(ticks_of("2026-12-17T10:00:00.5"), Some(639_330_984_005_000_000));
        assert_eq!(ticks_of("not a time"), None);
    }

    #[test]
    fn a_series_carries_every_key_and_its_choices_are_checked() {
        let s = series(&json!({ "subject": "Office", "recurrenceOccurrenceStartTime": "08:00", "recurrenceOccurrenceDuration": "01:00", "recurrencePatternFrequency": "Weekly", "recurrencePatternInterval": 1, "recurrencePatternDaysOfWeek": 62, "recurrenceRangeStartDate": "2026-12-17T00:00:00", "recurrenceRangeLimit": "NoLimit" })).unwrap();
        assert_eq!(Value::Object(s.clone()), json!({ "subject": "Office", "recurrenceOccurrenceStartTime": "08:00:00", "recurrenceOccurrenceDuration": "01:00:00", "recurrencePatternFrequency": "Weekly", "recurrencePatternInterval": 1,
            "recurrencePatternDaysOfWeek": 62, "recurrencePatternDayOfMonth": 1, "recurrencePatternMonthOfYear": 1, "recurrencePatternOccurrenceOfDayInMonth": "None", "recurrencePatternType": "Explicit",
            "recurrenceRangeStartDate": "2026-12-17T00:00:00", "recurrenceRangeEndDate": "2026-12-17T00:00:00", "recurrenceRangeLimit": "NoLimit", "recurrenceRangeMaxOccurrences": 10 }));
        assert_eq!(series_words(&Value::Object(s)), "the series “Office”, every week on Monday, Tuesday, Wednesday, Thursday and Friday, 08:00 for 01:00, from 2026-12-17, without end");
        let m = series(&json!({ "subject": "Audit", "recurrenceOccurrenceStartTime": "22:00:00", "recurrenceOccurrenceDuration": "02:30:00", "recurrencePatternFrequency": "Monthly", "recurrencePatternInterval": 2, "recurrencePatternType": "Calculated", "recurrencePatternDaysOfWeek": 1, "recurrencePatternOccurrenceOfDayInMonth": "Last", "recurrenceRangeStartDate": "2027-01-01T00:00:00", "recurrenceRangeLimit": "LimitByNumberOfOccurrences", "recurrenceRangeMaxOccurrences": 6 })).unwrap();
        assert_eq!(series_words(&Value::Object(m)), "the series “Audit”, every 2 months on the last Sunday, 22:00 for 02:30, from 2027-01-01, 6 times");
        let base = json!({ "subject": "x", "recurrenceOccurrenceStartTime": "08:00", "recurrenceOccurrenceDuration": "01:00", "recurrencePatternFrequency": "Weekly", "recurrencePatternInterval": 1, "recurrencePatternDaysOfWeek": 62, "recurrenceRangeStartDate": "2026-12-17T00:00:00", "recurrenceRangeLimit": "NoLimit" });
        let with = |k: &str, v: Value| { let mut b = base.clone(); b[k] = v; b };
        for (wrong, said) in [
            (with("recurrencePatternInterval", json!(0)), "Every must be between 1 and 999."),
            (with("recurrencePatternDaysOfWeek", json!(0)), "The days of the week must be between 1 and 127."),
            (with("recurrencePatternDaysOfWeek", json!(128)), "The days of the week must be between 1 and 127."),
            (with("recurrencePatternFrequency", json!("Hourly")), "How often must be one of its choices."),
            (with("recurrenceRangeLimit", json!("Never")), "How the series ends must be one of its choices."),
            (with("recurrenceOccurrenceDuration", json!("00:00")), "The duration must be longer than nothing."),
            (with("recurrenceOccurrenceStartTime", json!("25:00")), "The start time must be a time of day."),
            (with("appointmentRootId", json!("x")), "appointmentRootId cannot be set here."),
        ] {
            assert_eq!(series(&wrong).unwrap_err(), said, "{wrong}");
        }
        let mut until = with("recurrenceRangeLimit", json!("LimitByDate"));
        until["recurrenceRangeEndDate"] = json!("2026-12-16T00:00:00");
        assert_eq!(series(&until).unwrap_err(), "The last day must not come before the first.");
    }
}

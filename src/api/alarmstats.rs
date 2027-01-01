//! The alarm statistics of the Viewing mode: the alarms of a time range with the signed-in user's
//! own login, as rows the page counts by time, camera, priority and state, as a CSV file with a
//! line per alarm, and as a PDF with the same four counts (by the clock of the service).

use super::alarms::{alarm_out, assignee, book, listed, unreadable, Book};
use super::logcsv::{file, in_pieces, local, thousands};
use super::*;
use crate::report::{fit, natural, text_width, Pdf, H, M, W};
use chrono::{DateTime, Datelike, NaiveDate, SecondsFormat, TimeZone, Timelike, Utc};
use std::collections::HashSet;

/// Measured on 2026 R2: Milestone gives at most 2000 alarms at once, further ones by `page`.
const PAGE: usize = 2000;
const PAGES: usize = 10;
const DAYS_AT_MOST: i64 = 366;
const READ_A_MINUTE: u32 = 20;
const FILES_A_MINUTE: u32 = 6;
/// The cameras a PDF has room for, on its one page.
const CAMERAS_IN_PDF: usize = 22;

#[derive(Clone, Copy, Debug, PartialEq)]
struct Range {
    from: DateTime<Utc>,
    to: DateTime<Utc>,
}

fn range(q: &HashMap<String, String>) -> Result<Range, ApiError> {
    let at = |key: &str| q.get(key).and_then(|t| DateTime::parse_from_rfc3339(t.trim()).ok()).map(|t| t.with_timezone(&Utc)).filter(|t| t.timestamp() >= 946_684_800 && *t <= Utc::now() + chrono::Duration::days(1));
    // An end that is still to come is now ("this week" asked on a Friday): nothing is counted after it.
    let later = q.get("to").and_then(|t| DateTime::parse_from_rfc3339(t.trim()).ok()).is_some_and(|t| t.with_timezone(&Utc) > Utc::now());
    let (Some(from), Some(to)) = (at("from"), if later { Some(Utc::now()) } else { at("to") }) else { return Err(bad("This is not a time range alarms can be counted in")) };
    if from >= to {
        return Err(bad("The begin of the range must lie before its end"));
    }
    if to - from > chrono::Duration::days(DAYS_AT_MOST) {
        return Err(bad(format!("Alarms are counted for at most {DAYS_AT_MOST} days at once")));
    }
    Ok(Range { from, to })
}

/// The alarms of the range, newest first, and whether older ones of it were left out. Measured on
/// 2026 R2: two filters of `time` do not work together (one order is refused, the other counts only
/// the first one without a word), so only the end is asked and the reading stops at the begin.
async fn read(client: &Milestone, r: Range) -> Result<(Vec<Value>, bool), ApiError> {
    let mut out: Vec<Value> = vec![];
    let mut had = HashSet::new();
    for page in 0..PAGES {
        let path = format!("alarms?time=lt:'{}'&orderBy=desc:time&size={PAGE}&page={page}", r.to.to_rfc3339_opts(SecondsFormat::Millis, true));
        let read = client.page_of(&path).await.map_err(unreadable)?;
        for a in listed(&read) {
            let Some(time) = moment_of(a) else { continue };
            if time < r.from {
                return Ok((out, false));
            }
            if time < r.to && a["id"].as_str().is_some_and(|id| had.insert(id.to_lowercase())) {
                out.push(a.clone());
            }
        }
        if listed(&read).len() < PAGE {
            return Ok((out, false));
        }
    }
    Ok((out, true))
}

fn moment_of(a: &Value) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(a["time"].as_str()?).ok().map(|t| t.with_timezone(&Utc))
}

/// What is said when the range has more alarms than are read.
fn left_out(rows: usize, more: bool) -> Option<String> {
    more.then(|| format!("Only the newest {} alarms of this range are counted. Choose a shorter range to count the others.", thousands(rows as u64)))
}

/// The alarms of a range as the panel gets them (`alarm_out`).
async fn rows(app: &App, me: &Me, r: Range) -> Result<(Vec<Value>, Arc<Book>, bool), ApiError> {
    let (read, book, seen) = tokio::join!(read(&me.client, r), book(app, me), me.sees(app, false));
    let (alarms, more) = read?;
    let user = assignee(me.client.milestone_name());
    Ok((alarms.iter().map(|a| alarm_out(a, &book, &seen, &user)).collect(), book, more))
}

/// `GET /api/alarms/stats?from=<moment>&to=<moment>`: the alarms of the range the user may see,
/// `leftOut` a sentence when there are more than are read.
pub(super) async fn stats(State(app): State<App>, Extension(me): Extension<Me>, Query(q): Query<HashMap<String, String>>) -> R {
    let r = range(&q)?;
    not_too_often(&me.user, "alarm statistics", READ_A_MINUTE)?;
    let (alarms, book, more) = rows(&app, &me, r).await?;
    let named = |list: &[(u64, String, String)]| {
        let mut list = list.to_vec();
        list.sort();
        list.iter().map(|(level, _, name)| json!({ "level": level, "name": name })).collect::<Vec<_>>()
    };
    Ok(Json(json!({ "leftOut": left_out(alarms.len(), more), "alarms": alarms, "priorities": named(&book.priorities), "states": named(&book.states) })))
}

async fn camera_names(me: &Me) -> Result<HashMap<String, String>, ApiError> {
    Ok(me.client.cameras_all().await?.iter().filter_map(|c| Some((c["id"].as_str()?.to_lowercase(), c["name"].as_str()?.to_string()))).collect())
}

/// The names of the cameras of an alarm; one the list does not name is not guessed.
fn cameras_in(a: &Value, names: &HashMap<String, String>) -> Vec<String> {
    a["cameras"].as_array().into_iter().flatten().filter_map(|id| id.as_str()).map(|id| names.get(id).cloned().unwrap_or_else(|| "Unknown camera".into())).collect()
}

/// The alarms, the names of the cameras, the shared lists, and whether alarms were left out.
type ForFile = (Vec<Value>, HashMap<String, String>, Arc<Book>, bool);

/// One Activity entry per file and outcome.
fn noted(app: &App, me: &Me, r: Range, kind: &str, got: Result<ForFile, ApiError>) -> Result<ForFile, ApiError> {
    let about = format!("{} to {}", crate::models::moment(r.from.timestamp_millis()), crate::models::moment(r.to.timestamp_millis()));
    match got {
        Ok(got) => {
            app.store.audit(&me.user, "Alarm statistics downloaded", &format!("{about}; {} alarms as {kind}", thousands(got.0.len() as u64)), true);
            Ok(got)
        }
        Err(e) => {
            note_refused(app, &me.user, "Alarm statistics downloaded", &format!("{about}, as {kind}"), &e);
            Err(e)
        }
    }
}

async fn for_file(app: &App, me: &Me, r: Range, kind: &str) -> Result<ForFile, ApiError> {
    not_too_often(&me.user, "alarm statistics as a file", FILES_A_MINUTE)?;
    let got = async {
        let (rows, names) = tokio::join!(rows(app, me, r), camera_names(me));
        let (alarms, book, more) = rows?;
        Ok((alarms, names?, book, more))
    };
    let got = got.await;
    noted(app, me, r, kind, got)
}

/// `GET /api/alarms/stats/csv?from&to`: a line per alarm of the range, newest first.
pub(super) async fn csv(State(app): State<App>, Extension(me): Extension<Me>, Query(q): Query<HashMap<String, String>>) -> Result<Response, ApiError> {
    let r = range(&q)?;
    let (alarms, names, _, more) = for_file(&app, &me, r, "CSV").await?;
    let said = left_out(alarms.len(), more);
    Ok(file("alarms", &["Time", "Number", "Alarm", "Message", "Source", "Cameras", "Priority", "State", "Assigned to"], in_pieces(alarms, move |a| csv_row(&a, &names)), said))
}

fn csv_row(a: &Value, names: &HashMap<String, String>) -> Vec<String> {
    let word = |v: &Value| match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    };
    vec![local(&word(&a["time"])), word(&a["localId"]), word(&a["name"]), word(&a["message"]), word(&a["source"]), cameras_in(a, names).join(", "), word(&a["priority"]["name"]), word(&a["state"]["name"]), word(&a["assignedTo"])]
}

/// `GET /api/alarms/stats/pdf?from&to`: the four counts on one page.
pub(super) async fn pdf(State(app): State<App>, Extension(me): Extension<Me>, Query(q): Query<HashMap<String, String>>) -> Result<Response, ApiError> {
    let r = range(&q)?;
    let (alarms, names, book, more) = for_file(&app, &me, r, "PDF").await?;
    let counts = Counts::of(&alarms, &names, &book, r);
    let said = left_out(alarms.len(), more);
    let body = draw(&counts, said.as_deref());
    let headers = [(header::CONTENT_TYPE, "application/pdf".to_string()), (header::CONTENT_DISPOSITION, format!("attachment; filename=\"OpenXClient-alarms-{}.pdf\"", Local::now().format("%Y%m%d-%H%M%S")))];
    let mut answer = (headers, body).into_response();
    if let Some(value) = said.and_then(|text| text.parse().ok()) {
        answer.headers_mut().insert("x-left-out", value);
    }
    Ok(answer)
}

// ---------- counting, for the PDF (the page counts for itself, by the clock of the browser)

#[derive(Clone, Copy, Debug, PartialEq)]
enum Step {
    Hour,
    Day,
    Month,
}

/// The same steps as on the page (`stepOf` in alarmstats.js).
fn step_of(r: Range) -> Step {
    match (r.to - r.from).num_hours() {
        0..=48 => Step::Hour,
        49..=2232 => Step::Day,
        _ => Step::Month,
    }
}

/// The begin of the step a moment lies in, by the clock of the service; where that clock has no
/// such time (it was put forward), the moment itself.
fn begin_of(t: DateTime<Utc>, step: Step) -> DateTime<Utc> {
    let here = t.with_timezone(&Local);
    if step == Step::Hour {
        return t - chrono::Duration::seconds(i64::from(here.minute() * 60 + here.second())) - chrono::Duration::nanoseconds(i64::from(here.nanosecond()));
    }
    let day = if step == Step::Day { here.date_naive() } else { here.date_naive().with_day(1).unwrap_or(here.date_naive()) };
    midnight(day).unwrap_or(t)
}

fn midnight(day: NaiveDate) -> Option<DateTime<Utc>> {
    (0..3).find_map(|hour| Local.from_local_datetime(&day.and_hms_opt(hour, 0, 0)?).earliest()).map(|t| t.with_timezone(&Utc))
}

fn steps(r: Range) -> Vec<DateTime<Utc>> {
    let step = step_of(r);
    let mut at = begin_of(r.from, step);
    let mut out = vec![];
    while at < r.to && out.len() < 400 {
        out.push(at);
        let next = match step {
            Step::Hour => Some(at + chrono::Duration::hours(1)),
            Step::Day => at.with_timezone(&Local).date_naive().succ_opt().and_then(midnight),
            Step::Month => at.with_timezone(&Local).date_naive().checked_add_months(chrono::Months::new(1)).and_then(midnight),
        };
        match next.filter(|next| *next > at) {
            Some(next) => at = next,
            None => break,
        }
    }
    out
}

struct Counts {
    range: Range,
    total: usize,
    times: Vec<(String, usize)>,
    cameras: Vec<(String, usize)>,
    priorities: Vec<(String, usize)>,
    states: Vec<(String, usize)>,
}

impl Counts {
    fn of(alarms: &[Value], names: &HashMap<String, String>, book: &Book, r: Range) -> Counts {
        let step = step_of(r);
        let begins = steps(r);
        let mut per = vec![0; begins.len()];
        for t in alarms.iter().filter_map(moment_of) {
            if let Some(n) = begins.partition_point(|b| *b <= t).checked_sub(1).and_then(|i| per.get_mut(i)) {
                *n += 1;
            }
        }
        let form = match step {
            Step::Hour => "%H:%M",
            Step::Day => "%m-%d",
            Step::Month => "%Y-%m",
        };
        let mut cameras: HashMap<String, usize> = HashMap::new();
        for a in alarms {
            let mut of: HashSet<String> = cameras_in(a, names).into_iter().collect();
            if of.is_empty() {
                of.insert("No camera".into());
            }
            for name in of {
                *cameras.entry(name).or_default() += 1;
            }
        }
        let mut cameras: Vec<_> = cameras.into_iter().collect();
        cameras.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| natural(&a.0, &b.0)));
        let by_level = |key: &str, known: &[(u64, String, String)]| {
            let mut all: std::collections::BTreeMap<u64, (String, usize)> = known.iter().map(|(level, _, name)| (*level, (name.clone(), 0))).collect();
            for a in alarms {
                let level = a[key]["level"].as_u64().unwrap_or(u64::MAX);
                all.entry(level).or_insert_with(|| (a[key]["name"].as_str().unwrap_or("Unknown").to_string(), 0)).1 += 1;
            }
            all.into_values().collect::<Vec<_>>()
        };
        Counts {
            range: r,
            total: alarms.len(),
            times: begins.iter().zip(per).map(|(b, n)| (b.with_timezone(&Local).format(form).to_string(), n)).collect(),
            cameras,
            priorities: by_level("priority", &book.priorities),
            states: by_level("state", &book.states),
        }
    }
}

/// A round number at or above the highest count, for the end of the scale.
fn scale(most: usize) -> usize {
    let most = most.max(1);
    let ten = 10usize.pow(most.ilog10());
    [1, 2, 4, 5, 10].into_iter().map(|n| n * ten).find(|n| *n >= most && (*n == 1 || n % 2 == 0 || ten == 1)).unwrap_or(10 * ten)
}

const BAR: (f32, f32, f32) = (0.54, 0.40, 0.0);

fn draw(c: &Counts, said: Option<&str>) -> Vec<u8> {
    let mut pdf = Pdf::new();
    let at = |t: DateTime<Utc>| t.with_timezone(&Local).format("%Y-%m-%d %H:%M").to_string();
    pdf.text(M, H - M - 22.0, 22.0, true, 0.1, "Alarm statistics");
    pdf.text(M, H - M - 40.0, 10.0, false, 0.4, &format!("{} to {} · {} {}", at(c.range.from), at(c.range.to), thousands(c.total as u64), if c.total == 1 { "alarm" } else { "alarms" }));
    if let Some(said) = said {
        pdf.text(M, H - M - 54.0, 8.5, false, 0.4, said);
    }
    // Alarms by time: a column per step, the scale at the left.
    let (left, top, foot) = (M + 34.0, H - M - 92.0, H - M - 222.0);
    pdf.text(M, top + 16.0, 11.0, true, 0.1, "Time");
    let end = scale(c.times.iter().map(|t| t.1).max().unwrap_or(0));
    for (part, n) in [(0.0, 0), (0.5, end / 2), (1.0, end)] {
        if part == 0.5 && end % 2 == 1 {
            continue;
        }
        let y = foot + (top - foot) * part;
        pdf.line(left, y, W - M, y, if n == 0 { 0.6 } else { 0.88 });
        let label = thousands(n as u64);
        pdf.text(left - 6.0 - text_width(&label, 7.5, false), y - 2.5, 7.5, false, 0.4, &label);
    }
    let wide = (W - M - left) / c.times.len().max(1) as f32;
    let every = (38.0 / wide).ceil().max(1.0) as usize;
    for (i, (label, n)) in c.times.iter().enumerate() {
        let x = left + i as f32 * wide;
        if *n > 0 {
            pdf.rect(x + wide * 0.12, foot, (wide * 0.76).min(60.0), (top - foot) * *n as f32 / end as f32, BAR);
        }
        if i % every == 0 {
            pdf.text(x, foot - 11.0, 7.5, false, 0.4, label);
        }
    }
    // The three counts beside each other: name, bar, number.
    let begin = foot - 42.0;
    let column = |pdf: &mut Pdf, x: f32, width: f32, title: &str, rows: &[(String, usize)]| {
        pdf.text(x, begin, 11.0, true, 0.1, title);
        let most = rows.iter().map(|r| r.1).max().unwrap_or(0).max(1) as f32;
        let (name, number) = (width * 0.45, 34.0);
        for (i, (label, n)) in rows.iter().enumerate() {
            let y = begin - 17.0 - i as f32 * 12.0;
            pdf.text(x, y, 8.5, false, 0.15, &fit(label, 8.5, false, name - 8.0));
            pdf.rect(x + name, y - 1.0, (width - name - number) * *n as f32 / most, 7.0, BAR);
            let count = thousands(*n as u64);
            pdf.text(x + width - text_width(&count, 8.5, false), y, 8.5, false, 0.15, &count);
        }
    };
    let mut cameras: Vec<_> = c.cameras.iter().take(CAMERAS_IN_PDF).cloned().collect();
    if c.cameras.len() > CAMERAS_IN_PDF {
        cameras.truncate(CAMERAS_IN_PDF - 1);
    }
    let shown = cameras.len();
    column(&mut pdf, M, 380.0, "Cameras", &cameras);
    if shown < c.cameras.len() {
        pdf.text(M, begin - 17.0 - shown as f32 * 12.0, 8.5, false, 0.4, &format!("and {} more", thousands((c.cameras.len() - shown) as u64)));
    }
    column(&mut pdf, M + 412.0, 170.0, "Priority", &c.priorities);
    column(&mut pdf, M + 612.0, 170.0, "State", &c.states);
    pdf.finish(&format!("OpenXClient · {} · An alarm with several cameras counts for each of them.", Local::now().format("%Y-%m-%d %H:%M")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(t: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(t).unwrap().with_timezone(&Utc)
    }
    fn asked(from: &str, to: &str) -> HashMap<String, String> {
        [("from".to_string(), from.to_string()), ("to".to_string(), to.to_string())].into()
    }
    fn alarm(time: &str, cameras: &[&str], priority: (u64, &str), state: (u64, &str)) -> Value {
        json!({ "time": time, "localId": 7, "name": "=Door <b>\"x\"", "message": null, "source": "Gate", "cameras": cameras, "priority": { "level": priority.0, "name": priority.1 }, "state": { "level": state.0, "name": state.1 }, "assignedTo": null })
    }

    #[test]
    fn only_a_range_of_at_most_a_year_is_taken() {
        assert_eq!(range(&asked("2026-12-01T00:00:00Z", "2026-12-02T00:00:00+01:00")).unwrap(), Range { from: at("2026-12-01T00:00:00Z"), to: at("2026-12-01T23:00:00Z") });
        let week = range(&asked(&(Utc::now() - chrono::Duration::days(3)).to_rfc3339(), "2999-01-03T00:00:00Z")).unwrap();
        assert!(week.to <= Utc::now() && week.to > Utc::now() - chrono::Duration::minutes(1));
        for (from, to) in [("", ""), ("2026-12-02T00:00:00Z", "2026-12-01T00:00:00Z"), ("2025-01-01T00:00:00Z", "2026-12-01T00:00:00Z"), ("1990-01-01T00:00:00Z", "1990-01-02T00:00:00Z"), ("2026-12-01T00:00:00Z", "2026-12-02T00:00:00Z'&size=1")] {
            assert!(range(&asked(from, to)).is_err(), "{from} {to}");
        }
    }

    #[tokio::test]
    async fn the_reading_asks_for_the_end_only_and_stops_at_the_begin() {
        let asks = Arc::new(std::sync::Mutex::new(vec![]));
        let seen = asks.clone();
        // Milestone answers a full first page of the range, and a second one that goes past its begin.
        let base = crate::recorders::tests::stand_in(move |head, _| {
            let line = head.lines().next().unwrap_or("").to_string();
            if line.contains("/connect/token") {
                return (200, json!({ "access_token": "t", "expires_in": 3600 }).to_string());
            }
            let second = line.contains("page=1");
            seen.lock().unwrap().push(line);
            let list: Vec<Value> = match second {
                false => (0..PAGE).map(|i| json!({ "id": format!("a{i}"), "time": "2026-12-10T12:00:00Z" })).collect(),
                // One that slipped onto the next page as a new alarm came, one of the range, one before it, and one behind that.
                true => [("A1", "2026-12-10T12:00:00Z"), ("b", "2026-12-09T00:00:00Z"), ("c", "2026-12-08T23:59:59Z"), ("d", "2026-12-10T00:00:00Z")].iter().map(|(id, t)| json!({ "id": id, "time": t })).collect(),
            };
            (200, json!({ "array": list }).to_string())
        });
        let client = Milestone::new(&crate::models::ConnectionSettings { server_url: base, username: "anna".into(), password: Some("x".into()), ..Default::default() }).unwrap();
        let (got, more) = read(&client, Range { from: at("2026-12-09T00:00:00Z"), to: at("2026-12-11T00:00:00Z") }).await.unwrap();
        assert_eq!((got.len(), more), (PAGE + 1, false));
        let asks = asks.lock().unwrap();
        assert_eq!(asks.len(), 2);
        assert!(asks.iter().all(|a| a.matches("time=").count() == 1 && a.contains("time=lt:")), "{asks:?}");
    }

    #[test]
    fn every_alarm_of_the_range_is_counted_once_per_step_priority_and_state_and_for_each_of_its_cameras() {
        let r = Range { from: at("2026-12-01T00:00:00Z"), to: at("2026-12-08T00:00:00Z") };
        let names: HashMap<String, String> = [("c1".to_string(), "Camera 1".to_string()), ("c2".to_string(), "Camera 2".to_string())].into();
        let mut book = Book::default();
        book.priorities = vec![(1, "p".into(), "High".into()), (2, "q".into(), "Medium".into())];
        let alarms = [
            alarm("2026-12-01T00:00:00Z", &["c1", "c2"], (1, "High"), (1, "New")),
            alarm("2026-12-07T23:59:59.9Z", &["c2"], (1, "High"), (11, "Closed")),
            alarm("2026-12-03T12:00:00Z", &[], (9, "Own level"), (1, "New")),
        ];
        let c = Counts::of(&alarms, &names, &book, r);
        assert_eq!(c.times.iter().map(|t| t.1).sum::<usize>(), 3);
        let pairs = |list: &[(String, usize)]| list.iter().map(|(n, c)| format!("{n} {c}")).collect::<Vec<_>>().join(", ");
        assert_eq!(pairs(&c.cameras), "Camera 2 2, Camera 1 1, No camera 1");
        assert_eq!(pairs(&c.priorities), "High 2, Medium 0, Own level 1");
        assert_eq!(pairs(&c.states), "New 2, Closed 1");
        let pdf = draw(&c, Some("Only some"));
        assert!(pdf.starts_with(b"%PDF-1.4") && pdf.ends_with(b"%%EOF\n"));
        // A name is a cell of text, whatever it begins with.
        let cells = csv_row(&alarms[0], &names);
        assert_eq!((cells[1].as_str(), cells[5].as_str(), cells[8].as_str()), ("7", "Camera 1, Camera 2", ""));
        assert!(support::csv(&[cells]).contains("\"'=Door <b>\"\"x\"\"\""));
    }

    #[test]
    fn the_steps_follow_the_calendar_and_the_scale_ends_at_a_round_number() {
        let r = |from, to| Range { from: at(from), to: at(to) };
        assert_eq!(steps(r("2026-12-01T10:30:00Z", "2026-12-02T10:30:00Z")).len(), 25);
        // A year over both changes of the clock: every day begins once.
        let days = steps(r("2026-03-01T12:00:00Z", "2026-05-01T12:00:00Z"));
        assert_eq!(days.len(), 62);
        assert!(days.windows(2).all(|d| (22..=26).contains(&(d[1] - d[0]).num_hours())));
        assert!((12..=13).contains(&steps(r("2025-12-17T12:00:00Z", "2026-12-17T12:00:00Z")).len()));
        assert_eq!([0, 1, 2, 3, 7, 10, 11, 45, 99, 101].map(scale), [1, 1, 2, 4, 10, 10, 20, 50, 100, 200]);
    }
}

//! The device inventory and the recordings report: what is read for them, and the one table both are written from, as
//! a PDF and as an Excel file. Only the values named here are taken out of Milestone's answers, so no user name or
//! password of a device can reach a file.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::time::{Duration, Instant};

use chrono::{Datelike, Local, NaiveDate, NaiveDateTime, TimeZone, Utc};
use rust_xlsxwriter::{Format, Workbook, Worksheet, XlsxError};
use serde_json::Value;

use super::{fit, natural, text_width, Pdf, Reports, H, M, W};
use crate::recorders::{DeviceStatistics, Recorder, Recorders, StreamStatistics};
use crate::sysstatus::Camera;

/// The most hardware one inventory reads; what is over it is left out and said.
const HARDWARE_AT_MOST: usize = 5000;
/// The most cameras one recordings report reads; what is over it is left out and said.
const CAMERAS_AT_MOST: usize = 5000;
/// The settings of so many hardware are read at once: half of what one login may have under way (6.2).
const SETTINGS_AT_ONCE: usize = 2;
/// The recordings of so many cameras are asked for at once, as the timeline of a view does.
const TIMES_AT_ONCE: usize = 4;
/// Each question to a recording server gets this long.
const WITHIN: Duration = Duration::from_secs(10);
/// First and last recording are asked for this long in all; the cameras after that have none, and the report says so.
const TIMES_BUDGET: Duration = Duration::from_secs(600);
/// A recording server that failed so many cameras in a row is not asked about the others.
const FAILURES: u32 = 3;
const NO_SERVER: &str = "Recording server not known";

/// One value of a row. A value that is not given is `Empty`.
#[derive(Clone, Debug, PartialEq)]
enum Cell {
    Empty,
    Text(String),
    Number(f64),
}

impl Cell {
    fn text(text: &str) -> Cell {
        let text = text.trim();
        if text.is_empty() { Cell::Empty } else { Cell::Text(crate::models::cut(text, 500)) }
    }

    fn shown(&self) -> String {
        match self {
            Cell::Empty => String::new(),
            Cell::Text(text) => text.clone(),
            Cell::Number(n) => n.to_string(),
        }
    }
}

#[derive(Debug)]
struct Column {
    title: &'static str,
    /// The head of the column in the PDF, where there is less room.
    head: &'static str,
    /// The width in the PDF, in points; the columns of a table fit between the margins.
    pdf: f32,
    excel: f64,
}

const fn column(title: &'static str, head: &'static str, pdf: f32, excel: f64) -> Column {
    Column { title, head, pdf, excel }
}

const INVENTORY: [Column; 15] = [
    column("Hardware", "Hardware", 100.0, 40.0),
    column("Enabled", "On", 30.0, 9.0),
    column("Address", "Address", 80.0, 28.0),
    column("Model", "Model", 80.0, 30.0),
    column("Driver", "Driver", 88.0, 36.0),
    column("Firmware", "Firmware", 50.0, 18.0),
    column("MAC address", "MAC address", 66.0, 20.0),
    column("Serial number", "Serial number", 60.0, 20.0),
    column("Cameras, enabled / all", "Cam.", 32.0, 22.0),
    column("Microphones, enabled / all", "Mic.", 28.0, 24.0),
    column("Speakers, enabled / all", "Spk.", 30.0, 22.0),
    column("Metadata, enabled / all", "Meta", 32.0, 22.0),
    column("Inputs, enabled / all", "In", 26.0, 20.0),
    column("Outputs, enabled / all", "Out", 30.0, 20.0),
    column("Password changed in Milestone", "Pw changed", 50.0, 30.0),
];

const RECORDINGS: [Column; 12] = [
    column("Camera", "Camera", 130.0, 40.0),
    column("Hardware", "Hardware", 112.0, 40.0),
    column("Storage", "Storage", 70.0, 24.0),
    column("First recording", "First recording", 68.0, 18.0),
    column("Last recording", "Last recording", 68.0, 18.0),
    column("Span, days", "Days", 34.0, 11.0),
    column("Used space, GB", "GB", 38.0, 15.0),
    column("Recorded stream", "Stream", 90.0, 26.0),
    column("Codec now", "Codec", 40.0, 12.0),
    column("Resolution now", "Resolution", 58.0, 16.0),
    column("Frames a second now", "FPS", 32.0, 20.0),
    column("Bit rate now, Mbit/s", "Mbit/s", 36.0, 20.0),
];

#[derive(Debug)]
struct Summary {
    title: &'static str,
    heads: Vec<&'static str>,
    rows: Vec<Vec<Cell>>,
}

/// A report that is one table: rows under the name of their recording server, then sums and notes.
#[derive(Debug)]
pub(super) struct Table {
    title: &'static str,
    site: String,
    about: String,
    pub(super) created: NaiveDateTime,
    columns: &'static [Column],
    /// The size of the text of the rows in the PDF.
    size: f32,
    groups: Vec<(String, Vec<Vec<Cell>>)>,
    summaries: Vec<Summary>,
    notes: Vec<String>,
}

/// The site and its version, for the head of a report.
struct Head {
    site: String,
    version: String,
    created: NaiveDateTime,
}

impl Head {
    fn about(&self, what: &str) -> String {
        format!("{} · XProtect {} · {} · {what}", self.site, self.version, self.created.format("%d.%m.%Y %H:%M"))
    }
}

/// Cuts a list to `at_most`; how many were left out.
fn cap<T>(list: &mut Vec<T>, at_most: usize) -> usize {
    let over = list.len().saturating_sub(at_most);
    list.truncate(at_most);
    over
}

fn field(v: &Value, key: &str) -> String {
    v[key].as_str().unwrap_or("").to_string()
}

fn parent_of(v: &Value) -> String {
    v["relations"]["parent"]["id"].as_str().unwrap_or("").to_lowercase()
}

/// Host and port (and nothing else) of the address Milestone stores for a hardware. A name and a password in front of
/// the host never reach a report.
fn host_of(address: &str) -> String {
    let address = address.trim();
    let rest = address.split_once("://").map_or(address, |x| x.1);
    let rest = rest.rsplit_once('@').map_or(rest, |x| x.1);
    rest.split(['/', '?', '#']).next().unwrap_or("").to_string()
}

/// The date of a moment as Milestone writes it, without the time.
fn date_of(v: &Value) -> Cell {
    let date = v.as_str().and_then(|t| t.get(..10)).and_then(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").ok()).filter(|d| d.year() > 1970);
    date.map_or(Cell::Empty, |d| Cell::Text(d.format("%Y-%m-%d").to_string()))
}

/// One value of the driver settings of a hardware, whatever the case of its name.
fn setting(settings: Option<&Value>, name: &str) -> Cell {
    let found = settings.and_then(Value::as_object).and_then(|o| o.iter().find(|(key, _)| key.eq_ignore_ascii_case(name)));
    match found.map(|(_, v)| v) {
        Some(Value::String(text)) => Cell::text(text),
        Some(Value::Number(n)) => Cell::text(&n.to_string()),
        _ => Cell::Empty,
    }
}

/// "enabled / all".
fn counted<'a>(devices: impl Iterator<Item = &'a Value>) -> Cell {
    let (on, all) = devices.fold((0, 0), |(on, all), d| (on + usize::from(d["enabled"].as_bool() != Some(false)), all + 1));
    Cell::Text(format!("{on} / {all}"))
}

/// What the inventory is made of. Ids of the maps are in small letters.
struct Found {
    recorders: Vec<Recorder>,
    /// With their devices that record under `cameras`, `microphones`, `speakers` and `metadata`.
    hardware: Vec<Value>,
    /// None when Milestone did not give the list.
    inputs: Option<Vec<Value>>,
    outputs: Option<Vec<Value>>,
    /// Driver id to name and version.
    drivers: HashMap<String, (String, String)>,
    /// Hardware id to the values of its driver settings.
    settings: HashMap<String, Value>,
}

/// Recording server name (or `NO_SERVER`) of a hardware.
fn server_of(recorders: &[Recorder], hardware: &Value) -> String {
    let id = parent_of(hardware);
    recorders.iter().find(|r| r.id.eq_ignore_ascii_case(&id)).map_or_else(|| NO_SERVER.to_string(), |r| r.name.clone())
}

fn sort_hardware(recorders: &[Recorder], hardware: &mut Vec<Value>) {
    let mut keyed: Vec<(String, Value)> = std::mem::take(hardware).into_iter().map(|h| (server_of(recorders, &h), h)).collect();
    keyed.sort_by(|a, b| natural(&a.0, &b.0).then_with(|| natural(&field(&a.1, "name"), &field(&b.1, "name"))));
    hardware.extend(keyed.into_iter().map(|(_, h)| h));
}

fn inventory_table(head: Head, found: &Found, mut notes: Vec<String>) -> Table {
    let by_hardware = |list: &Option<Vec<Value>>, id: &str| list.as_ref().map_or(Cell::Empty, |all| counted(all.iter().filter(|d| parent_of(d) == id)));
    let mut groups: Vec<(String, Vec<Vec<Cell>>)> = vec![];
    let mut models: BTreeMap<(String, String), usize> = BTreeMap::new();
    let mut drivers: BTreeMap<String, usize> = BTreeMap::new();
    for h in &found.hardware {
        let id = field(h, "id").to_lowercase();
        let general = found.settings.get(&id);
        let driver = found.drivers.get(&h["hardwareDriverPath"]["id"].as_str().unwrap_or("").to_lowercase()).map(|(name, version)| format!("{name} {version}").trim().to_string()).unwrap_or_default();
        let model = field(h, "model").trim().to_string();
        let firmware = setting(general, "firmwareVersion");
        *models.entry((model.clone(), firmware.shown())).or_default() += 1;
        *drivers.entry(driver.clone()).or_default() += 1;
        let own = |kind: &str| counted(h[kind].as_array().into_iter().flatten());
        let row = vec![
            Cell::text(&field(h, "name")),
            h["enabled"].as_bool().map_or(Cell::Empty, |on| Cell::Text(if on { "Yes" } else { "No" }.into())),
            Cell::text(&host_of(&field(h, "address"))),
            Cell::text(&model),
            Cell::text(&driver),
            firmware,
            setting(general, "macAddress"),
            setting(general, "serialNumber"),
            own("cameras"),
            own("microphones"),
            own("speakers"),
            own("metadata"),
            by_hardware(&found.inputs, &id),
            by_hardware(&found.outputs, &id),
            date_of(&h["passwordLastModified"]),
        ];
        let server = server_of(&found.recorders, h);
        match groups.last_mut() {
            Some(group) if group.0 == server => group.1.push(row),
            _ => groups.push((server, vec![row])),
        }
    }
    if found.inputs.is_none() || found.outputs.is_none() {
        notes.push("Milestone did not give the list of inputs or outputs: their column is empty.".into());
    }
    notes.insert(0, "An empty cell means Milestone does not give this value for the device.".into());
    notes.push("Firmware, MAC address and serial number are what the driver of the hardware says in Milestone, read while this report was written. The address is the one Milestone stores.".into());
    let number = |n: usize| Cell::Number(n as f64);
    let summaries = vec![
        Summary { title: "Hardware per model and firmware", heads: vec!["Model", "Firmware", "Hardware"], rows: models.into_iter().map(|((model, firmware), n)| vec![Cell::text(&model), Cell::text(&firmware), number(n)]).collect() },
        Summary { title: "Hardware per driver", heads: vec!["Driver", "Hardware"], rows: drivers.into_iter().map(|(driver, n)| vec![Cell::text(&driver), number(n)]).collect() },
    ];
    let about = head.about(&format!("{} hardware", found.hardware.len()));
    Table { title: "Device inventory", site: head.site, about, created: head.created, columns: &INVENTORY, size: 6.5, groups, summaries, notes }
}

/// The cameras the recordings report is about: enabled, on enabled hardware, and not on a recording server that is
/// disabled; by recording server, then by name (the order `sysstatus::join` gives).
fn shown_cameras(recorders: &[Recorder], mut cameras: Vec<Camera>) -> Vec<Camera> {
    cameras.retain(|c| c.enabled && c.hardware_enabled && !recorders.iter().any(|r| !r.enabled && r.id.eq_ignore_ascii_case(&c.recorder_id)));
    cameras.sort_by(|a, b| natural(&a.recorder_name, &b.recorder_name).then_with(|| a.recorder_id.cmp(&b.recorder_id)));
    cameras
}

fn round(n: f64, places: i32) -> f64 {
    let f = 10f64.powi(places);
    (n * f).round() / f
}

/// One value for every recorded stream of a camera: the value itself for one stream, else all in one text.
fn per_stream(mut values: Vec<Cell>) -> Cell {
    if values.len() < 2 {
        return values.pop().unwrap_or(Cell::Empty);
    }
    if values.iter().all(|v| *v == Cell::Empty) {
        return Cell::Empty;
    }
    Cell::Text(values.iter().map(|v| if *v == Cell::Empty { "-".to_string() } else { v.shown() }).collect::<Vec<_>>().join("; "))
}

fn moment(ms: i64) -> Cell {
    Local.timestamp_millis_opt(ms).single().map_or(Cell::Empty, |t| Cell::Text(t.format("%Y-%m-%d %H:%M").to_string()))
}

fn positive(n: f64, places: i32) -> Cell {
    if n > 0.0 && n.is_finite() { Cell::Number(round(n, places)) } else { Cell::Empty }
}

/// First and newest recording of a camera (ms).
type Times = (i64, Option<i64>);

/// `storages`, `figures` and `times` are by the id in small letters.
fn recordings_table(head: Head, cameras: &[Camera], storages: &HashMap<String, String>, figures: &HashMap<String, DeviceStatistics>, times: &HashMap<String, Times>, mut notes: Vec<String>) -> Table {
    let mut groups: Vec<(String, Vec<Vec<Cell>>)> = vec![];
    let mut last_server: Option<&str> = None;
    for c in cameras {
        let id = c.id.to_lowercase();
        let found = figures.get(&id);
        let recorded: Vec<&StreamStatistics> = found.map(|f| f.streams.iter().filter(|s| s.recording).collect()).unwrap_or_default();
        let (first, newest) = times.get(&id).map_or((None, None), |t| (Some(t.0), t.1));
        let span = match (first, newest) {
            (Some(first), Some(newest)) if newest >= first => Cell::Number(round(newest.saturating_sub(first) as f64 / 86_400_000.0, 1)),
            _ => Cell::Empty,
        };
        let row = vec![
            Cell::text(&c.name),
            Cell::text(&c.hardware_name),
            storages.get(&c.storage_id).map_or(Cell::Empty, |name| Cell::text(name)),
            first.map_or(Cell::Empty, moment),
            newest.map_or(Cell::Empty, moment),
            span,
            found.map_or(Cell::Empty, |f| Cell::Number(round(f.used as f64 / 1_073_741_824.0, 2))),
            per_stream(recorded.iter().map(|s| Cell::text(&s.name)).collect()),
            // A stream that sends nothing is "Unknown" to the recording server: that is no codec.
            per_stream(recorded.iter().map(|s| if s.format.eq_ignore_ascii_case("unknown") { Cell::Empty } else { Cell::text(&s.format) }).collect()),
            per_stream(recorded.iter().map(|s| s.size.filter(|(w, h)| *w > 0 && *h > 0).map_or(Cell::Empty, |(w, h)| Cell::Text(format!("{w} x {h}")))).collect()),
            per_stream(recorded.iter().map(|s| positive(s.fps, 1)).collect()),
            per_stream(recorded.iter().map(|s| positive(s.bps as f64 * 8.0 / 1_000_000.0, 2)).collect()),
        ];
        match groups.last_mut() {
            Some(group) if last_server == Some(c.recorder_id.as_str()) => group.1.push(row),
            _ => groups.push((if c.recorder_name.is_empty() { NO_SERVER.to_string() } else { c.recorder_name.clone() }, vec![row])),
        }
        last_server = Some(&c.recorder_id);
    }
    notes.splice(0..0, [
        "An empty cell means this value was not given for the camera. A camera without recordings has no first and last recording.".to_string(),
        "Disabled cameras, and cameras of disabled hardware or recording servers, are not in this report.".to_string(),
        "First and last recording were asked of the recording servers while this report was written: the start of the oldest recording found and the end of the newest. The oldest is looked for 400 days back, so for recordings that reach further the first date can be later than the true one.".to_string(),
        "Used space is what the recording server says the recordings of the camera take, in GB of 1024 MB.".to_string(),
        "Stream, codec, resolution, frames a second and bit rate are what the recording server reports at the moment of this report for the stream it records. They are not the values set in Milestone.".to_string(),
    ]);
    let about = head.about(&format!("{} enabled cameras", cameras.len()));
    Table { title: "Recordings", site: head.site, about, created: head.created, columns: &RECORDINGS, size: 6.5, groups, summaries: vec![], notes }
}

/// The oldest and the newest recording of one camera; None when it has none.
async fn times_of(recorders: &Recorders, server: &Recorder, camera: &str, now: i64) -> Result<Option<Times>, String> {
    let Some(first) = recorders.oldest_recording(server, camera, now, WITHIN).await? else { return Ok(None) };
    Ok(Some((first, recorders.newest_recording(server, camera, now, WITHIN).await?)))
}

impl Reports {
    async fn head(&self, client: &crate::milestone::Milestone) -> Result<Head, String> {
        let (site, version) = client.site().await.map_err(|e| e.message)?;
        Ok(Head { site, version, created: Local::now().naive_local() })
    }

    /// Every hardware with what Milestone knows of it: a few lists, the drivers of each recording server, and one
    /// request for each hardware, with the login of the service.
    pub(super) async fn inventory(&self) -> Result<Table, String> {
        let client = self.conn.need().map_err(|e| e.message)?;
        let msg = |e: crate::milestone::MsError| e.message;
        let (head, recorders, hardware, inputs, outputs) = tokio::join!(self.head(&client), self.conn.recorders(), client.hardware_with_recording_devices(), client.io_all(false), client.io_all(true));
        let (head, recorders, mut hardware) = (head?, recorders.map_err(msg)?, hardware.map_err(msg)?);
        let mut notes = vec![];
        sort_hardware(&recorders, &mut hardware);
        let over = cap(&mut hardware, HARDWARE_AT_MOST);
        if over > 0 {
            notes.push(format!("{over} hardware are left out: one report holds at most {HARDWARE_AT_MOST}."));
        }
        self.progress().total = hardware.len();
        let mut drivers = HashMap::new();
        for server in &recorders {
            self.go_on()?;
            match client.recorder_drivers(&server.id).await {
                Ok(list) => drivers.extend(list.iter().map(|d| (field(d, "id").to_lowercase(), (field(d, "name"), field(d, "driverVersion"))))),
                Err(_) => notes.push(format!("Milestone did not give the drivers of {}.", server.name)),
            }
        }
        let ids: Vec<String> = hardware.iter().map(|h| field(h, "id").to_lowercase()).collect();
        let mut settings = HashMap::new();
        let mut unread = 0usize;
        for some in ids.chunks(SETTINGS_AT_ONCE) {
            self.go_on()?;
            let reads = futures::future::join_all(some.iter().map(|id| {
                let client = &client;
                async move { if uuid::Uuid::parse_str(id).is_ok() { client.hardware_general(id).await.map(Some) } else { Ok(None) } }
            }))
            .await;
            for (id, read) in some.iter().zip(reads) {
                match read {
                    Ok(Some(general)) => {
                        settings.insert(id.clone(), general);
                    }
                    Ok(None) => {}
                    // Milestone is left alone: a report full of holes is worse than none.
                    Err(e) if e.status == Some(503) => return Err(e.message),
                    Err(_) => unread += 1,
                }
            }
            self.progress().done += some.len();
        }
        if unread > 0 {
            notes.push(format!("The settings of {unread} hardware could not be read: their firmware, MAC address and serial number are empty."));
        }
        let found = Found { recorders, hardware, inputs: inputs.ok(), outputs: outputs.ok(), drivers, settings };
        Ok(inventory_table(head, &found, notes))
    }

    /// Every enabled camera with how far its recordings reach and what its recording server says of it: a few lists,
    /// one status call for each recording server, and two quick questions to it for each camera.
    pub(super) async fn recordings(&self) -> Result<Table, String> {
        let client = self.conn.need().map_err(|e| e.message)?;
        let msg = |e: crate::milestone::MsError| e.message;
        let (head, recorders, hardware, cameras) = tokio::join!(self.head(&client), self.conn.recorders(), client.hardware_all(), client.cameras_all());
        let (head, recorders) = (head?, recorders.map_err(msg)?);
        let mut cameras = shown_cameras(&recorders, crate::sysstatus::join(&recorders, &hardware.map_err(msg)?, &cameras.map_err(msg)?));
        let mut notes = vec![];
        let over = cap(&mut cameras, CAMERAS_AT_MOST);
        if over > 0 {
            notes.push(format!("{over} cameras are left out: one report holds at most {CAMERAS_AT_MOST}."));
        }
        self.progress().total = cameras.len();
        let mut storages = HashMap::new();
        let mut figures = HashMap::new();
        for server in recorders.iter().filter(|r| r.enabled) {
            self.go_on()?;
            let ids: Vec<String> = cameras.iter().filter(|c| c.recorder_id.eq_ignore_ascii_case(&server.id) && uuid::Uuid::parse_str(&c.id).is_ok()).map(|c| c.id.to_lowercase()).collect();
            if ids.is_empty() {
                continue;
            }
            match client.recorder_storages(&server.id).await {
                Ok(list) => storages.extend(list.iter().map(|s| (field(s, "id").to_lowercase(), field(s, "name")))),
                Err(_) => notes.push(format!("Milestone did not give the storages of {}.", server.name)),
            }
            match self.recorders.device_statistics(server, &ids).await {
                Ok(list) => figures.extend(list.into_iter().map(|d| (d.id.to_lowercase(), d))),
                Err(_) => notes.push(format!("{} did not answer: used space and stream of its cameras are empty.", server.name)),
            }
        }
        let started = Instant::now();
        let mut times = HashMap::new();
        let mut failures: HashMap<String, u32> = HashMap::new();
        let (mut unanswered, mut late) = (0usize, 0usize);
        for some in cameras.chunks(TIMES_AT_ONCE) {
            self.go_on()?;
            if started.elapsed() >= TIMES_BUDGET {
                late += some.len();
                self.progress().done += some.len();
                continue;
            }
            let now = Utc::now().timestamp_millis();
            let reads = futures::future::join_all(some.iter().map(|c| {
                let server = recorders.iter().find(|r| r.enabled && !r.uri.is_empty() && r.id.eq_ignore_ascii_case(&c.recorder_id));
                let server = server.filter(|r| failures.get(&r.id).is_none_or(|n| *n < FAILURES) && self.recorders.reach(&r.id).wait().is_none() && uuid::Uuid::parse_str(&c.id).is_ok());
                async move {
                    match server {
                        Some(server) => (Some(server), times_of(&self.recorders, server, &c.id, now).await),
                        None => (None, Ok(None)),
                    }
                }
            }))
            .await;
            for (c, (server, read)) in some.iter().zip(reads) {
                let Some(server) = server else {
                    unanswered += 1;
                    continue;
                };
                match read {
                    Ok(found) => {
                        failures.remove(&server.id);
                        if let Some(found) = found {
                            times.insert(c.id.to_lowercase(), found);
                        }
                    }
                    Err(_) => {
                        *failures.entry(server.id.clone()).or_default() += 1;
                        unanswered += 1;
                    }
                }
            }
            self.progress().done += some.len();
        }
        if unanswered > 0 {
            notes.push(format!("First and last recording are empty for {unanswered} cameras: their recording server did not answer."));
        }
        if late > 0 {
            notes.push(format!("First and last recording are empty for {late} cameras: a report asks for them for at most {} minutes.", TIMES_BUDGET.as_secs() / 60));
        }
        Ok(recordings_table(head, &cameras, &storages, &figures, &times, notes))
    }
}

/// The words of a text in lines that fit `width`.
fn lines(text: &str, size: f32, width: f32) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for word in text.split_whitespace() {
        match out.last_mut() {
            Some(line) if text_width(&format!("{line} {word}"), size, false) <= width => {
                line.push(' ');
                line.push_str(word);
            }
            _ => out.push(fit(word, size, false, width)),
        }
    }
    out
}

/// A4 across: the rows under their recording server, the column heads again on every page, then the sums and notes.
pub(super) fn table_pdf(t: &Table) -> Vec<u8> {
    let mut pdf = Pdf::new();
    pdf.y = H - M - 22.0;
    pdf.text(M, pdf.y, 22.0, true, 0.1, t.title);
    pdf.y -= 18.0;
    pdf.text(M, pdf.y, 10.0, false, 0.4, &fit(&t.about, 10.0, false, W - 2.0 * M));
    pdf.y -= 6.0;
    let row_h = 11.0;
    let head = |pdf: &mut Pdf, caption: &str| {
        pdf.y -= 16.0;
        pdf.text(M, pdf.y, 11.0, true, 0.1, &fit(caption, 11.0, true, W - 2.0 * M));
        pdf.y -= 14.0;
        let y = pdf.y;
        let mut x = M;
        for c in t.columns {
            pdf.text(x + 2.0, y, t.size, true, 0.35, &fit(c.head, t.size, true, c.pdf - 3.0));
            x += c.pdf;
        }
        pdf.line(M, y - 4.0, W - M, y - 4.0, 0.6);
        pdf.y -= 5.0;
    };
    for (server, rows) in &t.groups {
        pdf.y -= 8.0;
        pdf.room(16.0 + 14.0 + 5.0 + 2.0 * row_h);
        head(&mut pdf, server);
        for (i, row) in rows.iter().enumerate() {
            if pdf.room(row_h) {
                head(&mut pdf, &format!("{server} (continued)"));
            }
            pdf.y -= row_h;
            let y = pdf.y;
            if i % 2 == 1 {
                pdf.rect(M, y, W - 2.0 * M, row_h, (0.955, 0.955, 0.965));
            }
            let mut x = M;
            for (c, cell) in t.columns.iter().zip(row) {
                pdf.text(x + 2.0, y + 3.0, t.size, false, 0.1, &fit(&cell.shown(), t.size, false, c.pdf - 3.0));
                x += c.pdf;
            }
        }
    }
    for summary in &t.summaries {
        // The last column is the number; the ones before it share the room.
        let step = 300.0;
        let columns = |pdf: &mut Pdf, texts: &[String], bold: bool| {
            let y = pdf.y;
            for (i, text) in texts.iter().enumerate() {
                pdf.text(M + i as f32 * step, y, 8.0, bold, 0.1, &fit(text, 8.0, bold, step - 8.0));
            }
        };
        let heads: Vec<String> = summary.heads.iter().map(|h| h.to_string()).collect();
        let title = |pdf: &mut Pdf, caption: &str| {
            pdf.y -= 16.0;
            pdf.text(M, pdf.y, 12.0, true, 0.1, caption);
            pdf.y -= 15.0;
            columns(pdf, &heads, true);
            pdf.line(M, pdf.y - 4.0, W - M, pdf.y - 4.0, 0.6);
            pdf.y -= 5.0;
        };
        pdf.y -= 10.0;
        pdf.room(16.0 + 15.0 + 5.0 + 2.0 * row_h);
        title(&mut pdf, summary.title);
        for row in &summary.rows {
            if pdf.room(row_h) {
                title(&mut pdf, &format!("{} (continued)", summary.title));
            }
            pdf.y -= row_h;
            columns(&mut pdf, &row.iter().map(Cell::shown).collect::<Vec<_>>(), false);
        }
    }
    pdf.y -= 14.0;
    for note in &t.notes {
        for line in lines(note, 8.0, W - 2.0 * M) {
            pdf.room(11.0);
            pdf.y -= 11.0;
            pdf.text(M, pdf.y, 8.0, false, 0.4, &line);
        }
    }
    pdf.finish(&format!("OpenXClient · {} · {} · {}", t.title, t.site, t.created.format("%d.%m.%Y %H:%M")))
}

/// Every text goes into a text cell: a name like "=1+1" is never a formula there.
fn write_cell(sheet: &mut Worksheet, row: u32, col: u16, cell: &Cell) -> Result<(), XlsxError> {
    match cell {
        Cell::Empty => {}
        Cell::Text(text) => {
            sheet.write_string(row, col, text)?;
        }
        Cell::Number(n) => {
            sheet.write_number(row, col, *n)?;
        }
    }
    Ok(())
}

pub(super) fn table_excel(t: &Table, path: &Path) -> Result<(), XlsxError> {
    let mut book = Workbook::new();
    let title = Format::new().set_bold().set_font_size(14);
    let head = Format::new().set_bold().set_background_color(0xE7E7EC);

    let sheet = book.add_worksheet();
    sheet.set_name(t.title)?;
    sheet.write_string_with_format(0, 0, "Recording server", &head)?;
    sheet.set_column_width(0, 28)?;
    for (i, c) in t.columns.iter().enumerate() {
        sheet.write_string_with_format(0, i as u16 + 1, c.title, &head)?;
        sheet.set_column_width(i as u16 + 1, c.excel)?;
    }
    let mut row = 1;
    for (server, rows) in &t.groups {
        for cells in rows {
            sheet.write_string(row, 0, server)?;
            for (i, cell) in cells.iter().enumerate() {
                write_cell(sheet, row, i as u16 + 1, cell)?;
            }
            row += 1;
        }
    }
    sheet.set_freeze_panes(1, 0)?;
    if row > 1 {
        sheet.autofilter(0, 0, row - 1, t.columns.len() as u16)?;
    }

    if !t.summaries.is_empty() {
        let sheet = book.add_worksheet();
        sheet.set_name("Summary")?;
        let mut row = 0;
        for summary in &t.summaries {
            sheet.write_string_with_format(row, 0, summary.title, &title)?;
            row += 1;
            for (i, text) in summary.heads.iter().enumerate() {
                sheet.write_string_with_format(row, i as u16, *text, &head)?;
            }
            row += 1;
            for cells in &summary.rows {
                for (i, cell) in cells.iter().enumerate() {
                    write_cell(sheet, row, i as u16, cell)?;
                }
                row += 1;
            }
            row += 1;
        }
        for c in 0..3 {
            sheet.set_column_width(c, 40)?;
        }
    }

    let sheet = book.add_worksheet();
    sheet.set_name("Notes")?;
    sheet.write_string_with_format(0, 0, t.title, &title)?;
    sheet.write_string(1, 0, &t.about)?;
    for (i, note) in t.notes.iter().enumerate() {
        sheet.write_string(3 + i as u32, 0, note)?;
    }
    sheet.set_column_width(0, 120)?;
    book.save(path)
}

#[cfg(test)]
mod tests {
    use std::io::Read;

    use serde_json::json;

    use super::*;

    const R: &str = "11111111-0000-4000-8000-000000000001";
    const HW: &str = "22222222-0000-4000-8000-000000000001";
    const CAM: &str = "33333333-0000-4000-8000-000000000001";

    fn head() -> Head {
        Head { site: "vms.example".into(), version: "26.2".into(), created: NaiveDate::from_ymd_opt(2026, 12, 23).unwrap().and_hms_opt(10, 0, 0).unwrap() }
    }

    fn server(id: &str, name: &str, enabled: bool) -> Recorder {
        Recorder { id: id.into(), name: name.into(), enabled, ..Recorder::default() }
    }

    fn camera(name: &str, enabled: bool, hardware_enabled: bool, recorder: &str) -> Camera {
        Camera { id: CAM.into(), name: name.into(), enabled, hardware_enabled, recorder_id: recorder.into(), recorder_name: "Rec".into(), hardware_name: "Gate".into(), storage_id: "s1".into(), ..Camera::default() }
    }

    fn found(hardware: Value, settings: Value) -> Found {
        Found {
            recorders: vec![server(R, "Rec", true)],
            hardware: vec![hardware],
            inputs: Some(vec![json!({ "enabled": false, "relations": { "parent": { "id": HW } } })]),
            outputs: Some(vec![]),
            drivers: [("d1".to_string(), ("Acme driver".to_string(), "1.2".to_string()))].into(),
            settings: [(HW.to_string(), settings)].into(),
        }
    }

    fn hardware(name: &str) -> Value {
        json!({ "id": HW, "name": name, "enabled": true, "address": "http://root:PLANTED-in-address@192.0.2.10:8080/", "model": "Seven", "userName": "PLANTED-user", "password": "PLANTED-password",
            "passwordLastModified": "2026-03-04T05:06:07.000+01:00", "hardwareDriverPath": { "type": "hardwareDrivers", "id": "D1" }, "relations": { "parent": { "type": "recordingServers", "id": R } },
            "cameras": [{ "enabled": true }, { "enabled": false }], "microphones": [] })
    }

    fn inflated(pdf: &[u8]) -> String {
        let (mut out, mut rest) = (String::new(), pdf);
        while let Some(at) = rest.windows(8).position(|w| w == b"stream\n\x78") {
            rest = &rest[at + 7..];
            let mut page = Vec::new();
            flate2::read::ZlibDecoder::new(rest).read_to_end(&mut page).unwrap();
            out.push_str(&String::from_utf8_lossy(&page));
        }
        out
    }

    #[test]
    fn the_inventory_has_a_row_for_each_hardware_with_its_values() {
        let settings = json!({ "macAddress": "00:00:5E:00:53:01", "firmwareVersion": "1.0", "SerialNumber": "S-1" });
        let t = inventory_table(head(), &found(hardware("Gate"), settings), vec![]);
        let row: Vec<String> = t.groups[0].1[0].iter().map(Cell::shown).collect();
        assert_eq!(t.groups[0].0, "Rec");
        assert_eq!(row, ["Gate", "Yes", "192.0.2.10:8080", "Seven", "Acme driver 1.2", "1.0", "00:00:5E:00:53:01", "S-1", "1 / 2", "0 / 0", "0 / 0", "0 / 0", "0 / 1", "0 / 0", "2026-03-04"]);
        assert_eq!(t.summaries[0].rows, [vec![Cell::text("Seven"), Cell::text("1.0"), Cell::Number(1.0)]]);
        assert_eq!(t.summaries[1].rows, [vec![Cell::text("Acme driver 1.2"), Cell::Number(1.0)]]);
    }

    #[test]
    fn no_user_name_or_password_of_a_device_can_reach_a_report() {
        let settings = json!({ "macAddress": "00:00:5E:00:53:01", "userName": "PLANTED-setting-user", "tlsCertificatePassword": "PLANTED-setting-password" });
        let t = inventory_table(head(), &found(hardware("Gate"), settings), vec![]);
        // The table is all that both writers are given.
        let all = format!("{t:?}{}", inflated(&table_pdf(&t)));
        assert!(all.contains("Gate") && !all.contains("PLANTED"), "{all}");
    }

    #[test]
    fn a_value_milestone_does_not_give_is_an_empty_cell() {
        let bare = json!({ "id": HW, "name": "Gate" });
        let mut found = found(bare, Value::Null);
        found.inputs = None;
        let t = inventory_table(head(), &found, vec![]);
        let row = &t.groups[0].1[0];
        assert_eq!(t.groups[0].0, NO_SERVER);
        for i in [1, 2, 3, 4, 5, 6, 7, 12, 14] {
            assert_eq!(row[i], Cell::Empty, "{}", INVENTORY[i].title);
        }
        assert_eq!(t.notes[0], "An empty cell means Milestone does not give this value for the device.");
        assert_eq!(date_of(&json!("0001-01-01T00:00:00")), Cell::Empty);
    }

    #[test]
    fn a_list_past_the_cap_is_cut_and_the_rest_counted() {
        let mut list = vec![1, 2, 3, 4, 5];
        assert_eq!((cap(&mut list, 3), list.as_slice()), (2, &[1, 2, 3][..]));
        assert_eq!(cap(&mut list, 3), 0);
        let t = inventory_table(head(), &found(hardware("Gate"), Value::Null), vec!["2 hardware are left out: one report holds at most 5000.".into()]);
        assert!(t.notes.iter().any(|n| n.starts_with("2 hardware are left out")));
    }

    #[test]
    fn disabled_cameras_are_not_in_the_recordings_report() {
        let servers = [server(R, "Rec", true), server("r2", "Off", false)];
        let all = vec![camera("on", true, true, R), camera("off", false, true, R), camera("hardware off", true, false, R), camera("server off", true, true, "r2")];
        assert_eq!(shown_cameras(&servers, all).iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["on"]);
    }

    fn stream(name: &str, recording: bool, width: u32) -> StreamStatistics {
        StreamStatistics { name: name.into(), recording, format: "H264".into(), size: Some((width, 1080)), fps: 12.5, bps: 500_000, ..StreamStatistics::default() }
    }

    #[test]
    fn the_stream_of_the_report_is_the_one_the_recording_server_records() {
        let figures: HashMap<String, DeviceStatistics> = [(CAM.to_string(), DeviceStatistics { id: CAM.into(), used: 3 * 1_073_741_824, streams: vec![stream("Live only", false, 640), stream("Recorded", true, 1920)] })].into();
        let day = 86_400_000;
        let times: HashMap<String, Times> = [(CAM.to_string(), (day * 100, Some(day * 102 + day / 2)))].into();
        let storages = [("s1".to_string(), "Local default".to_string())].into();
        let t = recordings_table(head(), &[camera("Door", true, true, R)], &storages, &figures, &times, vec![]);
        let row = &t.groups[0].1[0];
        assert_eq!(row[2], Cell::text("Local default"));
        assert_eq!(row[5..], [Cell::Number(2.5), Cell::Number(3.0), Cell::text("Recorded"), Cell::text("H264"), Cell::text("1920 x 1080"), Cell::Number(12.5), Cell::Number(4.0)]);
        assert_eq!((row[3].clone(), row[4].clone()), (moment(day * 100), moment(day * 102 + day / 2)));
        assert_eq!(per_stream(vec![Cell::Number(25.0), Cell::Empty]), Cell::text("25; -"));
    }

    #[test]
    fn a_camera_nothing_is_known_of_has_empty_cells() {
        let t = recordings_table(head(), &[camera("Door", true, true, R)], &HashMap::new(), &HashMap::new(), &HashMap::new(), vec![]);
        assert_eq!(t.groups[0].1[0][2..], vec![Cell::Empty; 10]);
    }

    #[test]
    fn a_stream_that_sends_nothing_has_no_codec() {
        let silent = StreamStatistics { format: "Unknown".into(), size: None, fps: 0.0, bps: 0, ..stream("Recorded", true, 0) };
        let figures: HashMap<String, DeviceStatistics> = [(CAM.to_string(), DeviceStatistics { id: CAM.into(), used: 0, streams: vec![silent] })].into();
        let t = recordings_table(head(), &[camera("Door", true, true, R)], &HashMap::new(), &figures, &HashMap::new(), vec![]);
        assert_eq!(t.groups[0].1[0][8], Cell::Empty);
    }

    #[test]
    fn a_name_like_a_formula_or_markup_stays_text_in_both_files() {
        let name = "=cmd|' /C calc'!A0 <b>\"x\"";
        let t = recordings_table(head(), &[camera(name, true, true, R)], &HashMap::new(), &HashMap::new(), &HashMap::new(), vec![]);
        // A text cell, which `write_cell` writes with `write_string`.
        assert_eq!(t.groups[0].1[0][0], Cell::Text(name.into()));
        let pdf = table_pdf(&t);
        assert!(pdf.starts_with(b"%PDF-1.4") && pdf.ends_with(b"%%EOF\n"));
        assert!(inflated(&pdf).contains("=cmd|' /C calc'!A0 <b>\"x\""), "{}", inflated(&pdf));
        let path = std::env::temp_dir().join(format!("oxc-report-devices-{}.xlsx", std::process::id()));
        table_excel(&t, &path).unwrap();
        assert!(std::fs::metadata(&path).unwrap().len() > 2000);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn the_columns_of_both_reports_fit_across_the_page() {
        for columns in [&INVENTORY[..], &RECORDINGS[..]] {
            assert!(columns.iter().map(|c| c.pdf).sum::<f32>() <= W - 2.0 * M);
        }
    }
}

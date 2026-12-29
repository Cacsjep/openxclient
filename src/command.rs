//! The command service of a recording server (`RecorderCommandService.asmx`, SOAP, the token in
//! the body): where recordings are (the timeline and the sequences), and moving a PTZ camera.
//!
//! Measured on XProtect 2026 R2. A `PTZArgs` is written as the WSDL says: repeated `<movement>`
//! and `<speed>` elements, each with `<name>` and `<value>`, then `<Normalized>`. Wrapped any other
//! way the recording server answers 200 and moves nothing.

use chrono::{DateTime, SecondsFormat, TimeZone, Utc};

use crate::recorders::{child, first, parse, text, xml_escape, Recorder, Recorders};

pub const NS: &str = "http://videoos.net/2/XProtectCSRecorderCommand";
pub const PATH: &str = "RecorderCommandService/RecorderCommandService.asmx";
const SOAP: &str = "http://schemas.xmlsoap.org/soap/envelope/";
/// What `TimeLineInformationGet` is asked for: where there are recordings, and where motion.
const RECORDED: &str = "78289503-cbf4-43be-9dc3-9f34a8b60e6d";
const MOTION: &str = "f445ce14-0038-4302-994e-39d99e4c0733";
/// The sequences of recordings, for `SequencesGetAround`.
const RECORDING_SEQUENCE: &str = "f9c62604-d0c5-4050-ae25-72de51639b14";
/// The error number of everything a recording server refuses about PTZ; the sub number says what.
const PTZ_ERROR: u32 = 40295;
/// The oldest recording is the first sequence around a time this far back [M].
const LONG_AGO_MS: i64 = 400 * 86_400_000;

/// Why a call did not do what it was asked.
#[derive(Debug, Clone, PartialEq)]
pub enum Failed {
    /// The token was not taken: worth one new token.
    Token(String),
    /// The recording server said no: its numbers, and a sentence for the person.
    Fault { number: u32, sub: u32, said: String },
    /// No answer, or one that cannot be read.
    Other(String),
}

impl Failed {
    pub fn sentence(&self) -> &str {
        match self {
            Failed::Token(said) | Failed::Other(said) | Failed::Fault { said, .. } => said,
        }
    }
}

pub fn envelope(method: &str, token: &str, inner: &str) -> String {
    format!("<soap:Envelope xmlns:soap=\"{SOAP}\"><soap:Body><{method} xmlns=\"{NS}\"><token>{}</token>{inner}</{method}></soap:Body></soap:Envelope>", xml_escape(token))
}

/// A time as the service wants it: "2026-12-10T14:02:23.000Z".
pub fn iso(ms: i64) -> String {
    Utc.timestamp_millis_opt(ms).single().unwrap_or_default().to_rfc3339_opts(SecondsFormat::Millis, true)
}

fn millis(text: &str) -> Option<i64> {
    DateTime::parse_from_rfc3339(text.trim()).ok().map(|t| t.timestamp_millis())
}

/// What a fault means for the person. The numbers were measured: 20001 is a token that is not
/// taken; 40295 is PTZ, with 10 no PTZ, 20 someone with a higher priority, 21 too many requests.
fn fault_sentence(name: &str, method: &str, number: u32, sub: u32, said: &str) -> String {
    match (number, sub) {
        (PTZ_ERROR, 10) => "This camera cannot be moved: it is not a PTZ camera, or PTZ is switched off for it in Milestone.".into(),
        (PTZ_ERROR, 20) => "Someone with a higher PTZ priority is controlling this camera. Try again when they are done.".into(),
        (PTZ_ERROR, 21) => "The camera gets too many PTZ requests at once. Wait a moment.".into(),
        // Measured while the recording server had no connection to the camera.
        (PTZ_ERROR, 2) => "The camera could not be moved. It may be offline.".into(),
        (10000, _) if method == "PTZGetAbsolutePosition" => "The camera did not say where it stands. It may be offline, or not be a PTZ camera.".into(),
        (PTZ_ERROR, _) => format!("{name} refused to move the camera (PTZ error {sub})."),
        _ if said.to_lowercase().contains("access") || said.to_lowercase().contains("permission") || said.to_lowercase().contains("not authori") => "Milestone does not allow you to do this with this camera.".into(),
        _ => format!("{name} could not do this ({method}): {}{}.", said.trim_end_matches('.'), if number > 0 { format!(", error {number}{}", if sub > 0 { format!("/{sub}") } else { String::new() }) } else { String::new() }),
    }
}

/// The body of an answer, or why there is none to use.
pub fn answered(name: &str, method: &str, status: u16, body: &str) -> Result<(), Failed> {
    let doc = parse(body);
    if let Some(fault) = doc.as_ref().and_then(|d| first(d.root(), "Fault")) {
        let said = child(fault, "faultstring").unwrap_or_default();
        let number = |tag: &str| first(fault, tag).map(text).and_then(|n| n.parse::<u32>().ok()).unwrap_or(0);
        let (number, sub) = (number("ErrorNumber"), number("SubErrorNumber"));
        if number == 20001 || said.to_lowercase().contains("token") {
            return Err(Failed::Token(format!("{name} did not take the token: {}.", said.trim_end_matches('.'))));
        }
        return Err(Failed::Fault { number, sub, said: fault_sentence(name, method, number, sub, &said) });
    }
    match status {
        200..=299 if doc.is_some() => Ok(()),
        200..=299 => Err(Failed::Other(format!("{name} gave an answer to {method} that is not XML."))),
        401 | 403 => Err(Failed::Token(format!("{name} did not take the token ({status})."))),
        _ => Err(Failed::Other(format!("{name} could not do this ({method}, {status})."))),
    }
}

// ---------- where recordings are

/// One mark per interval from `begin_ms` on: '1' where there is something, '0' where not.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Timeline {
    pub begin_ms: i64,
    pub interval_ms: i64,
    pub recorded: String,
    pub motion: String,
}

pub fn timeline_xml(camera: &str, begin_ms: i64, interval_ms: i64, count: u32) -> String {
    format!(
        "<deviceId>{}</deviceId><timeLineInformationTypes><guid>{RECORDED}</guid><guid>{MOTION}</guid></timeLineInformationTypes><timeLineInformationBeginTime>{}</timeLineInformationBeginTime><timeLineInformationInterval><MicroSeconds>{}</MicroSeconds></timeLineInformationInterval><timeLineInformationCount>{count}</timeLineInformationCount>",
        xml_escape(camera),
        iso(begin_ms),
        interval_ms.max(1) * 1000
    )
}

/// Reads `TimeLineInformationGetResult`: one `TimeLineInformationData` per kind. A kind the
/// recording server leaves out is all '0'; marks that are neither 0 nor 1 count as 0.
pub fn read_timeline(body: &str, begin_ms: i64, interval_ms: i64, count: u32) -> Timeline {
    let mut out = Timeline { begin_ms, interval_ms, recorded: "0".repeat(count as usize), motion: "0".repeat(count as usize) };
    let Some(doc) = parse(body) else { return out };
    for data in doc.descendants().filter(|n| n.is_element() && n.tag_name().name() == "TimeLineInformationData") {
        let marks: String = child(data, "Data").unwrap_or_default().chars().map(|c| if c == '1' { '1' } else { '0' }).chain(std::iter::repeat('0')).take(count as usize).collect();
        match child(data, "Type").unwrap_or_default().to_lowercase().as_str() {
            RECORDED => out.recorded = marks,
            MOTION => out.motion = marks,
            _ => {}
        }
    }
    out
}

pub fn around_xml(camera: &str, center_ms: i64, before: u32, after: u32) -> String {
    format!("<deviceId>{}</deviceId><sequenceType>{RECORDING_SEQUENCE}</sequenceType><centerTime>{}</centerTime><maxCountBefore>{before}</maxCountBefore><maxCountAfter>{after}</maxCountAfter>", xml_escape(camera), iso(center_ms))
}

/// Reads `SequenceEntry` elements: begin and end of each sequence in milliseconds, by begin.
pub fn read_sequences(body: &str) -> Vec<(i64, i64)> {
    let Some(doc) = parse(body) else { return vec![] };
    let mut all: Vec<(i64, i64)> = doc.descendants().filter(|n| n.is_element() && n.tag_name().name() == "SequenceEntry").filter_map(|e| Some((millis(&child(e, "TimeBegin")?)?, millis(&child(e, "TimeEnd")?)?))).collect();
    all.sort();
    all.dedup();
    all
}

// ---------- PTZ

/// A continuous move as the person means it: each from -1 to 1, right, up and in are positive,
/// 0 is an axis that stays.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Move {
    pub pan: f64,
    pub tilt: f64,
    pub zoom: f64,
}

impl Move {
    pub fn clamped(self) -> Move {
        let c = |v: f64| if v.is_finite() { v.clamp(-1.0, 1.0) } else { 0.0 };
        Move { pan: c(self.pan), tilt: c(self.tilt), zoom: c(self.zoom) }
    }

    pub fn is_still(self) -> bool {
        self.pan.abs() < 0.01 && self.tilt.abs() < 0.01 && self.zoom.abs() < 0.01
    }
}

fn number(value: f64) -> String {
    let text = format!("{value:.4}");
    text.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// How the recording server counts against what the person means (right, up and in positive).
/// Measured on an AXIS Q6135-LE (2026 R2) with short moves, before and after pictures and
/// `PTZGetAbsolutePosition`: pan 1 turns to the right (the position's pan grows), tilt 1 turns
/// DOWN (so up is -1; the position's tilt falls when the camera looks up), zoom 1 goes in.
/// The owner's earlier client found pan turned round as well on an AXIS Q6355: this is the
/// camera's doing, not the protocol's, so a camera can be the other way round.
const PAN_SIGN: f64 = 1.0;
const TILT_SIGN: f64 = -1.0;
const ZOOM_SIGN: f64 = 1.0;
/// Whether `PTZCenter` counts x from the right edge of the picture. Not on the Q6135: sent
/// mirrored, a press on the left quarter turned the camera to the right.
const CENTER_MIRRORED: bool = false;

/// `ptzArgs` of `PTZMoveStart`: per moving axis a direction (-1 or 1) and a speed (0 to 1), not
/// normalized. Only the axes that move are named.
pub fn move_xml(m: Move) -> String {
    let m = m.clamped();
    let (mut movement, mut speed) = (String::new(), String::new());
    for (name, value, sign) in [("pan", m.pan, PAN_SIGN), ("tilt", m.tilt, TILT_SIGN), ("zoom", m.zoom, ZOOM_SIGN)] {
        if value.abs() < 0.01 {
            continue;
        }
        movement.push_str(&format!("<movement><name>{name}</name><value>{}</value></movement>", if value * sign > 0.0 { 1 } else { -1 }));
        speed.push_str(&format!("<speed><name>{name}</name><value>{}</value></speed>", number(value.abs())));
    }
    format!("<ptzArgs>{movement}{speed}<Normalized>false</Normalized></ptzArgs>")
}

/// `PTZCenter`: the point of the picture (in a picture of `width` by `height`, x from the left,
/// y from the top) that is to be its middle. A zoom of -1 keeps the zoom.
pub fn center_xml(width: f64, height: f64, x: f64, y: f64) -> String {
    let (width, height) = (width.clamp(1.0, 100_000.0), height.clamp(1.0, 100_000.0));
    let x = x.clamp(0.0, width);
    let x = if CENTER_MIRRORED { width - x } else { x };
    format!("<refWidth>{}</refWidth><refHeight>{}</refHeight><centerX>{}</centerX><centerY>{}</centerY><zoom>-1</zoom>", number(width), number(height), number(x), number(y.clamp(0.0, height)))
}

/// Reads `PTZGetAbsolutePositionResult`: pan, tilt and zoom as the camera counts them.
pub fn read_position(body: &str) -> Option<(f64, f64, f64)> {
    let doc = parse(body)?;
    let result = first(doc.root(), "PTZGetAbsolutePositionResult")?;
    let axis = |name: &str| result.children().filter(|n| n.is_element() && n.tag_name().name() == "movement").find(|m| child(*m, "name").is_some_and(|n| n.eq_ignore_ascii_case(name))).and_then(|m| child(m, "value")).and_then(|v| v.parse::<f64>().ok());
    Some((axis("pan")?, axis("tilt")?, axis("zoom")?))
}

/// Reads `PTZGetSessionInfoResult`: the patrolling profile that runs, one started by hand before one
/// of a rule; `Some(None)` is a camera that does not patrol, None an answer that does not say.
pub fn read_patrolling(body: &str) -> Option<Option<String>> {
    let doc = parse(body)?;
    let result = first(doc.root(), "PTZGetSessionInfoResult")?;
    match child(result, "IsPatrolling")?.to_lowercase().as_str() {
        "false" => Some(None),
        "true" => ["ManualPatrollingProfileId", "PatrollingProfileId"].iter().filter_map(|key| child(result, key)).filter_map(|id| uuid::Uuid::parse_str(id.trim()).ok()).find(|id| !id.is_nil()).map(|id| Some(id.to_string())),
        _ => None,
    }
}

fn device(camera: &str) -> String {
    format!("<deviceId>{}</deviceId>", xml_escape(camera))
}

/// Several devices, as the manual recording takes them.
fn devices(camera: &str) -> String {
    format!("<deviceIds><guid>{}</guid></deviceIds>", xml_escape(camera))
}

/// What came of `StartManualRecording` or `StopManualRecording` for the one camera asked for.
fn read_manual(name: &str, method: &str, body: &str) -> Result<(), Failed> {
    let doc = parse(body);
    let result = doc.as_ref().and_then(|d| first(d.root(), "ManualRecordingResult"));
    let code = result.and_then(|r| child(r, "ResultCode")).and_then(|c| c.trim().parse::<i64>().ok());
    match code {
        Some(0) => Ok(()),
        Some(code) => {
            let said = result.and_then(|r| child(r, "Message")).unwrap_or_default();
            let said = if said.trim().is_empty() { format!("result {code}") } else { said.trim().trim_end_matches('.').to_string() };
            Err(Failed::Fault { number: u32::try_from(code).unwrap_or(0), sub: 0, said: fault_sentence(name, method, 0, 0, &said) })
        }
        None => Err(Failed::Other(format!("{name} gave an answer to {method} that says nothing about the camera."))),
    }
}

impl Recorders {
    /// Begins or ends the manual recording of a camera. One that is on, or off, already is no failure [D]. Whether the
    /// camera records also hangs on Milestone's rules: a stop does not end what they began [D].
    pub async fn manual_recording(&self, r: &Recorder, ask: &crate::ptz::UserToken, camera: &str, on: bool) -> Result<(), Failed> {
        let method = if on { "StartManualRecording" } else { "StopManualRecording" };
        read_manual(&r.name, method, &self.command_renewed(r, ask, method, &devices(camera)).await?)
    }

    pub async fn is_manual_recording(&self, r: &Recorder, ask: &crate::ptz::UserToken, camera: &str) -> Result<bool, Failed> {
        let body = self.command_renewed(r, ask, "IsManualRecording", &devices(camera)).await?;
        let doc = parse(&body);
        let on = doc.as_ref().and_then(|d| first(d.root(), "ManualRecordingInfo")).and_then(|i| child(i, "IsManualRecording"));
        on.map(|on| on.trim() == "true").ok_or_else(|| Failed::Other(format!("{} did not say whether the camera is recording.", r.name)))
    }

    /// One call of the command service with this token. Nothing is tried again here, and the
    /// token never gets into a sentence or the log.
    pub async fn command(&self, r: &Recorder, token: &str, method: &str, inner: &str) -> Result<String, Failed> {
        let started = std::time::Instant::now();
        let result = match self.post_to(r, PATH, NS, method, envelope(method, token, inner), self.patience.call).await.0 {
            Ok((status, body)) => answered(&r.name, method, status, &body).map(|_| body),
            Err(said) => Err(Failed::Other(said)),
        };
        let ms = started.elapsed().as_millis();
        match &result {
            Ok(_) if ms >= 1500 => crate::warn!("{method} ok recorder={} {} ms={ms} slow=true", r.id, crate::log::kv("name", &r.name)),
            Ok(_) => crate::debug!("{method} ok recorder={} {} ms={ms}", r.id, crate::log::kv("name", &r.name)),
            Err(e) => crate::warn!("{method} failed recorder={} {} ms={ms} {}", r.id, crate::log::kv("name", &r.name), crate::log::kv("said", &e.sentence().replace(token, "<token>"))),
        }
        result.map_err(|e| match e {
            Failed::Token(said) => Failed::Token(said.replace(token, "<token>")),
            Failed::Other(said) => Failed::Other(said.replace(token, "<token>")),
            fault => fault,
        })
    }

    /// The same with the token of whoever asks: one that is refused is renewed once.
    async fn command_as(&self, r: &Recorder, ask: &crate::ptz::UserToken, method: &str, inner: &str) -> Result<String, String> {
        self.command_renewed(r, ask, method, inner).await.map_err(|e| e.sentence().to_string())
    }

    async fn command_renewed(&self, r: &Recorder, ask: &crate::ptz::UserToken, method: &str, inner: &str) -> Result<String, Failed> {
        let token = ask(false).await.map_err(Failed::Other)?;
        match self.command(r, &token, method, inner).await {
            Err(Failed::Token(said)) => match ask(true).await {
                Ok(fresh) if fresh != token => self.command(r, &fresh, method, inner).await,
                _ => Err(Failed::Token(said)),
            },
            other => other,
        }
    }

    /// Where a camera has recordings and motion: `count` marks of `interval_ms` from `begin_ms` on.
    pub async fn timeline(&self, r: &Recorder, ask: &crate::ptz::UserToken, camera: &str, begin_ms: i64, interval_ms: i64, count: u32) -> Result<Timeline, String> {
        let body = self.command_as(r, ask, "TimeLineInformationGet", &timeline_xml(camera, begin_ms, interval_ms, count)).await?;
        Ok(read_timeline(&body, begin_ms, interval_ms, count))
    }

    /// The sequences of recordings around a time: at most `before` that begin before it and `after` after it.
    pub async fn sequences_around(&self, r: &Recorder, ask: &crate::ptz::UserToken, camera: &str, center_ms: i64, before: u32, after: u32) -> Result<Vec<(i64, i64)>, String> {
        let body = self.command_as(r, ask, "SequencesGetAround", &around_xml(camera, center_ms, before, after)).await?;
        Ok(read_sequences(&body))
    }

    /// The begin of the oldest recording of a camera (ms), or None when it has none, with the token of the service:
    /// for the statistics and the recordings report, which have no user. Nothing is logged: the caller says once a round what failed. Each call
    /// gets `within`; a token that is refused is renewed once.
    pub async fn oldest_recording(&self, r: &Recorder, camera: &str, now_ms: i64, within: std::time::Duration) -> Result<Option<i64>, String> {
        Ok(self.sequences_as_service(r, around_xml(camera, now_ms - LONG_AGO_MS, 3, 3), within).await?.first().map(|s| s.0))
    }

    /// The end of the newest recording of a camera (ms), or None when it has none, as `oldest_recording`: the sequences
    /// that begin before a minute from now, the latest end of them. [U] that a recording still going on ends at its
    /// newest picture.
    pub async fn newest_recording(&self, r: &Recorder, camera: &str, now_ms: i64, within: std::time::Duration) -> Result<Option<i64>, String> {
        Ok(self.sequences_as_service(r, around_xml(camera, now_ms + 60_000, 3, 0), within).await?.iter().map(|s| s.1).max())
    }

    /// `SequencesGetAround` with the token of the service, which is renewed once when it is refused.
    async fn sequences_as_service(&self, r: &Recorder, inner: String, within: std::time::Duration) -> Result<Vec<(i64, i64)>, String> {
        let mut token = self.token.get().await.map_err(|e| e.message)?;
        let mut renewed = false;
        loop {
            let called = match self.post_to(r, PATH, NS, "SequencesGetAround", envelope("SequencesGetAround", &token, &inner), within).await.0 {
                Ok((status, body)) => answered(&r.name, "SequencesGetAround", status, &body).map(|()| read_sequences(&body)),
                Err(said) => Err(Failed::Other(said)),
            };
            match called {
                Err(Failed::Token(_)) if !renewed => {
                    renewed = true;
                    token = self.token.refused(&token).await.map_err(|e| e.message)?;
                }
                other => return other.map_err(|e| e.sentence().replace(&token, "<token>")),
            }
        }
    }

    pub async fn ptz_start(&self, r: &Recorder, token: &str, camera: &str, m: Move) -> Result<(), Failed> {
        self.command(r, token, "PTZMoveStart", &format!("{}{}", device(camera), move_xml(m))).await.map(|_| ())
    }

    pub async fn ptz_stop(&self, r: &Recorder, token: &str, camera: &str) -> Result<(), Failed> {
        self.command(r, token, "PTZMoveStop", &device(camera)).await.map(|_| ())
    }

    pub async fn ptz_home(&self, r: &Recorder, token: &str, camera: &str) -> Result<(), Failed> {
        self.command(r, token, "PTZMoveHome", &device(camera)).await.map(|_| ())
    }

    #[allow(clippy::too_many_arguments)] // the parameters of `PTZCenter`, in its order
    pub async fn ptz_center(&self, r: &Recorder, token: &str, camera: &str, width: f64, height: f64, x: f64, y: f64) -> Result<(), Failed> {
        self.command(r, token, "PTZCenter", &format!("{}{}", device(camera), center_xml(width, height, x, y))).await.map(|_| ())
    }

    pub async fn ptz_preset(&self, r: &Recorder, token: &str, camera: &str, name: &str) -> Result<(), Failed> {
        self.command(r, token, "PresetMoveTo", &format!("{}<presetName>{}</presetName>", device(camera), xml_escape(name))).await.map(|_| ())
    }

    /// Starts (`on`) or stops the patrolling profile with this id (the WSDL of the recording server
    /// calls a profile a schema).
    pub async fn ptz_patrol(&self, r: &Recorder, token: &str, camera: &str, profile: &str, on: bool) -> Result<(), Failed> {
        let method = if on { "PTZActivatePatrollingSchema" } else { "PTZDeactivatePatrollingSchema" };
        self.command(r, token, method, &format!("{}<patrollingSchemaId>{}</patrollingSchemaId>", device(camera), xml_escape(profile))).await.map(|_| ())
    }

    /// The patrolling profile the camera runs now, in small letters; none when it runs none.
    pub async fn ptz_patrolling(&self, r: &Recorder, token: &str, camera: &str) -> Result<Option<String>, Failed> {
        let body = self.command(r, token, "PTZGetSessionInfo", &device(camera)).await?;
        read_patrolling(&body).ok_or_else(|| Failed::Other(format!("{} did not say whether the camera patrols.", r.name)))
    }

    pub async fn ptz_position(&self, r: &Recorder, token: &str, camera: &str) -> Result<Option<(f64, f64, f64)>, Failed> {
        self.command(r, token, "PTZGetAbsolutePosition", &device(camera)).await.map(|body| read_position(&body))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // The replies are those of a real XProtect 2026 R2 (captured 2026-12-10), the ids replaced.
    const HEAD: &str = "<?xml version=\"1.0\" encoding=\"utf-8\"?><soap:Envelope xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\" xmlns:xsd=\"http://www.w3.org/2001/XMLSchema\" xmlns:soap=\"http://schemas.xmlsoap.org/soap/envelope/\"><soap:Body>";
    const TAIL: &str = "</soap:Body></soap:Envelope>";
    const CAMERA: &str = "11111111-2222-4333-8444-555555555555";

    fn real(inner: &str) -> String {
        format!("{HEAD}{inner}{TAIL}")
    }

    #[test]
    fn the_timeline_reply_gives_a_mark_per_interval_for_recordings_and_motion() {
        let body = real(&format!("<TimeLineInformationGetResponse xmlns=\"{NS}\"><TimeLineInformationGetResult><TimeLineInformationData><DeviceId>{CAMERA}</DeviceId><Type>78289503-cbf4-43be-9dc3-9f34a8b60e6d</Type><BeginTime>2026-12-10T14:02:23.0000000Z</BeginTime><Interval><MicroSeconds>60000000</MicroSeconds></Interval><Count>12</Count><Data>111111001111</Data></TimeLineInformationData><TimeLineInformationData><DeviceId>{CAMERA}</DeviceId><Type>f445ce14-0038-4302-994e-39d99e4c0733</Type><BeginTime>2026-12-10T14:02:23.0000000Z</BeginTime><Interval><MicroSeconds>60000000</MicroSeconds></Interval><Count>12</Count><Data>010000000110</Data></TimeLineInformationData></TimeLineInformationGetResult></TimeLineInformationGetResponse>"));
        assert_eq!(answered("Recorder", "TimeLineInformationGet", 200, &body), Ok(()));
        let begin = millis("2026-12-10T14:02:23.0000000Z").unwrap();
        assert_eq!(read_timeline(&body, begin, 60_000, 12), Timeline { begin_ms: begin, interval_ms: 60_000, recorded: "111111001111".into(), motion: "010000000110".into() });
        // Fewer marks than asked for are filled with nothing recorded, more are cut; an answer without a kind has none of it.
        assert_eq!(read_timeline(&body, begin, 60_000, 14).recorded, "11111100111100");
        assert_eq!(read_timeline(&body, begin, 60_000, 3).motion, "010");
        let empty = real(&format!("<TimeLineInformationGetResponse xmlns=\"{NS}\"><TimeLineInformationGetResult /></TimeLineInformationGetResponse>"));
        assert_eq!(read_timeline(&empty, 0, 1000, 4), Timeline { begin_ms: 0, interval_ms: 1000, recorded: "0000".into(), motion: "0000".into() });
        assert_eq!(read_timeline("not xml", 0, 1000, 2).recorded, "00");
        // The request names both kinds, the begin as a time and the interval in microseconds.
        let xml = timeline_xml(CAMERA, begin, 60_000, 12);
        assert!(xml.contains("<timeLineInformationBeginTime>2026-12-10T14:02:23.000Z</timeLineInformationBeginTime><timeLineInformationInterval><MicroSeconds>60000000</MicroSeconds></timeLineInformationInterval><timeLineInformationCount>12</timeLineInformationCount>"));
        assert!(xml.contains(&format!("<timeLineInformationTypes><guid>{RECORDED}</guid><guid>{MOTION}</guid></timeLineInformationTypes>")));
    }

    #[test]
    fn the_sequences_reply_gives_begin_and_end_of_each() {
        let body = real(&format!("<SequencesGetResponse xmlns=\"{NS}\"><SequencesGetResult><SequenceEntry><TimeBegin>2026-12-10T12:59:32.1630000Z</TimeBegin><TimeTrigged>2026-12-10T12:59:32.1630000Z</TimeTrigged><TimeEnd>2026-12-10T13:00:06.1630000Z</TimeEnd></SequenceEntry><SequenceEntry><TimeBegin>2026-12-10T13:00:13.1960000Z</TimeBegin><TimeTrigged>2026-12-10T13:00:13.1960000Z</TimeTrigged><TimeEnd>2026-12-10T13:00:24.1630000Z</TimeEnd></SequenceEntry><SequenceEntry><TimeBegin>2026-12-10T13:00:28.1960000Z</TimeBegin><TimeTrigged>2026-12-10T13:00:28.1960000Z</TimeTrigged><TimeEnd>2026-12-10T13:01:06.1630000Z</TimeEnd></SequenceEntry></SequencesGetResult></SequencesGetResponse>"));
        let all = read_sequences(&body);
        assert_eq!(all.len(), 3);
        assert_eq!(all[0], (millis("2026-12-10T12:59:32.163Z").unwrap(), millis("2026-12-10T13:00:06.163Z").unwrap()));
        // Between two sequences there is a gap: 7 seconds here.
        assert_eq!(all[1].0 - all[0].1, 7033);
        assert_eq!(read_sequences(&real(&format!("<SequencesGetAroundResponse xmlns=\"{NS}\"><SequencesGetAroundResult /></SequencesGetAroundResponse>"))), vec![]);
        assert!(around_xml(CAMERA, all[0].0, 2, 1).ends_with("<centerTime>2026-12-10T12:59:32.163Z</centerTime><maxCountBefore>2</maxCountBefore><maxCountAfter>1</maxCountAfter>"));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_oldest_recording_is_asked_far_back_with_the_token_of_the_service() {
        let b = crate::live::tests::bench(crate::live::Limits::default()).await;
        let place = b.live.place(crate::live::tests::CAMERA).await.ok().unwrap();
        let now = 1_796_911_343_000;
        // The stand-in answers no sequence: a camera without recordings.
        assert_eq!(b.recorders.oldest_recording(&place.recorder, CAMERA, now, std::time::Duration::from_secs(10)).await, Ok(None));
        let asked = b.fake.get(|s| s.commands.clone());
        assert!(asked.len() == 1 && asked[0].starts_with(&format!("SequencesGetAround {} -3 +3 by TOKEN#", iso(now - LONG_AGO_MS))), "{asked:?}");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_newest_recording_is_asked_up_to_now_with_nothing_after() {
        let b = crate::live::tests::bench(crate::live::Limits::default()).await;
        let place = b.live.place(crate::live::tests::CAMERA).await.ok().unwrap();
        let now = 1_796_911_343_000;
        assert_eq!(b.recorders.newest_recording(&place.recorder, CAMERA, now, std::time::Duration::from_secs(10)).await, Ok(None));
        let asked = b.fake.get(|s| s.commands.clone());
        assert!(asked.len() == 1 && asked[0].starts_with(&format!("SequencesGetAround {} -3 +0 by TOKEN#", iso(now + 60_000))), "{asked:?}");
    }

    #[test]
    fn the_position_is_read() {
        let position = real(&format!("<PTZGetAbsolutePositionResponse xmlns=\"{NS}\"><PTZGetAbsolutePositionResult><movement><name>pan</name><value>0</value></movement><movement><name>tilt</name><value>0.181818181818182</value></movement><movement><name>zoom</name><value>0</value></movement></PTZGetAbsolutePositionResult></PTZGetAbsolutePositionResponse>"));
        assert_eq!(read_position(&position), Some((0.0, 0.181818181818182, 0.0)));
        assert_eq!(read_position(&real("<PTZGetAbsolutePositionResult />")), None);
    }

    #[test]
    fn the_patrol_that_runs_is_read_one_started_by_hand_first() {
        const NONE: &str = "00000000-0000-0000-0000-000000000000";
        let info = |runs: &str, by_rule: &str, by_hand: &str| real(&format!("<PTZGetSessionInfoResponse xmlns=\"{NS}\"><PTZGetSessionInfoResult><DeviceId>{CAMERA}</DeviceId><PatrollingProfileId>{by_rule}</PatrollingProfileId><ManualPatrollingProfileId>{by_hand}</ManualPatrollingProfileId><IsPatrolling>{runs}</IsPatrolling></PTZGetSessionInfoResult></PTZGetSessionInfoResponse>"));
        let (rule, hand) = ("AAAAAAAA-0000-4000-8000-000000000001", "bbbbbbbb-0000-4000-8000-000000000001");
        assert_eq!(read_patrolling(&info("false", NONE, NONE)), Some(None));
        assert_eq!(read_patrolling(&info("true", rule, hand)), Some(Some(hand.into())));
        assert_eq!(read_patrolling(&info("true", rule, NONE)), Some(Some(rule.to_lowercase())));
        // It patrols and does not say what, or does not say whether: not known.
        assert_eq!((read_patrolling(&info("true", NONE, NONE)), read_patrolling(&info("", rule, NONE)), read_patrolling(&real("<PTZGetSessionInfoResult />"))), (None, None, None));
    }

    #[test]
    fn a_fault_is_a_sentence_and_a_refused_token_is_told_apart() {
        let fault = |code: &str, said: &str, detail: &str| real(&format!("<soap:Fault><faultcode>soap:{code}</faultcode><faultstring>{said}</faultstring><detail>{detail}</detail></soap:Fault>"));
        // Real: a token that is not taken.
        assert!(matches!(answered("Recorder", "PTZMoveHome", 500, &fault("Client", "Token invalid", "<ErrorNumber>20001</ErrorNumber><SubErrorNumber>2</SubErrorNumber>")), Err(Failed::Token(said)) if said == "Recorder did not take the token: Token invalid."));
        // Real: asking a camera without PTZ for its position.
        let plain = answered("Recorder", "PTZGetAbsolutePosition", 500, &fault("Server", "Error processing message", "<ErrorNumber>10000</ErrorNumber>")).unwrap_err();
        assert_eq!(plain, Failed::Fault { number: 10000, sub: 0, said: "The camera did not say where it stands. It may be offline, or not be a PTZ camera.".into() });
        let other = answered("Recorder", "SequencesGet", 500, &fault("Server", "Error processing message", "<ErrorNumber>10000</ErrorNumber>")).unwrap_err();
        assert_eq!(other.sentence(), "Recorder could not do this (SequencesGet): Error processing message, error 10000.");
        // The PTZ refusals, by their sub number.
        let ptz = |sub: u32| answered("Recorder", "PTZMoveStart", 500, &fault("Server", "Error processing message", &format!("<ErrorNumber>40295</ErrorNumber><SubErrorNumber>{sub}</SubErrorNumber>"))).unwrap_err();
        assert!(ptz(10).sentence().contains("not a PTZ camera") && ptz(20).sentence().contains("higher PTZ priority") && ptz(21).sentence().contains("too many PTZ requests") && ptz(2).sentence().contains("may be offline"));
        assert_eq!(ptz(77), Failed::Fault { number: 40295, sub: 77, said: "Recorder refused to move the camera (PTZ error 77).".into() });
        assert!(matches!(answered("R", "X", 401, ""), Err(Failed::Token(_))) && matches!(answered("R", "X", 500, "boom"), Err(Failed::Other(_))) && matches!(answered("R", "X", 200, "no xml"), Err(Failed::Other(_))));
    }

    #[test]
    fn a_move_names_only_the_axes_that_move_with_direction_and_speed() {
        assert_eq!(move_xml(Move { pan: 0.5 * PAN_SIGN, tilt: -0.25 * TILT_SIGN, zoom: 0.0 }), "<ptzArgs><movement><name>pan</name><value>1</value></movement><movement><name>tilt</name><value>-1</value></movement><speed><name>pan</name><value>0.5</value></speed><speed><name>tilt</name><value>0.25</value></speed><Normalized>false</Normalized></ptzArgs>");
        assert_eq!(move_xml(Move { pan: 0.0, tilt: 0.0, zoom: -7.0 * ZOOM_SIGN }), "<ptzArgs><movement><name>zoom</name><value>-1</value></movement><speed><name>zoom</name><value>1</value></speed><Normalized>false</Normalized></ptzArgs>");
        // As measured on the Q6135: right is pan 1, up is tilt -1, in is zoom 1; a press on the picture is sent as it is.
        assert_eq!(move_xml(Move { pan: 1.0, tilt: 1.0, zoom: 1.0 }), "<ptzArgs><movement><name>pan</name><value>1</value></movement><movement><name>tilt</name><value>-1</value></movement><movement><name>zoom</name><value>1</value></movement><speed><name>pan</name><value>1</value></speed><speed><name>tilt</name><value>1</value></speed><speed><name>zoom</name><value>1</value></speed><Normalized>false</Normalized></ptzArgs>");
        assert!(center_xml(1000.0, 500.0, 250.0, 100.0).contains("<centerX>250</centerX><centerY>100</centerY>"));
        assert_eq!(move_xml(Move { pan: f64::NAN, tilt: 0.001, zoom: 0.0 }), "<ptzArgs><Normalized>false</Normalized></ptzArgs>");
        assert!(Move { pan: 0.001, tilt: 0.0, zoom: 0.0 }.is_still() && !Move { pan: 0.0, tilt: 0.0, zoom: 0.2 }.is_still());
        assert_eq!(center_xml(1280.0, 720.0, if CENTER_MIRRORED { 960.0 } else { 320.0 }, 9000.0), "<refWidth>1280</refWidth><refHeight>720</refHeight><centerX>320</centerX><centerY>720</centerY><zoom>-1</zoom>");
        // A token is an opaque text: it cannot break out of its element.
        assert!(envelope("PTZMoveStop", "T<&>", "<deviceId>x</deviceId>").contains("<PTZMoveStop xmlns=\"http://videoos.net/2/XProtectCSRecorderCommand\"><token>T&lt;&amp;&gt;</token><deviceId>x</deviceId></PTZMoveStop>"));
        assert_eq!(iso(1796911343000), "2026-12-10T14:02:23.000Z");
    }
}

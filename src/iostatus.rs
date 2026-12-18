//! How inputs and outputs are, for the Inputs and outputs widget of a dashboard (`GET /api/status/io`): active,
//! inactive or not available, as their recording servers say in `GetCurrentDeviceStatus` (6.11).
//!
//! Read with the service account and its recorder token, as the system status is, and filtered to what the
//! user's own login may read (`Me::sees`). Two things are kept, for everybody:
//! - which inputs and outputs there are, with their names and recording servers (three lists of Milestone),
//!   for five minutes and until `Conn::changes` moves; a failed reading is tried again after 30 s;
//! - what a recording server said of each input or output asked for, by recording server and device, for
//!   `ANSWER_FOR` (10 s): many pages and widgets that show the same cost one call per recording server in
//!   that time. Older answers are dropped at every request, and no more than `KEPT_AT_MOST` are kept.

use std::collections::{HashMap, HashSet};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use serde_json::{json, Value};

use crate::api::{AppState, Me};
use crate::milestone::Visible;
use crate::recorders::{field, IoDeviceStatus, Recorder, Recorders};
use crate::sync::Conn;

/// Ids one request may name: two widgets of 20.
pub const IDS_AT_MOST: usize = 40;
/// How often one user may ask in a minute: a widget asks every 15 s, so 240 leave room for many widgets and windows.
const PER_MINUTE: u32 = 240;
const ANSWER_FOR: Duration = Duration::from_secs(10);
const KEPT_AT_MOST: usize = 5000;
const LIST_FOR: Duration = Duration::from_secs(300);
const LIST_RETRY: Duration = Duration::from_secs(30);
const NO_ANSWER: &str = "The recording server does not answer.";

/// One input or output as Milestone lists it.
#[derive(Debug, Clone, PartialEq)]
struct Device {
    output: bool,
    name: String,
    enabled: bool,
    /// In small letters; empty when the hardware or its recording server is not in the lists.
    recorder: String,
}

/// What a recording server said of one input or output: its state, or why there is none.
#[derive(Debug, Clone, PartialEq)]
enum Said {
    Active,
    Inactive,
    Unavailable(String),
}

#[derive(Default)]
struct Listed {
    devices: HashMap<String, Device>,
    recorders: Vec<Recorder>,
    /// When it was read, at which count of changes, and whether that worked.
    tried: Option<(Instant, u64, bool)>,
}

/// What one recording server said, by device, and when.
type SaidOf = HashMap<String, (Instant, Said)>;

#[derive(Default)]
pub struct IoStatus {
    listed: Mutex<Listed>,
    /// One reading of the lists at a time: who asks meanwhile waits for it instead of being told it failed.
    reading: tokio::sync::Mutex<()>,
    /// By recording server, then by device: what was said and when.
    said: Mutex<HashMap<String, SaidOf>>,
}

/// What a recording server's word on an input or output comes to. Measured on 2026 R2: `Activated`, and
/// `NotAvailable` for one that is switched off or whose hardware has no connection; `Deactivated` [U].
fn said_of(s: &IoDeviceStatus) -> Said {
    let why = if !s.enabled {
        "It is switched off."
    } else if s.not_licensed {
        "It is not licensed."
    } else if s.no_connection {
        "The recording server has no connection to its hardware."
    } else if !s.started {
        "The recording server has not started it."
    } else if s.state.eq_ignore_ascii_case("Activated") {
        return Said::Active;
    } else if s.state.eq_ignore_ascii_case("Deactivated") {
        return Said::Inactive;
    } else if s.error {
        "The recording server reports an error."
    } else {
        "The recording server says it is not available."
    };
    Said::Unavailable(why.into())
}

/// The ids of `?ids=a,b`: GUIDs, in small letters, each once, 1 to `IDS_AT_MOST`.
fn ids_of(q: &HashMap<String, String>) -> Result<Vec<String>, String> {
    let mut ids: Vec<String> = vec![];
    for raw in q.get("ids").map(String::as_str).unwrap_or("").split(',').map(str::trim).filter(|s| !s.is_empty()) {
        let id = uuid::Uuid::parse_str(raw).map_err(|_| "An input or output is named by its id.".to_string())?.to_string();
        if !ids.contains(&id) {
            ids.push(id);
        }
        if ids.len() > IDS_AT_MOST {
            return Err(format!("At most {IDS_AT_MOST} inputs and outputs are asked about at once."));
        }
    }
    if ids.is_empty() {
        return Err("Name the inputs and outputs to ask about.".into());
    }
    Ok(ids)
}

/// Input or output → hardware → recording server, out of the lists.
fn join(recorders: &[Recorder], hardware: &[Value], inputs: &[Value], outputs: &[Value]) -> HashMap<String, Device> {
    let on: HashMap<String, String> = hardware
        .iter()
        .filter(|h| h.is_object() && h["relations"]["parent"]["type"].as_str().is_none_or(|t| t.eq_ignore_ascii_case("recordingServers")))
        .map(|h| (field(h, "id").to_lowercase(), h["relations"]["parent"]["id"].as_str().unwrap_or("").to_lowercase()))
        .collect();
    let known: HashSet<String> = recorders.iter().map(|r| r.id.to_lowercase()).collect();
    let device = |d: &Value, output: bool| {
        let id = field(d, "id").to_lowercase();
        let name = [field(d, "name"), field(d, "displayName"), id.clone()].into_iter().find(|n| !n.is_empty()).unwrap_or_default();
        let recorder = on.get(&d["relations"]["parent"]["id"].as_str().unwrap_or("").to_lowercase()).filter(|r| known.contains(*r)).cloned().unwrap_or_default();
        (id, Device { output, name, enabled: !field(d, "enabled").eq_ignore_ascii_case("false"), recorder })
    };
    inputs.iter().filter(|d| d.is_object()).map(|d| device(d, false)).chain(outputs.iter().filter(|d| d.is_object()).map(|d| device(d, true))).filter(|(id, _)| !id.is_empty()).collect()
}

impl IoStatus {
    /// The lists, read again when they are due. What was read before stays while a new reading fails.
    async fn listed(&self, conn: &Conn) -> Result<(HashMap<String, Device>, Vec<Recorder>), String> {
        // What is kept is handed out at once; only a reading that is due waits for one already on its way.
        let kept = |l: &Listed| if l.tried.is_some_and(|t| t.2) || !l.devices.is_empty() { Ok((l.devices.clone(), l.recorders.clone())) } else { Err("The inputs and outputs could not be read from Milestone.".to_string()) };
        let due_at = |l: &Listed, now: Instant, changes: u64| l.tried.is_none_or(|(at, of, ok)| of != changes || now.saturating_duration_since(at) >= if ok { LIST_FOR } else { LIST_RETRY });
        {
            let l = self.listed.lock().unwrap();
            if !due_at(&l, Instant::now(), conn.changes()) {
                return kept(&l);
            }
        }
        let _turn = self.reading.lock().await;
        let (now, changes) = (Instant::now(), conn.changes());
        {
            let mut l = self.listed.lock().unwrap();
            let due = l.tried.is_none_or(|(at, of, ok)| of != changes || now.saturating_duration_since(at) >= if ok { LIST_FOR } else { LIST_RETRY });
            if !due {
                return if l.tried.is_some_and(|t| t.2) || !l.devices.is_empty() { Ok((l.devices.clone(), l.recorders.clone())) } else { Err("The inputs and outputs could not be read from Milestone.".into()) };
            }
            l.tried = Some((now, changes, false));
        }
        let read = async {
            let ms = conn.need()?;
            let (recorders, hardware, inputs, outputs) = tokio::join!(conn.recorders(), ms.hardware_all(), ms.io_all(false), ms.io_all(true));
            let recorders = recorders?;
            Ok::<_, crate::milestone::MsError>((join(&recorders, &hardware?, &inputs?, &outputs?), recorders))
        }
        .await;
        let mut l = self.listed.lock().unwrap();
        match read {
            Ok((devices, recorders)) => {
                (l.devices, l.recorders, l.tried) = (devices, recorders, Some((now, changes, true)));
                Ok((l.devices.clone(), l.recorders.clone()))
            }
            Err(e) => {
                crate::log::trouble("iostatus", "lists", &format!("the inputs and outputs could not be read {}", crate::log::kv("said", &e.message)));
                if l.devices.is_empty() { Err("The inputs and outputs could not be read from Milestone.".into()) } else { Ok((l.devices.clone(), l.recorders.clone())) }
            }
        }
    }

    /// What the recording servers say of these devices: from what was said within `ANSWER_FOR`, else asked,
    /// one call per recording server for the rest, never of one that is being left alone after failures.
    async fn said(&self, recorders: &Recorders, all: &[Recorder], asked: &[(String, String)]) -> HashMap<String, Said> {
        let now = Instant::now();
        let mut out = HashMap::new();
        let mut todo: HashMap<String, Vec<String>> = HashMap::new();
        {
            let mut kept = self.said.lock().unwrap();
            for of in kept.values_mut() {
                of.retain(|_, (at, _)| now.saturating_duration_since(*at) < ANSWER_FOR);
            }
            kept.retain(|_, of| !of.is_empty());
            for (id, recorder) in asked {
                match kept.get(recorder).and_then(|of| of.get(id)) {
                    Some((_, said)) => _ = out.insert(id.clone(), said.clone()),
                    None => todo.entry(recorder.clone()).or_default().push(id.clone()),
                }
            }
        }
        let asking = todo.into_iter().map(|(recorder, ids)| async move {
            let r = all.iter().find(|r| r.id.eq_ignore_ascii_case(&recorder));
            let read = match r {
                None => Err(NO_ANSWER.to_string()),
                Some(r) if !r.enabled => Err("Its recording server is switched off.".to_string()),
                Some(r) if recorders.reach(&r.id).wait().is_some() => Err(NO_ANSWER.to_string()),
                Some(r) => recorders.io_status(r, &ids).await.map_err(|_| NO_ANSWER.to_string()),
            };
            let mut said: HashMap<String, Said> = HashMap::new();
            match read {
                Ok(list) => {
                    let mut by: HashMap<String, IoDeviceStatus> = list.into_iter().map(|s| (s.id.clone(), s)).collect();
                    for id in &ids {
                        // The recording server leaves out what it does not run (6.11).
                        said.insert(id.clone(), by.remove(id).map(|s| said_of(&s)).unwrap_or_else(|| Said::Unavailable("The recording server does not run it.".into())));
                    }
                }
                Err(why) => said.extend(ids.iter().map(|id| (id.clone(), Said::Unavailable(why.clone())))),
            }
            (recorder, said)
        });
        let answers = futures::future::join_all(asking).await;
        let at = Instant::now();
        let mut kept = self.said.lock().unwrap();
        let mut room = KEPT_AT_MOST.saturating_sub(kept.values().map(HashMap::len).sum());
        for (recorder, said) in answers {
            for (id, s) in said {
                if room > 0 {
                    room -= 1;
                    kept.entry(recorder.clone()).or_default().insert(id.clone(), (at, s.clone()));
                }
                out.insert(id, s);
            }
        }
        out
    }

    /// The answer of the route: the devices among `ids` this user may read (`seen`; `None` is an administrator),
    /// in the order asked. One that Milestone does not list is left out.
    pub async fn answer(&self, conn: &Conn, recorders: &Recorders, ids: &[String], seen: Option<&Visible>) -> Result<Value, String> {
        let (devices, all) = self.listed(conn).await?;
        let shown: Vec<(&String, &Device)> = ids
            .iter()
            .filter_map(|id| devices.get(id).map(|d| (id, d)))
            .filter(|(id, d)| seen.is_none_or(|s| if d.output { s.outputs.contains(*id) } else { s.inputs.contains(*id) }))
            .collect();
        let asked: Vec<(String, String)> = shown.iter().filter(|(_, d)| d.enabled && !d.recorder.is_empty()).map(|(id, d)| ((*id).clone(), d.recorder.clone())).collect();
        let said = self.said(recorders, &all, &asked).await;
        let items: Vec<Value> = shown
            .iter()
            .map(|(id, d)| {
                let s = if !d.enabled {
                    Said::Unavailable("It is switched off.".into())
                } else if d.recorder.is_empty() {
                    Said::Unavailable("Milestone names no recording server for it.".into())
                } else {
                    said.get(*id).cloned().unwrap_or(Said::Unavailable(NO_ANSWER.into()))
                };
                let (state, reason) = match s {
                    Said::Active => ("active", None),
                    Said::Inactive => ("inactive", None),
                    Said::Unavailable(why) => ("unavailable", Some(why)),
                };
                json!({ "id": id, "kind": if d.output { "output" } else { "input" }, "name": d.name, "state": state, "reason": reason })
            })
            .collect();
        Ok(json!({ "items": items }))
    }
}

/// `GET /api/status/io?ids=<id,id,…>`: how these inputs and outputs are, those the user may read.
pub async fn get_io(State(app): State<std::sync::Arc<AppState>>, Extension(me): Extension<Me>, Query(q): Query<HashMap<String, String>>) -> Response {
    let ids = match ids_of(&q) {
        Ok(ids) => ids,
        Err(said) => return (StatusCode::BAD_REQUEST, Json(json!({ "error": said }))).into_response(),
    };
    if let Err(too_often) = crate::api::not_too_often(&me.user, "states of inputs and outputs", PER_MINUTE) {
        return too_often.into_response();
    }
    let seen = me.sees(&app, false).await;
    match app.io.answer(&app.conn, &app.recorders, &ids, seen.as_deref()).await {
        Ok(answer) => Json(answer).into_response(),
        Err(said) => (StatusCode::BAD_GATEWAY, Json(json!({ "error": said }))).into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::ConnectionSettings;
    use crate::recorders::tests::{stand_in, temp_store, LOGIN_REPLY};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    const R1: &str = "11111111-0000-4000-8000-000000000001";
    const H1: &str = "22222222-0000-4000-8000-000000000001";
    const IN1: &str = "44444444-0000-4000-8000-000000000001";
    const IN2: &str = "44444444-0000-4000-8000-000000000002";
    const OUT1: &str = "55555555-0000-4000-8000-000000000001";
    const OUT2: &str = "55555555-0000-4000-8000-000000000002";
    const OUT3: &str = "55555555-0000-4000-8000-000000000003";

    fn status(enabled: bool, started: bool, flags: (bool, bool, bool), state: &str) -> IoDeviceStatus {
        IoDeviceStatus { id: "x".into(), output: true, enabled, started, error: flags.0, not_licensed: flags.1, no_connection: flags.2, state: state.into() }
    }

    #[test]
    fn a_state_is_active_inactive_or_not_available_with_why() {
        assert_eq!(said_of(&status(true, true, (false, false, false), "Activated")), Said::Active);
        assert_eq!(said_of(&status(true, true, (false, false, false), "deactivated")), Said::Inactive);
        assert_eq!(said_of(&status(true, true, (false, false, false), "NotAvailable")), Said::Unavailable("The recording server says it is not available.".into()));
        assert_eq!(said_of(&status(true, true, (false, false, false), "")), Said::Unavailable("The recording server says it is not available.".into()));
        assert_eq!(said_of(&status(false, false, (false, false, false), "NotAvailable")), Said::Unavailable("It is switched off.".into()));
        assert_eq!(said_of(&status(true, true, (true, false, true), "Activated")), Said::Unavailable("The recording server has no connection to its hardware.".into()));
        assert_eq!(said_of(&status(true, false, (true, true, false), "NotAvailable")), Said::Unavailable("It is not licensed.".into()));
        assert_eq!(said_of(&status(true, false, (false, false, false), "Activated")), Said::Unavailable("The recording server has not started it.".into()));
        assert_eq!(said_of(&status(true, true, (true, false, false), "Unknown")), Said::Unavailable("The recording server reports an error.".into()));
    }

    #[test]
    fn the_ids_asked_are_guids_each_once_and_no_more_than_forty() {
        let q = |ids: &str| HashMap::from([("ids".to_string(), ids.to_string())]);
        assert_eq!(ids_of(&q(&format!("{},{IN1}, {OUT1},,", IN1.to_uppercase()))), Ok(vec![IN1.to_string(), OUT1.to_string()]));
        assert!(ids_of(&q("")).is_err() && ids_of(&HashMap::new()).is_err());
        assert!(ids_of(&q(&format!("{IN1},x"))).is_err());
        assert!(ids_of(&q(&format!("{IN1},../{OUT1}"))).is_err());
        let many = |n: usize| (0..n).map(|i| format!("66666666-0000-4000-8000-{i:012}")).collect::<Vec<_>>().join(",");
        assert_eq!(ids_of(&q(&many(40))).map(|v| v.len()), Ok(40));
        assert!(ids_of(&q(&many(41))).is_err());
    }

    fn io(kind: &str, id: &str, state: &str) -> String {
        format!("<{kind}DeviceStatus><DeviceId>{}</DeviceId><Enabled>true</Enabled><Started>true</Started><Error>false</Error><ErrorNotLicensed>false</ErrorNotLicensed><ErrorNoConnection>false</ErrorNoConnection><State>{state}</State></{kind}DeviceStatus>", id.to_uppercase())
    }

    #[tokio::test]
    async fn only_what_the_user_may_read_is_answered_and_a_recording_server_is_asked_once_in_ten_seconds() {
        let calls = Arc::new(AtomicUsize::new(0));
        let asked = Arc::new(Mutex::new(Vec::<String>::new()));
        let own = Arc::new(Mutex::new(String::new()));
        let (counted, noted, me) = (calls.clone(), asked.clone(), own.clone());
        let base = stand_in(move |head, body| {
            let line = head.lines().next().unwrap_or("").to_string();
            let path = line.split(' ').nth(1).unwrap_or("").to_string();
            if path.contains("/API/IDP/connect/token") {
                return (200, "{\"access_token\":\"oauth\",\"expires_in\":3600}".into());
            }
            if path.ends_with("/api/rest/v1/sites") {
                return (200, "{\"array\":[{\"name\":\"stand-in\",\"version\":\"26.2\"}]}".into());
            }
            if path.to_lowercase().contains("servercommandserviceoauth.svc") {
                return (200, LOGIN_REPLY.into());
            }
            if path.contains("RecorderStatusService2.asmx") {
                counted.fetch_add(1, Ordering::SeqCst);
                noted.lock().unwrap().push(body.to_string());
                assert!(!body.contains(OUT3) && !body.contains(IN2), "what is switched off, or may not be read, is not asked about: {body}");
                let reply = format!("<soap:Envelope xmlns:soap=\"http://schemas.xmlsoap.org/soap/envelope/\"><soap:Body><GetCurrentDeviceStatusResponse xmlns=\"http://videoos.net/2/XProtectCSRecorderStatus2\"><GetCurrentDeviceStatusResult><CameraDeviceStatusArray /><InputDeviceStatusArray>{}</InputDeviceStatusArray><OutputDeviceStatusArray>{}</OutputDeviceStatusArray></GetCurrentDeviceStatusResult></GetCurrentDeviceStatusResponse></soap:Body></soap:Envelope>", io("Input", IN1, "Activated"), io("Output", OUT1, "Deactivated"));
                return (200, reply);
            }
            let rest = path.trim_start_matches("/api/rest/v1/");
            let base = me.lock().unwrap().clone();
            let on = |id: &str, name: &str, enabled: bool| json!({ "id": id.to_uppercase(), "name": name, "enabled": enabled, "relations": { "parent": { "type": "hardware", "id": H1.to_uppercase() } } });
            match rest {
                "recordingServers" => (200, json!({ "array": [{ "id": R1, "name": "Rec one", "enabled": true, "hostName": "ignored", "webServerUri": format!("{base}/"), "activeWebServerUri": "" }] }).to_string()),
                "hardware?disabled" => (200, json!({ "array": [{ "id": H1, "name": "Door", "enabled": true, "relations": { "parent": { "type": "recordingServers", "id": R1 } } }] }).to_string()),
                "inputEvents?disabled" => (200, json!({ "array": [on(IN1, "Door <b>open</b>", true), on(IN2, "Window", true)] }).to_string()),
                "outputs?disabled" => (200, json!({ "array": [on(OUT1, "Siren", true), on(OUT2, "Light", true), on(OUT3, "Gate", false)] }).to_string()),
                _ => (404, String::new()),
            }
        });
        *own.lock().unwrap() = base.clone();
        let store = temp_store("iostatus");
        let conn = Arc::new(Conn::new(store.clone()));
        conn.connect(ConnectionSettings { server_url: base.clone(), username: "service".into(), password: Some("x".into()), ..Default::default() }).await.unwrap();
        let recorders = Recorders::new(conn.clone(), store);
        let io = IoStatus::default();
        let set = |ids: &[&str]| ids.iter().map(|s| s.to_string()).collect::<HashSet<_>>();
        // Reads IN1 and OUT1..3, not IN2; the output Light is not run by the recording server.
        let seen = Visible { inputs: set(&[IN1]), outputs: set(&[OUT1, OUT2, OUT3]), ..Default::default() };
        let ids = [IN1, IN2, OUT1, OUT2, OUT3, "66666666-0000-4000-8000-000000000009"].map(String::from);
        let got = io.answer(&conn, &recorders, &ids, Some(&seen)).await.unwrap();
        assert_eq!(got, json!({ "items": [
            { "id": IN1, "kind": "input", "name": "Door <b>open</b>", "state": "active", "reason": null },
            { "id": OUT1, "kind": "output", "name": "Siren", "state": "inactive", "reason": null },
            { "id": OUT2, "kind": "output", "name": "Light", "state": "unavailable", "reason": "The recording server does not run it." },
            { "id": OUT3, "kind": "output", "name": "Gate", "state": "unavailable", "reason": "It is switched off." },
        ] }));
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert!(asked.lock().unwrap()[0].contains(&format!("<guid>{IN1}</guid>")));
        // Another page, another widget within ten seconds: nothing asked again. An administrator gets all.
        let all = io.answer(&conn, &recorders, &[IN1.to_string(), OUT1.to_string()], None).await.unwrap();
        assert_eq!(all["items"].as_array().unwrap().len(), 2);
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        // Nothing the user may read: nothing is asked of the recording server.
        assert_eq!(io.answer(&conn, &recorders, &[IN2.to_string()], Some(&Visible::default())).await.unwrap(), json!({ "items": [] }));
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        // After ten seconds it is asked again.
        for of in io.said.lock().unwrap().values_mut() {
            for (at, _) in of.values_mut() {
                *at -= ANSWER_FOR;
            }
        }
        io.answer(&conn, &recorders, &[OUT1.to_string()], None).await.unwrap();
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    }
}

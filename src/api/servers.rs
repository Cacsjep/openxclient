//! The servers of Milestone as Management Client has them under "Servers": recording servers
//! (their settings, storages, failover and multicast), failover servers and their groups, and
//! mobile servers. Everything is read and changed with the login of who is signed in: Milestone
//! decides, and a refusal is a sentence. Measured on 2026 R2:
//! - The failover and multicast settings of a recording server are parts whose id is the id of the
//!   recording server; the OpenAPI lists only GET for them, PATCH works (as for the settings of a hardware).
//! - A storage is added with POST recordingServers/{id}/storages and removed with DELETE there;
//!   how full it is comes from storageInformation/{id}. A smaller size or a shorter retention makes
//!   Milestone archive or delete recordings at once, so that is taken only with `confirm`.
//! - A failover server is in one group; MoveFailoverGroup puts it into a group at a place.
//! - A mobile server is no resource of its own but a MIP item of about 80 texts ("True", "30").
//!   Only the values named in `MOBILE` leave the service, and never a password.
//!
//! The archives of a storage are in archives.rs, moving and encrypting in storagetasks.rs.
//!
//! Left out on purpose: truncating storages and archives, and disabling a recording server.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use axum::extract::{Path, State};
use axum::http::{Method, StatusCode};
use axum::{Extension, Json};
use futures::future::join_all;
use serde::Deserialize;
use serde_json::{json, Map, Value};

use super::devadmin::{follow, guid, is_guid, lost};
use super::{archives, storagetasks, bad, change_item, change_part, changed_values, conflict, done, fail, gone, name_of, not_found, note, note_refused, refused, ApiError, App, Me, Who, FAILOVER, FAILOVER_GROUP, NAME_AT_MOST, R, RECORDER, SITE, STORAGE};
use crate::milestone::{without_secrets, Milestone, MsError};

const MOBILE_KIND: &str = "9947f340-397c-483b-9e03-f27253f7f403";
const NO_GROUP: &str = "failoverGroups/00000000-0000-0000-0000-000000000000";
/// The kinds of devices that record and fail over: (resource, word).
const RECORDING: [(&str, &str); 4] = [("cameras", "camera"), ("microphones", "microphone"), ("speakers", "speaker"), ("metadata", "metadata device")];
const FAILOVER_SETTINGS: [&str; 3] = ["FullSupport", "LiveOnly", "Disabled"];
pub(crate) const FAILOVER_WARNING: &str = "Failover server has been configured, but the recording server is configured to keep running if a recording storage is unavailable. For the failover server to take over, select 'Stop the recording server if a recording storage is unavailable' on the Storage tab.";

pub(super) fn one(v: Value) -> Value {
    v.get("data").cloned().unwrap_or(v)
}
pub(super) fn rows(v: &Value) -> &[Value] {
    v["array"].as_array().map(|a| a.as_slice()).unwrap_or(&[])
}
pub(super) fn text(v: &Value, key: &str) -> String {
    v[key].as_str().unwrap_or("").to_string()
}
fn same(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}
/// Owns its path, so that several can be asked side by side.
pub(super) fn get(client: &Milestone, path: impl Into<String>) -> impl std::future::Future<Output = Result<Value, MsError>> + '_ {
    let path = path.into();
    async move { client.call(Method::GET, &path, None).await }
}

// ---------- whether a server answers: asked in the background, kept for a minute

/// Of one address: whether it answered, when that was asked (None: never yet), and whether a question
/// is on its way. No time is reckoned back from now: shortly after the computer started there is
/// no earlier moment, and the subtraction would panic.
type Reach = (Option<bool>, Option<Instant>, bool);
static REACH: LazyLock<Mutex<HashMap<String, Reach>>> = LazyLock::new(|| Mutex::new(HashMap::new()));
const REACH_FOR: Duration = Duration::from_secs(60);

/// Whether a web service answers at `url`: any answer to a GET counts, no login is sent. It believes any
/// certificate, so it goes nowhere else: a redirect is an answer and is not followed.
async fn answers(url: &str) -> Result<(), String> {
    static HTTP: LazyLock<Option<reqwest::Client>> = LazyLock::new(|| reqwest::Client::builder().danger_accept_invalid_certs(true).redirect(reqwest::redirect::Policy::none()).timeout(Duration::from_secs(3)).build().ok());
    let http = HTTP.as_ref().ok_or("No request can be made")?;
    http.get(url).send().await.map(|_| ()).map_err(|e| format!("{url} does not answer ({})", if e.is_timeout() { "no reply in 3 seconds" } else { "no connection" }))
}

/// Where the Failover Server service of a failover server answers: port 8990, where the management server asks
/// it how it is [D]. Not its recording server port: in standby nothing needs to listen there.
fn failover_service(f: &Value) -> String {
    let named = f["hostName"].as_str().filter(|h| !h.trim().is_empty()).map(str::to_string);
    let host = named.or_else(|| reqwest::Url::parse(f["webServerUri"].as_str()?).ok()?.host_str().map(str::to_string));
    // An address of IPv6 stands in brackets in a URL.
    host.map(|h| h.trim().trim_matches(|c| c == '[' || c == ']').to_string()).map(|h| if h.contains(':') { format!("http://[{h}]:8990/") } else { format!("http://{h}:8990/") }).unwrap_or_default()
}

/// Where a mobile server answers whoever asks, without a login.
pub(super) fn mobile_service(address: &str) -> String {
    if address.is_empty() { String::new() } else { format!("{}/XProtectMobile/Communication", address.trim_end_matches('/')) }
}

/// What is known about an address without waiting: asks in the background when that is older than a minute.
pub(super) fn reach(address: &str) -> Option<bool> {
    if address.is_empty() {
        return None;
    }
    let mut all = REACH.lock().unwrap_or_else(|e| e.into_inner());
    all.retain(|_, (_, at, on_its_way)| *on_its_way || at.is_some_and(|at| at.elapsed() < REACH_FOR * 10));
    let entry = all.entry(address.to_string()).or_insert((None, None, false));
    if entry.1.is_none_or(|at| at.elapsed() >= REACH_FOR) && !entry.2 {
        entry.2 = true;
        let address = address.to_string();
        // Asked for by the request that reads the tree: its id goes along.
        crate::log::spawn(async move {
            let ok = answers(&address).await.is_ok();
            REACH.lock().unwrap_or_else(|e| e.into_inner()).insert(address, (Some(ok), Some(Instant::now()), false));
        });
    }
    entry.0
}

// ---------- the tree: failover groups with their servers, and the mobile servers

fn failover_row(f: &Value) -> Value {
    // `asked`: false where there is no address to ask, so the page does not wait for an answer that never comes.
    let service = failover_service(f);
    json!({ "id": f["id"], "name": f["name"], "enabled": f["enabled"], "hostName": f["hostName"], "position": f["position"], "answers": reach(&service), "asked": !service.is_empty(), "standsInFor": [] })
}

/// Which recording servers each failover server stands in for. [M] 2026 R2: while it does, Milestone gives the
/// recording server the failover server's host name and address (`activeWebServerUri` of both stays empty).
fn standing_in(failover: &mut Value, recorders: &[crate::recorders::Recorder]) {
    let Some(all) = failover.as_object_mut() else { return };
    let (mut groups, mut loose) = (all.remove("groups").unwrap_or_default(), all.remove("ungrouped").unwrap_or_default());
    let rows = groups.as_array_mut().into_iter().flatten().flat_map(|g| g["servers"].as_array_mut().into_iter().flatten()).chain(loose.as_array_mut().into_iter().flatten());
    for f in rows {
        let host = f["hostName"].as_str().unwrap_or("").trim().to_string();
        let covered: Vec<Value> = recorders.iter().filter(|r| !host.is_empty() && r.host.eq_ignore_ascii_case(&host)).map(|r| json!({ "id": r.id.to_lowercase(), "name": r.name })).collect();
        f["standsInFor"] = json!(covered);
    }
    all.insert("groups".into(), groups);
    all.insert("ungrouped".into(), loose);
}

/// The failover groups in the order of their names, each with its servers in their order, and the servers in no group.
pub(crate) async fn failover_all(client: &Milestone) -> Result<Value, MsError> {
    let (groups, loose) = tokio::join!(get(client, "failoverGroups?disabled"), get(client, "failoverRecorders?disabled"));
    let groups = groups?;
    // "includeChildren" gives nothing on the list of groups (measured): one request per group.
    let servers = join_all(rows(&groups).iter().map(|g| async move { get(client, format!("failoverGroups/{}/failoverRecorders?disabled", g["id"].as_str().unwrap_or(""))).await })).await;
    let groups: Vec<Value> = rows(&groups).iter().zip(servers).map(|(g, s)| {
        let mut list: Vec<&Value> = s.as_ref().map(|s| rows(s).iter().collect()).unwrap_or_default();
        list.sort_by_key(|f| f["position"].as_i64().unwrap_or(0));
        json!({ "id": g["id"], "name": g["name"], "description": g["description"], "servers": list.into_iter().map(failover_row).collect::<Vec<_>>() })
    }).collect();
    Ok(json!({ "groups": groups, "ungrouped": loose.as_ref().map(|l| rows(l).iter().map(failover_row).collect::<Vec<_>>()).unwrap_or_default() }))
}

/// The mobile servers: the MIP items of their kind, each with the address its service is registered at (an
/// https one where Milestone names several).
pub(crate) async fn mobile_items(client: &Milestone) -> Result<Vec<(Value, String)>, MsError> {
    let (items, services) = tokio::join!(get(client, format!("mipKinds/{MOBILE_KIND}/mipItems")), get(client, "servers"));
    let services = services.unwrap_or(Value::Null);
    Ok(rows(&items?).iter().map(|item| {
        let address = rows(&services).iter().find(|s| same(s["id"].as_str().unwrap_or(""), item["ServerId"].as_str().unwrap_or("-"))).and_then(|s| { let all = s["addresses"].as_array()?; all.iter().filter_map(Value::as_str).find(|a| a.to_ascii_lowercase().starts_with("https://")).or_else(|| all.first()?.as_str()) }).unwrap_or("").to_string();
        (item.clone(), address)
    }).collect())
}

/// The addresses Milestone names of the mobile server of an item (`servers`), the https ones first; at most four.
pub(crate) async fn mobile_addresses(client: &Milestone, items: &[(Value, String)]) -> Vec<Vec<String>> {
    let services = get(client, "servers").await.unwrap_or(Value::Null);
    items.iter().map(|(item, _)| {
        let mut all: Vec<String> = rows(&services).iter().find(|s| same(s["id"].as_str().unwrap_or(""), item["ServerId"].as_str().unwrap_or("-"))).and_then(|s| s["addresses"].as_array()).map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default();
        all.sort_by_key(|a| !a.to_ascii_lowercase().starts_with("https://")); // stable: Milestone's order within each
        all.truncate(4);
        all
    }).collect()
}

/// `GET /api/servers`: what the tree shows under "Failover servers" and "Mobile servers". A part
/// that cannot be read (no permission) is empty and says why.
pub async fn list(State(app): State<App>, Extension(me): Extension<Me>) -> Json<Value> {
    let (failover, mobile, recorders, sees) = tokio::join!(failover_all(&me.client), mobile_items(&me.client), app.conn.recorders(), me.sees(&app, false));
    // Which recording server a failover server stands in for names only those this user may see.
    let recorders: Option<Vec<_>> = recorders.ok().map(|all| all.into_iter().filter(|r| sees.as_ref().is_none_or(|v| v.recorders.contains(&r.id.to_lowercase()))).collect());
    let mut out = json!({});
    match failover {
        Ok(mut f) => {
            standing_in(&mut f, &recorders.unwrap_or_default());
            out["failover"] = f;
        }
        Err(e) => out["failover"] = json!({ "groups": [], "ungrouped": [], "error": super::said(&e) }),
    }
    match mobile {
        Ok(items) => out["mobile"] = items.iter().map(|(item, address)| json!({ "id": item["Id"].as_str().map(str::to_lowercase), "name": item["Name"], "address": address, "answers": reach(&mobile_service(address)), "asked": !address.is_empty(), "version": item["Version"] })).collect(),
        Err(e) => {
            out["mobile"] = json!([]);
            out["mobileError"] = json!(super::said(&e));
        }
    }
    Json(out)
}

// ---------- one recording server

/// The devices that record: (kind, device) for cameras, microphones, speakers and metadata, also the ones
/// that are switched off. Of one recording server: one request, every hardware with its devices in it, of
/// which those of this recording server are kept (`hardware_with_recording_devices`). Of all (what a storage
/// is removed by): one request per kind, the lists as Milestone gives them whole.
async fn recording_devices(client: &Milestone, recorder: Option<&str>) -> Result<Vec<Value>, MsError> {
    let device = |kind: &str, d: &Value, hardware: String| json!({ "kind": kind, "id": d["id"], "name": d["name"], "enabled": d["enabled"], "hardware": hardware, "failoverSetting": d["failoverSetting"], "storage": d["recordingStorage"]["id"].as_str().map(str::to_lowercase) });
    let mut out = vec![];
    let Some(recorder) = recorder else {
        let lists = join_all(RECORDING.map(|(kind, _)| async move { get(client, format!("{kind}?disabled")).await })).await;
        for ((kind, _), list) in RECORDING.iter().zip(lists) {
            for d in rows(&list?) {
                out.push(device(kind, d, d["relations"]["parent"]["id"].as_str().unwrap_or("").to_lowercase()));
            }
        }
        return Ok(out);
    };
    let hardware = client.hardware_with_recording_devices().await?;
    let own: Vec<&Value> = hardware.iter().filter(|h| h["relations"]["parent"]["id"].as_str().is_some_and(|of| same(of, recorder))).collect();
    for (kind, _) in RECORDING {
        for h in &own {
            for d in h[kind].as_array().map(Vec::as_slice).unwrap_or_default() {
                out.push(device(kind, d, h["id"].as_str().unwrap_or("").to_lowercase()));
            }
        }
    }
    Ok(out)
}

/// How many of `devices` record to the storage `id`.
pub(crate) fn recording_to(devices: &[Value], id: &str) -> usize {
    devices.iter().filter(|d| d["storage"].as_str().is_some_and(|s| same(s, id))).count()
}

/// `GET /api/recorders/{id}`: the recording server with its failover and multicast settings, its
/// storages (each with how full it is, its archives and how many devices record to it) and its
/// devices that record, with Milestone's definitions for what can be set. Only the recording
/// server itself must be readable; what else cannot be read is null.
pub async fn recorder(State(app): State<App>, Extension(me): Extension<Me>, Path(id): Path<String>) -> R {
    let id = guid(&id, RECORDER.this)?;
    let client = &*me.client;
    let read = get(client, format!("recordingServers/{id}?definitions")).await.map_err(gone(RECORDER.this))?;
    let mut definitions = json!({ "recorder": read.get("definitions").cloned().unwrap_or(Value::Null) });
    let mut out = json!({ "recorder": one(read) });
    const PARTS: [&str; 3] = ["recordingServerFailovers", "recordingServerMulticasts", "storages"];
    let parts = join_all(PARTS.map(|part| { let id = &id; async move { get(client, format!("recordingServers/{id}/{part}?definitions")).await } }));
    let (parts, devices) = tokio::join!(parts, recording_devices(client, Some(&id)));
    let devices = devices.ok();
    for (part, read) in PARTS.iter().zip(parts) {
        match read {
            Ok(v) => {
                out[*part] = Value::Array(rows(&v).to_vec());
                definitions[*part] = v.get("definitions").cloned().unwrap_or(Value::Null);
            }
            Err(_) => out[*part] = Value::Null,
        }
    }
    let busy = storagetasks::at_work(&app.store, client.base());
    // Per storage how full it is and its archives: small requests, and one more per archive.
    if let Some(storages) = out["storages"].as_array().cloned() {
        let more = join_all(storages.iter().map(|s| async move {
            let sid = s["id"].as_str().unwrap_or("");
            tokio::join!(get(client, format!("storageInformation/{sid}")), archives::of_storage(client, sid))
        })).await;
        out["storages"] = storages.into_iter().zip(more).map(|(mut s, (info, archives))| {
            let info = info.map(one).unwrap_or(Value::Null);
            s["info"] = if info.is_null() { Value::Null } else { json!({ "usedSpace": info["usedSpace"], "lockedUsedSpace": info["lockedUsedSpace"], "isAvailable": info["isAvailable"], "isMounted": info["isMounted"] }) };
            // What works on it, or on an archive, now, in words, or null.
            let sid = text(&s, "id");
            s["busy"] = json!(storagetasks::said_of(&busy, &sid, None));
            s["archives"] = archives.map(|all| Value::Array(all.into_iter().map(|mut a| { a["busy"] = json!(storagetasks::said_of(&busy, &sid, Some(&text(&a, "id")))); a }).collect())).unwrap_or(Value::Null);
            s["devices"] = devices.as_ref().map(|d| json!(recording_to(d, s["id"].as_str().unwrap_or("")))).unwrap_or(Value::Null);
            s
        }).collect();
    }
    out["devices"] = devices.map(Value::Array).unwrap_or(Value::Null);
    out["definitions"] = definitions;
    out["failoverWarning"] = json!(FAILOVER_WARNING);
    without_secrets(&mut out);
    Ok(Json(out))
}

/// An address of a network card, as Milestone keeps it for multicast: an IP address.
fn ip(value: &Value, what: &str) -> Result<std::net::IpAddr, String> {
    value.as_str().and_then(|t| t.trim().parse().ok()).ok_or(format!("{what} must be an IP address like 0.0.0.0."))
}

/// The address others reach a server by from outside: a host name or an address, nothing else.
fn public_host(asked: &Value) -> Result<(), String> {
    match asked.get("publicWebserverHostName").map(|v| v.as_str().unwrap_or("").trim()) {
        Some(host) if !host.is_empty() && !host.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':' | '[' | ']')) => Err("The public address must be a host name or an IP address, without http:// and without a path.".into()),
        _ => Ok(()),
    }
}

fn own_checks(asked: &Value) -> Result<(), ApiError> {
    if let Some(address) = asked.get("multicastServerAddress") {
        ip(address, "The multicast address").map_err(bad)?;
    }
    public_host(asked).map_err(bad)
}

/// `PUT /api/recorders/{id}`: its name, its description, whether it stops when a storage is
/// missing, its public address and the address multicast goes out from.
pub async fn update_recorder(State(app): State<App>, Extension(me): Extension<Me>, Path(id): Path<String>, Json(asked): Json<Value>) -> R {
    own_checks(&asked)?;
    change_item(&app, &me, &RECORDER, &id, &asked).await
}

/// The failover settings as they would be with `changes`, checked against the rules of Management
/// Client. `now` is the part as it is, `options` what Milestone offers per value (its definitions).
pub(crate) fn failover_changes(now: &Value, options: &Value, changes: &Value) -> Result<Value, String> {
    let asked = changes.as_object().ok_or("The changes must be an object.")?;
    let mut next = now.clone();
    for (key, value) in asked {
        match key.as_str() {
            "failoverPort" => {
                if !value.as_u64().is_some_and(|p| (1..=65535).contains(&p)) {
                    return Err("The failover port must be a whole number between 1 and 65535.".into());
                }
            }
            "primaryFailoverGroup" | "secondaryFailoverGroup" | "hotStandby" => {
                let offered = options[key]["options"].as_array().is_some_and(|o| o.iter().any(|x| x["value"] == *value));
                if !value.is_string() || !offered {
                    return Err(format!("Milestone does not offer this choice for the {}.", if key == "hotStandby" { "hot standby server" } else { "failover group" }));
                }
            }
            _ => return Err(format!("{key} cannot be changed here.")),
        }
        next[key] = value.clone();
    }
    let group = |key: &str| next[key].as_str().filter(|g| !g.is_empty() && !same(g, NO_GROUP)).map(str::to_lowercase);
    let (primary, secondary, standby) = (group("primaryFailoverGroup"), group("secondaryFailoverGroup"), next["hotStandby"].as_str().is_some_and(|h| !h.is_empty()));
    if standby && (primary.is_some() || secondary.is_some()) {
        return Err("A recording server has failover groups or a hot standby server, not both. Set the other to “Not used”.".into());
    }
    if secondary.is_some() && primary.is_none() {
        return Err("Choose a primary failover group before a secondary one.".into());
    }
    if primary.is_some() && primary == secondary {
        return Err("The primary and the secondary failover group cannot be the same.".into());
    }
    Ok(next)
}

/// Whether the failover settings name a failover server at all.
fn failover_used(part: &Value) -> bool {
    ["primaryFailoverGroup", "secondaryFailoverGroup", "hotStandby"].iter().any(|k| part[*k].as_str().is_some_and(|v| !v.is_empty() && !same(v, NO_GROUP)))
}

/// The multicast settings as they would be with `changes`, checked: a range of multicast addresses
/// of one kind, a range of ports, and whole numbers for MTU and TTL (Milestone keeps those as text).
pub(crate) fn multicast_changes(now: &Value, changes: &Value) -> Result<Value, String> {
    let asked = changes.as_object().ok_or("The changes must be an object.")?;
    let mut next = now.clone();
    for (key, value) in asked {
        let fine = match key.as_str() {
            "enabled" => value.is_boolean(),
            "iPAddressStart" | "iPAddressEnd" => value.is_string(),
            "portRangeStart" | "portRangeEnd" => value.as_u64().is_some_and(|p| (1..=65535).contains(&p)),
            "MTU" => value.as_str().and_then(|t| t.parse::<u32>().ok()).is_some_and(|n| (68..=65535).contains(&n)),
            "TTL" => value.as_str().and_then(|t| t.parse::<u32>().ok()).is_some_and(|n| n <= 255),
            _ => return Err(format!("{key} cannot be changed here.")),
        };
        if !fine {
            return Err(match key.as_str() {
                "enabled" => "Multicast is on or off.",
                "MTU" => "The MTU must be a whole number between 68 and 65535.",
                "TTL" => "The TTL must be a whole number between 0 and 255.",
                "iPAddressStart" | "iPAddressEnd" => "The addresses must be IP addresses.",
                _ => "A port must be a whole number between 1 and 65535.",
            }.into());
        }
        next[key] = value.clone();
    }
    let (start, end) = (ip(&next["iPAddressStart"], "The first address")?, ip(&next["iPAddressEnd"], "The last address")?);
    if !start.is_multicast() || !end.is_multicast() || start.is_ipv4() != end.is_ipv4() {
        return Err("The addresses must be multicast addresses of one kind: 224.0.0.0 to 239.255.255.255, or ff00:: and above.".into());
    }
    if end < start {
        return Err("The last address cannot be before the first.".into());
    }
    if next["portRangeEnd"].as_u64() < next["portRangeStart"].as_u64() {
        return Err("The last port cannot be before the first.".into());
    }
    Ok(next)
}

/// `PUT /api/recorders/{id}/{part}`: the failover or the multicast settings, checked here first.
/// A failover that cannot take over as the recording server is set says so in `note`.
pub async fn update_recorder_part(State(app): State<App>, Extension(me): Extension<Me>, Path((id, part)): Path<(String, String)>, Json(changes): Json<Value>) -> R {
    let id = guid(&id, RECORDER.this)?;
    if !RECORDER.parts.contains(&part.as_str()) {
        return Err(bad("This part of a recording server cannot be changed here."));
    }
    let client = &*me.client;
    let (own, now) = tokio::join!(get(client, format!("recordingServers/{id}")), get(client, format!("recordingServers/{id}/{part}?definitions")));
    let own = one(own.map_err(gone(RECORDER.this))?);
    let now = now.map_err(gone(RECORDER.this))?;
    let current = rows(&now).first().cloned().ok_or_else(|| fail(StatusCode::BAD_GATEWAY, "Milestone did not give these settings."))?;
    let next = if part == "recordingServerFailovers" { failover_changes(&current, &now["definitions"][0], &changes) } else { multicast_changes(&current, &changes) }.map_err(bad)?;
    let answer = change_part(&app, &me, &RECORDER, &id, &part, changes, Some(text(&own, "name"))).await?;
    if part == "recordingServerFailovers" && failover_used(&next) && own["shutdownOnStorageFailure"] == false {
        return Ok(Json(json!({ "ok": true, "note": FAILOVER_WARNING })));
    }
    Ok(answer)
}

#[derive(Deserialize)]
pub struct DeleteAsked {
    /// The name of the recording server, typed by who deletes it.
    name: String,
}

/// Whether the body of a DELETE names the thing as it is called in Milestone at this moment (`{"name": …}`):
/// what a removal that cannot be undone is taken with, as `remove_recorder` is. No body or no name is no.
pub(super) fn named(body: &[u8], name: &str) -> bool {
    serde_json::from_slice::<Value>(body).is_ok_and(|v| v["name"].as_str().is_some_and(|said| !said.trim().is_empty() && said.trim() == name.trim()))
}

/// `DELETE /api/recorders/{id}` with `{ "name" }`: deletes a recording server with its hardware and
/// settings. Taken only with the name it has in Milestone at this moment, so that neither a slip
/// nor an old page deletes another one. [U] not tried: the test system has one recording server.
pub async fn remove_recorder(State(app): State<App>, Extension(me): Extension<Me>, Extension(Who(who)): Extension<Who>, Path(id): Path<String>, Json(asked): Json<DeleteAsked>) -> R {
    let id = guid(&id, RECORDER.this)?;
    let client = &*me.client;
    let name = text(&one(get(client, format!("recordingServers/{id}")).await.map_err(gone(RECORDER.this))?), "name");
    if asked.name.trim().is_empty() || asked.name.trim() != name.trim() {
        return Err(bad("This is not the name of the recording server. Nothing was deleted."));
    }
    let _changing = storagetasks::changing_all(&app, client, &id)?;
    // Sent once: a second one would find nothing and call the first a failure.
    let result = match client.call(Method::DELETE, &format!("recordingServers/{id}"), None).await {
        Ok(started) => follow(&app.store, client, app.conn.client().as_deref(), &started, Duration::from_secs(600), "Deleting the recording server", (&who, &name)).await.map(|_| ()),
        Err(e) => Err(lost(RECORDER.this)(e)),
    };
    note(&app, &who, "Recording server deleted", &name, &result);
    app.conn.invalidate();
    result?;
    done()
}

// ---------- storages

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewStorage {
    name: String,
    #[serde(default)]
    description: String,
    disk_path: String,
    /// In megabytes, as Milestone keeps it.
    max_size: u64,
    retain_minutes: u64,
    #[serde(default)]
    signing: bool,
}

const SIZE_AT_MOST: u64 = 1_099_511_627_776;
const RETAIN_AT_MOST: u64 = 525_600_000;

/// A folder on the recording server or on the network: "D:\Recordings" or "\\nas\video\site".
pub(crate) fn storage_path(text: &str) -> Result<String, String> {
    let path = text.trim().trim_end_matches('\\').to_string();
    let bytes = path.as_bytes();
    let drive = bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && (bytes.len() == 2 || bytes[2] == b'\\');
    let share = path.starts_with("\\\\") && path[2..].split('\\').filter(|p| !p.is_empty()).count() >= 2;
    let odd = |c: char| c.is_control() || matches!(c, '<' | '>' | '"' | '|' | '?' | '*' | '/');
    if !(drive || share) || path.len() > 240 || path.chars().skip(2).any(|c| odd(c) || c == ':') || path.contains("..") {
        return Err("The path must be a folder with its drive, like D:\\Recordings, or a network folder like \\\\server\\share\\folder.".into());
    }
    Ok(if bytes.len() == 2 { format!("{path}\\") } else { path })
}

pub(super) fn megabytes(mb: u64) -> String {
    if mb >= 1024 * 1024 { format!("{:.1} TB", mb as f64 / 1048576.0) } else if mb >= 1024 { format!("{:.1} GB", mb as f64 / 1024.0) } else { format!("{mb} MB") }
}
pub(super) fn minutes(m: u64) -> String {
    if m >= 2880 && m.is_multiple_of(1440) { format!("{} days", m / 1440) } else if m >= 120 && m.is_multiple_of(60) { format!("{} hours", m / 60) } else { format!("{m} minutes") }
}

/// `POST /api/recorders/{id}/storages`: a new storage. Milestone makes its folder on the recording server.
pub async fn add_storage(State(app): State<App>, Extension(me): Extension<Me>, Extension(Who(who)): Extension<Who>, Path(id): Path<String>, Json(req): Json<NewStorage>) -> R {
    let id = guid(&id, RECORDER.this)?;
    let name = name_of(Some(&req.name), "A storage", NAME_AT_MOST)?;
    let path = storage_path(&req.disk_path).map_err(bad)?;
    if !(1..=SIZE_AT_MOST).contains(&req.max_size) || !(1..=RETAIN_AT_MOST).contains(&req.retain_minutes) {
        return Err(bad("The largest size and the retention time must be more than nothing."));
    }
    if req.description.chars().count() > 400 {
        return Err(bad("Description is too long"));
    }
    let client = &*me.client;
    let (own, storages) = tokio::join!(get(client, format!("recordingServers/{id}")), client.recorder_storages(&id));
    let recorder = text(&one(own.map_err(gone(RECORDER.this))?), "name");
    if storages?.iter().any(|s| s["name"].as_str().is_some_and(|n| n.trim().eq_ignore_ascii_case(&name))) {
        return Err(conflict(format!("This recording server has a storage called “{name}” already.")));
    }
    let body = json!({ "name": name, "description": req.description.trim(), "diskPath": path, "maxSize": req.max_size, "retainMinutes": req.retain_minutes, "signing": req.signing });
    let result = client.call(Method::POST, &format!("recordingServers/{id}/storages"), Some(body)).await.map_err(lost(RECORDER.this));
    note(&app, &who, "Storage added", &format!("{recorder}: {name} at {path}, up to {}, keeps {}", megabytes(req.max_size), minutes(req.retain_minutes)), &result);
    let made = result?;
    app.conn.invalidate();
    Ok(Json(json!({ "ok": true, "id": made["result"]["id"].as_str().or(made["data"]["id"].as_str()) })))
}

/// A size or a time of a storage: a number, also when it is written as text ("30720").
pub(super) fn amount(v: &Value) -> Option<f64> {
    v.as_f64().or_else(|| v.as_str().and_then(|t| t.trim().parse().ok())).filter(|n| n.is_finite() && *n >= 0.0)
}

/// What a change of a storage would make smaller: Milestone archives or deletes at once what no
/// longer fits. Nothing when nothing gets smaller. A size or a time that is asked for and cannot
/// be compared with the one Milestone has (that one is missing or no number, or the new one is
/// none) counts as smaller: recordings are never put at risk on a guess.
pub(crate) fn shrinks(now: &Value, asked: &Value) -> Option<String> {
    let (mut less, mut blind) = (vec![], vec![]);
    for (key, what, said) in [("maxSize", "the largest size", megabytes as fn(u64) -> String), ("retainMinutes", "the retention time", minutes)] {
        let Some(new) = asked.get(key) else { continue };
        match (amount(new), amount(&now[key])) {
            (Some(new), Some(old)) if new < old => less.push(format!("{what} from {} to {}", said(old as u64), said(new as u64))),
            (Some(_), Some(_)) => {}
            _ => blind.push(what),
        }
    }
    let mut said = vec![];
    if !less.is_empty() {
        said.push(format!("This reduces {}.", less.join(" and ")));
    }
    if !blind.is_empty() {
        said.push(format!("{} {}, and it could not be told whether that is less than it is now.", if less.is_empty() { "This changes" } else { "It also changes" }, blind.join(" and ")));
    }
    (!said.is_empty()).then(|| format!("{} Milestone archives or deletes the recordings beyond the new limit at once, and they cannot be brought back.", said.join(" ")))
}

/// `PUT /api/storages/{id}`: its name, description, signing, largest size (MB) and retention
/// (minutes). Less size or less retention is refused with `needsConfirm` and the consequence,
/// and taken only with `"confirm": true` in the request.
pub async fn update_storage(State(app): State<App>, Extension(me): Extension<Me>, Path(id): Path<String>, Json(mut asked): Json<Value>) -> R {
    let id = guid(&id, STORAGE.this)?;
    let confirmed = asked.as_object_mut().and_then(|o| o.remove("confirm")) == Some(json!(true));
    let _changing = storagetasks::changing(&app, &me.client, &id)?;
    let now = me.client.item("storages", &id).await.map_err(gone(STORAGE.this))?;
    if let Some(what) = shrinks(&now, &asked).filter(|_| !confirmed) {
        return Err(ApiError(StatusCode::CONFLICT, json!({ "error": what, "needsConfirm": true })));
    }
    change_item(&app, &me, &STORAGE, &id, &asked).await
}

/// The storage with the recording server it belongs to: (storage, recorder id).
pub(super) async fn storage_of(client: &Milestone, id: &str) -> Result<(Value, String), ApiError> {
    let storage = client.item("storages", id).await.map_err(gone(STORAGE.this))?;
    let recorder = storage["relations"]["parent"]["id"].as_str().filter(|r| is_guid(r)).map(str::to_lowercase).ok_or_else(|| fail(StatusCode::BAD_GATEWAY, "Milestone did not say which recording server this storage belongs to."))?;
    Ok((storage, recorder))
}

/// `DELETE /api/storages/{id}`: removes a storage nothing records to. Never the default one. One with
/// archives only with `"confirm": true`, as they are deleted with it.
pub async fn remove_storage(State(app): State<App>, Extension(me): Extension<Me>, Extension(Who(who)): Extension<Who>, Path(id): Path<String>, body: axum::body::Bytes) -> R {
    let id = guid(&id, STORAGE.this)?;
    let client = &*me.client;
    let _changing = storagetasks::changing(&app, client, &id)?;
    let (storage, recorder) = storage_of(client, &id).await?;
    let name = text(&storage, "name");
    if storage["isDefault"] == true {
        return Err(conflict(format!("“{name}” is the default storage of its recording server. Make another storage the default first.")));
    }
    let using = recording_to(&recording_devices(client, None).await?, &id);
    if using > 0 {
        return Err(conflict(format!("{using} {} to “{name}”. Let {} record to another storage first.", if using == 1 { "device records" } else { "devices record" }, if using == 1 { "it" } else { "them" })));
    }
    if !named(&body, &name) {
        let refused = bad("This is not the name of the storage. Nothing was removed.");
        note_refused(&app, &who, "Storage removed", &format!("{name} at {}", text(&storage, "diskPath")), &refused);
        return Err(refused);
    }
    let lost_too = archives::go_along(client, &storage).await;
    if let Some((what, _)) = lost_too.as_ref().filter(|_| !archives::sure(&body)) {
        return Err(ApiError(StatusCode::CONFLICT, json!({ "error": what, "needsConfirm": true })));
    }
    let result = client.call(Method::DELETE, &format!("recordingServers/{recorder}/storages/{id}"), None).await.map_err(lost(STORAGE.this));
    note(&app, &who, "Storage removed", &format!("{name} at {}{}", text(&storage, "diskPath"), lost_too.map(|(_, said)| said).unwrap_or_default()), &result);
    result?;
    app.conn.invalidate();
    done()
}

/// `POST /api/storages/{id}/default`: new devices of its recording server record to this storage.
/// Milestone's task SetStorageAsDefault, which takes no values.
pub async fn default_storage(State(app): State<App>, Extension(me): Extension<Me>, Extension(Who(who)): Extension<Who>, Path(id): Path<String>) -> R {
    let id = guid(&id, STORAGE.this)?;
    let client = &*me.client;
    let _changing = storagetasks::changing(&app, client, &id)?;
    let (storage, recorder) = storage_of(client, &id).await?;
    if storage["isDefault"] == true {
        return done();
    }
    let before = client.recorder_storages(&recorder).await.ok().and_then(|all| all.iter().find(|s| s["isDefault"] == true).map(|s| text(s, "name"))).unwrap_or_default();
    let name = text(&storage, "name");
    let result = match client.call_once(Method::POST, &format!("storages/{id}?task=SetStorageAsDefault"), json!({})).await {
        Ok(started) => follow(&app.store, client, app.conn.client().as_deref(), &started, Duration::from_secs(60), "Making the storage the default", (&who, &name)).await.map(|_| ()),
        Err(e) if e.status == Some(404) => Err(not_found(STORAGE.this)),
        Err(e) => Err(refused(e)),
    };
    note(&app, &who, "Storage made default", &format!("{before} -> {name}"), &result);
    result?;
    app.conn.invalidate();
    done()
}

// ---------- what a device does while a failover server has taken over

#[derive(Deserialize)]
pub struct FailoverSetting {
    setting: String,
}

/// `PUT /api/devices/{kind}/{id}/failover` with `{ "setting" }`: FullSupport, LiveOnly or Disabled.
pub async fn device_failover(State(app): State<App>, Extension(me): Extension<Me>, Extension(Who(who)): Extension<Who>, Path((kind, id)): Path<(String, String)>, Json(req): Json<FailoverSetting>) -> R {
    let (resource, word) = RECORDING.iter().find(|(k, _)| *k == kind).copied().ok_or_else(|| not_found("This kind of device"))?;
    let id = guid(&id, "This device")?;
    if !FAILOVER_SETTINGS.contains(&req.setting.as_str()) {
        return Err(bad("The failover setting is FullSupport, LiveOnly or Disabled."));
    }
    let before = me.client.item(resource, &id).await.map_err(gone("This device"))?;
    if before["failoverSetting"] == req.setting.as_str() {
        return done();
    }
    let result = me.client.update_item(resource, &id, json!({ "failoverSetting": req.setting })).await.map_err(lost("This device"));
    note(&app, &who, "Device changed", &format!("{} ({word}): failoverSetting: {} -> \"{}\"", before["name"].as_str().unwrap_or(&id), before["failoverSetting"], req.setting), &result);
    result?;
    done()
}

// ---------- failover groups and servers

#[derive(Deserialize)]
pub struct GroupAsked {
    name: String,
    #[serde(default)]
    description: String,
}

/// `POST /api/failover/groups`: a new, empty failover group.
pub async fn create_group(State(app): State<App>, Extension(me): Extension<Me>, Extension(Who(who)): Extension<Who>, Json(req): Json<GroupAsked>) -> R {
    let name = name_of(Some(&req.name), "A failover group", NAME_AT_MOST)?;
    if req.description.chars().count() > 400 {
        return Err(bad("The description is too long"));
    }
    let result = me.client.call(Method::POST, "failoverGroups", Some(json!({ "name": name, "description": req.description.trim() }))).await;
    note(&app, &who, "Failover group created", &name, &result);
    let made = result.map_err(refused)?;
    app.conn.invalidate();
    Ok(Json(json!({ "ok": true, "id": made["result"]["id"].as_str().or(made["data"]["id"].as_str()).map(str::to_lowercase), "name": name })))
}

/// `GET /api/failover/groups/{id}`: the group, with what can be set, and its servers in their order.
pub async fn group(Extension(me): Extension<Me>, Path(id): Path<String>) -> R {
    let id = guid(&id, FAILOVER_GROUP.this)?;
    let client = &*me.client;
    let (own, servers) = tokio::join!(get(client, format!("failoverGroups/{id}?definitions")), get(client, format!("failoverGroups/{id}/failoverRecorders?disabled")));
    let own = own.map_err(gone(FAILOVER_GROUP.this))?;
    let mut list: Vec<Value> = servers.as_ref().map(|s| rows(s).iter().map(failover_row).collect()).unwrap_or_default();
    list.sort_by_key(|f| f["position"].as_i64().unwrap_or(0));
    Ok(Json(json!({ "group": one(own.clone()), "definitions": { "group": own["definitions"] }, "servers": list })))
}

pub async fn update_group(State(app): State<App>, Extension(me): Extension<Me>, Path(id): Path<String>, Json(asked): Json<Value>) -> R {
    change_item(&app, &me, &FAILOVER_GROUP, &id, &asked).await
}

/// `DELETE /api/failover/groups/{id}`: only a group without servers.
pub async fn delete_group(State(app): State<App>, Extension(me): Extension<Me>, Extension(Who(who)): Extension<Who>, Path(id): Path<String>) -> R {
    let id = guid(&id, FAILOVER_GROUP.this)?;
    let client = &*me.client;
    let (own, servers) = tokio::join!(get(client, format!("failoverGroups/{id}")), get(client, format!("failoverGroups/{id}/failoverRecorders?disabled")));
    let name = text(&one(own.map_err(gone(FAILOVER_GROUP.this))?), "name");
    let inside = rows(&servers?).len();
    if inside > 0 {
        return Err(conflict(format!("“{name}” has {inside} failover server{}. Move {} to another group first.", if inside == 1 { "" } else { "s" }, if inside == 1 { "it" } else { "them" })));
    }
    let result = client.call(Method::DELETE, &format!("failoverGroups/{id}"), None).await.map_err(lost(FAILOVER_GROUP.this));
    note(&app, &who, "Failover group deleted", &name, &result);
    result?;
    app.conn.invalidate();
    done()
}

/// `GET /api/failover/servers/{id}`: the failover server with what can be set, its group, the
/// groups it could move to, and whether it answers right now.
pub async fn failover_server(Extension(me): Extension<Me>, Path(id): Path<String>) -> R {
    let id = guid(&id, FAILOVER.this)?;
    let client = &*me.client;
    let (own, all) = tokio::join!(get(client, format!("failoverRecorders/{id}?definitions")), failover_all(client));
    let own = own.map_err(gone(FAILOVER.this))?;
    let mut server = one(own.clone());
    without_secrets(&mut server);
    let all = all.unwrap_or(Value::Null);
    let groups: Vec<Value> = all["groups"].as_array().map(|g| g.iter().map(|g| json!({ "id": g["id"], "name": g["name"], "servers": g["servers"].as_array().map_or(0, |s| s.len()) })).collect()).unwrap_or_default();
    Ok(Json(json!({ "server": server, "definitions": { "server": own["definitions"] }, "group": group_of(&all, &id).map(|g| g["id"].clone()), "groups": groups })))
}

/// The group a failover server is in, out of what `failover_all` gave: the server itself does not say (measured).
fn group_of<'a>(all: &'a Value, id: &str) -> Option<&'a Value> {
    all["groups"].as_array()?.iter().find(|g| g["servers"].as_array().is_some_and(|s| s.iter().any(|f| f["id"].as_str().is_some_and(|x| same(x, id)))))
}

pub async fn update_failover_server(State(app): State<App>, Extension(me): Extension<Me>, Path(id): Path<String>, Json(asked): Json<Value>) -> R {
    own_checks(&asked)?;
    if let Some(path) = asked.get("databasePath") {
        storage_path(path.as_str().unwrap_or("")).map_err(bad)?;
    }
    change_item(&app, &me, &FAILOVER, &id, &asked).await
}

#[derive(Deserialize)]
pub struct MoveAsked {
    group: String,
    #[serde(default)]
    position: u32,
}

/// `POST /api/failover/servers/{id}/move` with `{ "group", "position" }`: puts the failover server
/// into a group at a place (0 is the first), also within its own group. Milestone's task MoveFailoverGroup.
pub async fn move_failover_server(State(app): State<App>, Extension(me): Extension<Me>, Extension(Who(who)): Extension<Who>, Path(id): Path<String>, Json(req): Json<MoveAsked>) -> R {
    let id = guid(&id, FAILOVER.this)?;
    let to = guid(&req.group, FAILOVER_GROUP.this)?;
    if req.position > 1000 {
        return Err(bad("This is no place in a group."));
    }
    let client = &*me.client;
    let (own, target, all) = tokio::join!(get(client, format!("failoverRecorders/{id}")), get(client, format!("failoverGroups/{to}")), failover_all(client));
    let server = one(own.map_err(gone(FAILOVER.this))?);
    let target = text(&one(target.map_err(gone(FAILOVER_GROUP.this))?), "name");
    let name = text(&server, "name");
    let from_name = all.as_ref().ok().and_then(|all| group_of(all, &id)).map(|g| text(g, "name")).unwrap_or_else(|| "no group".into());
    let said = format!("{name}: {from_name}, place {} -> {target}, place {}", server["position"].as_i64().unwrap_or(0) + 1, req.position + 1);
    let body = json!({ "failoverGroup": format!("failoverGroups/{to}"), "failoverServer": format!("failoverRecorders/{id}"), "position": req.position });
    let result = match client.call_once(Method::POST, "failoverGroups?task=MoveFailoverGroup", body).await {
        Ok(started) => follow(&app.store, client, app.conn.client().as_deref(), &started, Duration::from_secs(60), "Moving the failover server", (&who, &name)).await.map(|_| ()),
        Err(e) => Err(refused(e)),
    };
    note(&app, &who, "Failover server moved", &said, &result);
    result?;
    app.conn.invalidate();
    done()
}

// ---------- mobile servers

/// What a value of a mobile server is: a switch ("True"/"False"), a whole number in a range, a
/// text, a password (never read, written when one is typed), or something only shown.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Is {
    Switch,
    Number(i64, i64),
    Text,
    Secret,
    Shown,
}

const LEVEL: [(&str, &str, Is); 6] = [("Name", "Name", Is::Text), ("Active", "Use this level", Is::Switch), ("FPS", "Max FPS", Is::Number(1, 60)), ("Size", "Max image resolution", Is::Text), ("CPU", "CPU threshold (%)", Is::Number(0, 100)), ("Bandwidth", "Bandwidth threshold", Is::Number(0, 100_000_000))];

/// The values of a mobile server that the page shows, as Management Client's tabs have them:
/// (tab, group, key, label, what it is). Nothing else of the MIP item leaves the service.
/// "Audio" and "IncomingAudioPlayback" are named as Milestone keeps them: which of the two
/// Management Client calls "Enable push-to-talk" is not measured.
pub(crate) const MOBILE: &[(&str, &str, &str, &str, Is)] = &[
    ("General", "Features", "WebClient", "Enable XProtect Web Client", Is::Switch),
    ("General", "Features", "AllCamerasView", "Enable the All cameras view", Is::Switch),
    ("General", "Features", "Bookmarks", "Enable bookmarks", Is::Switch),
    ("General", "Features", "OutputsAndEvents", "Enable actions (outputs and events)", Is::Switch),
    ("General", "Features", "IncomingAudio", "Enable incoming audio", Is::Switch),
    ("General", "Features", "Audio", "Audio", Is::Switch),
    ("General", "Features", "IncomingAudioPlayback", "Incoming audio in playback", Is::Switch),
    ("General", "Features", "DenyAdminLogin", "Deny the built-in Administrator role access", Is::Switch),
    ("Connectivity", "General", "WatchDogTimeOut", "Client timeout (seconds)", Is::Number(1, 86400)),
    ("Connectivity", "General", "UpnpDiscoverabilityEnabled", "Enable UPnP discoverability", Is::Switch),
    ("Connectivity", "General", "StaticPortMappingEnabled", "Enable automatic port mapping", Is::Switch),
    ("Connectivity", "General", "SmartConnectEnabled", "Enable Smart Connect", Is::Switch),
    ("Connectivity", "Internet access", "AccessCustomConfigEnabled", "Configure custom internet access", Is::Switch),
    ("Connectivity", "Internet access", "AccessServerHttp", "HTTP", Is::Switch),
    ("Connectivity", "Internet access", "AccessServerHttps", "HTTPS", Is::Switch),
    ("Connectivity", "Internet access", "AccessServerPort", "Port", Is::Number(0, 65535)),
    ("Connectivity", "Internet access", "AccessDynamicIpEnabled", "Retrieve IP address dynamically", Is::Switch),
    ("Connectivity", "Internet access", "AccessDisableDefaultAddress", "Use the configured URL address only", Is::Switch),
    ("Performance", "Video streaming", "DirectStreamingEnabled", "Enable direct streaming", Is::Switch),
    ("Performance", "Video streaming", "AdaptiveStreamingEnabled", "Enable adaptive streaming", Is::Switch),
    ("Performance", "Video streaming", "AdaptiveStreamingMode", "Streaming mode (as Milestone numbers it)", Is::Number(0, 2)),
    ("Performance", "Logging", "LoggingWarningCpuLvl", "Warn in the log above CPU load (%)", Is::Number(0, 100)),
    ("Performance", "Logging", "LoggingWarningMuBand", "Warn in the log above bandwidth", Is::Number(0, 100_000_000)),
    ("Investigations", "Investigations", "ExportsEnabled", "Enable investigations", Is::Switch),
    ("Investigations", "Investigations", "ExportsLocation", "Investigations folder", Is::Shown),
    ("Investigations", "Investigations", "ExportsViewOtherUsers", "View investigations made by other users", Is::Switch),
    ("Investigations", "Investigations", "ExportsLimitSizeEnabled", "Limit the size of the investigations folder", Is::Switch),
    ("Investigations", "Investigations", "ExportsLimitSizeMbValue", "Size limit (MB)", Is::Number(1, 100_000_000)),
    ("Investigations", "Investigations", "ExportsRetentionPolicyEnabled", "Delete investigations after a time", Is::Switch),
    ("Investigations", "Investigations", "ExportsRetentionTime", "Keep investigations (days)", Is::Number(1, 36500)),
    ("Investigations", "Export formats", "ExportsEnableAvi", "AVI format", Is::Switch),
    ("Investigations", "Export formats", "ExportsEnableDb", "XProtect format", Is::Switch),
    ("Investigations", "Export formats", "ExportsEnableMkv", "MKV format", Is::Switch),
    ("Investigations", "Export formats", "ExportsIncludeTimestamps", "Include timestamps for AVI exports", Is::Switch),
    ("Investigations", "Export formats", "ExportsAviCodec", "Codec for AVI exports", Is::Text),
    ("Investigations", "Export formats", "ExportsAviBitrate", "Audio bit rate for AVI exports", Is::Text),
    ("Video Push", "Video Push", "VideoUploadEnbled", "Video Push", Is::Switch),
    ("Video Push", "Video Push", "VideoUploadCameraCount", "Number of channels", Is::Shown),
    ("Notifications", "Notifications", "NotificationsEnabled", "Notifications", Is::Switch),
    ("Notifications", "Notifications", "MaintainDeviceRegistration", "Maintain device registration", Is::Switch),
    ("Two-step verification", "Two-step verification", "TwoStepsVerificationEnabled", "Enable two-step verification", Is::Switch),
    ("Two-step verification", "Two-step verification", "TwoStepsVerificationAllowLoginWithoutTwoStepsVerification", "Allow login without two-step verification", Is::Switch),
    ("Two-step verification", "Email provider", "TwoStepsVerificationEMailProviderSMTPServer", "SMTP server", Is::Text),
    ("Two-step verification", "Email provider", "TwoStepsVerificationEMailProviderSMTPServerPort", "SMTP server port", Is::Number(1, 65535)),
    ("Two-step verification", "Email provider", "TwoStepsVerificationEMailProviderUseSSL", "Use SSL", Is::Switch),
    ("Two-step verification", "Email provider", "TwoStepsVerificationEMailProviderUserName", "User name", Is::Text),
    ("Two-step verification", "Email provider", "TwoStepsVerificationEMailProviderPassword", "Password", Is::Secret),
    ("Two-step verification", "Email provider", "TwoStepsVerificationEMailProviderUseSPA", "Use Secure Password Authentication (SPA)", Is::Switch),
    ("Two-step verification", "Email provider", "TwoStepsVerificationEMailProviderSenderEmail", "Sender’s email address", Is::Text),
    ("Two-step verification", "Email provider", "TwoStepsVerificationEMailProviderSubject", "Email subject", Is::Text),
    ("Two-step verification", "Email provider", "TwoStepsVerificationEMailProviderText", "Email text ({0} is the code)", Is::Text),
    ("Two-step verification", "Verification code", "TwoStepsVerificationSessionTimeOut", "Reconnection timeout (minutes)", Is::Number(0, 30)),
    ("Two-step verification", "Verification code", "TwoStepsVerificationTokenTimeoutSec", "Code expires after (seconds)", Is::Number(60, 600)),
    ("Two-step verification", "Verification code", "TwoStepsVerificationSessionNumTries", "Code entry attempts", Is::Number(1, 10)),
    ("Two-step verification", "Verification code", "TwoStepsVerificationTokenLength", "Code length", Is::Number(4, 6)),
    ("Two-step verification", "Verification code", "TwoStepsVerificationTokenSymbols", "Code composition", Is::Text),
];
/// The passwords a mobile server item carries. Named here so that they stay inside whatever the
/// table above says: the login it reads the system with, and the one of its mail server.
const MOBILE_SECRETS: [&str; 2] = ["SystemInfoPassword", "TwoStepsVerificationEMailProviderPassword"];
/// Whether Milestone lets the item be written. Measured on 2026 R2 with one write of a value to itself: see `update_mobile`.
pub(crate) const MOBILE_WRITABLE: bool = true;

/// Every value the page shows, with the three performance levels: (tab, group, key, label, what it is).
fn mobile_fields(item: &Value) -> Vec<(String, String, String, String, Is)> {
    let mut all: Vec<_> = MOBILE.iter().map(|(tab, group, key, label, is)| (tab.to_string(), group.to_string(), key.to_string(), label.to_string(), *is)).collect();
    let levels = item["LimitationsLevelCount"].as_str().and_then(|n| n.parse::<usize>().ok()).unwrap_or(0).min(8);
    for n in 0..levels {
        let title = item[format!("LimitationsLevelName{n}")].as_str().filter(|t| !t.is_empty()).map(String::from).unwrap_or_else(|| format!("Level {}", n + 1));
        all.extend(LEVEL.iter().map(|(key, label, is)| ("Performance".to_string(), title.clone(), format!("LimitationsLevel{key}{n}"), label.to_string(), *is)));
    }
    all.retain(|(.., key, _, _)| item.get(key).is_some());
    all
}

/// What the page gets of a mobile server: the named values, each with what it is, and for a
/// password only that there is a place for one. `can`: whether the values are fields.
pub(crate) fn mobile_view(item: &Value, address: &str, can: bool) -> Value {
    let (mut values, mut definitions, mut fields) = (Map::new(), Map::new(), vec![]);
    for (tab, group, key, label, is) in mobile_fields(item) {
        let secret = is == Is::Secret || MOBILE_SECRETS.contains(&key.as_str());
        let set = can && is != Is::Shown;
        values.insert(key.clone(), if secret { json!("") } else { item[&key].clone() });
        definitions.insert(key.clone(), match is {
            Is::Switch => json!({ "canSet": set, "valueType": "bool" }),
            Is::Number(low, high) => json!({ "canSet": set, "valueType": "int", "MinValue": low, "MaxValue": high }),
            Is::Secret => json!({ "canSet": set, "valueType": "string", "secret": true, "maxLength": 200, "tip": "Empty: the password stays as it is" }),
            _ => json!({ "canSet": set, "valueType": "string", "maxLength": 400 }),
        });
        fields.push(json!([tab, group, key, label]));
    }
    json!({
        "mobile": values, "definitions": { "mobile": definitions }, "fields": fields, "canWrite": can,
        "id": item["Id"].as_str().map(str::to_lowercase), "name": item["Name"], "version": item["Version"], "address": address, "lastModified": item["LastModified"],
    })
}

/// The changes to a mobile server as Milestone keeps them (texts), checked against `MOBILE`.
/// A password that is empty is no change.
pub(crate) fn mobile_changes(item: &Value, asked: &Value) -> Result<Map<String, Value>, String> {
    let fields = mobile_fields(item);
    let mut out = Map::new();
    for (key, value) in asked.as_object().ok_or("The changes must be an object.")? {
        let (.., label, is) = fields.iter().find(|(_, _, k, ..)| k == key).ok_or(format!("{key} cannot be changed here."))?;
        let typed = value.as_str().ok_or(format!("{label} must be given as a text, as Milestone keeps it."))?;
        match is {
            Is::Shown => return Err(format!("{label} cannot be changed here.")),
            Is::Switch if typed != "True" && typed != "False" => return Err(format!("{label} is on or off.")),
            Is::Number(low, high) if !typed.parse::<i64>().is_ok_and(|n| (*low..=*high).contains(&n)) => return Err(format!("{label} must be a whole number between {low} and {high}.")),
            Is::Secret if typed.is_empty() => continue,
            Is::Text | Is::Secret if typed.chars().count() > 400 || typed.chars().any(|c| c.is_control() && c != '\n' && c != '\r') => return Err(format!("{label} is too long, or has characters that cannot be typed.")),
            _ => {}
        }
        out.insert(key.clone(), json!(typed));
    }
    Ok(out)
}

async fn mobile_item(client: &Milestone, id: &str) -> Result<(Value, String), ApiError> {
    let items = mobile_items(client).await.map_err(|e| match e.status { Some(404) => not_found("This mobile server"), _ => e.into() })?;
    items.into_iter().find(|(item, _)| item["Id"].as_str().is_some_and(|x| same(x, id))).ok_or_else(|| not_found("This mobile server"))
}

// ---------- the site

/// The site of the management server this service is connected to: the first `sites` lists (2026 R2 lists the own one).
async fn own_site(client: &Milestone) -> Result<String, ApiError> {
    let all = client.call(Method::GET, "sites", None).await.map_err(refused)?;
    all["array"].as_array().and_then(|a| a.first()).and_then(|s| s["id"].as_str()).filter(|id| is_guid(id)).map(String::from).ok_or_else(|| not_found("The site"))
}

/// `GET /api/site`: the site of the management server, with the user's own login: its name, which may be changed (with
/// Milestone's definition of it), its version, computer and time zone. Nothing else is handed over.
pub async fn site(Extension(me): Extension<Me>) -> R {
    let id = own_site(&me.client).await?;
    let read = get(&me.client, format!("sites/{id}?definitions")).await.map_err(gone(SITE.this))?;
    let s = &read["data"];
    let text = |key: &str| s[key].as_str().filter(|v| !v.trim().is_empty() && *v != "[Not Available]").map(|v| crate::models::cut(v, 400));
    let site = json!({ "id": id, "name": text("name"), "version": text("version"), "computer": text("computerName"), "timeZone": text("timeZone") });
    Ok(Json(json!({ "site": site, "definitions": { "site": { "name": read["definitions"]["name"].clone() } } })))
}

/// `PUT /api/site` with `name`: written with the user's own login, one Activity entry.
pub async fn update_site(State(app): State<App>, Extension(me): Extension<Me>, Json(asked): Json<Value>) -> R {
    let id = own_site(&me.client).await?;
    change_item(&app, &me, &SITE, &id, &asked).await
}

/// `GET /api/mobile/{id}`: the settings of a mobile server, and whether it answers right now.
pub async fn mobile(Extension(me): Extension<Me>, Path(id): Path<String>) -> R {
    let id = guid(&id, "This mobile server")?;
    let (item, address) = mobile_item(&me.client, &id).await?;
    // Whether it answers is shown by the tree, which asks in the background: the page does not wait for it.
    Ok(Json(mobile_view(&item, &address, MOBILE_WRITABLE)))
}

/// `PUT /api/mobile/{id}` with the values to change, as Milestone keeps them ("True", "30"): a
/// PATCH of the MIP item with only those. The OpenAPI lists no PATCH for MIP items; whether 2026 R2
/// takes it was measured with one write of the client timeout to the value it had. The request may
/// carry the password of the mail server, so it goes out once and is not logged.
pub async fn update_mobile(State(app): State<App>, Extension(me): Extension<Me>, Extension(Who(who)): Extension<Who>, Path(id): Path<String>, Json(asked): Json<Value>) -> R {
    let id = guid(&id, "This mobile server")?;
    let (item, _) = mobile_item(&me.client, &id).await?;
    let changes = mobile_changes(&item, &asked).map_err(bad)?;
    if changes.is_empty() {
        return done();
    }
    let mut what = vec![];
    changed_values(&Value::Object(changes.clone()), "", Some(&item), &mut what).map_err(bad)?;
    let name = text(&item, "Name");
    let result = me.client.call_once(Method::PATCH, &format!("mipKinds/{MOBILE_KIND}/mipItems/{id}"), Value::Object(changes)).await.map_err(|e| match e.status {
        Some(404) => not_found("This mobile server"),
        Some(405 | 501) => fail(StatusCode::BAD_GATEWAY, "Milestone's API does not allow changing these settings."),
        _ => refused(e),
    });
    note(&app, &who, "Mobile server changed", &format!("{name}: {}", what.join(", ")), &result);
    result?;
    Ok(Json(json!({ "ok": true, "name": name })))
}

#[cfg(test)]
mod tests {
    use super::*;

    const G1: &str = "failoverGroups/888b888b-88b8-bbb8-bb88-8888888b8b88";
    const G2: &str = "failoverGroups/aaaaaaaa-88b8-bbb8-bb88-8888888b8b88";

    fn failover(primary: &str, secondary: &str, standby: &str) -> Value {
        json!({ "primaryFailoverGroup": primary, "secondaryFailoverGroup": secondary, "hotStandby": standby, "failoverPort": 11000 })
    }

    #[test]
    fn the_failover_rules_of_management_client_are_checked_before_anything_is_sent() {
        let groups = json!([{ "value": NO_GROUP, "displayName": "Not used" }, { "value": G1 }, { "value": G2 }]);
        let options = json!({ "primaryFailoverGroup": { "options": groups }, "secondaryFailoverGroup": { "options": groups }, "hotStandby": { "options": [{ "value": "" }, { "value": "failoverRecorders/eee2eee2-22e2-e222-2222-2e22e2ee2e2e" }] } });
        let now = failover(G1, NO_GROUP, "");
        let said = |now: &Value, changes: Value| failover_changes(now, &options, &changes).unwrap_err();
        // A value put to what it is, the port, another group: fine, and the whole part comes back.
        assert_eq!(failover_changes(&now, &options, &json!({ "primaryFailoverGroup": G1 })).unwrap(), now);
        assert_eq!(failover_changes(&now, &options, &json!({ "secondaryFailoverGroup": G2, "failoverPort": 11001 })).unwrap(), json!({ "primaryFailoverGroup": G1, "secondaryFailoverGroup": G2, "hotStandby": "", "failoverPort": 11001 }));
        assert_eq!(said(&now, json!({ "secondaryFailoverGroup": G1 })), "The primary and the secondary failover group cannot be the same.");
        assert_eq!(said(&now, json!({ "hotStandby": "failoverRecorders/eee2eee2-22e2-e222-2222-2e22e2ee2e2e" })), "A recording server has failover groups or a hot standby server, not both. Set the other to “Not used”.");
        assert_eq!(said(&now, json!({ "primaryFailoverGroup": NO_GROUP, "secondaryFailoverGroup": G2 })), "Choose a primary failover group before a secondary one.");
        // Hot standby instead of the groups, in one request.
        assert!(failover_changes(&now, &options, &json!({ "primaryFailoverGroup": NO_GROUP, "hotStandby": "failoverRecorders/eee2eee2-22e2-e222-2222-2e22e2ee2e2e" })).is_ok());
        // Only what Milestone offers, and only these four values.
        assert_eq!(said(&now, json!({ "primaryFailoverGroup": "failoverGroups/22222222-88b8-bbb8-bb88-8888888b8b88" })), "Milestone does not offer this choice for the failover group.");
        assert_eq!(said(&now, json!({ "hotStandby": "roles/1" })), "Milestone does not offer this choice for the hot standby server.");
        for port in [json!(0), json!(65536), json!("11000"), json!(1.5), json!(-1)] {
            assert_eq!(said(&now, json!({ "failoverPort": port })), "The failover port must be a whole number between 1 and 65535.");
        }
        assert_eq!(said(&now, json!({ "id": "x" })), "id cannot be changed here.");
        assert!((failover_used(&now), failover_used(&failover(NO_GROUP, NO_GROUP, "")), failover_used(&failover("", "", "failoverRecorders/x"))) == (true, false, true));
    }

    #[test]
    fn multicast_takes_ranges_that_are_ranges() {
        let now = json!({ "enabled": true, "iPAddressStart": "232.0.1.0", "iPAddressEnd": "232.0.1.0", "portRangeStart": 6000, "portRangeEnd": 7000, "MTU": "1500", "TTL": "32" });
        let said = |changes: Value| multicast_changes(&now, &changes).unwrap_err();
        assert_eq!(multicast_changes(&now, &json!({ "TTL": "32" })).unwrap(), now);
        assert!(multicast_changes(&now, &json!({ "iPAddressEnd": "232.0.1.9", "portRangeEnd": 6000, "enabled": false, "MTU": "9000" })).is_ok());
        assert_eq!(said(json!({ "iPAddressEnd": "232.0.0.9" })), "The last address cannot be before the first.");
        assert_eq!(said(json!({ "iPAddressStart": "192.0.2.1" })), "The addresses must be multicast addresses of one kind: 224.0.0.0 to 239.255.255.255, or ff00:: and above.");
        assert!(said(json!({ "iPAddressEnd": "ff02::1" })).starts_with("The addresses must be multicast addresses of one kind"));
        assert_eq!(said(json!({ "portRangeStart": 7001 })), "The last port cannot be before the first.");
        assert_eq!(said(json!({ "TTL": 32 })), "The TTL must be a whole number between 0 and 255.");
        assert_eq!(said(json!({ "TTL": "300" })), "The TTL must be a whole number between 0 and 255.");
        assert_eq!(said(json!({ "MTU": "12" })), "The MTU must be a whole number between 68 and 65535.");
        assert_eq!(said(json!({ "portRangeEnd": 70000 })), "A port must be a whole number between 1 and 65535.");
        assert_eq!(said(json!({ "displayName": "x" })), "displayName cannot be changed here.");
    }

    #[test]
    fn a_smaller_storage_is_named_with_what_it_costs_and_devices_are_counted_per_storage() {
        let now = json!({ "maxSize": 30720, "retainMinutes": 4320 });
        assert_eq!(shrinks(&now, &json!({ "name": "x", "maxSize": 30720, "retainMinutes": 10080 })), None);
        assert_eq!(shrinks(&now, &json!({ "maxSize": 40960 })), None);
        assert_eq!(shrinks(&now, &json!({ "maxSize": 1024 })).unwrap(), "This reduces the largest size from 30.0 GB to 1.0 GB. Milestone archives or deletes the recordings beyond the new limit at once, and they cannot be brought back.");
        assert!(shrinks(&now, &json!({ "maxSize": 512, "retainMinutes": 60 })).unwrap().starts_with("This reduces the largest size from 30.0 GB to 512 MB and the retention time from 3 days to 60 minutes."));
        assert_eq!((minutes(4320), minutes(180), minutes(90), megabytes(2 * 1048576)), ("3 days".into(), "3 hours".into(), "90 minutes".into(), "2.0 TB".into()));
        // Numbers written as text are numbers, on either side.
        let texts = json!({ "maxSize": "30720", "retainMinutes": " 4320 " });
        assert_eq!(shrinks(&texts, &json!({ "maxSize": 30720, "retainMinutes": "10080" })), None);
        assert!(shrinks(&texts, &json!({ "maxSize": 1024 })).unwrap().starts_with("This reduces the largest size from 30.0 GB to 1.0 GB."));
        assert!(shrinks(&now, &json!({ "retainMinutes": "60" })).unwrap().starts_with("This reduces the retention time from 3 days to 60 minutes."));
        let devices = [json!({ "storage": "7777777a-7777-a77a-a777-7777aa777a77" }), json!({ "storage": "7777777a-7777-a77a-a777-7777aa777a77" }), json!({ "storage": null }), json!({ "storage": "99999999-7777-a77a-a777-7777aa777a77" })];
        assert_eq!((recording_to(&devices, "7777777a-7777-a77a-a777-7777aa777a77"), recording_to(&devices, "00000000-7777-a77a-a777-7777aa777a77")), (2, 0));
    }

    #[test]
    fn a_size_or_retention_that_cannot_be_compared_needs_the_confirm_as_a_smaller_one_does() {
        const AT_ONCE: &str = "Milestone archives or deletes the recordings beyond the new limit at once, and they cannot be brought back.";
        // What Milestone has is missing, null or no number: nobody knows whether this is less.
        for now in [json!({}), json!({ "maxSize": null }), json!({ "maxSize": "N/A" }), json!({ "maxSize": [30720] }), Value::Null] {
            assert_eq!(shrinks(&now, &json!({ "maxSize": 40960 })).unwrap(), format!("This changes the largest size, and it could not be told whether that is less than it is now. {AT_ONCE}"), "{now}");
        }
        // What is asked for is no number: not waved through here either.
        let now = json!({ "maxSize": 30720, "retainMinutes": 4320 });
        assert!(shrinks(&now, &json!({ "retainMinutes": "long" })).unwrap().starts_with("This changes the retention time, and it could not be told whether"));
        assert!(shrinks(&now, &json!({ "maxSize": null })).is_some() && shrinks(&now, &json!({ "maxSize": -1 })).is_some());
        // One that is known to be less and one that cannot be compared: both are said.
        assert_eq!(shrinks(&json!({ "maxSize": 30720 }), &json!({ "maxSize": 1024, "retainMinutes": 60 })).unwrap(), format!("This reduces the largest size from 30.0 GB to 1.0 GB. It also changes the retention time, and it could not be told whether that is less than it is now. {AT_ONCE}"));
        // What is not asked for is not looked at, whatever Milestone has for it.
        assert_eq!(shrinks(&json!({}), &json!({ "name": "x", "signing": true })), None);
        assert!(shrinks(&json!({ "maxSize": "?" }), &json!({ "retainMinutes": 10080, "description": "" })).is_some());
    }

    #[test]
    fn a_storage_path_is_a_folder_with_its_drive_or_on_a_share() {
        assert_eq!(storage_path(" C:\\OpenXClientTest\\ ").unwrap(), "C:\\OpenXClientTest");
        assert_eq!(storage_path("d:").unwrap(), "d:\\");
        assert_eq!(storage_path("\\\\nas\\video\\site 1").unwrap(), "\\\\nas\\video\\site 1");
        for wrong in ["", "Recordings", "C:Recordings", "\\\\nas", "\\\\nas\\", "C:\\a\\..\\b", "C:\\a|b", "C:\\a:b", "/var/media", "C:/Media", "C:\\a\nb"] {
            assert!(storage_path(wrong).is_err(), "{wrong:?}");
        }
        assert!(public_host(&json!({ "publicWebserverHostName": "vms.example.com" })).is_ok() && public_host(&json!({ "publicWebserverHostName": "" })).is_ok() && public_host(&json!({})).is_ok());
        assert!(public_host(&json!({ "publicWebserverHostName": "https://vms.example.com/" })).is_err() && own_checks(&json!({ "multicastServerAddress": "vms" })).is_err() && own_checks(&json!({ "multicastServerAddress": "0.0.0.0" })).is_ok());
    }

    fn mobile_item_like() -> Value {
        json!({ "Id": "9C9999c9-9999-c999-9cCc-9c99cC99999c", "Name": "vms", "Version": "25.3.0.0", "ServerId": "dddd0d0d-d0d0-d00d-dd00-000d000d00dd", "SystemInfoUserName": "svc-user", "SystemInfoPassword": "hunter2-system",
            "WebClient": "True", "WatchDogTimeOut": "30", "ExportsLocation": "", "VideoUploadCameraCount": "0", "LimitationsLevelCount": "2", "LimitationsLevelName0": "Level 1", "LimitationsLevelFPS0": "20", "LimitationsLevelActive0": "False",
            "LimitationsLevelName1": "", "LimitationsLevelFPS1": "8", "TwoStepsVerificationEMailProviderUserName": "mailer", "TwoStepsVerificationEMailProviderPassword": "hunter2-mail", "TwoStepsVerificationTokenLength": "6", "ConfigurationId": "19331844", "__Encrypt": true })
    }

    #[test]
    fn a_mobile_server_leaves_the_service_without_its_passwords_and_only_with_named_values() {
        let item = mobile_item_like();
        let view = mobile_view(&item, "https://vms:8082/", true);
        let sent = view.to_string();
        assert!(!sent.contains("hunter2") && !sent.contains("svc-user") && !sent.contains("SystemInfo") && !sent.contains("ConfigurationId") && !sent.contains("__Encrypt"), "{sent}");
        // The password of the mail server has a place to type a new one, and no value.
        assert_eq!((&view["mobile"]["TwoStepsVerificationEMailProviderPassword"], &view["definitions"]["mobile"]["TwoStepsVerificationEMailProviderPassword"]["secret"]), (&json!(""), &json!(true)));
        // What is no secret although "token" is in its name is shown; switches and numbers say what they are.
        assert_eq!(view["mobile"]["TwoStepsVerificationTokenLength"], "6");
        assert_eq!(view["definitions"]["mobile"]["WebClient"], json!({ "canSet": true, "valueType": "bool" }));
        assert_eq!(view["definitions"]["mobile"]["WatchDogTimeOut"], json!({ "canSet": true, "valueType": "int", "MinValue": 1, "MaxValue": 86400 }));
        assert_eq!((view["definitions"]["mobile"]["ExportsLocation"]["canSet"].as_bool(), view["id"].as_str(), view["address"].as_str()), (Some(false), Some("9c9999c9-9999-c999-9ccc-9c99cc99999c"), Some("https://vms:8082/")));
        // The levels the item has, under their names; a value it does not have is no field.
        let fields: Vec<String> = view["fields"].as_array().unwrap().iter().map(|f| format!("{}/{}/{}", f[0].as_str().unwrap(), f[1].as_str().unwrap(), f[2].as_str().unwrap())).collect();
        assert!(fields.contains(&"Performance/Level 1/LimitationsLevelFPS0".to_string()) && fields.contains(&"Performance/Level 2/LimitationsLevelFPS1".to_string()) && !fields.iter().any(|f| f.contains("LimitationsLevelFPS2") || f.contains("Bookmarks")), "{fields:?}");
        // Read-only: nothing is a field.
        assert!(mobile_view(&item, "", false)["definitions"]["mobile"].as_object().unwrap().values().all(|d| d["canSet"] == false));
    }

    #[test]
    fn changes_to_a_mobile_server_are_texts_as_milestone_keeps_them() {
        let item = mobile_item_like();
        let ok = mobile_changes(&item, &json!({ "WatchDogTimeOut": "30", "WebClient": "False", "LimitationsLevelFPS1": "12", "TwoStepsVerificationEMailProviderPassword": "" })).unwrap();
        assert_eq!(Value::Object(ok), json!({ "WatchDogTimeOut": "30", "WebClient": "False", "LimitationsLevelFPS1": "12" }));
        assert_eq!(mobile_changes(&item, &json!({ "TwoStepsVerificationEMailProviderPassword": "new" })).unwrap()["TwoStepsVerificationEMailProviderPassword"], "new");
        let said = |asked: Value| mobile_changes(&item, &asked).unwrap_err();
        assert_eq!(said(json!({ "WatchDogTimeOut": 30 })), "Client timeout (seconds) must be given as a text, as Milestone keeps it.");
        assert_eq!(said(json!({ "WatchDogTimeOut": "0" })), "Client timeout (seconds) must be a whole number between 1 and 86400.");
        assert_eq!(said(json!({ "WebClient": "true" })), "Enable XProtect Web Client is on or off.");
        assert_eq!(said(json!({ "SystemInfoPassword": "x" })), "SystemInfoPassword cannot be changed here.");
        assert_eq!(said(json!({ "ExportsLocation": "C:\\x" })), "Investigations folder cannot be changed here.");
        assert_eq!(said(json!({ "Bookmarks": "True" })), "Bookmarks cannot be changed here."); // this item does not have it
        // Activity never gets the password.
        let mut what = vec![];
        changed_values(&json!({ "TwoStepsVerificationEMailProviderPassword": "new", "WatchDogTimeOut": "45" }), "", Some(&item), &mut what).unwrap();
        assert_eq!(what, ["TwoStepsVerificationEMailProviderPassword: (changed)", "WatchDogTimeOut: \"30\" -> \"45\""]);
    }

    #[test]
    fn a_failover_server_is_asked_at_its_failover_service_and_a_mobile_server_at_its_own() {
        assert_eq!(failover_service(&json!({ "hostName": "spare", "webServerUri": "https://other:7563/" })), "http://spare:8990/");
        assert_eq!(failover_service(&json!({ "hostName": "", "webServerUri": "https://spare.example:7563/" })), "http://spare.example:8990/");
        assert_eq!(failover_service(&json!({})), "");
        // Without an address it is never asked, and says so: the page does not wait for its answer.
        assert_eq!((failover_row(&json!({}))["answers"].clone(), failover_row(&json!({}))["asked"].clone()), (Value::Null, json!(false)));
        assert_eq!(mobile_service("https://mob:8082/"), "https://mob:8082/XProtectMobile/Communication");
        assert_eq!(mobile_service(""), "");
    }

    #[test]
    fn a_failover_server_stands_in_for_the_recording_servers_milestone_gave_its_host_name() {
        let at = |id: &str, host: &str| crate::recorders::Recorder { id: id.into(), name: format!("Rec {id}"), enabled: true, host: host.into(), port: 7563, uri: format!("http://{host}:7563/"), tls: false, version: String::new() };
        let mut f = json!({ "groups": [{ "servers": [{ "hostName": "Spare" }, { "hostName": "idle" }] }], "ungrouped": [{ "hostName": "" }] });
        standing_in(&mut f, &[at("A", "spare"), at("b", "rec2")]);
        assert_eq!(f["groups"][0]["servers"][0]["standsInFor"], json!([{ "id": "a", "name": "Rec A" }]));
        assert_eq!(f["groups"][0]["servers"][1]["standsInFor"], json!([]));
        assert_eq!(f["ungrouped"][0]["standsInFor"], json!([]), "no host name stands in for nobody");
    }

    #[tokio::test]
    async fn a_server_that_does_not_listen_is_said_plainly() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://127.0.0.1:{}/", listener.local_addr().unwrap().port());
        drop(listener);
        assert_eq!(answers(&url).await, Err(format!("{url} does not answer (no connection)")));
    }

    #[tokio::test]
    async fn what_is_known_about_an_address_is_asked_in_the_background_and_never_reckoned_back_from_now() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = format!("http://127.0.0.1:{}/", listener.local_addr().unwrap().port());
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                let mut head = [0u8; 2048];
                let _ = socket.read(&mut head).await;
                let _ = socket.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await;
            }
        });
        assert_eq!((reach(""), reach(&address)), (None, None), "not known yet: asked now, in the background");
        assert_eq!(REACH.lock().unwrap().get(&address).map(|e| (e.1, e.2)), Some((None, true)));
        for _ in 0..100 {
            if reach(&address).is_some() { break; }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(reach(&address), Some(true), "any answer counts, a 404 too");
        assert!(REACH.lock().unwrap().get(&address).is_some_and(|e| e.1.is_some() && !e.2), "kept with its time, and not asked again within the minute");
    }

    #[tokio::test]
    async fn the_question_to_a_mobile_server_follows_no_redirect() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let elsewhere = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        elsewhere.set_nonblocking(true).unwrap();
        let to = elsewhere.local_addr().unwrap().port();
        let mobile = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = format!("http://127.0.0.1:{}/", mobile.local_addr().unwrap().port());
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = mobile.accept().await {
                let mut head = [0u8; 2048];
                let _ = socket.read(&mut head).await;
                let _ = socket.write_all(format!("HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:{to}/away\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").as_bytes()).await;
            }
        });
        assert_eq!(answers(&address).await, Ok(()), "a redirect is an answer");
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(elsewhere.accept().is_err(), "and nobody went where it points");
    }
}

//! The licences of Milestone as Management Client shows them under "License information".
//! Measured on 2026 R2: four small resources of about 130 ms each ("licenseInformations" and,
//! under its id, "licenseOverviewAll", "licenseDetails" and "licenseInstalledProducts"), read
//! side by side; "includeChildren" is slower. Every value is text except "inGrace"; a total may
//! be "N/A". The page is read with the login of who looks, and the software licence code leaves
//! the service in full only for a built-in administrator. The figures of the device licences are
//! also read with the login of the service, for the Overview and for adding a hardware: those
//! never carry a licence code.
//!
//! Activation (`act`, administrators only, with their own login): online with a login of My Milestone
//! (ActivateLicense, the login passed through and never kept), automatic activation stopped
//! (StopAutomaticLicenseActivation), a request file for activation elsewhere (RequestLicense), the file
//! activated elsewhere taken (UpdateLicense) and another licence file (ChangeLicense). [D] from the
//! OpenAPI text: none of these tasks was ever called (section 6.9 of the guide); the answer of
//! ActivateLicense repeats the password, so a task's answer never leaves the service as it came.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use axum::extract::State;
use axum::http::{Method, StatusCode};
use axum::{Extension, Json};
use serde_json::{json, Value};

use super::{bad, fail, note, not_too_often, ApiError, App, Me, R};
use crate::milestone::{Milestone, MsError};

/// How Milestone calls the licences of cameras and other devices.
const DEVICE: &str = "Device License";
const NO_PLUGIN: &str = "00000000-0000-0000-0000-000000000000";
const NOT_ALLOWED: &str = "Milestone does not allow you to see the licence information.";
/// How long the figures for the Overview are kept; a change through the service asks again.
const KEPT_FOR: Duration = Duration::from_secs(60);

/// The id of the licence per management server: read once, so that the four parts go out together.
static IDS: Mutex<Option<HashMap<String, String>>> = Mutex::new(None);
/// The figures of the device licences as the service last read them: (server, changes, when, figures).
static KEPT: Mutex<Option<(String, u64, Instant, Value)>> = Mutex::new(None);

/// A licence code for who is no administrator: only its last four characters. A short one shows nothing.
pub(crate) fn masked(slc: &str) -> String {
    let all: Vec<char> = slc.trim().chars().collect();
    if all.is_empty() {
        return String::new();
    }
    let shown: String = if all.len() > 8 { all[all.len() - 4..].iter().collect() } else { String::new() };
    format!("••••{shown}")
}

/// "16 out of 25" as (16, 25). A part that is no number ("N/A") is none; "15" is (15, none).
pub(crate) fn out_of(text: &str) -> (Option<u64>, Option<u64>) {
    let number = |part: &str| part.trim().parse::<u64>().ok();
    match text.split_once("out of") {
        Some((used, total)) => (number(used), number(total)),
        None => (number(text), None),
    }
}

/// A count that Milestone gives as text or as a number.
fn count(v: &Value) -> u64 {
    v.as_u64().or_else(|| v.as_str().and_then(|t| t.trim().parse().ok())).unwrap_or(0)
}

fn text(v: &Value, key: &str) -> String {
    v[key].as_str().unwrap_or("").trim().to_string()
}

fn rows(v: &Value) -> &[Value] {
    v["array"].as_array().map(|a| a.as_slice()).unwrap_or(&[])
}

/// A date of Milestone as a day ("2027-12-09"); nothing for "", "Unrestricted" and "N/A".
fn day(text: &str) -> Option<&str> {
    let d = text.get(..10)?;
    (d.len() == 10 && d.bytes().enumerate().all(|(i, c)| if matches!(i, 4 | 7) { c == b'-' } else { c.is_ascii_digit() })).then_some(d)
}

/// The name the Management Client shows for the short code Milestone's API answers for an
/// add-on product (measured on 2026 R2: "XPIM" where the client says "XProtect Incident Manager").
fn add_on(code: &str) -> Option<&'static str> {
    Some(match code {
        "XPIM" => "XProtect Incident Manager",
        "XPAC" => "XProtect Access",
        "XPT" => "XProtect Transact",
        "XPLPR" => "XProtect LPR",
        _ => return None,
    })
}

/// "2026 R2" out of "XProtect Corporate 2026 R2 Test": the client writes it behind an add-on.
fn release(product: &str) -> Option<String> {
    let words: Vec<&str> = product.split_whitespace().collect();
    words.windows(2).find(|w| w[0].len() == 4 && w[0].bytes().all(|c| c.is_ascii_digit()) && w[1].len() == 2 && w[1].starts_with('R') && w[1].as_bytes()[1].is_ascii_digit()).map(|w| format!("{} {}", w[0], w[1]))
}

/// The type of a licence row as the Management Client names it.
fn kind(row: &Value) -> String {
    let code = text(row, "licenseType");
    if is_device(row) { "Device Licenses".to_string() } else { add_on(&code).map(String::from).unwrap_or(code) }
}

/// The rows the Management Client shows: the device licences always; a row of an add-on only
/// when something of it is in use or wants attention. The API also lists add-ons nobody has
/// ("0 out of N/A"), which the client leaves out: the page shows no more than the client.
fn shown(row: &Value) -> bool {
    if is_device(row) {
        return true;
    }
    let (used, _) = out_of(row["activated"].as_str().unwrap_or(""));
    let some = |key: &str| count(&row[key]) > 0;
    used.is_some_and(|n| n > 0) || some("inGrace") || some("graceExpired") || some("notLicensed")
}

fn is_device(row: &Value) -> bool {
    row["licenseType"] == DEVICE || (row["licenseType"].is_null() && row["pluginId"] == NO_PLUGIN)
}

/// The device licences in numbers, out of the overview of all sites and the details of this one.
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct Devices {
    pub activated: u64,
    /// None when Milestone says "N/A".
    pub total: Option<u64>,
    pub in_grace: u64,
    pub grace_expired: u64,
    pub not_licensed: u64,
    /// Changes without activation: used and allowed, when Milestone counts them.
    pub changes: Option<(u64, u64)>,
    pub first_grace: Option<String>,
}

impl Devices {
    pub(crate) fn read(overview: &Value, details: &Value) -> Option<Devices> {
        let all = rows(overview).iter().find(|r| is_device(r));
        let here = rows(details).iter().find(|r| is_device(r));
        if all.is_none() && here.is_none() {
            return None;
        }
        let (used, total) = all.map(|r| out_of(r["activated"].as_str().unwrap_or(""))).unwrap_or((None, None));
        let d = here.unwrap_or(&Value::Null);
        let changes = match out_of(d["changesWithoutActivation"].as_str().unwrap_or("")) {
            (Some(used), Some(most)) => Some((used, most)),
            _ => None,
        };
        Some(Devices {
            activated: here.and_then(|d| out_of(d["activated"].as_str().unwrap_or("")).0).or(used).unwrap_or(0),
            total,
            in_grace: count(&d["inGrace"]),
            grace_expired: count(&d["graceExpired"]),
            not_licensed: count(&d["notLicensed"]),
            changes,
            first_grace: day(d["firstGraceExpirationDate"].as_str().unwrap_or("")).map(String::from),
        })
    }

    /// Every device that holds a licence or waits for one.
    pub(crate) fn used(&self) -> u64 {
        self.activated + self.in_grace + self.grace_expired
    }

    /// The total less what is in use, never below nothing. None without a total.
    pub(crate) fn free(&self) -> Option<u64> {
        self.total.map(|t| t.saturating_sub(self.used()))
    }

    /// "bad": devices stand still for lack of a licence. "warn": some run in a grace period, or none is free.
    pub(crate) fn state(&self) -> &'static str {
        if self.grace_expired > 0 || self.not_licensed > 0 {
            "bad"
        } else if self.in_grace > 0 || self.free() == Some(0) {
            "warn"
        } else {
            "ok"
        }
    }

    /// What is said before a hardware is added. Nothing when Milestone names no total: never a guess.
    pub(crate) fn before_adding(&self) -> Option<String> {
        let total = self.total?;
        let free = self.free()?;
        let mut said = if free == 0 || self.not_licensed > 0 {
            let without = if self.not_licensed > 0 { format!("; {} already without one", devices(self.not_licensed)) } else { String::new() };
            format!("No device licence free ({}{without}). The hardware can be added, but its devices will not run until a licence is free.", licences(total))
        } else {
            format!("{free} of {total} device licences free, as Milestone counts them.")
        };
        if free > 0 && self.not_licensed == 0 && self.changes.is_some_and(|(used, most)| used >= most) {
            said.push_str(" New devices run in a grace period until the licence is activated.");
        }
        Some(said)
    }

    /// The line under the bar of the Overview: only what is not nothing.
    pub(crate) fn line(&self) -> String {
        let mut parts = vec![format!("{} activated", self.activated)];
        for (n, what) in [(self.in_grace, "in grace period"), (self.grace_expired, "grace period expired"), (self.not_licensed, "without licence")] {
            if n > 0 {
                parts.push(format!("{n} {what}"));
            }
        }
        if let Some((used, most)) = self.changes {
            parts.push(format!("{used} of {most} changes without activation used"));
        }
        parts.join(" · ")
    }

    fn view(&self) -> Value {
        json!({
            "known": true, "activated": self.activated, "used": self.used(), "total": self.total, "free": self.free(),
            "inGrace": self.in_grace, "graceExpired": self.grace_expired, "notLicensed": self.not_licensed,
            "changesUsed": self.changes.map(|c| c.0), "changesTotal": self.changes.map(|c| c.1), "firstGraceExpiration": self.first_grace,
            "state": self.state(), "line": self.line(), "beforeAdding": self.before_adding(),
        })
    }
}

fn devices(n: u64) -> String {
    if n == 1 { "1 device".into() } else { format!("{n} devices") }
}

fn licences(n: u64) -> String {
    if n == 1 { "1 licence".into() } else { format!("{n} licences") }
}

/// The warnings Management Client shows in red, per kind of licence: (how bad, sentence).
pub(crate) fn warnings(details: &Value) -> Vec<(&'static str, String)> {
    let mut out = vec![];
    for d in rows(details) {
        let kind = if is_device(d) { DEVICE.to_string() } else { kind(d) };
        let (grace, expired, without) = (count(&d["inGrace"]), count(&d["graceExpired"]), count(&d["notLicensed"]));
        if expired > 0 {
            out.push(("bad", format!("{kind}: the grace period of {expired} has expired. Activate your licenses.")));
        }
        if without > 0 {
            out.push(("bad", format!("{kind}: {without} without a licence. There are not enough licences.")));
        }
        if grace > 0 {
            let until = day(d["firstGraceExpirationDate"].as_str().unwrap_or("")).map(|d| format!(" The first grace period expires on {d}.")).unwrap_or_default();
            out.push(("warn", format!("{kind}: {grace} in a grace period.{until} Activate your licenses.")));
        }
    }
    out
}

/// `warnings` of this site, read with the client given. None when they cannot be read: that is not "no warnings".
pub(crate) async fn warnings_now(client: &Milestone) -> Option<Vec<(&'static str, String)>> {
    let [_, _, _, details] = read(client, false).await.ok()?;
    Some(warnings(&details))
}

/// The page, out of the four answers. `full`: the licence codes as they are (administrators);
/// otherwise masked here, so that a full code never leaves the service. Only named values are
/// taken over: whatever else Milestone puts into its answers stays inside.
pub(crate) fn page(info: &Value, products: &Value, overview: &Value, details: &Value, full: bool) -> Value {
    let slc = |v: &Value| { let code = text(v, "slc"); if full { code } else { masked(&code) } };
    let product = rows(info).first().cloned().unwrap_or(Value::Null);
    let of_release = release(&text(&product, "displayName"));
    let named = |p: &Value| {
        let name = if text(p, "productDisplayName").is_empty() { text(p, "displayName") } else { text(p, "productDisplayName") };
        match (add_on(&name), &of_release) {
            (Some(long), Some(release)) => format!("{long} {release}"),
            (Some(long), None) => long.to_string(),
            (None, _) => name,
        }
    };
    let installed: Vec<Value> = rows(products).iter().map(|p| json!({
        "product": named(p),
        "slc": slc(p), "expiration": text(p, "expirationDate"), "carePlus": text(p, "carePlus"), "carePremium": text(p, "carePremium"),
    })).collect();
    let all: Vec<Value> = rows(overview).iter().filter(|r| shown(r)).map(|r| {
        let (used, total) = out_of(r["activated"].as_str().unwrap_or(""));
        json!({ "type": kind(r), "activated": text(r, "activated"), "used": used, "total": total })
    }).collect();
    let here: Vec<Value> = rows(details).iter().filter(|d| shown(d)).map(|d| json!({
        "type": kind(d), "activated": text(d, "activated"), "changesWithoutActivation": text(d, "changesWithoutActivation"),
        "inGrace": count(&d["inGrace"]), "graceExpired": count(&d["graceExpired"]), "notLicensed": count(&d["notLicensed"]),
        "firstGraceExpiration": text(d, "firstGraceExpirationDate"), "note": text(d, "note"),
    })).collect();
    json!({
        "product": { "name": text(&product, "displayName"), "slc": slc(&product), "sku": text(&product, "sku"), "careLevel": text(&product, "careLevel"), "careId": text(&product, "careId"), "activationAutomatic": product["activationAutomatic"] },
        "slcMasked": !full,
        "products": installed, "overview": all, "details": here,
        "warnings": warnings(details).into_iter().map(|(level, text)| json!({ "level": level, "text": text })).collect::<Vec<_>>(),
        "devices": Devices::read(overview, details).map(|d| d.view()).unwrap_or_else(|| json!({ "known": false })),
    })
}

/// The id of the licence at this server (that of the site), asked for once.
async fn licence_id(client: &Milestone) -> Result<(String, Option<Value>), MsError> {
    if let Some(id) = IDS.lock().unwrap_or_else(|e| e.into_inner()).as_ref().and_then(|all| all.get(client.base()).cloned()) {
        return Ok((id, None));
    }
    let info = client.call(Method::GET, "licenseInformations", None).await?;
    let id = rows(&info).first().and_then(|l| l["relations"]["self"]["id"].as_str()).filter(|id| super::devadmin::is_guid(id)).map(str::to_lowercase).ok_or_else(|| MsError::new("Milestone named no licence."))?;
    IDS.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(HashMap::new).insert(client.base().to_string(), id.clone());
    Ok((id, Some(info)))
}

/// The four answers: (licence, installed products, overview of all sites, details of this site).
/// `whole`: with the licence itself and the products; without, those two are not asked for.
pub(super) async fn read(client: &Milestone, whole: bool) -> Result<[Value; 4], MsError> {
    let (id, info) = licence_id(client).await?;
    let get = |path: String| async move { client.call(Method::GET, &path, None).await };
    let info = async { match info { Some(read) => Ok(read), None if whole => get("licenseInformations".into()).await, None => Ok(Value::Null) } };
    let products = async { if whole { get(format!("licenseInformations/{id}/licenseInstalledProducts")).await } else { Ok(Value::Null) } };
    let (info, products, overview, details) = tokio::join!(info, products, get(format!("licenseInformations/{id}/licenseOverviewAll")), get(format!("licenseInformations/{id}/licenseDetails")));
    Ok([info?, products?, overview?, details?])
}

/// `GET /api/licenses`: the page, read with the login of who looks.
pub async fn get_page(State(app): State<App>, Extension(me): Extension<Me>) -> R {
    let [info, products, overview, details] = read(&me.client, true).await.map_err(|e| match e.status {
        Some(401 | 403) => fail(StatusCode::FORBIDDEN, NOT_ALLOWED),
        _ => ApiError::from(e),
    })?;
    let mut answer = page(&info, &products, &overview, &details, me.admin);
    if me.admin {
        answer["activatedAs"] = login_kept(&app.store).unwrap_or(Value::Null);
    }
    Ok(Json(answer))
}

/// `GET /api/licenses/devices`: the figures of the device licences for the Overview and for
/// adding a hardware, read with the login of the service and kept for a minute. Never a licence
/// code. When they cannot be read the answer says so (`known: false`): nothing waits for this.
pub async fn get_devices(State(app): State<App>) -> Json<Value> {
    let unknown = || Json(json!({ "known": false }));
    let Some(client) = app.conn.client() else { return unknown() };
    let changes = app.conn.changes();
    if let Some((server, of, at, kept)) = KEPT.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
        if server == client.base() && *of == changes && at.elapsed() < KEPT_FOR {
            return Json(kept.clone());
        }
    }
    let Ok([_, _, overview, details]) = read(&client, false).await else { return unknown() };
    let Some(figures) = Devices::read(&overview, &details) else { return unknown() };
    let mut view = figures.view();
    view["warnings"] = warnings(&details).into_iter().map(|(level, text)| json!({ "level": level, "text": text })).collect();
    *KEPT.lock().unwrap_or_else(|e| e.into_inner()) = Some((client.base().to_string(), changes, Instant::now(), view.clone()));
    Json(view)
}

/// Who may activate: what Milestone's Management Client asks too. Not the sentence of OpenXClient's own areas (5.4).
pub(crate) const ADMINS_ONLY: &str = "Only members of the Administrators role in Milestone may activate or change the licence.";

/// The licence file of a request, in base64: at most 1 MiB of file.
const FILE_AT_MOST: usize = 1_400_000;
/// How long a licence task is followed; activation online asks Milestone's own servers.
const TASK_WITHIN: Duration = Duration::from_secs(120);
/// The setting with the user name of My Milestone of the last online activation that worked here, and when: Milestone
/// does not say which login automatic activation uses (6.9), so an administrator sees the one given here. Never the
/// password; never in the log, Activity or the server report (owner's decision, 2026-12-18).
pub(crate) const LOGIN_KEPT: &str = "licenceLogin";

/// The user name kept in `LOGIN_KEPT`, if any.
pub(crate) fn login_kept(store: &crate::store::Store) -> Option<Value> {
    store.setting(LOGIN_KEPT).and_then(|s| serde_json::from_str::<Value>(&s).ok()).filter(|v| v["user"].as_str().is_some_and(|u| !u.is_empty()))
}

/// What an administrator asks to be done with the licence, checked.
enum Act {
    Online { user: String, password: String, automatic: bool },
    StopAutomatic,
    Request,
    /// `activated`: the file Milestone activated elsewhere (UpdateLicense); else another licence (ChangeLicense).
    File { content: String, activated: bool },
}

impl Act {
    fn checked(what: &str, body: &Value) -> Result<Act, ApiError> {
        let text = |key: &str| body[key].as_str().map(str::trim).unwrap_or("");
        Ok(match what {
            "activate" => {
                let (user, password) = (text("userName"), body["password"].as_str().unwrap_or(""));
                if user.is_empty() || password.is_empty() {
                    return Err(bad("Give the user name and password of My Milestone."));
                }
                if user.chars().count() > 256 || password.chars().count() > 256 || user.chars().any(char::is_control) {
                    return Err(bad("This user name or password is too long."));
                }
                Act::Online { user: user.to_string(), password: password.to_string(), automatic: body["automatic"].as_bool().unwrap_or(false) }
            }
            "stop-automatic" => Act::StopAutomatic,
            "request" => Act::Request,
            "activated" | "change" => {
                let content: String = text("license").chars().filter(|c| !c.is_ascii_whitespace()).collect();
                if content.is_empty() {
                    return Err(bad("Choose a licence file."));
                }
                if content.len() > FILE_AT_MOST {
                    return Err(bad("This file is too large for a licence file."));
                }
                if !is_base64(&content) {
                    return Err(bad("The file did not arrive whole. Choose it again."));
                }
                Act::File { content, activated: what == "activated" }
            }
            _ => return Err(fail(StatusCode::NOT_FOUND, "There is no such thing to do with the licence.")),
        })
    }

    fn task(&self) -> &'static str {
        match self {
            Act::Online { .. } => "ActivateLicense",
            Act::StopAutomatic => "StopAutomaticLicenseActivation",
            Act::Request => "RequestLicense",
            Act::File { activated: true, .. } => "UpdateLicense",
            Act::File { activated: false, .. } => "ChangeLicense",
        }
    }

    fn body(&self) -> Value {
        match self {
            Act::Online { user, password, automatic } => json!({ "activationAutomatic": automatic, "userName": user, "password": password }),
            Act::File { content, .. } => json!({ "license": content }),
            Act::StopAutomatic | Act::Request => json!({}),
        }
    }

    /// What the task does, for a sentence of how it failed.
    fn doing(&self) -> &'static str {
        match self {
            Act::Online { .. } => "Activating the licence online",
            Act::StopAutomatic => "Stopping automatic activation",
            Act::Request => "Making the request file",
            Act::File { activated: true, .. } => "Taking the activated licence file",
            Act::File { activated: false, .. } => "Changing the licence file",
        }
    }

    /// The entry of Activity: action and detail.
    fn words(&self) -> (&'static str, String) {
        match self {
            Act::Online { automatic, .. } => ("Licence activated online", format!("automatic activation: {}", if *automatic { "on" } else { "off" })),
            Act::StopAutomatic => ("Automatic licence activation stopped", String::new()),
            Act::Request => ("Licence request file made", String::new()),
            Act::File { content, activated: true } => ("Activated licence file taken", format!("{} bytes", size(content))),
            Act::File { content, activated: false } => ("Licence file changed", format!("{} bytes", size(content))),
        }
    }
}

/// How large the file is that `content` (checked base64) holds.
fn size(content: &str) -> usize {
    (content.len() / 4 * 3).saturating_sub(content.bytes().rev().take_while(|&b| b == b'=').count())
}

/// Whether `text` (without white space) is base64 as a file is written: whole groups of four, at most two `=`
/// and only at the end, and something before them.
fn is_base64(text: &str) -> bool {
    let body = text.trim_end_matches('=');
    !body.is_empty() && text.len() - body.len() <= 2 && text.len().is_multiple_of(4) && body.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'+' || b == b'/')
}

/// The request file in what a task answered: the longest text that is base64 of some length. [U] where
/// Milestone puts it is not documented; the names of what came are written to the log when none is found.
fn request_file(ended: &Value) -> Option<String> {
    fn walk<'a>(v: &'a Value, out: &mut Vec<&'a str>) {
        match v {
            Value::String(s) if s.len() >= 64 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"+/=\r\n".contains(&b)) => out.push(s),
            Value::Object(o) => o.values().for_each(|v| walk(v, out)),
            Value::Array(a) => a.iter().for_each(|v| walk(v, out)),
            _ => {}
        }
    }
    let mut found = vec![];
    walk(ended, &mut found);
    found.into_iter().max_by_key(|s| s.len()).map(|s| s.chars().filter(|c| !c.is_ascii_whitespace()).collect::<String>()).filter(|s| is_base64(s))
}

/// `POST /api/licenses/{what}`: `activate` (`{userName, password, automatic}`), `stop-automatic`, `request`,
/// `activated` and `change` (`{license}`: the file in base64). Administrators only, with their own login; each
/// task is sent once and followed to its end, then the licence is read again and the page answered (a request
/// also with `file`). One Activity entry per outcome; the login of My Milestone is in none of it.
pub async fn act(State(app): State<App>, Extension(me): Extension<Me>, axum::extract::Path(what): axum::extract::Path<String>, Json(body): Json<Value>) -> R {
    if !me.admin {
        return Err(fail(StatusCode::FORBIDDEN, ADMINS_ONLY));
    }
    let act = Act::checked(&what, &body)?;
    not_too_often(&me.user, "licence changes", 6)?;
    let (action, detail) = act.words();
    let done: Result<Value, ApiError> = async {
        let (id, _) = licence_id(&me.client).await?;
        let started = me.client.call_once(Method::POST, &format!("licenseInformations/{id}?task={}", act.task()), act.body()).await?;
        super::devadmin::follow(&app.store, &me.client, app.conn.client().as_deref(), &started, TASK_WITHIN, act.doing(), (&me.user, "licence")).await
    }
    .await;
    // Milestone may repeat the login in why it refused: the user name of My Milestone is not said either.
    let done = done.map_err(|mut e| {
        if let (Act::Online { user, .. }, Some(why)) = (&act, e.1["error"].as_str()) {
            e.1["error"] = json!(super::devadmin::without_word(why, user));
        }
        e
    });
    // Whatever came of it, the licence may be another now.
    *KEPT.lock().unwrap_or_else(|e| e.into_inner()) = None;
    app.conn.invalidate();
    let file = match (&act, &done) {
        (Act::Request, Ok(ended)) => match request_file(ended) {
            Some(file) => Some(file),
            None => {
                let keys: Vec<&str> = ended.as_object().map(|o| o.keys().map(String::as_str).collect()).unwrap_or_default();
                crate::warn!("the licence request answered no file keys={}", keys.join(","));
                const NO_FILE: &str = "Milestone made the request but handed out no file. Make it in Management Client.";
                note(&app, &me.user, action, &detail, &Err::<(), _>(NO_FILE.to_string()));
                return Err(fail(StatusCode::BAD_GATEWAY, NO_FILE));
            }
        },
        _ => None,
    };
    note(&app, &me.user, action, &detail, &done);
    done?;
    if let Act::Online { user, .. } = &act {
        let kept = json!({ "user": user, "time": chrono::Utc::now().timestamp_millis() }).to_string();
        if let Err(said) = app.store.try_set_setting(LOGIN_KEPT, &kept) {
            crate::error!("the user name of the licence activation was not kept {}", crate::log::kv("said", &said));
        }
    }
    let [info, products, overview, details] = read(&me.client, true).await?;
    let mut answer = page(&info, &products, &overview, &details, true);
    answer["activatedAs"] = login_kept(&app.store).unwrap_or(Value::Null);
    if let Some(file) = file {
        answer["file"] = json!(file);
    }
    Ok(Json(answer))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SLC: &str = "M01-C01-262-01-ABCDEF";

    fn answers(overview: &str, activated: &str, changes: &str, grace: u64, expired: &str, without: &str, first: &str) -> (Value, Value, Value, Value) {
        let info = json!({ "array": [{ "displayName": "XProtect Corporate 2026 R2", "slc": SLC, "sku": "XPCO", "careLevel": "Basic", "careId": "", "activationAutomatic": true,
            "licenseFeature": [{ "displayName": "Secret feature" }], "relations": { "self": { "type": "licenseInformations", "id": "6f6fff6f-6666-ff66-66ff-6ffff6ff6f66" } } }] });
        let products = json!({ "array": [
            { "displayName": "XProtect Corporate 2026 R2", "productDisplayName": "XProtect Corporate 2026 R2", "slc": SLC, "expirationDate": "2027-12-09T03:16:26.0000000Z", "carePlus": "N/A", "carePremium": "N/A" },
            { "productDisplayName": "Milestone XProtect Smart Wall", "slc": "M01-P03-100-01-12340E", "expirationDate": "Unrestricted", "carePlus": "Unrestricted", "carePremium": "", "puAc": "2026-12-09" }] });
        let all = json!({ "array": [{ "licenseType": "Device License", "pluginId": NO_PLUGIN, "activated": overview }, { "licenseType": "XPAC", "activated": "0 out of N/A" }] });
        let here = json!({ "array": [
            { "licenseType": "Device License", "pluginId": NO_PLUGIN, "activated": activated, "changesWithoutActivation": changes, "inGrace": grace, "graceExpired": expired, "notLicensed": without, "firstGraceExpirationDate": first, "note": "" },
            { "licenseType": "XPAC", "activated": "0", "changesWithoutActivation": "N/A", "inGrace": 0, "graceExpired": "0", "notLicensed": "0", "firstGraceExpirationDate": "", "note": "" }] });
        (info, products, all, here)
    }

    #[test]
    fn a_licence_code_is_whole_only_for_an_administrator() {
        assert_eq!(masked(SLC), "••••CDEF");
        assert_eq!((masked(""), masked("  "), masked("ABCD"), masked("ABCDEFGH"), masked("ABCDEFGHI")), (String::new(), String::new(), "••••".into(), "••••".into(), "••••FGHI".into()));
        let (info, products, all, here) = answers("15 out of 25", "15", "0 out of 10", 0, "0", "0", "Unrestricted");
        let full = page(&info, &products, &all, &here, true);
        assert_eq!((full["product"]["slc"].as_str(), full["products"][0]["slc"].as_str(), full["slcMasked"].as_bool()), (Some(SLC), Some(SLC), Some(false)));
        // Everyone else: no code in full anywhere in the answer, and not the start of one either.
        let other = page(&info, &products, &all, &here, false);
        let sent = other.to_string();
        assert!(!sent.contains(SLC) && !sent.contains("M01-") && !sent.contains("12340E"), "{sent}");
        assert_eq!((other["product"]["slc"].as_str(), other["products"][1]["slc"].as_str(), other["slcMasked"].as_bool()), (Some("••••CDEF"), Some("••••340E"), Some(true)));
        // Only what the page shows is taken over, for anyone.
        assert!(!full.to_string().contains("Secret feature") && !full.to_string().contains("puAc"));
        assert_eq!(full["products"][1], json!({ "product": "Milestone XProtect Smart Wall", "slc": "M01-P03-100-01-12340E", "expiration": "Unrestricted", "carePlus": "Unrestricted", "carePremium": "" }));
        // The figures for the Overview never carry a code at all.
        assert!(!Devices::read(&all, &here).unwrap().view().to_string().to_lowercase().contains("slc"));
    }

    #[test]
    fn the_page_shows_what_the_management_client_shows_and_names_it_alike() {
        let info = json!({ "array": [{ "displayName": "XProtect Corporate 2026 R2 Test", "sku": "XPCO" }] });
        let products = json!({ "array": [
            { "productDisplayName": "XProtect Corporate 2026 R2 Test", "slc": "a" },
            { "productDisplayName": "XPIM", "slc": "b" },
            { "productDisplayName": "Something of a partner", "slc": "c" }] });
        let overview = json!({ "array": [
            { "licenseType": "Device License", "pluginId": NO_PLUGIN, "activated": "15 out of 25" },
            { "licenseType": "XPAC", "activated": "0 out of N/A" },
            { "licenseType": "XPIM", "activated": "0 out of 1" },
            { "licenseType": "XPT", "activated": "2 out of 5" }] });
        let details = json!({ "array": [
            { "licenseType": "Device License", "pluginId": NO_PLUGIN, "activated": "15", "inGrace": 0, "graceExpired": "0", "notLicensed": "0" },
            { "licenseType": "XPAC", "activated": "0", "inGrace": 0, "graceExpired": "0", "notLicensed": "3" },
            { "licenseType": "XPIM", "activated": "0", "inGrace": 0, "graceExpired": "0", "notLicensed": "0" }] });
        let page = page(&info, &products, &overview, &details, true);
        let names = |list: &Value, key: &str| list.as_array().unwrap().iter().map(|r| r[key].as_str().unwrap().to_string()).collect::<Vec<_>>();
        assert_eq!(names(&page["products"], "product"), ["XProtect Corporate 2026 R2 Test", "XProtect Incident Manager 2026 R2", "Something of a partner"]);
        // Unused add-ons are left out; one in use and one that wants attention stay, by their names.
        assert_eq!(names(&page["overview"], "type"), ["Device Licenses", "XProtect Transact"]);
        assert_eq!(names(&page["details"], "type"), ["Device Licenses", "XProtect Access"]);
        assert_eq!((release("XProtect Expert 2025 R3"), release("Milestone XProtect Smart Wall")), (Some("2025 R3".into()), None));
    }

    #[test]
    fn counts_are_read_out_of_milestones_text() {
        assert_eq!(out_of("16 out of 25"), (Some(16), Some(25)));
        assert_eq!(out_of("0 out of N/A"), (Some(0), None));
        assert_eq!(out_of("10 out of 10"), (Some(10), Some(10)));
        assert_eq!((out_of("15"), out_of("N/A"), out_of(""), out_of(" 7  out of  9 ")), ((Some(15), None), (None, None), (None, None), (Some(7), Some(9))));
        assert_eq!((count(&json!(3)), count(&json!("4")), count(&json!("")), count(&Value::Null), count(&json!("N/A"))), (3, 4, 0, 0, 0));
        assert_eq!((day("2027-12-09T03:16:26.0000000Z"), day("Unrestricted"), day(""), day("N/A"), day("2027-12-09")), (Some("2027-12-09"), None, None, None, Some("2027-12-09")));
    }

    #[test]
    fn free_is_the_total_less_what_is_activated_or_waits_and_never_below_nothing() {
        let of = |overview: &str, activated: &str, changes: &str, grace: u64, expired: &str, without: &str| {
            let (_, _, all, here) = answers(overview, activated, changes, grace, expired, without, "2027-01-15T00:00:00.0000000Z");
            Devices::read(&all, &here).unwrap()
        };
        let d = of("15 out of 25", "15", "0 out of 10", 0, "0", "0");
        assert_eq!((d.used(), d.free(), d.state(), d.changes), (15, Some(10), "ok", Some((0, 10))));
        assert_eq!(d.before_adding().as_deref(), Some("10 of 25 device licences free, as Milestone counts them."));
        assert_eq!(d.line(), "15 activated · 0 of 10 changes without activation used");
        // Devices in a grace period and past it hold a licence too.
        let d = of("16 out of 25", "16", "3 out of 10", 3, "2", "0");
        assert_eq!((d.used(), d.free(), d.state()), (21, Some(4), "bad"));
        // Milestone's figures do not always add up: more in use than there are is none free, not less.
        let d = of("25 out of 25", "25", "10 out of 10", 4, "0", "3");
        assert_eq!((d.free(), d.state()), (Some(0), "bad"));
        assert_eq!(d.before_adding().as_deref(), Some("No device licence free (25 licences; 3 devices already without one). The hardware can be added, but its devices will not run until a licence is free."));
        // None free and nobody without one yet.
        let d = of("25 out of 25", "25", "0 out of 10", 0, "0", "0");
        assert_eq!((d.state(), d.before_adding().as_deref()), ("warn", Some("No device licence free (25 licences). The hardware can be added, but its devices will not run until a licence is free.")));
        // Free ones, but a device is without a licence already: said as none free.
        let d = of("5 out of 25", "5", "0 out of 10", 0, "0", "1");
        assert!(d.before_adding().unwrap().starts_with("No device licence free (25 licences; 1 device already without one)."));
        // The changes without activation are used up.
        let d = of("15 out of 25", "15", "10 out of 10", 0, "0", "0");
        assert_eq!(d.before_adding().as_deref(), Some("10 of 25 device licences free, as Milestone counts them. New devices run in a grace period until the licence is activated."));
        // No total ("N/A"): nothing is said, and nothing is free or not free.
        let d = of("15 out of N/A", "15", "N/A", 0, "0", "0");
        assert_eq!((d.total, d.free(), d.before_adding(), d.changes, d.state()), (None, None, None, None, "ok"));
        assert_eq!(d.view()["total"], Value::Null);
        // Neither answer names device licences: unknown.
        assert_eq!(Devices::read(&json!({ "array": [{ "licenseType": "XPAC", "activated": "0 out of N/A" }] }), &json!({})), None);
        // The details may be missing: the overview alone gives activated and total.
        let only = Devices::read(&json!({ "array": [{ "licenseType": "Device License", "activated": "7 out of 8" }] }), &Value::Null).unwrap();
        assert_eq!((only.activated, only.free()), (7, Some(1)));
    }

    #[test]
    fn the_red_warnings_of_management_client() {
        let (_, _, _, calm) = answers("15 out of 25", "15", "0 out of 10", 0, "0", "0", "Unrestricted");
        assert!(warnings(&calm).is_empty());
        let (info, products, all, here) = answers("25 out of 25", "25", "10 out of 10", 2, "1", "3", "2027-01-15T00:00:00.0000000Z");
        assert_eq!(warnings(&here), vec![
            ("bad", "Device License: the grace period of 1 has expired. Activate your licenses.".to_string()),
            ("bad", "Device License: 3 without a licence. There are not enough licences.".to_string()),
            ("warn", "Device License: 2 in a grace period. The first grace period expires on 2027-01-15. Activate your licenses.".to_string())]);
        let shown = page(&info, &products, &all, &here, false);
        assert_eq!((shown["warnings"].as_array().map(Vec::len), shown["warnings"][0]["level"].as_str(), shown["devices"]["state"].as_str()), (Some(3), Some("bad"), Some("bad")));
        assert_eq!(shown["details"][0], json!({ "type": "Device Licenses", "activated": "25", "changesWithoutActivation": "10 out of 10", "inGrace": 2, "graceExpired": 1, "notLicensed": 3, "firstGraceExpiration": "2027-01-15T00:00:00.0000000Z", "note": "" }));
        // An add-on nobody uses is listed by the API and left out, as the Management Client leaves it out.
        assert_eq!((shown["overview"].as_array().unwrap().len(), shown["details"].as_array().unwrap().len()), (1, 1));
        // A grace period without a date is said without one.
        let (_, _, _, here) = answers("15 out of 25", "15", "1 out of 10", 1, "0", "0", "");
        assert_eq!(warnings(&here)[0].1, "Device License: 1 in a grace period. Activate your licenses.");
        // An add-on is named as the rows name it, not by its short code; so is a device row without a type.
        let here = json!({ "array": [{ "licenseType": "XPIM", "notLicensed": "1" }, { "licenseType": null, "pluginId": NO_PLUGIN, "notLicensed": "2" }] });
        assert_eq!(warnings(&here).iter().map(|w| w.1.split(':').next().unwrap()).collect::<Vec<_>>(), ["XProtect Incident Manager", "Device License"]);
    }

    #[tokio::test]
    async fn the_parts_are_read_with_the_login_that_asks_and_a_refusal_stays_one() {
        use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
        let asked = std::sync::Arc::new(AtomicUsize::new(0));
        let n = asked.clone();
        let base = crate::recorders::tests::stand_in(move |head, _| {
            let line = head.lines().next().unwrap_or("").to_string();
            if line.contains("/API/IDP/connect/token") {
                return (200, "{\"access_token\":\"t\",\"expires_in\":3600}".into());
            }
            n.fetch_add(1, SeqCst);
            let (info, products, all, here) = answers("15 out of 25", "15", "0 out of 10", 0, "0", "0", "Unrestricted");
            match line.split(' ').nth(1).unwrap_or("").trim_start_matches("/api/rest/v1/") {
                "licenseInformations" => (200, info.to_string()),
                "licenseInformations/6f6fff6f-6666-ff66-66ff-6ffff6ff6f66/licenseInstalledProducts" => (200, products.to_string()),
                "licenseInformations/6f6fff6f-6666-ff66-66ff-6ffff6ff6f66/licenseOverviewAll" => (200, all.to_string()),
                "licenseInformations/6f6fff6f-6666-ff66-66ff-6ffff6ff6f66/licenseDetails" => (200, here.to_string()),
                _ => (404, String::new()),
            }
        });
        let client = Milestone::new(&crate::models::ConnectionSettings { server_url: base, username: "service".into(), password: Some("x".into()), ..Default::default() }).unwrap();
        // The page: four requests, the first time and every time after.
        let [info, products, all, here] = read(&client, true).await.unwrap();
        assert_eq!(asked.swap(0, SeqCst), 4);
        assert!(!page(&info, &products, &all, &here, false).to_string().contains(SLC) && page(&info, &products, &all, &here, true)["product"]["slc"] == SLC);
        read(&client, true).await.unwrap();
        assert_eq!(asked.swap(0, SeqCst), 4);
        // The figures alone: two requests, and neither answer that holds a code.
        let [info, products, all, here] = read(&client, false).await.unwrap();
        assert_eq!((asked.swap(0, SeqCst), info, products), (2, Value::Null, Value::Null));
        assert_eq!(Devices::read(&all, &here).unwrap().free(), Some(10));
        // Milestone refuses who may not read licences: the status says so.
        let base = crate::recorders::tests::stand_in(|head, _| if head.contains("/API/IDP/connect/token") { (200, "{\"access_token\":\"t\",\"expires_in\":3600}".into()) } else { (403, "{}".into()) });
        let client = Milestone::new(&crate::models::ConnectionSettings { server_url: base, username: "sub".into(), password: Some("x".into()), ..Default::default() }).unwrap();
        assert_eq!(read(&client, true).await.unwrap_err().status, Some(403));
    }
}

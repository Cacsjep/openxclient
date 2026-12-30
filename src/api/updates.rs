//! Whether there is a newer release (administrators only): asked of the project's own releases on GitHub once a day, unless that
//! is switched off, and when an administrator presses "Check now". The question carries nothing of this installation, not even
//! its version. Nothing is downloaded or installed: the page shows what is new and links to the installer.

use std::sync::LazyLock;
use std::time::Duration;

use axum::extract::State;
use axum::{Extension, Json};
use chrono::{DateTime, Local};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::{kept, not_too_often, note, App, AppState, Me, Who, R};
use crate::store::Store;

const LATEST: &str = "https://api.github.com/repos/Cacsjep/openxclient/releases/latest";
const RELEASES: &str = "https://github.com/Cacsjep/openxclient/releases";
/// Whether the daily check is off; nothing stored is on.
const OFF: &str = "updates.off";
const FOUND: &str = "updates.found";
const EVERY_HOURS: i64 = 24;
const ANSWER_WITHIN: Duration = Duration::from_secs(20);
const ANSWER_AT_MOST: usize = 1024 * 1024;
const NOTES_AT_MOST: usize = 20_000;

/// The last check: when, and what came of it. A check that failed keeps the release that was known.
#[derive(Serialize, Deserialize, Default, Clone, PartialEq, Debug)]
#[serde(default)]
struct Found {
    time: String,
    error: String,
    version: String,
    notes: String,
}

static CLIENT: LazyLock<reqwest::Client> =
    LazyLock::new(|| reqwest::Client::builder().user_agent("OpenXClient").redirect(reqwest::redirect::Policy::none()).timeout(ANSWER_WITHIN).build().expect("a client of these settings can be made"));

type Version = (u32, u32, u32);

/// `1.2.3` or `v1.2.3` and nothing else: a pre-release (`1.2.3-rc1`) is none of ours to offer.
pub(crate) fn version_of(text: &str) -> Option<Version> {
    let mut parts = text.strip_prefix('v').unwrap_or(text).split('.').map(|p| p.parse::<u32>().ok().filter(|n| n.to_string() == p));
    let version = (parts.next()??, parts.next()??, parts.next()??);
    parts.next().is_none().then_some(version)
}

fn found(store: &Store) -> Found {
    store.setting(FOUND).and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default()
}

/// What GitHub answered, as version and notes. Its addresses are not taken: ours are made from the version.
fn release_of(answer: &Value) -> Result<(String, String), String> {
    const ODD: &str = "The answer of GitHub is not a release.";
    if answer["draft"] == true || answer["prerelease"] == true {
        return Err(ODD.into());
    }
    let (a, b, c) = answer["tag_name"].as_str().and_then(version_of).ok_or(ODD)?;
    let notes = answer["body"].as_str().unwrap_or("").chars().filter(|c| *c == '\n' || !c.is_control()).take(NOTES_AT_MOST).collect();
    Ok((format!("{a}.{b}.{c}"), notes))
}

async fn read(address: &str) -> Result<(String, String), String> {
    const NO_ANSWER: &str = "GitHub does not answer. The service may have no way to the internet.";
    let mut answer = CLIENT.get(address).header("Accept", "application/vnd.github+json").send().await.map_err(|e| {
        crate::info!("the check for a new release got no answer {}", crate::log::kv("said", &e.to_string()));
        NO_ANSWER.to_string()
    })?;
    if !answer.status().is_success() {
        return Err(format!("GitHub answered with {}.", answer.status().as_u16()));
    }
    let mut body = vec![];
    while let Some(part) = answer.chunk().await.map_err(|_| NO_ANSWER.to_string())? {
        if body.len() + part.len() > ANSWER_AT_MOST {
            return Err("The answer of GitHub is too large.".into());
        }
        body.extend_from_slice(&part);
    }
    release_of(&serde_json::from_slice(&body).unwrap_or_default())
}

async fn check(store: &Store, address: &str) -> Result<(), String> {
    let mut now = found(store);
    now.time = Local::now().to_rfc3339();
    now.error = String::new();
    match read(address).await {
        Ok((version, notes)) => (now.version, now.notes) = (version, notes),
        Err(why) => now.error = why,
    }
    crate::info!("checked for a new release {} {}", crate::log::kv("latest", &now.version), crate::log::kv("said", &now.error));
    store.try_set_setting(FOUND, &serde_json::to_string(&now).map_err(|e| e.to_string())?)
}

/// Whether the daily check is to be made now: the last one a day ago, or at a time that has not come yet (a clock put back).
fn due(store: &Store, now: DateTime<Local>) -> bool {
    let last = DateTime::parse_from_rfc3339(&found(store).time).ok();
    store.setting(OFF).is_none() && last.is_none_or(|t| !(0..EVERY_HOURS).contains(&(now.signed_duration_since(t).num_hours())) || t > now)
}

/// The daily check, for as long as the service runs.
pub async fn run(app: App) {
    tokio::time::sleep(Duration::from_secs(60)).await;
    loop {
        if due(&app.store, Local::now()) {
            let _ = check(&app.store, LATEST).await; // a failure to write is an ERROR line of the store
        }
        tokio::time::sleep(Duration::from_secs(3600)).await;
    }
}

fn shown(app: &AppState, ours: &str) -> Value {
    let f = found(&app.store);
    let newer = version_of(&f.version) > version_of(ours);
    json!({
        "current": ours, "daily": app.store.setting(OFF).is_none(), "time": f.time, "error": Some(&f.error).filter(|e| !e.is_empty()),
        "release": newer.then(|| json!({ "version": f.version, "notes": f.notes, "installer": format!("{RELEASES}/download/v{0}/OpenXClient-{0}-win-x64.msi", f.version) })),
    })
}

const OURS: &str = env!("CARGO_PKG_VERSION");

/// `GET /api/settings/updates`: what is known, without a call.
pub async fn get(State(app): State<App>) -> Json<Value> {
    Json(shown(&app, OURS))
}

#[derive(Deserialize)]
pub struct Asked {
    daily: bool,
}

/// `PUT /api/settings/updates`: the daily check on or off, for all administrators.
pub async fn put(State(app): State<App>, Extension(Who(who)): Extension<Who>, Json(asked): Json<Asked>) -> R {
    if asked.daily != app.store.setting(OFF).is_none() {
        let written = kept(if asked.daily { app.store.try_forget_setting(OFF) } else { app.store.try_set_setting(OFF, "true") });
        note(&app, &who, "Settings", &format!("Daily check for a new version: {}", if asked.daily { "on" } else { "off" }), &written);
        written?;
    }
    Ok(Json(shown(&app, OURS)))
}

/// `POST /api/settings/updates/check`: asks now, also while the daily check is off.
pub async fn check_now(State(app): State<App>, Extension(me): Extension<Me>) -> R {
    not_too_often(&me.user, "checks for a new version", 6)?;
    kept(check(&app.store, LATEST).await)?;
    Ok(Json(shown(&app, OURS)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::tests::{ask, served, sign_in};
    use crate::recorders::tests::stand_in;

    #[test]
    fn only_a_whole_version_is_one_and_a_later_one_is_newer() {
        assert_eq!((version_of("v0.7.0"), version_of("12.0.3")), (Some((0, 7, 0)), Some((12, 0, 3))));
        for odd in ["", "v", "0.7", "0.7.0.1", "0.7.0-rc1", "0.07.0", "0.7.x", "+1.0.0", "vv1.0.0", "1.0.99999999999"] {
            assert_eq!(version_of(odd), None, "{odd}");
        }
        assert!(version_of("0.10.0") > version_of("0.9.9") && version_of("") < version_of("0.0.1"));
    }

    #[tokio::test]
    async fn a_newer_release_is_kept_and_told_with_an_address_of_ours_and_a_failure_keeps_it() {
        let (app, _) = served("updates", None, true).await;
        let release = |tag: &str| json!({ "tag_name": tag, "body": "### Added\r\n- **A <b>**: x\u{7}", "prerelease": tag.ends_with('9'), "html_url": "https://evil.example/", "assets": [{ "browser_download_url": "https://evil.example/x.msi" }] }).to_string();
        let give = |tag: &'static str| { let body = release(tag); stand_in(move |head, _| { assert!(!head.contains(OURS), "our version is not told: {head}"); (200, body.clone()) }) };
        assert!(due(&app.store, Local::now()));
        check(&app.store, &give("v7.1.0")).await.unwrap();
        assert!(!due(&app.store, Local::now()) && due(&app.store, Local::now() + chrono::Duration::hours(25)) && due(&app.store, Local::now() - chrono::Duration::hours(2)));
        let told = shown(&app, "7.0.9");
        assert_eq!(told["release"], json!({ "version": "7.1.0", "notes": "### Added\n- **A <b>**: x", "installer": "https://github.com/Cacsjep/openxclient/releases/download/v7.1.0/OpenXClient-7.1.0-win-x64.msi" }));
        assert!(!told.to_string().contains("evil"));
        // The same and an older one are no news.
        assert!(shown(&app, "7.1.0")["release"].is_null() && shown(&app, "8.0.0")["release"].is_null());
        // No release, a pre-release, an error and nobody there: said, and what was known stays.
        for (address, why) in [(give("v7.2.9"), "not a release"), (give("latest"), "not a release"), (stand_in(|_, _| (403, String::new())), "403"), ("http://127.0.0.1:9".to_string(), "does not answer")] {
            check(&app.store, &address).await.unwrap();
            let told = shown(&app, "7.0.9");
            assert!(told["error"].as_str().unwrap().contains(why) && told["release"]["version"] == "7.1.0", "{told}");
        }
    }

    #[tokio::test]
    async fn an_administrator_switches_the_daily_check_off_and_on() {
        let (app, at) = served("updates-route", None, true).await;
        sign_in(&app, "plain", "plain user", false, "http://127.0.0.1:9");
        let boss = [("Cookie", "oxc_session=tok"), ("Content-Type", "application/json")];
        for (method, path) in [("GET", "/api/settings/updates"), ("PUT", "/api/settings/updates"), ("POST", "/api/settings/updates/check")] {
            assert_eq!(ask(at, method, path, &[("Cookie", "oxc_session=plain"), ("Content-Type", "application/json")], "{\"daily\":false}").await.0, 403);
        }
        let told = ask(at, "GET", "/api/settings/updates", &boss, "").await;
        assert!(told.0 == 200 && told.1.contains("\"daily\":true"), "{told:?}");
        assert_eq!(ask(at, "PUT", "/api/settings/updates", &boss, "{\"daily\":false}").await.0, 200);
        assert!(!due(&app.store, Local::now()));
        assert_eq!(app.store.audit_page("", 0, 10).0[0].detail, "Daily check for a new version: off");
        assert_eq!(ask(at, "PUT", "/api/settings/updates", &boss, "{\"daily\":true}").await.0, 200);
        assert!(due(&app.store, Local::now()));
    }

    #[tokio::test]
    async fn an_installation_from_before_the_terms_asks_an_administrator_once() {
        use crate::api::terms;
        let (app, at) = served("terms", None, true).await;
        let boss = [("Cookie", "oxc_session=tok"), ("Content-Type", "application/json")];
        sign_in(&app, "plain", "plain user", false, "http://127.0.0.1:9");
        assert_eq!(ask(at, "POST", "/api/settings/terms", &[("Cookie", "oxc_session=plain"), ("Content-Type", "application/json")], "{\"version\":1}").await.0, 403);
        let get = || async move { serde_json::from_str::<Value>(&ask(at, "GET", "/api/settings/terms", &boss, "").await.1).unwrap()["terms"].clone() };
        let text = get().await;
        assert!(text["text"].as_str().unwrap().starts_with("Terms of use\n") && text["text"].as_str().unwrap().contains("MIT License"));
        assert_eq!(ask(at, "POST", "/api/settings/terms", &boss, "{\"version\":0}").await.0, 400);
        assert_eq!(ask(at, "POST", "/api/settings/terms", &boss, "{\"version\":99}").await.0, 409);
        assert!(terms::owed(&app));
        for _ in 0..2 {
            assert_eq!(ask(at, "POST", "/api/settings/terms", &boss, &json!({ "version": text["version"] }).to_string()).await.0, 200);
        }
        assert!(get().await.is_null());
        assert_eq!(app.store.audit_page("Terms of use", 0, 10).0.len(), 1, "once");
    }
}

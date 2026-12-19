//! The port of the page, for administrators (everything under /api/settings is theirs): which one it is, and
//! another one at once, without a restart (`crate::port`).

use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, Uri};
use axum::{Extension, Json};
use serde::Deserialize;
use serde_json::{json, Value};

use super::{bad, conflict, external, fail, host_port, kept, note, note_refused, opened_at, passed_on, App, AppState, Who, R};
use crate::port;

/// Whether the browser found this page at the port the service listens on. Behind something that passes
/// requests on it did not: the address of the page stays as it is then.
fn direct(app: &AppState, headers: &HeaderMap, uri: &Uri, listens: u16) -> bool {
    !passed_on(headers) && opened_at(headers, uri).and_then(host_port).is_some_and(|(_, port)| port.unwrap_or(if app.secure { 443 } else { 80 }) == listens)
}

/// `GET /api/settings/port`. `external`: people sign in through an identity provider, whose way back to the page
/// is registered at Milestone with its port.
pub async fn get(State(app): State<App>, headers: HeaderMap, uri: Uri) -> Json<Value> {
    let port = app.place.port.listen().port();
    Json(json!({ "port": port, "direct": direct(&app, &headers, &uri, port), "external": external::offered(&app).await }))
}

#[derive(Deserialize)]
pub struct Ask {
    port: i64,
}

/// `PUT /api/settings/port`: binds the new port first, keeps it only when that worked, and changes over.
pub async fn put(State(app): State<App>, Extension(Who(who)): Extension<Who>, headers: HeaderMap, uri: Uri, Json(ask): Json<Ask>) -> R {
    const WHAT: &str = "Port changed";
    let page = &app.place.port;
    let _one = page.changing.lock().await;
    let was = page.listen().port();
    let follow = direct(&app, &headers, &uri, was);
    // After a start without the stored port it is that one that changes, not the port served meanwhile.
    let before = page.missed().and_then(|_| port::set(&app.store)).unwrap_or(was);
    let detail = format!("{before} -> {}", ask.port);
    let new = port::checked(ask.port).map_err(bad).inspect_err(|e| note_refused(&app, &who, WHAT, &detail, e))?;
    if new == was && page.missed().is_none() {
        return Ok(Json(json!({ "port": was, "follow": false })));
    }
    let changed = async {
        // The port that is served already (the one of --listen, after the stored one could not be had) is only kept.
        let listener = if new == was { None } else { Some(page.bound(new).await.map_err(conflict)?) };
        let before = app.store.setting(port::KEY);
        kept(page.keep(&app.store, new))?;
        if let Some(listener) = listener {
            if let Err(said) = page.change_over(listener).await {
                let _ = match before { Some(text) => app.store.try_set_setting(port::KEY, &text), None => app.store.try_forget_setting(port::KEY) }; // a failure is an ERROR line of the store
                return Err(fail(StatusCode::SERVICE_UNAVAILABLE, said));
            }
        }
        page.settled();
        Ok(())
    }
    .await;
    note(&app, &who, WHAT, &detail, &changed);
    changed?;
    crate::info!("the page is served on another port from={was} to={new} {}", crate::log::kv("user", &who));
    Ok(Json(json!({ "port": new, "follow": follow && new != was })))
}

#[cfg(test)]
mod tests {
    use crate::api::tests::{ask, served, sign_in};
    use crate::port::{self, tests::free};
    use serde_json::{json, Value};

    const JSON: (&str, &str) = ("Content-Type", "application/json");
    const BOSS: (&str, &str) = ("Cookie", "oxc_session=tok");

    #[tokio::test]
    async fn an_administrator_moves_the_page_to_another_port_at_once() {
        let (app, at) = served("port-route", None, true).await;
        let (was, new) = (at.port(), free());
        let body = json!({ "port": new }).to_string();
        sign_in(&app, "plain", "plain user", false, "http://127.0.0.1:9");
        assert_eq!(ask(at, "PUT", "/api/settings/port", &[JSON, ("Cookie", "oxc_session=plain")], &body).await.0, 403);
        let (status, said) = ask(at, "GET", "/api/settings/port", &[BOSS], "").await;
        assert_eq!((status, serde_json::from_str::<Value>(&said).unwrap()), (200, json!({ "port": was, "direct": true, "external": false })));
        let (status, said) = ask(at, "PUT", "/api/settings/port", &[JSON, BOSS], &body).await;
        assert_eq!((status, serde_json::from_str::<Value>(&said).unwrap()), (200, json!({ "port": new, "follow": true })));
        // The session goes on there, what asks for the port is told the new one, and the next start has it.
        let there = std::net::SocketAddr::new(at.ip(), new);
        assert_eq!(ask(there, "GET", "/api/settings/log", &[BOSS], "").await.0, 404);
        assert_eq!((app.place.port.listen(), app.store.setting(port::KEY).unwrap()), (there, format!("{{\"port\":{new},\"instead\":{}}}", 0)));
        let entry = &app.store.audit_page("", 0, 10).0[0];
        assert_eq!((entry.action.as_str(), entry.detail.as_str(), entry.user.as_str(), entry.success), ("Port changed", format!("{was} -> {new}").as_str(), "tester", true));
        // The same once more changes nothing and is no entry.
        assert_eq!(ask(there, "PUT", "/api/settings/port", &[JSON, BOSS], &body).await.0, 200);
        assert_eq!(app.store.audit_page("", 0, 10).1, 1);
    }

    #[tokio::test]
    async fn a_port_that_cannot_be_had_is_refused_and_nothing_is_kept() {
        let (app, at) = served("port-refused", None, true).await;
        let other = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let taken = other.local_addr().unwrap().port();
        for (port, status, why) in [(taken as i64, 409, format!("Port {taken} is used by another program on the computer of the service.")), (0, 400, "The port is a number from 1 to 65535.".into()), (6000, 400, "Browsers do not open pages on port 6000. Choose another one.".into())] {
            assert_eq!(ask(at, "PUT", "/api/settings/port", &[JSON, BOSS], &json!({ "port": port }).to_string()).await, (status, why.clone()));
            let entry = &app.store.audit_page("", 0, 1).0[0];
            assert_eq!((entry.success, entry.detail.clone()), (false, format!("{} -> {port} ({})", at.port(), why.trim_end_matches('.'))));
        }
        assert_eq!((app.place.port.listen(), app.store.setting(port::KEY)), (at, None));
    }

    #[tokio::test]
    async fn the_page_does_not_follow_the_port_behind_a_proxy() {
        let (_app, at) = served("port-proxy", None, true).await;
        for proxied in [("Host", "openxclient.example"), ("X-Forwarded-For", "192.0.2.7")] {
            let (_, said) = ask(at, "GET", "/api/settings/port", &[BOSS, proxied], "").await;
            assert_eq!(serde_json::from_str::<Value>(&said).unwrap()["direct"], false, "{proxied:?}");
        }
        let (_, said) = ask(at, "PUT", "/api/settings/port", &[JSON, BOSS, ("Via", "1.1 proxy")], &json!({ "port": free() }).to_string()).await;
        assert_eq!(serde_json::from_str::<Value>(&said).unwrap()["follow"], false);
    }
}

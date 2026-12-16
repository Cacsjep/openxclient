//! The certificate of the page, for administrators (everything under /api/settings is theirs):
//! which one is in use, an own one in its place, and back to one the service makes itself.
//! An upload is checked before anything is replaced (`tls::check_pem`, `tls::check_pfx`), and the
//! listener takes the new certificate at once: connections that are open keep the old one until
//! they close, every new one gets the new one. The key is never answered, logged or audited.

use axum::extract::State;
use axum::http::{header, HeaderMap, StatusCode, Uri};
use axum::{Extension, Json};
use base64::Engine;
use serde::Deserialize;
use serde_json::{json, Value};

use super::{bad, fail, host_port, App, AppState, Who, R};
use crate::tls;

const NO_TLS: &str = "The service was started with --http: it serves without encryption and uses no certificate.";

/// The host the administrator reached the page by, as the browser named it.
fn host_of(headers: &HeaderMap, uri: &Uri) -> String {
    uri.authority().map(|a| a.as_str()).or_else(|| headers.get(header::HOST).and_then(|v| v.to_str().ok())).and_then(host_port).map(|(host, _)| host).unwrap_or_default()
}

/// What is said when a certificate is not valid for the host in use; nothing when it is.
pub(crate) fn not_covered(info: &tls::Info, host: &str) -> Option<String> {
    (!host.is_empty() && !tls::covers(&info.names, host)).then(|| format!("This certificate is not valid for “{host}”, the address you are using now. Browsers will warn at this address. It is valid for: {}.", if info.names.is_empty() { "no name at all".to_string() } else { info.names.join(", ") }))
}

fn view(app: &AppState, host: &str) -> Value {
    let Some(live) = &app.tls else { return json!({ "served": false, "note": NO_TLS }) };
    match tls::current(&live.data) {
        Ok((info, ours)) => json!({ "served": true, "certificate": info, "selfMade": ours, "host": host, "warning": not_covered(&info, host), "folder": live.data.join("tls").to_string_lossy(), "previousKeptUntil": tls::previous_kept_until(&live.data) }),
        Err(e) => json!({ "served": true, "error": e, "host": host }),
    }
}

/// `GET /api/settings/certificate`
pub async fn get(State(app): State<App>, headers: HeaderMap, uri: Uri) -> Json<Value> {
    Json(view(&app, &host_of(&headers, &uri)))
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct Upload {
    /// PEM: the certificate (its chain after it) and its key.
    certificate: String,
    key: String,
    /// Or one PFX/P12 file, base64, with its password.
    pfx: String,
    password: String,
    /// Only check and say what it is: nothing is replaced.
    check: bool,
}

/// `POST /api/settings/certificate`: checks an own certificate and, without `check`, puts it in
/// place: the files are written, the old ones kept as .bak, and the listener takes it at once.
pub async fn post(State(app): State<App>, Extension(Who(who)): Extension<Who>, headers: HeaderMap, uri: Uri, Json(mut up): Json<Upload>) -> R {
    let Some(live) = &app.tls else { return Err(fail(StatusCode::CONFLICT, NO_TLS)) };
    let now = chrono::Utc::now();
    let checked = if !up.pfx.is_empty() {
        if up.pfx.len() > tls::PFX_AT_MOST * 4 / 3 + 8 {
            return Err(bad("The file is too large for a certificate."));
        }
        let file = base64::engine::general_purpose::STANDARD.decode(up.pfx.trim()).map_err(|_| bad("The PFX file did not arrive whole. Choose it again."))?;
        tls::check_pfx(&file, &up.password, now)
    } else if up.certificate.trim().is_empty() || up.key.trim().is_empty() {
        return Err(bad("Choose the certificate and its key, or one PFX file."));
    } else {
        tls::check_pem(&up.certificate, &up.key, now)
    };
    // Nothing of the key or the password outlives the check.
    up.key.clear();
    up.pfx.clear();
    up.password.clear();
    let new = checked.map_err(bad)?;
    let host = host_of(&headers, &uri);
    let warning = not_covered(&new.info, &host);
    if up.check {
        return Ok(Json(json!({ "ok": true, "checked": true, "certificate": new.info, "warning": warning })));
    }
    let said = format!("{}, issued by {}, valid until {}, SHA-256 {}", new.info.subject, new.info.issuer, new.info.not_after.format("%Y-%m-%d"), new.info.fingerprint);
    let (cert, key) = match tls::install(&live.data, &new) {
        Ok(both) => both,
        Err(e) => {
            app.store.audit(&who, "Certificate replaced", &format!("{said}: {e}"), false);
            return Err(fail(StatusCode::INTERNAL_SERVER_ERROR, e));
        }
    };
    let taken = live.config.reload_from_pem(cert, key).await;
    app.store.audit(&who, "Certificate replaced", &format!("{said}{}", if taken.is_ok() { "" } else { " (written; the service must be restarted to use it)" }), true);
    crate::info!("certificate of the page replaced {} {}", crate::log::kv("user", &who), crate::log::kv("said", &said));
    let mut answer = view(&app, &host);
    answer["ok"] = json!(true);
    answer["applied"] = json!(taken.is_ok());
    if taken.is_err() {
        answer["note"] = json!(NOT_TAKEN);
    }
    Ok(Json(answer))
}

const NOT_TAKEN: &str = "The certificate was written, but the listener did not take it. Restart the OpenXClient service to use it.";

/// `POST /api/settings/certificate/self-signed`: back to a certificate the service makes itself.
pub async fn self_signed(State(app): State<App>, Extension(Who(who)): Extension<Who>, headers: HeaderMap, uri: Uri) -> R {
    let Some(live) = &app.tls else { return Err(fail(StatusCode::CONFLICT, NO_TLS)) };
    if tls::current(&live.data).is_ok_and(|(_, ours)| ours) {
        return Err(fail(StatusCode::CONFLICT, "The certificate in use is a self-signed one of the service already."));
    }
    let made = tls::self_signed_again(&live.data);
    let (cert, key) = match made {
        Ok(both) => both,
        Err(e) => {
            app.store.audit(&who, "Certificate replaced", &format!("Back to a self-signed one: {e}"), false);
            return Err(fail(StatusCode::INTERNAL_SERVER_ERROR, e));
        }
    };
    let taken = live.config.reload_from_pem(cert, key).await;
    let said = tls::current(&live.data).map(|(info, _)| format!("{}, valid until {}, SHA-256 {}", info.subject, info.not_after.format("%Y-%m-%d"), info.fingerprint)).unwrap_or_default();
    app.store.audit(&who, "Certificate replaced", &format!("Back to a self-signed one: {said}. The certificate before is kept as cert.pem.bak for 30 days"), true);
    crate::info!("certificate of the page is a self-signed one again {} {}", crate::log::kv("user", &who), crate::log::kv("said", &said));
    let mut answer = view(&app, &host_of(&headers, &uri));
    answer["ok"] = json!(true);
    answer["applied"] = json!(taken.is_ok());
    if taken.is_err() {
        answer["note"] = json!(NOT_TAKEN);
    }
    Ok(Json(answer))
}

/// For the timer (once an hour): a self-signed certificate in its last thirty days is made anew and the
/// listener takes it at once, so a service that is never restarted does not run out of it.
/// The .bak pair that is older than thirty days goes on the same occasion (`tls::renew_if_due`).
pub(crate) async fn renew_self_signed(app: &AppState) {
    let Some(live) = &app.tls else { return };
    match tls::renew_if_due(&live.data) {
        None => crate::log::recovered("tls", "renew", "renewing the certificate of the page"),
        Some(Ok((cert, key, said))) => {
            let taken = live.config.reload_from_pem(cert, key).await;
            app.store.audit("", "Certificate renewed", &format!("{said}{}", if taken.is_ok() { "" } else { " (written; the service must be restarted to use it)" }), true);
            crate::log::recovered("tls", "renew", "renewing the certificate of the page");
        }
        // Tried again with every round of the timer: said once, not every hour.
        Some(Err(e)) => crate::log::trouble("tls", "renew", &format!("the self-signed certificate of the page was not renewed {}", crate::log::kv("said", &e))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_certificate_for_other_names_is_a_warning_with_the_names() {
        let (cert, key, _) = crate::tls::tests::made(&["vms.example.com", "192.0.2.7"], -1, 30);
        let info = tls::check_pem(&cert, &key, chrono::Utc::now()).unwrap().info;
        assert_eq!(not_covered(&info, "vms.example.com"), None);
        assert_eq!(not_covered(&info, "192.0.2.7"), None);
        assert_eq!(not_covered(&info, ""), None);
        assert_eq!(not_covered(&info, "localhost").unwrap(), "This certificate is not valid for “localhost”, the address you are using now. Browsers will warn at this address. It is valid for: vms.example.com, 192.0.2.7.");
    }
}

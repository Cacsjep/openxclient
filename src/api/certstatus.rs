//! Certificate Status (`GET /api/status/certificates`, administrators only): until when the certificates of the servers and
//! services of Milestone are valid, and the page's own. Nothing is changed here, and devices are not in it. What is read
//! and how: `certificates.rs`.

use axum::extract::State;
use axum::{Extension, Json};
use serde_json::{json, Value};

use super::{not_too_often, App, Me, R};
use crate::tls::Info;

const CHECKS_A_MINUTE: u32 = 10;

fn row(names: &[String], address: Option<String>, encrypted: bool, read: Option<Result<Info, String>>) -> Value {
    let (certificate, error) = match read {
        Some(Ok(info)) => (Some(info), None),
        Some(Err(e)) => (None, Some(e)),
        None => (None, None),
    };
    json!({ "names": names, "address": address, "encrypted": encrypted, "certificate": certificate, "error": error })
}

/// `GET /api/status/certificates`: every address with the certificate it shows now. What could not be read of Milestone is
/// named in `unread`, `more` counts the addresses beyond the most that are asked.
pub async fn get(State(app): State<App>, Extension(me): Extension<Me>) -> R {
    not_too_often(&me.user, "certificate status", CHECKS_A_MINUTE)?;
    let read = crate::certificates::read(&me.client, &app.conn).await;
    let mut rows: Vec<Value> = read.shown.into_iter().map(|s| row(&s.names, Some(s.address), s.read.is_some(), s.read)).collect();
    // The page's own is read from its file: the service need not call itself.
    let own = app.tls.as_ref().map(|t| crate::tls::current(&t.data).map(|(info, _)| info));
    rows.push(row(&["OpenXClient".to_string()], None, own.is_some(), own));
    Ok(Json(json!({ "rows": rows, "unread": read.unread, "more": read.more })))
}

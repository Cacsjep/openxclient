//! XVideo-Wall (wall.rs): the socket of a page that follows the wall (`/api/wall`), open to every
//! signed-in user. It only receives what a rule of XRules shows that user, fitted to what the user
//! may see. What is shown, when and to whom is a rule's (`api/xrules.rs`).

use std::collections::HashSet;
use std::sync::Arc;

use axum::extract::State;
use axum::http::HeaderMap;
use axum::response::Response;
use axum::Extension;
use serde_json::{json, Value};

use super::{cookie, App, Me};
use crate::wall::Fired;

/// `GET /api/wall`: the WebSocket of a page that follows XVideo-Wall (wall.rs `upgrade`).
pub async fn socket(State(app): State<App>, Extension(me): Extension<Me>, headers: HeaderMap, ws: axum::extract::ws::WebSocketUpgrade) -> Response {
    let token = cookie(&headers);
    let (app_of, me_of) = (app.clone(), me.clone());
    let allowed: crate::live::Allowed = Arc::new(move || {
        let (app, me, token) = (app_of.clone(), me_of.clone(), token.clone());
        Box::pin(async move { me.still_signed_in(&app, token.as_deref()) })
    });
    let (app_of, me_of) = (app.clone(), me.clone());
    let shape: crate::wall::Shape = Arc::new(move |fired| {
        let (app, me) = (app_of.clone(), me_of.clone());
        Box::pin(async move { shaped(&app, &me, fired).await })
    });
    crate::wall::upgrade(app.wall.clone(), me.user.clone(), me.sid().to_string(), &headers, app.secure, allowed, shape, ws)
}

/// What one user's page is told of a firing: a camera the user may not see stays an empty cell
/// (its place kept), and an own view of an earlier version, which is gone, is not named.
async fn shaped(app: &App, me: &Me, f: Fired) -> Value {
    let e = f.shown;
    let seen: Option<HashSet<String>> = me.sees(app, false).await.map(|s| s.cameras.clone());
    let cameras: Vec<Value> = e.show.cameras.iter().map(|c| if seen.as_ref().is_none_or(|s| s.contains(c)) { json!(c) } else { Value::Null }).collect();
    let id = match e.show.kind.as_str() {
        "view" => String::new(),
        _ => e.show.id.clone(),
    };
    json!({ "type": "wall", "entry": e.id, "name": e.name, "why": f.why, "show": { "kind": e.show.kind, "id": id, "cameras": cameras, "cell": e.show.cell }, "for": e.for_s })
}

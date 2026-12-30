//! Certificate Status (`GET /api/status/certificates`, administrators only): until when the certificates of the servers and
//! services of Milestone are valid, and the page's own. Nothing is changed here, and devices are not in it.
//!
//! The addresses are the management server of the settings, what Milestone lists as registered services, recording and mobile
//! servers: never one from a request. Of each only the certificate it shows at the start of TLS is read; no request, no login.
//! It is taken whether it is trusted or not, because one that has expired is what is looked for. Nothing is kept.

use std::time::Duration;

use axum::extract::State;
use axum::http::Method;
use axum::{Extension, Json};
use futures::StreamExt;
use serde_json::{json, Value};

use super::{not_too_often, servers, App, Me, R};
use crate::tls::Info;

const WITHIN: Duration = Duration::from_secs(5);
const AT_ONCE: usize = 16;
const ADDRESSES_AT_MOST: usize = 200;
const CHECKS_A_MINUTE: u32 = 10;

/// One host and port, with everything that is served there.
#[derive(Debug, PartialEq)]
struct Place {
    names: Vec<String>,
    host: String,
    port: u16,
    tls: bool,
}

impl Place {
    fn address(&self) -> String {
        let usual = if self.tls { 443 } else { 80 };
        format!("{}://{}{}", if self.tls { "https" } else { "http" }, self.host, if self.port == usual { String::new() } else { format!(":{}", self.port) })
    }
}

/// The hosts and ports of (name, address), each once; what is no web address is left out.
fn places(named: Vec<(String, String)>) -> Vec<Place> {
    let mut all: Vec<Place> = vec![];
    for (name, address) in named {
        let Ok(url) = reqwest::Url::parse(address.trim()) else { continue };
        let tls = match url.scheme() {
            "https" => true,
            "http" => false,
            _ => continue,
        };
        let (Some(host), Some(port)) = (url.host_str(), url.port_or_known_default()) else { continue };
        match all.iter_mut().find(|p| p.host == host && p.port == port && p.tls == tls) {
            Some(same) if same.names.contains(&name) => {}
            Some(same) => same.names.push(name),
            None => all.push(Place { names: vec![name], host: host.to_string(), port, tls }),
        }
    }
    all
}

/// The registered services that are enabled, as (name, address). [M] 2026 R2: `name` may be no more than the name of the
/// computer (Open Network Bridge); `description` says what it is then.
fn registered(list: &Value) -> Vec<(String, String)> {
    let mut all = vec![];
    for service in servers::rows(list).iter().filter(|s| s["enabled"] != json!(false)) {
        let uris: Vec<&str> = service["uris"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        let (name, description) = (servers::text(service, "name"), servers::text(service, "description"));
        let of_a_computer = uris.iter().any(|u| reqwest::Url::parse(u).is_ok_and(|u| u.host_str().is_some_and(|h| h.eq_ignore_ascii_case(name.trim()))));
        let named = if (of_a_computer || name.trim().is_empty()) && !description.trim().is_empty() { description } else { name };
        all.extend(uris.iter().map(|u| (crate::models::cut(named.trim(), 100), u.to_string())));
    }
    all
}

/// The certificate shown at `host`, or why there is none.
async fn shown_at(host: &str, port: u16) -> Result<Info, String> {
    let asked = async {
        // A name in brackets is an IPv6 address: connect takes it without them.
        let tcp = tokio::net::TcpStream::connect((host.trim_start_matches('[').trim_end_matches(']'), port)).await.map_err(|e| ("Does not answer", e.to_string()))?;
        let stream = crate::events::encrypted(tcp, host, true).await.map_err(|e| ("Does not answer with a certificate", e))?;
        let certificate = stream.get_ref().peer_certificate().map_err(|e| ("Does not answer with a certificate", e.to_string()))?;
        let der = certificate.ok_or(("Does not answer with a certificate", String::new()))?.to_der().map_err(|e| ("The certificate cannot be read", e.to_string()))?;
        crate::tls::info(&der, 1).map_err(|e| ("The certificate cannot be read", e))
    };
    let (sentence, said) = match tokio::time::timeout(WITHIN, asked).await {
        Ok(Ok(info)) => return Ok(info),
        Ok(Err(why)) => why,
        Err(_) => ("Does not answer", format!("nothing within {} s", WITHIN.as_secs())),
    };
    crate::info!("no certificate could be read {} port={port} {}", crate::log::kv("host", host), crate::log::kv("said", &said));
    Err(sentence.to_string())
}

fn row(names: &[String], address: Option<String>, encrypted: bool, read: Option<Result<Info, String>>) -> Value {
    let (certificate, error) = match read {
        Some(Ok(info)) => (Some(info), None),
        Some(Err(e)) => (None, Some(e)),
        None => (None, None),
    };
    json!({ "names": names, "address": address, "encrypted": encrypted, "certificate": certificate, "error": error })
}

/// `GET /api/status/certificates`: every address with the certificate it shows now. What could not be read of Milestone is
/// named in `unread`, `more` counts the addresses beyond `ADDRESSES_AT_MOST`.
pub async fn get(State(app): State<App>, Extension(me): Extension<Me>) -> R {
    not_too_often(&me.user, "certificate status", CHECKS_A_MINUTE)?;
    // Their names are often no more than that of the computer: the kind goes in front.
    let (services, recorders, mobile) = tokio::join!(me.client.call(Method::GET, "registeredServices", None), app.conn.recorders(), servers::mobile_items(&me.client));
    let mut named: Vec<(String, String)> = app.conn.settings().map(|s| ("Management server".to_string(), s.server_url)).into_iter().collect();
    let mut unread = vec![];
    match services {
        Ok(list) => named.extend(registered(&list)),
        Err(_) => unread.push("registered services"),
    }
    match recorders {
        Ok(all) => named.extend(all.into_iter().filter(|r| r.enabled).map(|r| (format!("Recording server {}", r.name), r.uri))),
        Err(_) => unread.push("recording servers"),
    }
    match mobile {
        Ok(all) => named.extend(all.iter().map(|(item, address)| (format!("Mobile server {}", servers::text(item, "Name")), address.clone()))),
        Err(_) => unread.push("mobile servers"),
    }
    let mut all = places(named);
    let more = all.len().saturating_sub(ADDRESSES_AT_MOST);
    all.truncate(ADDRESSES_AT_MOST);
    let mut rows: Vec<Value> = futures::stream::iter(all)
        .map(|p| async move {
            let read = if p.tls { Some(shown_at(&p.host, p.port).await) } else { None };
            row(&p.names, Some(p.address()), p.tls, read)
        })
        .buffered(AT_ONCE)
        .collect()
        .await;
    // The page's own is read from its file: the service need not call itself.
    let own = app.tls.as_ref().map(|t| crate::tls::current(&t.data).map(|(info, _)| info));
    rows.push(row(&["OpenXClient".to_string()], None, own.is_some(), own));
    Ok(Json(json!({ "rows": rows, "unread": unread, "more": more })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_host_and_port_is_asked_once_and_a_service_is_named_by_what_it_is() {
        let list = json!({ "array": [
            { "name": "vms", "description": "Open Network Bridge Service", "enabled": true, "uris": ["http://vms:580/Communication"] },
            { "name": "API", "description": "API Gateway Service", "enabled": true, "uris": ["https://VMS/API/", "https://vms:443/API/"] },
            { "name": "Incident Manager service", "description": "", "enabled": true, "uris": ["https://vms/IncidentManager/"] },
            { "name": "Old", "description": "", "enabled": false, "uris": ["https://old/"] },
            { "name": "Odd", "description": "", "uris": ["net.tcp://vms:9000/", "nothing", 7] },
        ] });
        let mut named = vec![("Management server".to_string(), "https://vms".to_string())];
        named.extend(registered(&list));
        named.push(("Recorder".into(), "https://[2001:db8::7]:7563/".into()));
        let all: Vec<(String, String)> = places(named).iter().map(|p| (p.address(), p.names.join(", "))).collect();
        assert_eq!(all, [
            ("https://vms".to_string(), "Management server, API, Incident Manager service".to_string()),
            ("http://vms:580".into(), "Open Network Bridge Service".into()),
            ("https://[2001:db8::7]:7563".into(), "Recorder".into()),
        ]);
        assert!(registered(&Value::Null).is_empty());
    }

    #[tokio::test]
    async fn an_expired_certificate_nobody_trusts_is_read_and_a_closed_door_says_so() {
        let (cert, key, _) = crate::tls::tests::made(&["vms.example"], -30, -2);
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let port = listener.local_addr().unwrap().port();
        let config = axum_server::tls_rustls::RustlsConfig::from_pem(cert.into_bytes(), key.into_bytes()).await.unwrap();
        tokio::spawn(axum_server::from_tcp_rustls(listener, config).unwrap().serve(axum::Router::new().into_make_service()));
        let info = shown_at("127.0.0.1", port).await.unwrap();
        assert!(info.names == ["vms.example"] && info.not_after < chrono::Utc::now(), "{info:?}");
        let closed = { let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap(); l.local_addr().unwrap().port() };
        assert_eq!(shown_at("127.0.0.1", closed).await.unwrap_err(), "Does not answer");
    }
}

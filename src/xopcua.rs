//! OPC UA for XRules, on the library `async-opcua`: the address of a server and a node id with their
//! check, what a data point reads (`Node`), the values either way, the certificate check, and the
//! connections made by hand. The connection that is held open is in xengine/opcua.rs.
//! The library is not left to itself: without a limit of ours it waits for ever for a server's first
//! answer, so every wait here is under `tokio::time::timeout`, and it is told not to connect again on its own
//! (`disable_reconnects`: its retry limit alone leaves it one attempt).

use std::net::SocketAddr;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use opcua::client::{ClientBuilder, IdentityToken, Password, Session};
use opcua::crypto::{CertificateValidationContext, SecurityPolicy, X509};
use opcua::types::{
    AttributeId, BrowseDescription, BrowseDirection, DataValue, EndpointDescription, LocalizedText, MessageSecurityMode, NodeClass, NodeId,
    ReadValueId, ReferenceDescription, ReferenceTypeId, StatusCode, TimestampsToReturn, UAString, UserTokenType, Variant, WriteValue,
};
use serde::{Deserialize, Serialize};
use tokio::task::JoinHandle;
use tokio::time::Instant;

use crate::connectors::{Miss, OpcUa};
use crate::points::{Now, PointKind};
use crate::xhttp;
use crate::xrules::{as_number, set_from};

pub const DEFAULT_PORT: u16 = 4840;
const SCHEME: &str = "opc.tcp://";
const ADDRESS_AT_MOST: usize = 300;
pub const NODE_AT_MOST: usize = 256;
/// The look-up, the endpoints, the channel and the session together.
pub const CONNECT_WITHIN: Duration = Duration::from_secs(if cfg!(test) { 3 } else { 10 });
/// Every later call by itself.
pub const CALL_WITHIN: Duration = Duration::from_secs(if cfg!(test) { 3 } else { 10 });
/// Nodes in one request: the library takes no array of more than 1000.
pub const PART: usize = 500;
/// The longest list the library takes in an answer.
const ARRAY_AT_MOST: usize = 20_000;
/// The children of one node that are shown, and the most requests made for them.
pub const CHILDREN_AT_MOST: usize = 500;
const BROWSE_ROUNDS: usize = 20;
/// `Server_ServerStatus_State`: what is read to see that the server still answers.
const SERVER_STATE: u32 = 2259;
/// The Objects folder, where looking for nodes begins.
const OBJECTS: u32 = 85;
/// What the certificate of OpenXClient says it is.
const APPLICATION_URI: &str = "urn:openxclient";

pub const SILENT: &str = "The server did not answer in time";
const UNREACHABLE: &str = "The server could not be reached";
const CANNOT_READ: &str = "The stored password cannot be read. Type it again at the connector";
const ALLOW_UNTRUSTED: &str = "“Allow untrusted certificate” of the connector accepts it all the same";
const BAD_ADDRESS: &str = "The address of a connector is opc.tcp://, a host and where wanted a port and a path, such as opc.tcp://plc.example:4840.";

/// How the messages are protected.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, PartialOrd)]
#[serde(rename_all = "camelCase")]
pub enum Security {
    #[default]
    None,
    Sign,
    SignEncrypt,
}

/// An `opc.tcp` address in its parts.
#[derive(Debug, PartialEq)]
pub struct Address {
    /// Without the brackets of an IPv6 address.
    pub host: String,
    pub port: u16,
    /// Empty, or from the first `/` on.
    pub path: String,
}

/// The parts of an address. Whether the host may be called is for connectors.rs, as of every host.
pub fn address(text: &str) -> Result<Address, &'static str> {
    if text.len() > ADDRESS_AT_MOST || text.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err(BAD_ADDRESS);
    }
    let rest = text.get(..SCHEME.len()).filter(|s| s.eq_ignore_ascii_case(SCHEME)).and_then(|_| text.get(SCHEME.len()..)).ok_or(BAD_ADDRESS)?;
    let (authority, path) = rest.find('/').map_or((rest, ""), |at| rest.split_at(at));
    if authority.contains(['@', '?', '#']) {
        return Err(BAD_ADDRESS);
    }
    let (host, port) = match authority.strip_prefix('[') {
        Some(inner) => {
            let (host, after) = inner.split_once(']').ok_or(BAD_ADDRESS)?;
            (host, if after.is_empty() { None } else { Some(after.strip_prefix(':').ok_or(BAD_ADDRESS)?) })
        }
        None => authority.rsplit_once(':').map_or((authority, None), |(host, port)| (host, Some(port))),
    };
    let port = match port {
        Some(port) => port.parse::<u16>().ok().filter(|p| *p > 0).ok_or(BAD_ADDRESS)?,
        None => DEFAULT_PORT,
    };
    if host.is_empty() || (host.contains(':') && !authority.starts_with('[')) {
        return Err(BAD_ADDRESS);
    }
    Ok(Address { host: host.to_string(), port, path: if path == "/" { String::new() } else { path.to_string() } })
}

/// A node id in its usual writing (`ns=2;s=Counter`, `i=2258`, `g=…`, `b=…`).
pub fn node_id(text: &str) -> Option<NodeId> {
    if text.chars().count() > NODE_AT_MOST || text.chars().any(char::is_control) {
        return None;
    }
    let identifier = match text.strip_prefix("ns=") {
        Some(rest) => rest.split_once(';')?.1,
        None => text,
    };
    // The library cuts the first two bytes off without looking whether a character ends there.
    if !["i=", "s=", "g=", "b="].iter().any(|kind| identifier.starts_with(kind)) {
        return None;
    }
    text.parse().ok()
}

/// What a data point of an OPC UA connector reads: one node of the server.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields, rename_all = "camelCase")]
pub struct Node {
    pub node: String,
    /// A number is what the node says times this, and is divided by it when it is written.
    pub factor: f64,
    /// Rules may write it.
    pub writable: bool,
}

impl Default for Node {
    fn default() -> Node {
        Node { node: String::new(), factor: 1.0, writable: false }
    }
}

impl Node {
    /// What a point of `kind` has no use for is as in a new one.
    pub fn fit(&mut self, kind: PointKind) {
        if kind != PointKind::Number {
            self.factor = 1.0;
        }
    }

    /// What makes a value: with another of it the value starts over.
    pub fn read_as(&self) -> Node {
        Node { writable: false, ..self.clone() }
    }

    /// `name` is that of the data point.
    pub fn tidy_and_check(&mut self, name: &str) -> Result<(), String> {
        self.node = self.node.trim().to_string();
        if node_id(&self.node).is_none() {
            return Err(format!("The node of \"{name}\" is a node id such as ns=2;s=Counter or i=2258, at most {NODE_AT_MOST} characters."));
        }
        if !self.factor.is_finite() || self.factor == 0.0 {
            return Err(format!("The factor of \"{name}\" is a number other than 0."));
        }
        Ok(())
    }

    /// What a point of `kind` takes of what the server gave; else why it takes nothing.
    pub fn value(&self, data: &DataValue, kind: PointKind) -> Result<Now, String> {
        if let Some(status) = data.status.filter(|s| s.is_bad()) {
            return Err(status_said(status));
        }
        let variant = data.value.as_ref().filter(|v| !matches!(v, Variant::Empty)).ok_or("The server gives no value")?;
        let shown = text(variant).ok_or("The value is a list or a structure, which a data point cannot hold")?;
        match kind {
            PointKind::Object(_) => Err("A node cannot give an object".to_string()),
            PointKind::Text => Ok(Now::Text(xhttp::picked(&shown))),
            PointKind::Switch => numeric(variant).map(|n| Now::Switch(n != 0.0)).ok_or_else(|| "The value is not on or off".to_string()),
            PointKind::Number => {
                let said = numeric(variant).ok_or("The value is not a number")?;
                let value = if self.factor == 1.0 { said } else { crate::xmodbus::round(said * self.factor) };
                if crate::points::valid(value) { Ok(Now::Number(value)) } else { Err("The number is too large".to_string()) }
            }
        }
    }

    /// What is written to a node of the data type `data_type` for `wanted`; else why it cannot be written.
    pub fn variant(&self, data_type: &NodeId, wanted: &Now) -> Result<Variant, String> {
        let number = || -> Result<f64, String> {
            match wanted {
                Now::Number(v) if self.factor == 1.0 => Ok(*v),
                Now::Number(v) => Some(v / self.factor).filter(|v| v.is_finite()).map(crate::xmodbus::round).ok_or_else(|| "The number cannot be written".to_string()),
                Now::Switch(on) => Ok(f64::from(u8::from(*on))),
                Now::Text(text) => as_number(text).ok_or_else(|| "The value is not a number".to_string()),
                Now::Object(..) => Err("The value is not a number".to_string()),
            }
        };
        /// The nearest whole number within the bounds of the type.
        fn whole(number: f64, least: f64, most: f64) -> Result<f64, String> {
            Some(number.round()).filter(|n| *n >= least && *n <= most).ok_or_else(|| "The number does not fit the data type of the node".to_string())
        }
        let text_wanted = || -> Result<String, String> {
            Ok(match wanted {
                Now::Number(_) => number()?.to_string(),
                wanted => crate::xengine::text_of(wanted),
            })
        };
        let unwritable = || "The data type of this node cannot be written from here".to_string();
        let built_in = match &data_type.identifier {
            opcua::types::Identifier::Numeric(n) if data_type.namespace == 0 => *n,
            _ => return Err(unwritable()),
        };
        Ok(match built_in {
            1 => Variant::Boolean(match wanted {
                Now::Switch(on) => *on,
                Now::Number(v) => *v != 0.0,
                Now::Text(text) => set_from(&Now::Switch(false), text).map(|v| v == Now::Switch(true)).map_err(|why| format!("The value {why}"))?,
                Now::Object(..) => return Err("The value is not on or off".to_string()),
            }),
            2 => Variant::SByte(whole(number()?, f64::from(i8::MIN), f64::from(i8::MAX))? as i8),
            3 => Variant::Byte(whole(number()?, 0.0, f64::from(u8::MAX))? as u8),
            4 => Variant::Int16(whole(number()?, f64::from(i16::MIN), f64::from(i16::MAX))? as i16),
            5 => Variant::UInt16(whole(number()?, 0.0, f64::from(u16::MAX))? as u16),
            6 => Variant::Int32(whole(number()?, f64::from(i32::MIN), f64::from(i32::MAX))? as i32),
            7 => Variant::UInt32(whole(number()?, 0.0, f64::from(u32::MAX))? as u32),
            8 => Variant::Int64(whole(number()?, i64::MIN as f64, i64::MAX as f64)? as i64),
            9 => Variant::UInt64(whole(number()?, 0.0, u64::MAX as f64)? as u64),
            10 => Variant::Float(Some(number()? as f32).filter(|v| v.is_finite()).ok_or_else(|| "The number does not fit the data type of the node".to_string())?),
            11 => Variant::Double(number()?),
            12 => Variant::String(UAString::from(text_wanted()?)),
            21 => Variant::LocalizedText(Box::new(LocalizedText::from(text_wanted()?.as_str()))),
            _ => return Err(unwritable()),
        })
    }
}

/// A scalar as a number; on and off are 1 and 0.
fn numeric(value: &Variant) -> Option<f64> {
    Some(match value {
        Variant::Boolean(on) => f64::from(u8::from(*on)),
        Variant::SByte(n) => f64::from(*n),
        Variant::Byte(n) => f64::from(*n),
        Variant::Int16(n) => f64::from(*n),
        Variant::UInt16(n) => f64::from(*n),
        Variant::Int32(n) => f64::from(*n),
        Variant::UInt32(n) => f64::from(*n),
        Variant::Int64(n) => *n as f64,
        Variant::UInt64(n) => *n as f64,
        // As written: 21.7 and not the 21.700000762939453 it is as a double.
        Variant::Float(n) => n.to_string().parse().ok()?,
        Variant::Double(n) => *n,
        _ => return None,
    })
}

/// A scalar as words; none of a list, a structure and bytes.
fn text(value: &Variant) -> Option<String> {
    Some(match value {
        Variant::String(text) => text.as_ref().to_string(),
        Variant::LocalizedText(text) => text.text.as_ref().to_string(),
        Variant::DateTime(time) => time.to_string(),
        Variant::Boolean(on) => on.to_string(),
        Variant::Float(n) => n.to_string(),
        Variant::Double(n) => n.to_string(),
        Variant::SByte(_) | Variant::Byte(_) | Variant::Int16(_) | Variant::UInt16(_) | Variant::Int32(_) | Variant::UInt32(_) => numeric(value)?.to_string(),
        // Their own digits: as a double the largest ones are another number.
        Variant::Int64(n) => n.to_string(),
        Variant::UInt64(n) => n.to_string(),
        Variant::Guid(_) | Variant::StatusCode(_) | Variant::NodeId(_) | Variant::ExpandedNodeId(_) | Variant::QualifiedName(_) => value.to_string(),
        _ => return None,
    })
}

/// A bad status as a sentence.
pub fn status_said(status: StatusCode) -> String {
    if status == StatusCode::BadNodeIdUnknown {
        return format!("The server answered {status}: this node does not exist");
    }
    if status == StatusCode::BadUserAccessDenied {
        return format!("The server answered {status}: it does not allow this to this sign-in");
    }
    if status == StatusCode::BadNotWritable {
        return format!("The server answered {status}: this node cannot be written");
    }
    format!("The server answered {status}")
}

/// Why no connection came to be.
#[derive(Debug)]
pub struct Failed {
    pub miss: Miss,
    pub said: String,
}

impl Failed {
    fn connect(said: impl Into<String>) -> Failed {
        Failed { miss: Miss::Connect, said: said.into() }
    }

    fn silent() -> Failed {
        Failed { miss: Miss::Silent, said: SILENT.to_string() }
    }

    fn of(status: StatusCode) -> Failed {
        let said = |miss, said: String| Failed { miss, said };
        if [StatusCode::BadUserAccessDenied, StatusCode::BadIdentityTokenRejected, StatusCode::BadIdentityTokenInvalid].contains(&status) {
            return said(Miss::SignIn, format!("The server refused the sign-in ({status})"));
        }
        if [StatusCode::BadSecurityChecksFailed, StatusCode::BadCertificateUntrusted].contains(&status) {
            return said(Miss::Connect, format!("The server refused the connection ({status}). It may have to trust the certificate of OpenXClient first"));
        }
        if status == StatusCode::BadTimeout {
            return Failed::silent();
        }
        said(Miss::Connect, format!("{UNREACHABLE} ({status})"))
    }
}

/// Whether the certificate of a server is taken: any one where the connector allows it, else what Windows trusts.
fn judge(any_certificate: bool, der: &[u8], host: &str) -> Result<(), String> {
    if any_certificate {
        return Ok(());
    }
    crate::win::certificate_trusted(der, host).map_err(|why| format!("{} {ALLOW_UNTRUSTED}", why.trim_end()))
}

/// The endpoint to connect to: of the security asked for, with the strongest of the policies taken and the
/// way of signing in; else why there is none.
pub fn choose(endpoints: &[EndpointDescription], security: Security, with_user: bool) -> Result<EndpointDescription, String> {
    let mode = match security {
        Security::None => MessageSecurityMode::None,
        Security::Sign => MessageSecurityMode::Sign,
        Security::SignEncrypt => MessageSecurityMode::SignAndEncrypt,
    };
    let policies: &[SecurityPolicy] = match security {
        Security::None => &[SecurityPolicy::None],
        _ => &[SecurityPolicy::Aes256Sha256RsaPss, SecurityPolicy::Aes128Sha256RsaOaep, SecurityPolicy::Basic256Sha256],
    };
    let token = if with_user { UserTokenType::UserName } else { UserTokenType::Anonymous };
    let mut offered = false;
    for policy in policies {
        // Endpoints of other protocols have an address of their own.
        let fits = endpoints.iter().filter(|e| {
            let url: &str = e.endpoint_url.as_ref();
            e.security_mode == mode && e.security_policy_uri.as_ref() == policy.to_uri() && (url.is_empty() || url.starts_with("opc.tcp:"))
        });
        for endpoint in fits {
            offered = true;
            if endpoint.user_identity_tokens.iter().flatten().any(|t| t.token_type == token) {
                return Ok(endpoint.clone());
            }
        }
    }
    Err(match (offered, with_user) {
        (false, _) if security == Security::None => "The server offers no connection without security. Choose “Sign” or “Sign and encrypt”".to_string(),
        (false, _) => "The server offers no connection with this security that OpenXClient can speak".to_string(),
        (true, true) => "The server offers no sign-in with a user name at this security. Choose another security or leave the user empty".to_string(),
        (true, false) => "The server does not allow a connection without a user. Give a user name".to_string(),
    })
}

/// A session with a server, and the task that carries it. Dropped, the task ends with it.
pub struct Link {
    pub session: Arc<Session>,
    events: JoinHandle<StatusCode>,
}

impl Drop for Link {
    fn drop(&mut self) {
        self.events.abort();
    }
}

impl Link {
    /// Whether the connection is over: the library was told not to connect again.
    pub fn ended(&self) -> bool {
        self.events.is_finished()
    }

    /// Ends the task and waits until it is gone, so that no socket is left: for a connection that failed.
    pub async fn stop(mut self) {
        if !self.events.is_finished() {
            self.events.abort();
            let _ = (&mut self.events).await;
        }
    }

    /// Says goodbye to the server where it still listens, and stops.
    pub async fn close(self) {
        if !self.ended() {
            let _ = tokio::time::timeout(CALL_WITHIN, self.session.disconnect()).await;
        }
        self.stop().await;
    }

    /// That the server still answers.
    pub async fn alive(&self) -> Result<(), String> {
        read(&self.session, &[NodeId::new(0, SERVER_STATE)], AttributeId::Value).await.map(|_| ())
    }
}

/// One attribute of each node, in their order.
pub async fn read(session: &Session, nodes: &[NodeId], attribute: AttributeId) -> Result<Vec<DataValue>, String> {
    let attribute = attribute as u32;
    let mut all = Vec::with_capacity(nodes.len());
    for part in nodes.chunks(PART) {
        let asked: Vec<ReadValueId> = part.iter().map(|node| ReadValueId { node_id: node.clone(), attribute_id: attribute, ..Default::default() }).collect();
        all.extend(call(session.read(&asked, TimestampsToReturn::Neither, 0.0)).await?);
    }
    Ok(all)
}

/// The data type of a node.
pub async fn data_type(session: &Session, node: &NodeId) -> Result<NodeId, String> {
    let read = read(session, std::slice::from_ref(node), AttributeId::DataType).await?;
    let data = read.first().ok_or("The server gives no data type for the node")?;
    if let Some(status) = data.status.filter(|s| s.is_bad()) {
        return Err(status_said(status));
    }
    match &data.value {
        Some(Variant::NodeId(data_type)) => Ok(data_type.as_ref().clone()),
        _ => Err("The server gives no data type for the node".to_string()),
    }
}

pub async fn write(session: &Session, node: &NodeId, value: Variant) -> Result<(), String> {
    let asked = [WriteValue { node_id: node.clone(), attribute_id: AttributeId::Value as u32, index_range: Default::default(), value: DataValue::value_only(value) }];
    let said = call(session.write(&asked)).await?;
    match said.first() {
        Some(status) if !status.is_bad() => Ok(()),
        Some(status) => Err(status_said(*status)),
        None => Err("The server said nothing of the write".to_string()),
    }
}

/// One call to a server under its time limit, a failure as a sentence.
pub async fn call<T>(work: impl std::future::Future<Output = Result<T, opcua::types::Error>>) -> Result<T, String> {
    match tokio::time::timeout(CALL_WITHIN, work).await {
        Err(_) => Err(SILENT.to_string()),
        Ok(Err(error)) => Err(status_said(error.status())),
        Ok(Ok(done)) => Ok(done),
    }
}

/// One at a time: the first builds the key pair of OpenXClient, which all connectors share.
static BUILDING: Mutex<()> = Mutex::new(());

/// Connects and signs in, all within `CONNECT_WITHIN`. `data` is the data folder of the service.
pub async fn connect(data: &Path, server: &OpcUa) -> Result<Link, Failed> {
    let at = address(&server.address).map_err(Failed::connect)?;
    let identity = if server.user.is_empty() {
        IdentityToken::Anonymous
    } else {
        let password = if server.secret.there() { server.secret.open().ok_or_else(|| Failed { miss: Miss::SignIn, said: CANNOT_READ.to_string() })? } else { String::new() };
        IdentityToken::UserName(server.user.clone(), Password::new(password))
    };
    // What the certificate check refused, which the library tells only by a status.
    let refused: Arc<Mutex<Option<String>>> = Default::default();
    let (folder, any, host, why) = (data.join("opcua"), server.any_certificate, at.host.clone(), refused.clone());
    // Making a key pair takes a while, the first time.
    let mut client = tokio::task::spawn_blocking(move || {
        let _one = BUILDING.lock().unwrap_or_else(|e| e.into_inner());
        ClientBuilder::new()
            .application_name("OpenXClient")
            .application_uri(APPLICATION_URI)
            .product_uri(APPLICATION_URI)
            .pki_dir(folder)
            .create_sample_keypair(true)
            .certificate_validator(move |certificate: &X509, _: &CertificateValidationContext<'_>| -> Result<(), opcua::types::Error> {
                let judged = certificate.to_der().map_err(|_| "What the server sent is not a certificate.".to_string()).and_then(|der| judge(any, &der, &host));
                judged.map_err(|said| {
                    *why.lock().unwrap_or_else(|e| e.into_inner()) = Some(said.clone());
                    opcua::types::Error::new(StatusCode::BadCertificateUntrusted, said)
                })
            })
            .session_retry_limit(0)
            // A server may give more children of a node than it was asked for: they are cut here, not refused whole.
            .max_array_length(ARRAY_AT_MOST)
            .request_timeout(CALL_WITHIN)
            .client()
    })
    .await
    .map_err(|_| Failed::connect("The certificate of OpenXClient could not be made"))?
    .map_err(|why| Failed::connect(format!("The certificate of OpenXClient could not be made: {}", why.join(", "))))?;
    let refusal = |status: StatusCode| match refused.lock().unwrap_or_else(|e| e.into_inner()).take() {
        Some(said) => Failed::connect(said),
        None => Failed::of(status),
    };

    let until = Instant::now() + CONNECT_WITHIN;
    let found = tokio::time::timeout_at(until, xhttp::resolve(&at.host, at.port)).await.map_err(|_| Failed::silent())?;
    let addresses = found.ok().filter(|all| !all.is_empty()).ok_or_else(|| Failed::connect(UNREACHABLE))?;
    // The address is dialled that was checked, not the name again.
    let url_of = |to: SocketAddr| format!("{SCHEME}{to}{}", at.path);
    let discover = &client;
    let asked = xhttp::in_turn(&addresses, until, |to| {
        let url = url_of(to);
        async move { discover.get_server_endpoints_from_url(url).await.map(|endpoints| (to, endpoints)) }
    })
    .await;
    let (to, endpoints) = asked.map_err(|why| why.map_or_else(Failed::silent, |error| refusal(error.status())))?;
    let mut endpoint = choose(&endpoints, server.security, !server.user.is_empty()).map_err(Failed::connect)?;
    endpoint.endpoint_url = UAString::from(url_of(to));
    let (session, events) = client.connect_to_endpoint_directly(endpoint, identity).map_err(|e| refusal(e.status()))?;
    // A lost connection ends the task: the next one is ours to make, under our limits.
    session.disable_reconnects();
    let mut link = Link { session, events: crate::log::spawn(events.run()) };
    // Why the task ended: its status says what the server refused.
    let why_ended = |ended: Result<StatusCode, tokio::task::JoinError>| ended.ok().filter(StatusCode::is_bad).unwrap_or(StatusCode::BadConnectionClosed);
    let waited = tokio::time::timeout_at(until, async {
        tokio::select! {
            // "Not connected" comes together with the end of the task, which alone knows the reason.
            up = link.session.wait_for_connection() => if up { Ok(()) } else { Err(why_ended((&mut link.events).await)) },
            ended = &mut link.events => Err(why_ended(ended)),
        }
    })
    .await;
    let failed = match waited {
        Ok(Ok(())) => return Ok(link),
        Ok(Err(status)) => refusal(status),
        // The check may have refused while the library still tries.
        Err(_) => refused.lock().unwrap_or_else(|e| e.into_inner()).take().map_or_else(Failed::silent, Failed::connect),
    };
    link.stop().await;
    Err(failed)
}

/// Connects, asks the server how it is and closes again.
pub async fn test(data: &Path, server: &OpcUa) -> Result<(), String> {
    let link = connect(data, server).await.map_err(|f| f.said)?;
    let answered = link.alive().await;
    link.close().await;
    answered
}

/// The value of one node, over a connection of its own.
pub async fn read_once(data: &Path, server: &OpcUa, node: &Node, kind: PointKind) -> Result<Now, String> {
    let id = node_id(&node.node).ok_or("The node is no node id")?;
    let link = connect(data, server).await.map_err(|f| f.said)?;
    let read = read(&link.session, &[id], AttributeId::Value).await;
    link.close().await;
    node.value(read?.first().ok_or("The server gives no value")?, kind)
}

/// A node under another one.
#[derive(Debug, Serialize, PartialEq)]
pub struct Child {
    pub node: String,
    pub name: String,
    pub folder: bool,
    /// What a data point of it would hold; none where it cannot hold it.
    #[serde(rename = "type")]
    pub kind: Option<PointKind>,
    pub value: Option<String>,
}

#[derive(Debug, Default)]
pub struct Found {
    pub nodes: Vec<Child>,
    /// There were more than are shown.
    pub cut: bool,
}

/// A child without its value; none of one on another server, or whose id no data point takes.
fn child(reference: &ReferenceDescription) -> Option<(NodeId, Child)> {
    let target = &reference.node_id;
    if target.server_index != 0 || !target.namespace_uri.is_empty() {
        return None;
    }
    let id = target.node_id.clone();
    let node = id.to_string();
    node_id(&node)?;
    let shown: &str = reference.display_name.text.as_ref();
    let name = xhttp::picked(if shown.is_empty() { reference.browse_name.name.as_ref() } else { shown });
    Some((id, Child { node, name, folder: reference.node_class != NodeClass::Variable, kind: None, value: None }))
}

/// The nodes under `parent` (the Objects folder without one), each variable with its value, over a
/// connection of its own.
pub async fn find(data: &Path, server: &OpcUa, parent: Option<NodeId>) -> Result<Found, String> {
    let link = connect(data, server).await.map_err(|f| f.said)?;
    let found = under(&link, parent.unwrap_or_else(|| NodeId::new(0, OBJECTS))).await;
    link.close().await;
    found
}

async fn under(link: &Link, parent: NodeId) -> Result<Found, String> {
    let asked = [BrowseDescription {
        node_id: parent,
        browse_direction: BrowseDirection::Forward,
        reference_type_id: ReferenceTypeId::HierarchicalReferences.into(),
        include_subtypes: true,
        // Objects and variables.
        node_class_mask: 3,
        result_mask: 63,
    }];
    let mut results = call(link.session.browse(&asked, CHILDREN_AT_MOST as u32, None)).await?;
    let mut found = Found::default();
    let mut ids = vec![];
    for round in 1.. {
        let Some(result) = results.pop() else { break };
        if result.status_code.is_bad() {
            return Err(status_said(result.status_code));
        }
        for (id, one) in result.references.iter().flatten().filter_map(child) {
            if found.nodes.len() >= CHILDREN_AT_MOST {
                found.cut = true;
                break;
            }
            ids.push(id);
            found.nodes.push(one);
        }
        if result.continuation_point.is_null_or_empty() {
            break;
        }
        if found.nodes.len() >= CHILDREN_AT_MOST || round >= BROWSE_ROUNDS {
            found.cut = true;
            break;
        }
        results = call(link.session.browse_next(false, &[result.continuation_point])).await?;
    }
    let variables: Vec<(usize, NodeId)> = ids.into_iter().enumerate().filter(|(at, _)| found.nodes.get(*at).is_some_and(|n| !n.folder)).collect();
    let nodes: Vec<NodeId> = variables.iter().map(|(_, id)| id.clone()).collect();
    let values = read(&link.session, &nodes, AttributeId::Value).await?;
    for ((at, _), data) in variables.iter().zip(&values) {
        let Some(one) = found.nodes.get_mut(*at) else { continue };
        let Some(variant) = data.value.as_ref().filter(|_| !data.status.is_some_and(|s| s.is_bad())) else { continue };
        let Some(shown) = text(variant) else { continue };
        one.kind = Some(match variant {
            Variant::Boolean(_) => PointKind::Switch,
            variant if numeric(variant).is_some() => PointKind::Number,
            _ => PointKind::Text,
        });
        one.value = Some(xhttp::picked(&shown));
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use opcua::types::UserTokenPolicy;

    use super::*;

    #[tokio::test]
    async fn a_server_that_takes_the_connection_and_never_answers_is_given_up() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let mute = tokio::spawn(async move {
            let mut kept = Vec::new();
            while let Ok((taken, _)) = listener.accept().await {
                kept.push(taken);
            }
        });
        let data = std::env::temp_dir().join(format!("oxc-opcua-mute-{}", std::process::id()));
        let server = OpcUa { address: format!("opc.tcp://127.0.0.1:{port}"), ..Default::default() };
        // The key pair of the first connection takes its time; the wait for the server is `CONNECT_WITHIN`.
        let tried = tokio::time::timeout(Duration::from_secs(120), connect(&data, &server)).await.expect("the library waited without an end");
        let failed = tried.err().expect("no server answered");
        assert_eq!((failed.miss, failed.said.as_str()), (Miss::Silent, SILENT));
        mute.abort();
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn an_opcua_address_is_opc_tcp_with_a_host_and_where_wanted_a_port_and_a_path() {
        let at = |host: &str, port, path: &str| Ok(Address { host: host.into(), port, path: path.into() });
        assert_eq!(address("opc.tcp://plc.example"), at("plc.example", 4840, ""));
        assert_eq!(address("OPC.TCP://192.0.2.4:50000/"), at("192.0.2.4", 50000, ""));
        assert_eq!(address("opc.tcp://[2001:db8::1]:4841/ua/server"), at("2001:db8::1", 4841, "/ua/server"));
        for bad in ["", "http://plc.example", "opc.tcp://", "opc.tcp://:4840", "opc.tcp://plc.example:0", "opc.tcp://plc.example:x", "opc.tcp://u:p@plc.example", "opc.tcp://2001:db8::1", "opc.tcp://[2001:db8::1", "opc.tcp://plc example", "opc.tcp:/é"] {
            assert!(address(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn an_opcua_node_id_is_written_as_the_standard_writes_it() {
        for good in ["ns=2;s=Counter", "i=2258", "ns=3;s=Tank.Level 1", "s=a;b"] {
            assert!(node_id(good).is_some(), "{good}");
        }
        for bad in ["", "2258", "Counter", "ns=2", "ns=2;Counter", "ns=x;i=1", "i=abc", "é=12", "aé=1", &format!("s={}", "x".repeat(NODE_AT_MOST))] {
            assert!(node_id(bad).is_none(), "{bad}");
        }
    }

    fn offered(mode: MessageSecurityMode, policy: SecurityPolicy, tokens: &[UserTokenType]) -> EndpointDescription {
        EndpointDescription {
            endpoint_url: UAString::from("opc.tcp://plc.example:4840"),
            security_mode: mode,
            security_policy_uri: UAString::from(policy.to_uri()),
            user_identity_tokens: Some(tokens.iter().map(|t| UserTokenPolicy { token_type: *t, ..Default::default() }).collect()),
            ..Default::default()
        }
    }

    #[test]
    fn of_the_opcua_endpoints_the_strongest_policy_of_the_security_asked_for_is_chosen() {
        use MessageSecurityMode as Mode;
        let both = [UserTokenType::Anonymous, UserTokenType::UserName];
        let all = [
            offered(Mode::None, SecurityPolicy::None, &[UserTokenType::Anonymous]),
            offered(Mode::Sign, SecurityPolicy::Basic256Sha256, &both),
            offered(Mode::Sign, SecurityPolicy::Aes256Sha256RsaPss, &[UserTokenType::Anonymous]),
            offered(Mode::Sign, SecurityPolicy::Aes128Sha256RsaOaep, &both),
        ];
        let chosen = |security, user| choose(&all, security, user).map(|e| e.security_policy_uri.as_ref().to_string());
        let uri = |policy: SecurityPolicy| Ok(policy.to_uri().to_string());
        assert_eq!(chosen(Security::None, false), uri(SecurityPolicy::None));
        assert_eq!(chosen(Security::Sign, false), uri(SecurityPolicy::Aes256Sha256RsaPss));
        assert_eq!(chosen(Security::Sign, true), uri(SecurityPolicy::Aes128Sha256RsaOaep));
        assert!(chosen(Security::None, true).unwrap_err().contains("no sign-in with a user name"));
        assert!(chosen(Security::SignEncrypt, false).unwrap_err().contains("no connection with this security"));
    }

    fn data(value: Variant) -> DataValue {
        DataValue::value_only(value)
    }

    #[test]
    fn an_opcua_value_is_taken_by_the_kind_of_its_data_point_or_said_why_not() {
        let tenth = Node { factor: 0.1, ..Node::default() };
        let same = Node::default();
        assert_eq!(tenth.value(&data(Variant::Int32(217)), PointKind::Number), Ok(Now::Number(21.7)));
        assert_eq!(same.value(&data(Variant::Float(21.7)), PointKind::Number), Ok(Now::Number(21.7)));
        assert_eq!(same.value(&data(Variant::Boolean(true)), PointKind::Number), Ok(Now::Number(1.0)));
        assert_eq!(same.value(&data(Variant::UInt16(2)), PointKind::Switch), Ok(Now::Switch(true)));
        assert_eq!(same.value(&data(Variant::Boolean(false)), PointKind::Switch), Ok(Now::Switch(false)));
        assert_eq!(same.value(&data(Variant::from("open")), PointKind::Text), Ok(Now::Text("open".into())));
        assert_eq!(same.value(&data(Variant::Int64(-5)), PointKind::Text), Ok(Now::Text("-5".into())));
        assert_eq!(same.value(&data(Variant::Int64(i64::MAX)), PointKind::Text), Ok(Now::Text("9223372036854775807".into())));
        assert_eq!(same.value(&data(Variant::UInt64(u64::MAX)), PointKind::Text), Ok(Now::Text("18446744073709551615".into())));
        assert_eq!(status_said(StatusCode::BadUserAccessDenied), "The server answered BadUserAccessDenied: it does not allow this to this sign-in");
        assert_eq!(status_said(StatusCode::BadNotWritable), "The server answered BadNotWritable: this node cannot be written");
        assert_eq!(same.value(&data(Variant::from("12")), PointKind::Number), Err("The value is not a number".into()));
        assert_eq!(same.value(&data(Variant::from("on")), PointKind::Switch), Err("The value is not on or off".into()));
        assert_eq!(same.value(&data(Variant::Double(1e300)), PointKind::Number), Err("The number is too large".into()));
        assert_eq!(same.value(&data(Variant::Empty), PointKind::Text), Err("The server gives no value".into()));
        let mut unknown = data(Variant::Int32(1));
        unknown.status = Some(StatusCode::BadNodeIdUnknown);
        assert_eq!(same.value(&unknown, PointKind::Number), Err("The server answered BadNodeIdUnknown: this node does not exist".into()));
    }

    #[test]
    fn an_opcua_write_has_the_data_type_of_the_node_or_is_refused() {
        let node = Node { factor: 0.1, ..Node::default() };
        let of = |built_in: u32, wanted: Now| node.variant(&NodeId::new(0, built_in), &wanted);
        assert_eq!(of(6, Now::Number(21.7)), Ok(Variant::Int32(217)));
        assert_eq!(of(11, Now::Number(2.0)), Ok(Variant::Double(20.0)));
        assert_eq!(of(1, Now::Switch(true)), Ok(Variant::Boolean(true)));
        assert_eq!(of(3, Now::Switch(true)), Ok(Variant::Byte(1)));
        assert_eq!(of(12, Now::Text("open".into())), Ok(Variant::from("open")));
        assert!(of(3, Now::Number(100.0)).unwrap_err().contains("does not fit"));
        assert!(of(6, Now::Text("open".into())).unwrap_err().contains("not a number"));
        assert!(of(1, Now::Text("maybe".into())).unwrap_err().contains("not on or off"));
        for unwritable in [NodeId::new(0, 13u32), NodeId::new(0, 862u32), NodeId::new(2, 6u32)] {
            assert!(node.variant(&unwritable, &Now::Number(1.0)).unwrap_err().contains("cannot be written"), "{unwritable}");
        }
    }

    #[test]
    fn an_opcua_certificate_is_taken_unchecked_only_where_the_connector_allows_it() {
        assert_eq!(judge(true, b"no certificate", "plc.example"), Ok(()));
        assert!(judge(false, b"no certificate", "plc.example").unwrap_err().contains("is not a certificate"));
    }

    #[test]
    fn what_an_opcua_data_point_reads_has_its_usual_values_and_is_checked() {
        let mut node: Node = serde_json::from_value(serde_json::json!({ "node": " ns=2;s=Counter " })).unwrap();
        node.tidy_and_check("Counter").unwrap();
        assert_eq!(serde_json::to_value(&node).unwrap(), serde_json::json!({ "node": "ns=2;s=Counter", "factor": 1.0, "writable": false }));
        node.factor = 0.0;
        assert_eq!(node.tidy_and_check("Counter").unwrap_err(), "The factor of \"Counter\" is a number other than 0.");
        assert!(serde_json::from_value::<Node>(serde_json::json!({ "node": "i=1", "topic": "a" })).is_err());
    }
}

//! Email for XRules: the parameters of the node "Send email" (xrules.rs) with their check, the message
//! and the sending over SMTP (crate lettre). The connector is in connectors.rs, the pictures come from
//! live.rs, and the action is in xengine.rs.

use std::net::SocketAddr;
use std::time::Duration;

use bytes::Bytes;
use lettre::address::{Address, Envelope};
use lettre::message::header::ContentType;
use lettre::message::{Attachment, Mailbox, MultiPart, SinglePart};
use lettre::transport::smtp::authentication::{Credentials, Mechanism};
use lettre::transport::smtp::client::{AsyncSmtpConnection, TlsParameters, TlsParametersBuilder};
use lettre::transport::smtp::commands::{Data, Mail, Rcpt};
use lettre::transport::smtp::extension::ClientId;
use lettre::transport::smtp::response::Severity;
use lettre::transport::smtp::Error as SmtpError;
use lettre::Message;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::connectors::Miss;
use crate::recorders::xml_escape;
use crate::xhttp::{self, Escape};
use crate::xrules::chosen;

pub const TO_AT_MOST: usize = 20;
pub const SUBJECT_AT_MOST: usize = 200;
pub const CAMERAS_AT_MOST: usize = 4;
/// In the cameras of a node: the camera the event came from.
pub const EVENT_CAMERA: &str = "event";
const ADDRESS_AT_MOST: usize = 254;
/// The look-up, the connection, the encryption and the sign-in together.
const CONNECT_WITHIN: Duration = Duration::from_secs(if cfg!(test) { 3 } else { 10 });
/// From MAIL FROM to the answer on the message.
const SEND_WITHIN: Duration = Duration::from_secs(if cfg!(test) { 2 } else { 30 });
/// Characters of what a server says about an email it refused.
const REFUSAL_AT_MOST: usize = 150;
const WAYS_TO_SIGN_IN: [Mechanism; 2] = [Mechanism::Plain, Mechanism::Login];

const UNREACHABLE: &str = "The mail server could not be reached";
pub const SILENT: &str = "The mail server did not answer in time";
pub const UNTRUSTED: &str = "The certificate of the mail server is not trusted. “Allow untrusted certificate” of the connector is for a server with its own";
const TLS_FAILED: &str = "The encrypted connection to the mail server failed";
pub const NO_STARTTLS: &str = "The mail server offers no encryption (STARTTLS)";
pub const REFUSED_SIGN_IN: &str = "The mail server refused the sign-in";
const NO_WAY_TO_SIGN_IN: &str = "The mail server offers no sign-in this program knows";
const CANNOT_READ: &str = "The stored password cannot be read. Type it again at the connector";
pub const NOT_CONFIRMED: &str = "The mail server did not confirm in time. It may have been sent all the same";
const NOT_WRITTEN: &str = "The email could not be put together";

/// How the connection is encrypted.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Security {
    /// Begun plain, encrypted before anything that matters is sent.
    #[default]
    Starttls,
    Tls,
    None,
}

/// The mail server of an email connector.
#[derive(Clone, Debug)]
pub struct Server {
    pub host: String,
    pub port: u32,
    pub security: Security,
    pub any_certificate: bool,
    /// Empty: no sign-in.
    pub user: String,
    pub password: xhttp::Secret,
    pub from: String,
    pub from_name: String,
    /// Emails the connector sends in an hour at most.
    pub per_hour: u32,
}

/// An email, its places filled.
pub struct Letter {
    pub to: Vec<String>,
    pub subject: String,
    pub text: String,
    pub pictures: Vec<Picture>,
}

/// The picture of a camera, or why there is none.
pub struct Picture {
    pub name: String,
    /// In milliseconds.
    pub time: i64,
    pub data: Result<Bytes, String>,
}

/// Why something was not sent: the sentence, and what the connector is told of the server. A server
/// that answered, also with a refusal of the email, did not miss.
#[derive(Debug, PartialEq)]
pub struct Failed {
    pub said: String,
    pub miss: Option<Miss>,
}

impl Failed {
    /// Whether the server was not reached, so that nothing was sent. A refusal is not that: tried without end, a wrong
    /// password locks the mailbox.
    pub fn unsent(&self) -> bool {
        matches!(self.miss, Some(Miss::Connect | Miss::Silent)) && self.said != NOT_CONFIRMED
    }
}

/// An email the server took: which recipients it refused, by their place in the list, and why.
#[derive(Debug, Default, PartialEq)]
pub struct Sent {
    pub refused: usize,
    pub said: String,
}

fn failed(said: &str, miss: Miss) -> Failed {
    Failed { said: said.to_string(), miss: Some(miss) }
}

/// Whether it is one email address, as it is written in the envelope.
pub fn is_address(text: &str) -> bool {
    text.len() <= ADDRESS_AT_MOST && text.is_ascii() && !text.chars().any(char::is_control) && text.parse::<Address>().is_ok()
}

/// A line of a header or of a name: nothing that ends it.
fn one_line(text: &str) -> String {
    text.chars().map(|c| if c.is_control() { ' ' } else { c }).collect()
}

// ---------- the parameters of the node

/// The email of a "Send email" node.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields, rename_all = "camelCase")]
pub struct Sending {
    /// The id of the email connector (connectors.rs); empty: none chosen.
    pub connector: String,
    pub to: Vec<String>,
    pub subject: String,
    pub body: String,
    /// Each a camera id, or `EVENT_CAMERA`.
    pub cameras: Vec<String>,
}

impl Sending {
    pub fn tidy_and_check(&mut self, node: &str) -> Result<(), String> {
        chosen(&mut self.connector, "connector", node)?;
        let mut to: Vec<String> = vec![];
        for one in self.to.iter().map(|t| t.trim()).filter(|t| !t.is_empty()) {
            if !is_address(one) {
                return Err(format!("In \"{node}\": \"{}\" is not an email address.", crate::models::cut(&one_line(one), 100)));
            }
            if !to.iter().any(|t| t.eq_ignore_ascii_case(one)) {
                to.push(one.to_string());
            }
        }
        if to.len() > TO_AT_MOST {
            return Err(format!("\"{node}\" sends to at most {TO_AT_MOST} recipients."));
        }
        self.to = to;
        self.subject = self.subject.trim().to_string();
        if !xhttp::line(&self.subject, SUBJECT_AT_MOST) {
            return Err(format!("The subject of \"{node}\" is at most {SUBJECT_AT_MOST} characters, on one line."));
        }
        if self.body.len() > xhttp::BODY_AT_MOST || self.body.chars().any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t')) {
            return Err(format!("The text of \"{node}\" is at most 8 KB of text."));
        }
        let mut cameras: Vec<String> = vec![];
        for camera in &self.cameras {
            let mut camera = camera.trim().to_string();
            if camera.eq_ignore_ascii_case(EVENT_CAMERA) {
                camera = EVENT_CAMERA.to_string();
            } else {
                chosen(&mut camera, "camera", node)?;
            }
            if !camera.is_empty() && !cameras.contains(&camera) {
                cameras.push(camera);
            }
        }
        if cameras.len() > CAMERAS_AT_MOST {
            return Err(format!("\"{node}\" sends the pictures of at most {CAMERAS_AT_MOST} cameras."));
        }
        self.cameras = cameras;
        Ok(())
    }

    pub fn lacks(&self) -> Option<&'static str> {
        if self.connector.is_empty() {
            return Some("a connector");
        }
        if self.to.is_empty() {
            return Some("a recipient");
        }
        self.subject.is_empty().then_some("a subject")
    }

    /// Whether a place in braces stands in the subject or the text. A recipient is never filled.
    pub fn uses(&self, place: &str) -> bool {
        self.subject.contains(place) || self.body.contains(place)
    }

    /// Subject and text with their places filled.
    pub fn filled(&self, values: &xhttp::Values) -> Result<(String, String), String> {
        let subject: String = one_line(&xhttp::fill(&self.subject, values, Escape::Plain)).chars().take(SUBJECT_AT_MOST).collect();
        let subject = subject.trim();
        if subject.is_empty() {
            return Err("The subject is empty once its places are filled".to_string());
        }
        Ok((subject.to_string(), xhttp::fill(&self.body, values, Escape::Plain)))
    }
}

// ---------- the message

/// The line that stands for a picture: the camera and when, or why there is none.
fn line_of(picture: &Picture) -> String {
    let name = one_line(&picture.name);
    match &picture.data {
        Ok(_) => {
            // For a reader of a mail program, where no page writes the time in their manner.
            let at = chrono::DateTime::from_timestamp_millis(picture.time).map(|t| t.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M:%S").to_string()).unwrap_or_default();
            format!("{name}, {at}")
        }
        Err(why) => format!("{name}: no picture. {why}"),
    }
}

fn content_id(n: usize) -> String {
    format!("picture{n}@openxclient")
}

/// The text and the pictures as a mail program shows them: styles on the elements only, nothing
/// from outside. Everything is escaped after it was filled: names come from outside.
fn html(text: &str, pictures: &[Picture]) -> String {
    let mut out = String::from("<!DOCTYPE html><html><body style=\"margin:0;padding:12px;font-family:Segoe UI,Arial,sans-serif;font-size:14px;color:#1f1f1f;background:#ffffff\"><div>");
    out.push_str(&xml_escape(text).replace('\n', "<br>"));
    out.push_str("</div>");
    let mut n = 0;
    for picture in pictures {
        out.push_str("<p style=\"margin:16px 0 0 0\">");
        if let Ok(data) = &picture.data {
            n += 1;
            let width = crate::live::jpeg_size(data).map_or(640, |(width, _)| width.min(640));
            out.push_str(&format!("<img src=\"cid:{}\" width=\"{width}\" alt=\"{}\" style=\"display:block;max-width:100%;height:auto;border:0\">", content_id(n), xml_escape(&one_line(&picture.name))));
        }
        out.push_str(&xml_escape(&line_of(picture)));
        out.push_str("</p>");
    }
    out.push_str("</body></html>");
    out
}

/// The message with all recipients in "To". With pictures: the text plain and as HTML, the
/// pictures inline.
fn message(server: &Server, letter: &Letter) -> Result<Message, Failed> {
    let unwritten = || Failed { said: NOT_WRITTEN.to_string(), miss: None };
    let address = |text: &str| text.parse::<Address>().map_err(|_| unwritten());
    let from = address(&server.from)?;
    let id = format!("<{}@{}>", Uuid::new_v4().simple(), from.domain());
    let name = (!server.from_name.is_empty()).then(|| one_line(&server.from_name));
    let mut builder = Message::builder().from(Mailbox::new(name, from)).subject(one_line(&letter.subject)).message_id(Some(id));
    for to in &letter.to {
        builder = builder.to(Mailbox::new(None, address(to)?));
    }
    let mut text = letter.text.replace("\r\n", "\n").replace('\r', "\n");
    if letter.pictures.is_empty() {
        return builder.header(ContentType::TEXT_PLAIN).body(text).map_err(|_| unwritten());
    }
    let html = html(&text, &letter.pictures);
    text.push('\n');
    for picture in &letter.pictures {
        text.push('\n');
        text.push_str(&line_of(picture));
    }
    let jpeg = ContentType::parse("image/jpeg").map_err(|_| unwritten())?;
    let mut related = MultiPart::related().singlepart(SinglePart::html(html));
    for (n, data) in (1..).zip(letter.pictures.iter().filter_map(|p| p.data.as_ref().ok())) {
        related = related.singlepart(Attachment::new_inline_with_name(content_id(n), format!("picture-{n}.jpg")).body(data.to_vec(), jpeg.clone()));
    }
    builder.multipart(MultiPart::alternative().singlepart(SinglePart::plain(text)).multipart(related)).map_err(|_| unwritten())
}

// ---------- sending

/// What a failed connection or handshake says.
fn connect_failed(e: &SmtpError, encrypting: bool) -> Failed {
    let mut said = e.to_string();
    let mut source = std::error::Error::source(e);
    let network = source.is_some_and(|s| s.is::<std::io::Error>());
    while let Some(inner) = source {
        said.push_str(" | ");
        said.push_str(&inner.to_string());
        source = inner.source();
    }
    let why = if crate::milestone::says_untrusted(&said) {
        UNTRUSTED
    } else if !network && encrypting && !e.is_response() && e.status().is_none() {
        TLS_FAILED
    } else {
        UNREACHABLE
    };
    crate::debug!("mail server not reached {}", crate::log::kv("said", &said));
    failed(why, Miss::Connect)
}

/// The encryption, for the host by its NAME.
fn tls(server: &Server) -> Result<TlsParameters, Failed> {
    TlsParametersBuilder::new(server.host.clone())
        .dangerous_accept_invalid_certs(server.any_certificate)
        .dangerous_accept_invalid_hostnames(server.any_certificate)
        .build()
        .map_err(|_| failed(TLS_FAILED, Miss::Connect))
}

/// Connected to an address of the host that may be called, by itself: a name cannot lead where its
/// address could not be written.
async fn dial(server: &Server, hello: &ClientId) -> Result<AsyncSmtpConnection, Failed> {
    let unreachable = || failed(UNREACHABLE, Miss::Connect);
    let port = u16::try_from(server.port).map_err(|_| unreachable())?;
    // An empty host would be looked up as this computer.
    if server.host.is_empty() {
        return Err(unreachable());
    }
    let until = tokio::time::Instant::now() + CONNECT_WITHIN;
    let found: Vec<SocketAddr> = tokio::net::lookup_host((server.host.as_str(), port)).await.map_err(|_| unreachable())?.filter(|a| xhttp::reachable(a.ip())).collect();
    let mut last = unreachable();
    for (at, address) in found.iter().enumerate() {
        // One that is silent leaves the others their share of the time.
        let share = until.saturating_duration_since(tokio::time::Instant::now()) / u32::try_from(found.len() - at).unwrap_or(1);
        let implicit = if server.security == Security::Tls { Some(tls(server)?) } else { None };
        match tokio::time::timeout(share, AsyncSmtpConnection::connect_tokio1(*address, None, hello, implicit, None)).await {
            Ok(Ok(conn)) => return Ok(conn),
            Err(_) => last = failed(SILENT, Miss::Silent),
            Ok(Err(e)) => last = connect_failed(&e, server.security == Security::Tls),
        }
    }
    Err(last)
}

/// Connected, encrypted as the connector says and signed in. Nothing, above all no password, goes
/// to a server before the encryption that was asked for.
async fn opening(server: &Server) -> Result<AsyncSmtpConnection, Failed> {
    let password = if !server.user.is_empty() && server.password.there() {
        server.password.open().ok_or_else(|| failed(CANNOT_READ, Miss::SignIn))?
    } else {
        String::new()
    };
    // The default names this computer by 127.0.0.1, not by its name.
    let hello = ClientId::default();
    let mut conn = dial(server, &hello).await?;
    if server.security == Security::Starttls {
        if !conn.can_starttls() {
            return Err(failed(NO_STARTTLS, Miss::Connect));
        }
        conn.starttls(tls(server)?, &hello).await.map_err(|e| connect_failed(&e, true))?;
    }
    if !server.user.is_empty() {
        if conn.server_info().get_auth_mechanism(&WAYS_TO_SIGN_IN).is_none() {
            return Err(failed(NO_WAY_TO_SIGN_IN, Miss::SignIn));
        }
        let signed_in = conn.auth(&WAYS_TO_SIGN_IN, &Credentials::new(server.user.clone(), password)).await;
        signed_in.map_err(|e| if e.status().is_some() { failed(REFUSED_SIGN_IN, Miss::SignIn) } else { failed(SILENT, Miss::Silent) })?;
    }
    Ok(conn)
}

async fn opened(server: &Server) -> Result<AsyncSmtpConnection, Failed> {
    tokio::time::timeout(CONNECT_WITHIN, opening(server)).await.unwrap_or_else(|_| Err(failed(SILENT, Miss::Silent)))
}

/// The end of the conversation; what became of the email is known already.
async fn quit(mut conn: AsyncSmtpConnection) {
    let _ = tokio::time::timeout(Duration::from_secs(1), conn.quit()).await;
}

/// Connects, signs in and quits: nothing is sent.
pub async fn check(server: &Server) -> Result<(), Failed> {
    quit(opened(server).await?).await;
    Ok(())
}

/// The no of a server, in its words; none when there was no answer.
fn refusal(e: &SmtpError, server: &Server, envelope: &Envelope) -> Option<String> {
    let code = e.status()?;
    let mut said = std::error::Error::source(e).map(ToString::to_string).unwrap_or_default();
    // What a server repeats of the envelope or the login goes into no log.
    for known in envelope.to().iter().map(AsRef::<str>::as_ref).chain([server.from.as_str(), server.user.as_str()]) {
        if !known.is_empty() {
            said = said.replace(known, "<address>");
        }
    }
    Some(format!("{code} {}", crate::models::cut(&crate::log::scrub(&one_line(&said)), REFUSAL_AT_MOST)))
}

/// What a command that was answered with a no, or not at all, says.
fn broke(e: &SmtpError, going: bool, server: &Server, envelope: &Envelope) -> Failed {
    match refusal(e, server, envelope) {
        Some(said) => Failed { said: format!("The mail server refused the email: {said}"), miss: None },
        None => failed(if going { NOT_CONFIRMED } else { UNREACHABLE }, Miss::Silent),
    }
}

/// MAIL, RCPT and DATA by hand: `going` is set once the message itself is on its way, when no
/// answer no longer means that nothing was sent. A recipient the server refuses does not keep the email from the others.
async fn deliver(conn: &mut AsyncSmtpConnection, server: &Server, envelope: &Envelope, message: &[u8], going: &mut bool) -> Result<Sent, Failed> {
    let no = |e: SmtpError, going: bool| broke(&e, going, server, envelope);
    conn.command(Mail::new(envelope.from().cloned(), vec![])).await.map_err(|e| no(e, false))?;
    let all = envelope.to().len();
    let (mut refused, mut why) = (vec![], String::new());
    for (at, to) in envelope.to().iter().enumerate() {
        let Err(e) = conn.command(Rcpt::new(to.clone(), vec![])).await else { continue };
        let Some(said) = refusal(&e, server, envelope).filter(|_| refused.len() + 1 < all) else { return Err(no(e, false)) };
        if refused.is_empty() {
            why = said;
        }
        refused.push((at + 1).to_string());
    }
    // A positive answer of another kind means the two are out of step: nothing more is written.
    let go_on = conn.command(Data).await.map_err(|e| no(e, false))?;
    if go_on.code().severity != Severity::PositiveIntermediate {
        return Err(failed(UNREACHABLE, Miss::Silent));
    }
    *going = true;
    let done = conn.message(message).await.map_err(|e| no(e, true))?;
    if done.code().severity != Severity::PositiveCompletion {
        return Err(failed(NOT_CONFIRMED, Miss::Silent));
    }
    Ok(match refused.len() {
        0 => Sent::default(),
        // By its place: no address goes into the log.
        n => Sent { refused: n, said: format!("Refused by the mail server: recipient {} of {all} ({why})", refused.join(", ")) },
    })
}

/// Sends the email once; it is never sent a second time by itself.
pub async fn send(server: &Server, letter: &Letter) -> Result<Sent, Failed> {
    let message = message(server, letter)?;
    let bytes = message.formatted();
    let mut conn = opened(server).await?;
    let mut going = false;
    let done = tokio::time::timeout(SEND_WITHIN, deliver(&mut conn, server, message.envelope(), &bytes, &mut going)).await;
    match done {
        Ok(Ok(sent)) => {
            quit(conn).await;
            Ok(sent)
        }
        Ok(Err(why)) => Err(why),
        Err(_) => Err(failed(if going { NOT_CONFIRMED } else { SILENT }, Miss::Silent)),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) mod smtp {
        use std::sync::{Arc, Mutex};

        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
        use tokio::net::{TcpListener, TcpStream};

        /// How a stand-in mail server behaves. It offers no STARTTLS.
        #[derive(Clone, Copy, Debug, PartialEq)]
        pub(crate) enum Mood {
            Accept,
            RefuseSignIn,
            RefuseRecipient,
            /// Refuses the address "ops@…" alone.
            RefuseOne,
            /// Takes the message and never answers.
            SilentAfterData,
        }

        /// A mail server: the command lines it got and the messages.
        pub(crate) struct Stand {
            pub port: u16,
            pub got: Mutex<Vec<String>>,
            pub messages: Mutex<Vec<String>>,
            pub mood: Mutex<Mood>,
        }

        impl Stand {
            pub(crate) fn commands(&self) -> Vec<String> {
                self.got.lock().unwrap().clone()
            }

            pub(crate) fn messages(&self) -> Vec<String> {
                self.messages.lock().unwrap().clone()
            }
        }

        async fn serve(socket: TcpStream, stand: Arc<Stand>) {
            let (read, mut write) = socket.into_split();
            let mut lines = BufReader::new(read).lines();
            if write.write_all(b"220 vms.example ESMTP\r\n").await.is_err() {
                return;
            }
            while let Ok(Some(line)) = lines.next_line().await {
                stand.got.lock().unwrap().push(line.clone());
                let mood = *stand.mood.lock().unwrap();
                let word = line.split(' ').next().unwrap_or("").to_ascii_uppercase();
                let answer: &str = match word.as_str() {
                    "EHLO" => "250-vms.example\r\n250-8BITMIME\r\n250 AUTH PLAIN LOGIN\r\n",
                    "AUTH" if mood == Mood::RefuseSignIn => "535 5.7.8 Credentials invalid\r\n",
                    "AUTH" => "235 2.7.0 ok\r\n",
                    "RCPT" if mood == Mood::RefuseRecipient || (mood == Mood::RefuseOne && line.contains("<ops@")) => "550 5.1.1 No such user\r\n",
                    "DATA" => {
                        if write.write_all(b"354 go on\r\n").await.is_err() {
                            return;
                        }
                        let mut message = String::new();
                        while let Ok(Some(line)) = lines.next_line().await {
                            if line == "." {
                                break;
                            }
                            message.push_str(&line);
                            message.push('\n');
                        }
                        stand.messages.lock().unwrap().push(message);
                        if mood == Mood::SilentAfterData {
                            std::future::pending::<()>().await;
                        }
                        "250 queued\r\n"
                    }
                    "QUIT" => "221 bye\r\n",
                    _ => "250 ok\r\n",
                };
                if write.write_all(answer.as_bytes()).await.is_err() || word == "QUIT" {
                    return;
                }
            }
        }

        pub(crate) async fn stand_in() -> Arc<Stand> {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let stand = Arc::new(Stand { port: listener.local_addr().unwrap().port(), got: Mutex::new(vec![]), messages: Mutex::new(vec![]), mood: Mutex::new(Mood::Accept) });
            let its = stand.clone();
            tokio::spawn(async move {
                while let Ok((socket, _)) = listener.accept().await {
                    tokio::spawn(serve(socket, its.clone()));
                }
            });
            stand
        }
    }

    use smtp::Mood;

    fn server(port: u16, security: Security) -> Server {
        let mut password = xhttp::Secret { value: "Invented-Pw-1".into(), ..Default::default() };
        password.seal().unwrap();
        Server { host: "127.0.0.1".into(), port: port.into(), security, any_certificate: false, user: "mailer".into(), password, from: "vms@vms.example".into(), from_name: "Gate".into(), per_hour: 60 }
    }

    /// Bytes no other transfer encoding than base64 is chosen for.
    fn picture_bytes() -> Vec<u8> {
        (0x80..0xB0).collect()
    }

    fn letter(pictures: Vec<Picture>) -> Letter {
        Letter { to: vec!["ops@vms.example".into(), "night@vms.example".into()], subject: "Gate opened".into(), text: "The gate was opened.".into(), pictures }
    }

    fn picture(name: &str, data: Result<Vec<u8>, &str>) -> Picture {
        Picture { name: name.into(), time: 1_700_000_000_000, data: data.map(Bytes::from).map_err(str::to_string) }
    }

    #[tokio::test]
    async fn the_whole_message_arrives_with_its_pictures() {
        use base64::Engine;
        let stand = smtp::stand_in().await;
        let pictures = vec![picture("Front door", Ok(picture_bytes())), picture("Yard", Err("This camera is disabled"))];
        assert_eq!(send(&server(stand.port, Security::None), &letter(pictures)).await, Ok(Sent::default()));
        let commands = stand.commands().join("\n");
        assert!(commands.contains("MAIL FROM:<vms@vms.example>") && commands.contains("RCPT TO:<ops@vms.example>") && commands.contains("RCPT TO:<night@vms.example>"), "{commands}");
        assert!(commands.contains("AUTH PLAIN "), "{commands}");
        let message = stand.messages().remove(0);
        let coded = base64::engine::general_purpose::STANDARD.encode(picture_bytes());
        for part in ["Subject: Gate opened", "Message-ID: <", "@vms.example>", "multipart/alternative", "multipart/related", "Content-ID: <picture1@openxclient>", "filename=\"picture-1.jpg\"", "This camera is disabled", &coded] {
            assert!(message.contains(part), "{part} is missing in {message}");
        }
        assert!(!message.contains("picture2@openxclient"), "{message}");
    }

    #[test]
    fn without_pictures_there_is_plain_text_only() {
        let message = String::from_utf8(message(&server(25, Security::None), &letter(vec![])).unwrap().formatted()).unwrap();
        assert!(message.contains("Content-Type: text/plain") && !message.contains("multipart") && message.contains("The gate was opened."), "{message}");
    }

    #[test]
    fn a_name_a_text_and_a_subject_do_not_break_out() {
        let shown = html("a <b>\"x\" & y", &[picture("Cam <b>\"", Ok(picture_bytes())), picture("<b>\"", Err("<i>why"))]);
        assert!(!shown.contains("<b>") && !shown.contains("<i>"), "{shown}");
        assert!(shown.contains("a &lt;b&gt;&quot;x&quot; &amp; y") && shown.contains("alt=\"Cam &lt;b&gt;&quot;\""), "{shown}");
        let odd = Letter { subject: "Gate\r\nBcc: thief@vms.example".into(), ..letter(vec![]) };
        let message = String::from_utf8(message(&server(25, Security::None), &odd).unwrap().formatted()).unwrap();
        assert!(!message.contains("\nBcc:"), "{message}");
    }

    #[test]
    fn the_node_is_tidied_and_refuses_what_is_no_address() {
        let camera = "638BC8F1-CF28-4329-B8E6-5BBA37BDB48F";
        let mut sending = Sending { to: vec![" ops@vms.example ".into(), String::new(), "OPS@vms.example".into()], cameras: vec![camera.into(), camera.to_lowercase(), "Event".into(), "event".into()], ..Default::default() };
        sending.tidy_and_check("Send email").unwrap();
        assert_eq!((sending.to.clone(), sending.cameras.clone()), (vec!["ops@vms.example".to_string()], vec![camera.to_lowercase(), "event".to_string()]));
        assert_eq!(sending.lacks(), Some("a connector"));
        sending.to = vec!["x".into()];
        assert_eq!(sending.tidy_and_check("Send email"), Err("In \"Send email\": \"x\" is not an email address.".to_string()));
    }

    #[test]
    fn places_are_filled_in_subject_and_text_and_the_subject_is_one_line() {
        let sending = Sending { subject: "{rule}".into(), body: "by {rule}".into(), ..Default::default() };
        let values = |rule: &str| xhttp::Values { rule: rule.into(), ..Default::default() };
        assert_eq!(sending.filled(&values("a\r\nb")), Ok(("a  b".to_string(), "by a\r\nb".to_string())));
        assert_eq!(sending.filled(&values("")), Err("The subject is empty once its places are filled".to_string()));
    }

    #[tokio::test]
    async fn no_password_is_sent_when_encryption_is_asked_and_not_offered() {
        let stand = smtp::stand_in().await;
        let done = send(&server(stand.port, Security::Starttls), &letter(vec![])).await;
        assert_eq!(done, Err(failed(NO_STARTTLS, Miss::Connect)));
        let commands = stand.commands();
        assert!(commands.iter().all(|line| !line.starts_with("AUTH") && !line.starts_with("MAIL")), "{commands:?}");
    }

    #[tokio::test]
    async fn a_refusal_and_a_silence_each_have_their_sentence_and_nothing_is_sent_twice() {
        let stand = smtp::stand_in().await;
        let server = server(stand.port, Security::None);
        *stand.mood.lock().unwrap() = Mood::RefuseSignIn;
        assert_eq!(check(&server).await, Err(failed(REFUSED_SIGN_IN, Miss::SignIn)));
        *stand.mood.lock().unwrap() = Mood::RefuseRecipient;
        let refused = send(&server, &letter(vec![])).await.unwrap_err();
        assert_eq!((refused.said.as_str(), refused.miss), ("The mail server refused the email: 550 5.1.1 No such user", None));
        assert!(!refused.unsent() && !failed(REFUSED_SIGN_IN, Miss::SignIn).unsent() && !failed(NOT_CONFIRMED, Miss::Silent).unsent() && failed(UNREACHABLE, Miss::Connect).unsent());
        // One of two: the other has the email.
        *stand.mood.lock().unwrap() = Mood::RefuseOne;
        assert_eq!(send(&server, &letter(vec![])).await, Ok(Sent { refused: 1, said: "Refused by the mail server: recipient 1 of 2 (550 5.1.1 No such user)".into() }));
        assert_eq!(stand.messages.lock().unwrap().drain(..).count(), 1);
        *stand.mood.lock().unwrap() = Mood::SilentAfterData;
        assert_eq!(send(&server, &letter(vec![])).await, Err(failed(NOT_CONFIRMED, Miss::Silent)));
        assert_eq!(stand.messages().len(), 1);
    }

    #[tokio::test]
    async fn a_check_signs_in_and_sends_nothing_and_a_closed_port_is_not_reached() {
        let stand = smtp::stand_in().await;
        assert_eq!(check(&server(stand.port, Security::None)).await, Ok(()));
        assert!(stand.commands().iter().all(|line| !line.starts_with("MAIL")));
        let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let closed = free.local_addr().unwrap().port();
        drop(free);
        let gone = check(&server(closed, Security::None)).await.unwrap_err();
        assert!(gone == failed(UNREACHABLE, Miss::Connect) || gone == failed(SILENT, Miss::Silent), "{gone:?}");
    }
}

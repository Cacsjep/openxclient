//! The ImageServer protocol of a recording server (TCP, port 7563 unless it publishes another):
//! `connect` with the token, `live`, and then what the recording server sends by itself:
//! pictures, the state of the camera, and replies. Plain TCP, or TLS from the first byte when
//! the recording server's address is https.
//!
//! Recordings come over the same kind of connection (`Client::playback`): `connect` declares
//! `multipartdata`, `live` is never said, and every `goto`/`next`/`previous` is answered with one
//! group of pictures (a key frame and what follows it) as `multipart/related`: each part is a
//! packet like a live one. Measured on XProtect 2026 R2: the outer header has no length, the parts
//! have, the reply ends with `--boundary--`, and `Prev`/`Current`/`Next` are the starts of the
//! groups around it (equal at the ends of the recordings).
//!
//! Ported from MilestoneMobile, lib/milestone/image_server.dart and byte_reader.dart, which play
//! the streams of a real XProtect; where they differ from Milestone's documentation the code is
//! followed.
//!
//! Privacy masks (privacy.rs): live and playback connections declare the client capability
//! `privacymask` of version 2, so that the pictures of a masked camera come unmasked with a
//! `PrivacyMask` header that says the mask, which the page paints. Without it every picture of a
//! masked camera is a picture of a lock, its header says `none` ([M] 2026 R2). An export declares
//! nothing (`Client::export`): it never gets an unmasked picture.

use std::collections::VecDeque;
use std::net::SocketAddr;
use std::time::Duration;

use bytes::{Buf, Bytes, BytesMut};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

use crate::h26x::{self, Codec};
use crate::recorders::{xml_escape, Trust};

/// A header block (XML or the lines before a picture) is at most this long.
/// The `PrivacyMask` header of a mask of 64 × 64 cells is about 15 KB of base64 (privacy.rs).
pub const MAX_HEADER: usize = 64 * 1024;
/// A picture is at most this large. Anything larger is a broken stream, not something to make room for.
pub const MAX_FRAME: usize = 16 * 1024 * 1024;
/// One answer for recordings (a group of pictures: a key frame and what depends on it) is at most
/// this large and holds at most this many pictures. The reply itself names no length and ends
/// only with its last line, so without a limit a recording server that never sends that line
/// fills the memory. Measured groups are about a second and a few megabytes; 128 MiB is eight
/// of the largest pictures taken, or a minute of 16 Mbit/s between two key frames.
pub const MAX_GROUP: usize = 128 * 1024 * 1024;
pub const MAX_GROUP_PICTURES: usize = 4096;

/// What `Client::group` says when a recording server stops in the middle of an answer.
pub const SILENT: &str = "The recording server did not answer in time.";

/// The longest a group may take in all, however steadily its pictures come: a recording server that sends one
/// picture just within the silence allowed would else hold its reader for hours before `MAX_GROUP_PICTURES` ends it.
/// 128 MiB in a minute are 17 Mbit/s.
pub const GROUP_WITHIN: Duration = Duration::from_secs(60);

/// What `Client::group` says of a group over these: asking again brings the same.
pub fn too_large() -> String {
    format!("The recording server sent a group of pictures of more than {} MB or {MAX_GROUP_PICTURES} pictures; it is not taken.", MAX_GROUP / (1024 * 1024))
}
/// The header of a GenericByteData video packet.
const VIDEO_HEADER: usize = 32;
/// The header of a GenericByteData audio stream packet ([D], Milestone's "Audio sub-formats").
const SOUND_HEADER: usize = 42;
/// The header of a GenericByteData metadata packet ([M] 2026 R2): type, length (u32), 0x0003, sequence, flags, time in ms (u64), 12 zeros.
const METADATA_HEADER: usize = 32;
/// A request is written within this time or the connection counts as dead.
const WRITE_WITHIN: Duration = Duration::from_secs(5);

/// What the camera does, as the recording server tells it every few seconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Status {
    pub started: bool,
    pub motion: bool,
    pub recording: bool,
    pub connection_lost: bool,
    pub db_fail: bool,
    pub disk_low: bool,
}

/// One packet of sound as a microphone sends it, without its header: every packet stands for itself.
#[derive(Debug, Clone, PartialEq)]
pub struct Sound {
    pub codec: u16,
    /// Which law of a companded codec.
    pub sub: u16,
    pub channels: u8,
    /// Of a sample that is not compressed.
    pub bits: u8,
    pub rate: u32,
    /// Of its first sample.
    pub timestamp_ms: u64,
    pub data: Bytes,
}

/// One thing a recording server sent.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// One coded picture in Annex B, without the 32 bytes the recording server puts in front.
    Frame { codec: Codec, key: bool, timestamp_ms: u64, data: Bytes },
    Jpeg { timestamp_ms: u64, data: Bytes },
    /// Only on the connection of a microphone (`Client::sound`).
    Sound(Sound),
    /// Only on the connection of a metadata device (`Client::metadata`): the XML as it was recorded.
    Metadata { timestamp_ms: u64, data: Bytes },
    Status(Status),
    /// The `PrivacyMask` header of the picture that follows: `none`, or a mask (privacy.rs).
    Mask(String),
    /// The answer to a request: `connect`, `connectupdate`.
    Reply { method: String, connected: Option<bool>, reason: String },
    /// A block that is no picture (its type), passed over.
    Skipped(u16),
    /// Playback only: the header of a reply, before its pictures. The times are the starts of
    /// the group before, of this one and of the next; equal where the recordings end.
    Position { request: u32, prev: u64, current: u64, next: u64 },
    /// Playback only: the picture a recording server sends in place of a recording the role may not play now.
    Locked,
    /// Playback only: the reply is complete.
    End,
    /// The end of the connection, and why. Nothing follows it.
    Closed(String),
}

/// A recording outside the time limit of the user's role is answered with a picture of a lock and
/// a clock instead of the video, always the same one, in the packet of a JPEG recording and with
/// nothing that names it (measured on 2026 R2). Told by its length and CRC: should another
/// version draw another one, it is shown as the picture it is.
fn is_lock(data: &[u8]) -> bool {
    if cfg!(test) && data.ends_with(b"LOCKED") {
        return true; // the real one is Milestone's and not in this repository
    }
    data.len() == 14_395 && {
        let mut crc = flate2::Crc::new();
        crc.update(data);
        crc.sum() == 0xC825_508A
    }
}

/// The header before a picture, as far as it is used.
struct Head {
    length: usize,
    current: u64,
    mask: Option<String>,
    request: u32,
    prev: u64,
    next: u64,
    /// `multipart/related`: no body of its own, parts follow between lines of `--boundary`.
    boundary: Option<String>,
}

/// Cuts the bytes of a connection into events. It never waits: bytes go in as they come, and
/// events come out as soon as they are complete.
#[derive(Default)]
pub struct Framer {
    buf: BytesMut,
    head: Option<Head>,
    out: VecDeque<Event>,
    codec: Option<Codec>,
    status: Status,
    /// A connection for recordings: replies are told with `Position` and `End`.
    playback: bool,
    /// The connection of a microphone: sound is told, not passed over.
    sound: bool,
    /// The connection of a metadata device: its packets are told, not passed over.
    metadata: bool,
    /// Inside a multipart reply: the line that starts a part.
    multi: Option<String>,
    /// The body that is waited for ends a reply.
    last: bool,
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

/// The text of `<tag>…</tag>`, whatever case the tag is written in; `name` is given in small letters.
pub(crate) fn tag(xml: &str, name: &str) -> Option<String> {
    let low = xml.to_ascii_lowercase();
    let open = format!("<{name}>");
    let from = low.find(&open)? + open.len();
    let to = from + low[from..].find(&format!("</{name}>"))?;
    Some(xml[from..to].trim().to_string())
}

/// The value of an attribute inside one element.
fn attribute<'a>(element: &'a str, name: &str) -> Option<&'a str> {
    let from = element.find(&format!(" {name}=\""))? + name.len() + 3;
    Some(&element[from..from + element[from..].find('"')?])
}

fn be16(b: &[u8], at: usize) -> u16 {
    u16::from_be_bytes([b[at], b[at + 1]])
}

impl Framer {
    #[cfg(test)]
    pub fn feed(&mut self, bytes: &[u8]) {
        self.buf.extend_from_slice(bytes);
    }

    /// The next event, or None when more bytes are needed. An error is a stream that cannot be
    /// followed any further.
    pub fn next(&mut self) -> Result<Option<Event>, String> {
        loop {
            if let Some(event) = self.out.pop_front() {
                return Ok(Some(event));
            }
            if self.head.is_none() {
                // After a picture there may be an empty line that belongs to nothing.
                let stray = self.buf.iter().take_while(|b| matches!(b, b'\r' | b'\n')).count();
                self.buf.advance(stray);
                let Some(end) = find(&self.buf[..self.buf.len().min(MAX_HEADER)], b"\r\n\r\n") else {
                    if self.buf.len() >= MAX_HEADER {
                        return Err(format!("The recording server sent a header of more than {MAX_HEADER} bytes."));
                    }
                    return Ok(None);
                };
                let text = String::from_utf8_lossy(&self.buf[..end]).into_owned();
                self.buf.advance(end + 4);
                match text.as_bytes()[0] {
                    b'<' => self.xml(&text),
                    b'I' => {
                        let mut head = Self::head(&text)?;
                        if self.playback {
                            self.out.push_back(Event::Position { request: head.request, prev: head.prev, current: head.current, next: head.next });
                        }
                        match head.boundary.take() {
                            Some(boundary) => {
                                self.out.extend(head.mask.map(Event::Mask));
                                self.multi = Some(format!("--{boundary}"));
                            }
                            None => (self.head, self.last) = (Some(head), self.playback),
                        }
                    }
                    // A part of a group of pictures, or the line that ends the group.
                    b'-' => {
                        if let Some(start) = self.multi.clone().filter(|start| text.starts_with(start.as_str())) {
                            if text[start.len()..].starts_with("--") {
                                self.multi = None;
                                self.out.push_back(Event::End);
                            } else {
                                // The time of a part is the one in its packet, not that of the group.
                                self.head = Some(Head { current: 0, ..Self::head(&text)? });
                            }
                        }
                    }
                    _ => {}
                }
                continue;
            }
            let length = self.head.as_ref().map_or(0, |h| h.length);
            if self.buf.len() < length {
                self.buf.reserve(length - self.buf.len());
                return Ok(None);
            }
            let Some(head) = self.head.take() else { continue };
            let body = self.buf.split_to(length).freeze();
            if let Some(mask) = head.mask {
                self.out.push_back(Event::Mask(mask));
            }
            if let Some(event) = self.picture(head.current, body)? {
                self.out.push_back(event);
            }
            if std::mem::take(&mut self.last) {
                self.out.push_back(Event::End);
            }
        }
    }

    /// The lines before a picture: `Key: Value`, the key in any case, cut at the first colon.
    fn head(text: &str) -> Result<Head, String> {
        let mut head = Head { length: 0, current: 0, mask: None, request: 0, prev: 0, next: 0, boundary: None };
        for line in text.lines() {
            let Some((key, value)) = line.split_once(':') else { continue };
            let value = value.trim();
            match key.trim().to_ascii_lowercase().as_str() {
                "content-length" => head.length = value.parse().map_err(|_| format!("The recording server sent a picture with the length '{}'.", value.chars().take(40).collect::<String>()))?,
                "current" => head.current = value.parse().unwrap_or(0),
                "prev" => head.prev = value.parse().unwrap_or(0),
                "next" => head.next = value.parse().unwrap_or(0),
                "requestid" => head.request = value.parse().unwrap_or(0),
                "content-type" if value.to_ascii_lowercase().starts_with("multipart/") => {
                    let from = value.to_ascii_lowercase().find("boundary=").map(|at| at + 9);
                    head.boundary = from.map(|at| value[at..].split(';').next().unwrap_or("").trim().trim_matches('"').to_string()).filter(|b| !b.is_empty() && b.len() <= 200);
                }
                "privacymask" => head.mask = Some(value.to_string()),
                _ => {}
            }
        }
        if head.length == 1 || head.length > MAX_FRAME {
            return Err(format!("The recording server announced a picture of {} bytes; at most {MAX_FRAME} are taken.", head.length));
        }
        Ok(head)
    }

    /// `methodresponse` and `livepackage`. Anything else in XML is passed over.
    fn xml(&mut self, text: &str) {
        let low = text.to_ascii_lowercase();
        if low.contains("<livepackage") {
            for element in low.split("<statusitem").skip(1) {
                let element = element.split('>').next().unwrap_or("");
                let (Some(id), Some(value)) = (attribute(element, "id"), attribute(element, "value")) else { continue };
                let on = value.trim() == "1";
                match id.trim() {
                    "1" => self.status.started = on,
                    "2" => self.status.motion = on,
                    "3" => self.status.recording = on,
                    "5" => self.status.connection_lost = on,
                    "6" => self.status.db_fail = on,
                    "7" => self.status.disk_low = on,
                    "100" if on => self.status.started = false,
                    _ => {}
                }
            }
            self.out.push_back(Event::Status(self.status));
        } else if low.contains("<methodresponse") {
            let connected = tag(text, "connected").map(|c| c.eq_ignore_ascii_case("yes"));
            self.out.push_back(Event::Reply { method: tag(text, "methodname").unwrap_or_default().to_ascii_lowercase(), connected, reason: tag(text, "errorreason").unwrap_or_default() });
        }
    }

    /// What a body is, told from its first bytes and not from the `Content-type` before it.
    fn picture(&mut self, current: u64, body: Bytes) -> Result<Option<Event>, String> {
        if body.len() < 2 {
            return Ok(None);
        }
        if body[..2] == [0xFF, 0xD8] {
            return Ok(Some(Event::Jpeg { timestamp_ms: current, data: body }));
        }
        let kind = be16(&body, 0);
        if kind == 0x0020 && self.sound && body.len() > SOUND_HEADER {
            let four = |at: usize| u32::from_be_bytes([body[at], body[at + 1], body[at + 2], body[at + 3]]);
            let total = four(2) as usize;
            let end = if total > SOUND_HEADER && total <= body.len() { total } else { body.len() };
            return Ok(Some(Event::Sound(Sound {
                codec: be16(&body, 6),
                sub: be16(&body, 30),
                channels: body[24],
                bits: body[25],
                rate: four(26),
                timestamp_ms: u64::from(four(12)) << 32 | u64::from(four(16)),
                data: body.slice(SOUND_HEADER..end),
            })));
        }
        if kind == 0x0030 && self.metadata && body.len() > METADATA_HEADER {
            let total = u32::from_be_bytes([body[2], body[3], body[4], body[5]]) as usize;
            let end = if total > METADATA_HEADER && total <= body.len() { total } else { body.len() };
            let time = u64::from_be_bytes([body[12], body[13], body[14], body[15], body[16], body[17], body[18], body[19]]);
            return Ok(Some(Event::Metadata { timestamp_ms: if time > 0 { time } else { current }, data: body.slice(METADATA_HEADER..end) }));
        }
        if kind != 0x0010 {
            return Ok(Some(Event::Skipped(kind)));
        }
        if body.len() < VIDEO_HEADER {
            return Err(format!("The recording server sent a video packet of {} bytes, less than its own header.", body.len()));
        }
        let total = u32::from_be_bytes([body[2], body[3], body[4], body[5]]) as usize;
        let payload = if total > VIDEO_HEADER && total <= body.len() { total - VIDEO_HEADER } else { body.len() - VIDEO_HEADER };
        if payload == 0 {
            return Ok(None);
        }
        let (code, flags) = (be16(&body, 6), be16(&body, 10));
        let pictured = u64::from_be_bytes([body[20], body[21], body[22], body[23], body[24], body[25], body[26], body[27]]);
        let timestamp_ms = if current > 0 { current } else { pictured };
        let data = body.slice(VIDEO_HEADER..VIDEO_HEADER + payload);
        if code == 0x0001 || data.starts_with(&[0xFF, 0xD8]) {
            if self.playback && is_lock(&data) {
                return Ok(Some(Event::Locked));
            }
            return Ok(Some(Event::Jpeg { timestamp_ms, data }));
        }
        // The code says H.264 or H.265; which of the two is taken from the parameter sets, because
        // a switch to another stream of the camera can change it in the middle.
        let codec = match code {
            0x000A | 0x000E => match h26x::sniff(&data) {
                Some(seen) => {
                    self.codec = Some(seen);
                    seen
                }
                None => self.codec.unwrap_or(if code == 0x000A { Codec::H264 } else { Codec::H265 }),
            },
            0x000F => Codec::Av1,
            other => Codec::Other(other),
        };
        let key = match codec {
            Codec::H264 | Codec::H265 | Codec::Av1 => h26x::is_key(&data, codec),
            _ => flags & 1 == 1,
        };
        Ok(Some(Event::Frame { codec, key, timestamp_ms, data }))
    }
}

/// A GenericByteData audio stream packet around one piece of sound, as a speaker takes it ([D]);
/// `sequence` counts the packets.
pub fn sound_packet(sound: &Sound, sequence: u16) -> Vec<u8> {
    let width = (usize::from(sound.bits / 8) * usize::from(sound.channels)).max(1);
    let mut out = Vec::with_capacity(SOUND_HEADER + sound.data.len());
    out.extend_from_slice(&[0x00, 0x20]);
    out.extend_from_slice(&((SOUND_HEADER + sound.data.len()) as u32).to_be_bytes());
    out.extend_from_slice(&sound.codec.to_be_bytes());
    out.extend_from_slice(&sequence.to_be_bytes());
    out.extend_from_slice(&[0, 0]);
    out.extend_from_slice(&sound.timestamp_ms.to_be_bytes());
    // Samples of each channel.
    out.extend_from_slice(&((sound.data.len() / width) as u32).to_be_bytes());
    out.extend_from_slice(&[sound.channels, sound.bits]);
    out.extend_from_slice(&sound.rate.to_be_bytes());
    out.extend_from_slice(&sound.sub.to_be_bytes());
    out.extend_from_slice(&[0; 10]);
    out.extend_from_slice(&sound.data);
    out
}

// ---------- the requests

/// What the recording server is asked to send.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Picture {
    /// What the camera sends, as it is.
    Raw,
    /// Every picture converted to JPEG by the recording server, at most this wide and high.
    Jpeg { width: u32, height: u32 },
}

fn method_call(id: u32, method: &str, body: &str) -> String {
    format!("<?xml version=\"1.0\" encoding=\"utf-8\"?><methodcall><requestid>{id}</requestid><methodname>{method}</methodname>{body}</methodcall>\r\n\r\n")
}

fn connect_param(camera: &str, token: &str) -> String {
    format!("<connectparam>id={}&amp;connectiontoken={}</connectparam>", xml_escape(camera), xml_escape(token))
}

/// What `connect` declares the client can do, before `<connectparam>`: parts of a group of pictures
/// (recordings), and that the client paints the privacy mask itself (`privacy`; version 2 tells
/// liftable areas from permanent ones, version 1 said all of them as permanent, [M] 2026 R2).
fn capabilities(multipart: bool, privacy: bool) -> String {
    let mut out = String::new();
    if multipart {
        out.push_str("<multipartdata>yes</multipartdata>");
    }
    if privacy {
        out.push_str("<privacymask>yes</privacymask><privacymaskversion>2</privacymaskversion>");
    }
    if out.is_empty() { out } else { format!("<clientcapabilities>{out}</clientcapabilities>") }
}

fn connect_with(camera: &str, token: &str, picture: Picture, capabilities: &str) -> String {
    let how = match picture {
        Picture::Raw => "<alwaysstdjpeg>no</alwaysstdjpeg>".to_string(),
        Picture::Jpeg { width, height } => format!("<alwaysstdjpeg>yes</alwaysstdjpeg><transcode><allframes>yes</allframes><width>{width}</width><height>{height}</height><keepaspectratio>yes</keepaspectratio><allowupsizing>no</allowupsizing></transcode>"),
    };
    method_call(0, "connect", &format!("<username>a</username><password>a</password><cameraid>{}</cameraid>{how}{capabilities}{}", xml_escape(camera), connect_param(camera, token)))
}

/// `connect`: the user name and password must be there but mean nothing; the token decides.
pub fn connect_xml(camera: &str, token: &str, picture: Picture, privacy: bool) -> String {
    connect_with(camera, token, picture, &capabilities(false, privacy))
}

/// `live`. With `hint` the recording server picks the smallest stream of the camera that still
/// covers that size. It is said once: saying it again can make the streams swing back and forth.
pub fn live_xml(id: u32, picture: Picture, hint: Option<(u32, u32)>) -> String {
    let rate = if picture == Picture::Raw { 100 } else { 75 };
    let adaptive = hint.map(|(w, h)| format!("<adaptivestreaming><resolution><widthhint>{w}</widthhint><heighthint>{h}</heighthint></resolution></adaptivestreaming>")).unwrap_or_default();
    method_call(id, "live", &format!("<compressionrate>{rate}</compressionrate><sendinitialimage>yes</sendinitialimage><attributes framerate=\"full\" motiononly=\"no\"/>{adaptive}"))
}

/// `connect` for recordings: the camera's own video comes as groups of pictures in parts
/// (`multipartdata`); as JPEG it is one picture per request, without parts.
pub fn connect_playback_xml(camera: &str, token: &str, picture: Picture, privacy: bool) -> String {
    connect_with(camera, token, picture, &capabilities(picture == Picture::Raw, privacy))
}

/// `goto`: the group of pictures that holds this time, or the last one before it.
pub fn goto_xml(id: u32, time_ms: u64) -> String {
    method_call(id, "goto", &format!("<time>{time_ms}</time>"))
}

/// `next`: the group after the one where the connection is. An export reads a span with `goto`
/// and then this (export.rs).
pub fn next_xml(id: u32) -> String {
    method_call(id, "next", "")
}

/// `connectupdate`: a renewed token for a connection that is open.
pub fn update_xml(id: u32, camera: &str, token: &str) -> String {
    method_call(id, "connectupdate", &connect_param(camera, token))
}

// ---------- the connection

/// What a connection is made of: a TCP socket, or TLS on one.
pub trait Io: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Io for T {}

/// Why a recording server could not be reached.
#[derive(Debug)]
pub struct DialError {
    pub timed_out: bool,
    pub why: String,
}

/// Opens the socket to one of `addresses`, and TLS on it when the recording server encrypts.
/// The certificate is checked against `host`, the name the recording server publishes, also
/// when it is reached by another address; `trust` is the decision of the connection settings.
pub async fn dial(addresses: &[SocketAddr], host: &str, tls: bool, trust: Trust, within: Duration) -> Result<Box<dyn Io>, DialError> {
    let failed = |why: String| DialError { timed_out: false, why };
    let opening = async {
        let tcp = tokio::net::TcpStream::connect(addresses).await.map_err(|e| failed(e.to_string()))?;
        let _ = tcp.set_nodelay(true);
        if !tls {
            return Ok(Box::new(tcp) as Box<dyn Io>);
        }
        let connector = tokio_native_tls::native_tls::TlsConnector::builder()
            .danger_accept_invalid_certs(trust.accept_untrusted)
            .danger_accept_invalid_hostnames(trust.accept_untrusted)
            .build()
            .map_err(|e| failed(format!("could not set up the encryption: {e}")))?;
        let secure = tokio_native_tls::TlsConnector::from(connector).connect(host, tcp).await.map_err(|e| failed(e.to_string()))?;
        Ok(Box::new(secure) as Box<dyn Io>)
    };
    tokio::time::timeout(within, opening).await.unwrap_or_else(|_| Err(DialError { timed_out: true, why: "no answer".into() }))
}

/// One connection to a recording server for one camera.
pub struct Client {
    io: Box<dyn Io>,
    framer: Framer,
    camera: String,
    picture: Picture,
    /// Declares the capability `privacymask`: the pictures come unmasked, the mask in a header.
    privacy: bool,
    request: u32,
    closed: Option<String>,
}

/// One answer of a connection for recordings: a group of pictures (one picture as JPEG).
#[derive(Debug, Default, PartialEq)]
pub struct Group {
    pub request: u32,
    pub prev: u64,
    pub current: u64,
    pub next: u64,
    pub mask: Option<String>,
    /// The role of the user may not play it now: its time limits, kept by the recording server.
    pub locked: bool,
    /// `Frame`, `Jpeg`, `Sound` and `Metadata` events, in the order they came.
    pub pictures: Vec<Event>,
}

impl Client {
    pub fn new(io: Box<dyn Io>, camera: &str, picture: Picture) -> Client {
        Client { io, framer: Framer::default(), camera: camera.to_string(), picture, privacy: true, request: 0, closed: None }
    }

    /// A connection for recordings: `live` is never asked on it.
    pub fn playback(io: Box<dyn Io>, camera: &str, picture: Picture) -> Client {
        Client { framer: Framer { playback: true, ..Framer::default() }, ..Client::new(io, camera, picture) }
    }

    /// A connection for recordings that are written into a file: it does not declare that it masks
    /// pictures itself, so a masked camera never sends it an unmasked one.
    pub fn export(io: Box<dyn Io>, camera: &str, picture: Picture) -> Client {
        Client { privacy: false, ..Client::playback(io, camera, picture) }
    }

    /// A connection for a microphone, live (`listen`) or for what was recorded of it (`goto`).
    pub fn sound(io: Box<dyn Io>, microphone: &str, recorded: bool) -> Client {
        Client { framer: Framer { playback: recorded, sound: true, ..Framer::default() }, privacy: false, ..Client::new(io, microphone, Picture::Raw) }
    }

    /// A connection for what was recorded of a metadata device (`goto`).
    pub fn metadata(io: Box<dyn Io>, device: &str) -> Client {
        Client { framer: Framer { playback: true, metadata: true, ..Framer::default() }, privacy: false, ..Client::new(io, device, Picture::Raw) }
    }

    /// A connection for what a metadata device sends as it comes (`listen`). [M] 2026 R2: `connect` without
    /// `multipartdata`, then `live`; the first packet follows at once, and a status every few seconds.
    pub fn metadata_live(io: Box<dyn Io>, device: &str) -> Client {
        Client { framer: Framer { metadata: true, ..Framer::default() }, privacy: false, ..Client::new(io, device, Picture::Raw) }
    }

    /// Asks a microphone for its sound, or a metadata device for its packets, as they come.
    pub async fn listen(&mut self) -> Result<(), String> {
        self.request += 1;
        self.write(method_call(self.request, "live", "<sendinitialimage>no</sendinitialimage>")).await
    }

    /// Asks for the group of pictures at a time. Answers the number of the request.
    pub async fn goto(&mut self, time_ms: u64) -> Result<u32, String> {
        self.request += 1;
        self.write(goto_xml(self.request, time_ms)).await.map(|_| self.request)
    }

    /// Asks for the group after the one it is at. Answers the number of the request.
    pub async fn following(&mut self) -> Result<u32, String> {
        self.request += 1;
        self.write(next_xml(self.request)).await.map(|_| self.request)
    }

    /// The answer to request `id`: answers to earlier requests that were not waited for are
    /// passed over. Dropped while it waits, what it read so far is lost, and the next call
    /// goes on with the answer after it. The error is the end of the connection.
    ///
    /// `silence` is how long the recording server may say nothing, counted anew from everything that comes: a long
    /// group that is still coming is waited for, up to `GROUP_WITHIN` and the limits of a group. `None` when nothing
    /// of the answer came in that time, which is what a recording server does when there is nothing recorded;
    /// `SILENT` when the answer had begun.
    pub async fn group(&mut self, id: u32, silence: Duration) -> Result<Option<Group>, String> {
        let mut group: Option<Group> = None;
        let mut held = 0usize;
        let until = tokio::time::Instant::now() + GROUP_WITHIN;
        let mut began = false;
        loop {
            let Ok(event) = tokio::time::timeout_at((tokio::time::Instant::now() + silence).min(until), self.next()).await else {
                if !began {
                    return Ok(None);
                }
                // What follows on this connection belongs to the answer that was given up.
                self.closed = Some(SILENT.into());
                return Err(SILENT.into());
            };
            match event {
                Event::Position { request, prev, current, next } => {
                    began |= request >= id;
                    (group, held) = (Some(Group { request, prev, current, next, ..Group::default() }), 0);
                }
                Event::Mask(mask) => {
                    if let Some(g) = group.as_mut() {
                        g.mask = Some(mask);
                    }
                }
                Event::Locked => {
                    if let Some(g) = group.as_mut() {
                        g.locked = true;
                    }
                }
                picture @ (Event::Frame { .. } | Event::Jpeg { .. } | Event::Sound(_) | Event::Metadata { .. }) => {
                    if let Some(g) = group.as_mut() {
                        held += match &picture {
                            Event::Frame { data, .. } | Event::Jpeg { data, .. } | Event::Metadata { data, .. } => data.len(),
                            Event::Sound(sound) => sound.data.len(),
                            _ => 0,
                        };
                        if held > MAX_GROUP || g.pictures.len() >= MAX_GROUP_PICTURES {
                            // What follows on this connection belongs to the answer that was given up: it is of no use any more.
                            let why = too_large();
                            self.closed = Some(why.clone());
                            return Err(why);
                        }
                        g.pictures.push(picture);
                    }
                }
                Event::End => match group.take() {
                    Some(g) if g.request >= id => return Ok(Some(g)),
                    _ => {}
                },
                Event::Reply { connected: Some(false), reason, .. } => return Err(format!("The recording server did not take the renewed token: {reason}")),
                Event::Closed(why) => return Err(why),
                _ => {}
            }
        }
    }

    async fn write(&mut self, xml: String) -> Result<(), String> {
        let writing = async {
            self.io.write_all(xml.as_bytes()).await?;
            self.io.flush().await
        };
        match tokio::time::timeout(WRITE_WITHIN, writing).await {
            Ok(Ok(())) => Ok(()),
            Ok(Err(e)) => Err(format!("The connection to the recording server broke: {e}")),
            Err(_) => Err("The recording server does not take requests any more.".into()),
        }
    }

    /// Sends `connect` and waits for its answer. `Ok(Err(reason))` is the recording server
    /// saying no; `Err` is a connection that did not get that far.
    pub async fn connect(&mut self, token: &str) -> Result<Result<(), String>, String> {
        self.write(if self.framer.playback { connect_playback_xml(&self.camera, token, self.picture, self.privacy) } else { connect_xml(&self.camera, token, self.picture, self.privacy) }).await?;
        loop {
            match self.next().await {
                Event::Reply { connected: Some(true), .. } => return Ok(Ok(())),
                Event::Reply { reason, .. } => return Ok(Err(if reason.is_empty() { "authentication rejected".into() } else { reason })),
                Event::Closed(why) => return Err(why),
                _ => {}
            }
        }
    }

    /// Asks for the live pictures. There is no answer to wait for: pictures follow, or nothing.
    pub async fn live(&mut self, hint: Option<(u32, u32)>) -> Result<(), String> {
        self.request += 1;
        self.write(live_xml(self.request, self.picture, hint)).await
    }

    /// Hands the open connection a renewed token. The answer comes among the pictures.
    pub async fn update_token(&mut self, token: &str) -> Result<(), String> {
        self.request += 1;
        self.write(update_xml(self.request, &self.camera, token)).await
    }

    /// The next thing the recording server sent. Can be dropped while it waits without losing
    /// anything. After `Closed` it answers `Closed` again.
    pub async fn next(&mut self) -> Event {
        loop {
            if let Some(why) = &self.closed {
                return Event::Closed(why.clone());
            }
            match self.framer.next() {
                Ok(Some(event)) => return event,
                Ok(None) => {}
                Err(why) => {
                    self.closed = Some(why);
                    continue;
                }
            }
            if self.framer.buf.capacity() - self.framer.buf.len() < 16 * 1024 {
                self.framer.buf.reserve(64 * 1024);
            }
            match self.io.read_buf(&mut self.framer.buf).await {
                Ok(0) => self.closed = Some("The recording server closed the connection.".into()),
                Ok(_) => {}
                Err(e) => self.closed = Some(format!("The connection to the recording server broke: {e}")),
            }
        }
    }
}

/// Byte samples for the tests here and in live.rs. They are constructed after the protocol and
/// after what a real XProtect 26.2 sent, not captured, except the bytes a test names as real.
#[cfg(test)]
pub mod samples {
    /// The first 32 bytes of the first key frame a real XProtect 26.2 sent (captured): type
    /// 0x0010, length 579662, H.264, sequence 0x9BF6, key frame, both times 1796888747215.
    pub const REAL_HEADER: [u8; 32] = [0x00, 0x10, 0x00, 0x08, 0xD8, 0x4E, 0x00, 0x0A, 0x9B, 0xF6, 0x00, 0x01, 0x00, 0x00, 0x01, 0xA2, 0x5E, 0xEA, 0x5C, 0xCF, 0x00, 0x00, 0x01, 0xA2, 0x5E, 0xEA, 0x5C, 0xCF, 0x00, 0x00, 0x00, 0x00];
    pub const REAL_TIME: u64 = 1796888747215;

    /// A GenericByteData video packet around one picture.
    pub fn video(code: u16, key: bool, time: u64, payload: &[u8]) -> Vec<u8> {
        let mut out = vec![0x00, 0x10];
        out.extend_from_slice(&((payload.len() + 32) as u32).to_be_bytes());
        out.extend_from_slice(&code.to_be_bytes());
        out.extend_from_slice(&[0, 7, 0, key as u8]);
        out.extend_from_slice(&time.to_be_bytes());
        out.extend_from_slice(&time.to_be_bytes());
        out.extend_from_slice(&[0; 4]);
        out.extend_from_slice(payload);
        out
    }

    /// A GenericByteData audio stream packet, after Milestone's documentation.
    pub fn sound(codec: u16, sub: u16, rate: u32, time: u64, payload: &[u8]) -> Vec<u8> {
        super::sound_packet(&super::Sound { codec, sub, channels: 1, bits: 16, rate, timestamp_ms: time, data: payload.to_vec().into() }, 7)
    }

    /// A GenericByteData metadata packet, as a real XProtect 26.2 sent it.
    pub fn metadata(time: u64, xml: &str) -> Vec<u8> {
        let mut out = vec![0x00, 0x30];
        out.extend_from_slice(&((xml.len() + 32) as u32).to_be_bytes());
        out.extend_from_slice(&[0, 3, 0, 0xF4, 0, 0]);
        out.extend_from_slice(&time.to_be_bytes());
        out.extend_from_slice(&[0; 12]);
        out.extend_from_slice(xml.as_bytes());
        out
    }

    /// An `ImageResponse` as the recording server writes it, with `extra` header lines.
    pub fn response(time: u64, extra: &str, body: &[u8]) -> Vec<u8> {
        let kind = if body.starts_with(&[0xFF, 0xD8]) { "image/jpeg" } else { "application/x-genericbytedata-octet-stream" };
        let mut out = format!("ImageResponse\r\nRequestId: 1\r\n{extra}Prev: 0\r\nCurrent: {time}\r\nNext: 0\r\nContent-length: {}\r\nContent-type: {kind}\r\n\r\n", body.len()).into_bytes();
        out.extend_from_slice(body);
        out
    }

    /// A group of pictures as a real XProtect 26.2 answers `goto` and `next` on a connection that
    /// declared `multipartdata` (the lines are captured, the pictures are not): no length outside,
    /// one inside each part, `--boundary--` and an empty line at the end.
    pub fn group(request: u32, prev: u64, current: u64, next: u64, mask: &str, packets: &[Vec<u8>]) -> Vec<u8> {
        const B: &str = "m01e2N864aE6895X49a7T8a01s";
        let mut out = format!("ImageResponse\r\nRequestId: {request}\r\n{mask}Prev: {prev}\r\nCurrent: {current}\r\nNext: {next}\r\nContent-type: multipart/related; boundary={B}; type=\"application/x-genericbytedata-octet-stream\"\r\n\r\n").into_bytes();
        for (i, packet) in packets.iter().enumerate() {
            out.extend(format!("{}--{B}\r\nContent-length: {}\r\nContent-type: application/x-genericbytedata-octet-stream\r\n\r\n", if i == 0 { "" } else { "\r\n" }, packet.len()).into_bytes());
            out.extend_from_slice(packet);
        }
        out.extend(format!("\r\n--{B}--\r\n\r\n").into_bytes());
        out
    }

    /// The status package as a real XProtect 26.2 writes it.
    pub fn status(started: bool, motion: bool, recording: bool, lost: bool) -> Vec<u8> {
        let items: String = [(1, started), (2, motion), (3, recording), (5, lost), (8, false)].iter().map(|(id, on)| format!("<statusitem id=\"{id}\" value=\"{}\" />", *on as u8)).collect();
        format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?><livepackage><status><statustime>1796888747300</statustime>{items}</status></livepackage>\r\n\r\n").into_bytes()
    }

    pub fn reply(method: &str, connected: bool, reason: &str) -> Vec<u8> {
        format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?><methodresponse><requestid>0</requestid><methodname>{method}</methodname><connected>{}</connected><errorreason>{reason}</errorreason><alwaysstdjpeg>no</alwaysstdjpeg></methodresponse>\r\n\r\n", if connected { "yes" } else { "no" }).into_bytes()
    }

    /// A JPEG with nothing in it but its size.
    pub fn jpeg(width: u16, height: u16, fill: usize) -> Vec<u8> {
        let mut out = vec![0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x04, 0x4A, 0x46, 0xFF, 0xC0, 0x00, 0x0B, 0x08];
        out.extend_from_slice(&height.to_be_bytes());
        out.extend_from_slice(&width.to_be_bytes());
        out.extend_from_slice(&[0x01, 0x01, 0x11, 0x00]);
        out.extend(vec![0x55; fill]);
        out.extend_from_slice(&[0xFF, 0xD9]);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::samples::*;
    use super::*;
    use crate::h26x::samples::{h264_delta, h264_key};

    fn all(framer: &mut Framer) -> Vec<Event> {
        let mut out = vec![];
        while let Some(event) = framer.next().unwrap() {
            out.push(event);
        }
        out
    }

    fn events(bytes: &[u8]) -> Vec<Event> {
        let mut framer = Framer::default();
        framer.feed(bytes);
        all(&mut framer)
    }

    /// What a recording server sends after `connect` and `live`: the reply, a status, a key
    /// frame with the mask header, an empty line that belongs to nothing, a small picture, a
    /// status, a JPEG, a block that is no picture, and a reply among the pictures.
    fn conversation() -> (Vec<u8>, Vec<Event>) {
        let key = h264_key(1920, 1080, 700);
        let delta = h264_delta(300);
        let picture = jpeg(640, 360, 200);
        let mut bytes = reply("connect", true, "Success");
        bytes.extend(status(true, false, true, false));
        bytes.extend(response(REAL_TIME, "PrivacyMask: none\r\n", &video(0x000A, true, REAL_TIME, &key)));
        bytes.extend(b"\r\n\r\n");
        bytes.extend(response(REAL_TIME + 30, "", &video(0x000A, false, REAL_TIME + 30, &delta)));
        bytes.extend(status(true, true, true, false));
        bytes.extend(response(REAL_TIME + 60, "", &picture));
        bytes.extend(b"\r\n");
        bytes.extend(response(REAL_TIME + 90, "", &[0x00, 0x20, 1, 2, 3, 4, 5, 6]));
        bytes.extend(reply("connectupdate", true, ""));
        let expected = vec![
            Event::Reply { method: "connect".into(), connected: Some(true), reason: "Success".into() },
            Event::Status(Status { started: true, recording: true, ..Status::default() }),
            Event::Mask("none".into()),
            Event::Frame { codec: Codec::H264, key: true, timestamp_ms: REAL_TIME, data: key.into() },
            Event::Frame { codec: Codec::H264, key: false, timestamp_ms: REAL_TIME + 30, data: delta.into() },
            Event::Status(Status { started: true, motion: true, recording: true, ..Status::default() }),
            Event::Jpeg { timestamp_ms: REAL_TIME + 60, data: picture.into() },
            Event::Skipped(0x0020),
            Event::Reply { method: "connectupdate".into(), connected: Some(true), reason: String::new() },
        ];
        (bytes, expected)
    }

    #[test]
    fn a_conversation_is_cut_into_its_events() {
        let (bytes, expected) = conversation();
        assert_eq!(events(&bytes), expected);
    }

    #[test]
    fn the_events_are_the_same_wherever_the_bytes_are_cut() {
        let (bytes, expected) = conversation();
        // Cut in two at every byte.
        for cut in 0..=bytes.len() {
            let mut framer = Framer::default();
            framer.feed(&bytes[..cut]);
            let mut seen = all(&mut framer);
            framer.feed(&bytes[cut..]);
            seen.extend(all(&mut framer));
            assert_eq!(seen, expected, "cut at {cut}");
        }
        // And arriving in pieces of every small size, down to byte by byte.
        for size in [1, 2, 3, 5, 7, 31, 33, 100] {
            let mut framer = Framer::default();
            let mut seen = vec![];
            for piece in bytes.chunks(size) {
                framer.feed(piece);
                seen.extend(all(&mut framer));
            }
            assert_eq!(seen, expected, "pieces of {size}");
        }
    }

    #[test]
    fn sound_is_told_on_the_connection_of_a_microphone_only() {
        let bytes = response(5, "", &sound(0x0003, 2, 8000, REAL_TIME, &[1, 2, 3]));
        assert_eq!(events(&bytes), vec![Event::Skipped(0x0020)]);
        let mut framer = Framer { sound: true, ..Framer::default() };
        framer.feed(&bytes);
        framer.feed(&response(6, "", &sound(0x0003, 2, 8000, 6, &[])));
        let told = Event::Sound(Sound { codec: 3, sub: 2, channels: 1, bits: 16, rate: 8000, timestamp_ms: REAL_TIME, data: Bytes::from_static(&[1, 2, 3]) });
        assert_eq!(all(&mut framer), vec![told, Event::Skipped(0x0020)]);
    }

    #[test]
    fn the_real_header_of_a_key_frame_is_read() {
        // The header is real; the picture behind it is constructed and much shorter than the
        // 579630 bytes the header announces, so the length of the response decides.
        let key = h264_key(1920, 1080, 100);
        let body = [&REAL_HEADER[..], &key].concat();
        let text = format!("ImageResponse\r\nRequestId: 1\r\nPrivacyMask: none\r\nPrev: 0\r\nCurrent: {REAL_TIME}\r\nNext: 0\r\nContent-length: {}\r\nContent-type: application/x-genericbytedata-octet-stream\r\n\r\n", body.len());
        let seen = events(&[text.as_bytes(), &body].concat());
        assert_eq!(seen, vec![Event::Mask("none".into()), Event::Frame { codec: Codec::H264, key: true, timestamp_ms: REAL_TIME, data: key.clone().into() }]);
        // Without `Current` the time of the picture in the packet itself is taken.
        let text = format!("ImageResponse\r\nContent-length: {}\r\n\r\n", body.len());
        assert_eq!(events(&[text.as_bytes(), &body].concat()), vec![Event::Frame { codec: Codec::H264, key: true, timestamp_ms: REAL_TIME, data: key.into() }]);
    }

    #[test]
    fn header_lines_are_read_in_any_case_and_cut_at_the_first_colon() {
        let picture = jpeg(320, 240, 10);
        let text = format!("ImageResponse\r\nCONTENT-LENGTH:{}\r\ncurrent :  42 \r\nprivacymask: a:b:c\r\nNo colon here\r\n\r\n", picture.len());
        assert_eq!(events(&[text.as_bytes(), &picture].concat()), vec![Event::Mask("a:b:c".into()), Event::Jpeg { timestamp_ms: 42, data: picture.into() }]);
        // No length, or none attached: nothing to show, and the next block is read as usual.
        let mut bytes = b"ImageResponse\r\nCurrent: 5\r\nContent-length: 0\r\n\r\n".to_vec();
        bytes.extend(b"ImageResponse\r\nCurrent: 6\r\n\r\n");
        bytes.extend(status(true, false, false, false));
        assert_eq!(events(&bytes), vec![Event::Status(Status { started: true, ..Status::default() })]);
    }

    #[test]
    fn a_body_is_told_from_its_bytes_not_from_its_type() {
        let time = 1_700_000_000_000;
        // A JPEG on a connection that asked for the camera's own video, announced as video.
        let picture = jpeg(1280, 720, 50);
        let text = format!("ImageResponse\r\nCurrent: {time}\r\nContent-length: {}\r\nContent-type: application/x-genericbytedata-octet-stream\r\n\r\n", picture.len());
        assert_eq!(events(&[text.as_bytes(), &picture].concat()), vec![Event::Jpeg { timestamp_ms: time, data: picture.clone().into() }]);
        // A JPEG inside a video packet.
        assert_eq!(events(&response(time, "", &video(0x0001, true, time, &picture))), vec![Event::Jpeg { timestamp_ms: time, data: picture.into() }]);
        // A codec a browser cannot play keeps its code and the key flag of the packet.
        let seen = events(&response(time, "", &video(0x0080, true, time, &[1, 2, 3, 4])));
        assert_eq!(seen, vec![Event::Frame { codec: Codec::Other(0x0080), key: true, timestamp_ms: time, data: Bytes::from_static(&[1, 2, 3, 4]) }]);
        // Blocks that are no live video are passed over and do not disturb what follows.
        let mut bytes = response(time, "", &[0x00, 0x0A, 9, 9, 9, 9]);
        bytes.extend(response(time, "", &[0x12, 0x34, 0x56]));
        bytes.extend(response(time, "", &video(0x000A, false, time, &h264_delta(3))));
        assert_eq!(events(&bytes), vec![Event::Skipped(0x000A), Event::Skipped(0x1234), Event::Frame { codec: Codec::H264, key: false, timestamp_ms: time, data: h264_delta(3).into() }]);
    }

    #[test]
    fn the_key_frame_is_told_from_the_picture_not_from_the_flag() {
        // The flag says key frame, the picture is none; and the other way round.
        let seen = events(&[response(1, "", &video(0x000A, true, 1, &h264_delta(9))), response(2, "", &video(0x000A, false, 2, &h264_key(640, 480, 9)))].concat());
        assert!(matches!(seen[0], Event::Frame { key: false, .. }) && matches!(seen[1], Event::Frame { key: true, .. }));
        // Pictures before any parameter set take the codec of the packet; after one, the codec seen.
        let h265 = crate::h26x::samples::annex_b(&[&crate::h26x::samples::h265_vps(), &crate::h26x::samples::h265_sps(640, 480), &crate::h26x::samples::h265_pps(), &[0x26, 1, 0xAF]]);
        let later = crate::h26x::samples::annex_b(&[&[0x02, 1, 0xD0]]);
        let bytes = [response(1, "", &video(0x000E, false, 1, &later)), response(2, "", &video(0x000A, true, 2, &h265)), response(3, "", &video(0x000A, false, 3, &later))].concat();
        let codecs: Vec<(Codec, bool)> = events(&bytes).into_iter().map(|e| if let Event::Frame { codec, key, .. } = e { (codec, key) } else { panic!("no picture") }).collect();
        assert_eq!(codecs, vec![(Codec::H265, false), (Codec::H265, true), (Codec::H265, false)]);
    }

    #[test]
    fn status_items_are_kept_until_they_change() {
        let mut framer = Framer::default();
        framer.feed(&status(true, true, true, false));
        assert_eq!(all(&mut framer), vec![Event::Status(Status { started: true, motion: true, recording: true, ..Status::default() })]);
        // A package with only some items, written as in Milestone's documentation.
        framer.feed(b"<?xml version=\"1.0\" encoding=\"UTF-8\"?><livepackage><status><statustime>1</statustime><statusitem id=\"5\" value=\"1\" description=\"Camera connection lost\"/><statusitem id=\"2\" value=\"0\"/><statusitem id=\"6\" value=\"1\"/><statusitem id=\"7\" value=\"1\"/><statusitem id=\"4\" value=\"1\"/></status></livepackage>\r\n\r\n");
        assert_eq!(all(&mut framer), vec![Event::Status(Status { started: true, motion: false, recording: true, connection_lost: true, db_fail: true, disk_low: true })]);
        framer.feed(b"<livepackage><status><statusitem id=\"100\" value=\"1\"/><statusitem id=\"5\" value=\"0\"/></status></livepackage>\r\n\r\n");
        assert_eq!(all(&mut framer), vec![Event::Status(Status { started: false, motion: false, recording: true, connection_lost: false, db_fail: true, disk_low: true })]);
    }

    #[test]
    fn replies_say_yes_or_no_with_the_reason() {
        assert_eq!(events(&reply("connect", false, "Security token invalid")), vec![Event::Reply { method: "connect".into(), connected: Some(false), reason: "Security token invalid".into() }]);
        let other = b"<?xml version=\"1.0\"?><MethodResponse><RequestId>3</RequestId><MethodName>ConnectUpdate</MethodName><Connected>YES</Connected><ErrorReason/></MethodResponse>\r\n\r\n";
        assert_eq!(events(other), vec![Event::Reply { method: "connectupdate".into(), connected: Some(true), reason: String::new() }]);
        // A reply without `connected`, other XML, and lines that are neither XML nor a picture.
        let mut bytes = b"<methodresponse><requestid>2</requestid><methodname>stop</methodname></methodresponse>\r\n\r\n".to_vec();
        bytes.extend(b"<somethingelse/>\r\n\r\nHTTP/1.1 400 Bad Request\r\n\r\n");
        assert_eq!(events(&bytes), vec![Event::Reply { method: "stop".into(), connected: None, reason: String::new() }]);
    }

    #[test]
    fn the_mask_header_comes_before_its_picture() {
        let seen = events(&response(7, "PrivacyMask: 0;0;10;10\r\n", &video(0x000A, true, 7, &h264_key(640, 480, 5))));
        assert_eq!(seen[0], Event::Mask("0;0;10;10".into()));
        assert!(matches!(seen[1], Event::Frame { .. }));
        // A picture without the header says nothing about masks.
        assert!(!events(&response(8, "", &jpeg(8, 8, 1))).iter().any(|e| matches!(e, Event::Mask(_))));
    }

    #[test]
    fn sizes_that_cannot_be_are_refused_without_making_room() {
        let refused = |bytes: &[u8]| {
            let mut framer = Framer::default();
            framer.feed(bytes);
            let result = framer.next();
            assert!(framer.buf.capacity() < 4 * MAX_HEADER, "no room is made for what is refused");
            result.unwrap_err()
        };
        assert!(refused(format!("ImageResponse\r\nContent-length: {}\r\n\r\n", MAX_FRAME + 1).as_bytes()).contains("at most"));
        assert!(refused(b"ImageResponse\r\nContent-length: 99999999999999999999999\r\n\r\n").contains("length"));
        assert!(refused(b"ImageResponse\r\nContent-length: -5\r\n\r\n").contains("length"));
        assert!(refused(b"ImageResponse\r\nContent-length: 1\r\n\r\n").contains("at most"));
        // The largest picture that is taken is waited for.
        let mut framer = Framer::default();
        framer.feed(format!("ImageResponse\r\nContent-length: {MAX_FRAME}\r\n\r\n").as_bytes());
        assert_eq!(framer.next(), Ok(None));
        // A header that never ends.
        assert!(refused(&vec![b'x'; MAX_HEADER]).contains("header"));
        assert!(refused(&[b"<livepackage>".to_vec(), vec![b' '; MAX_HEADER]].concat()).contains("header"));
        let mut framer = Framer::default();
        framer.feed(&vec![b'x'; MAX_HEADER - 1]);
        assert_eq!(framer.next(), Ok(None));
        // A video packet shorter than its own header.
        assert!(refused(&response(1, "", &[0x00, 0x10, 0, 0, 0, 40, 0, 0x0A])).contains("less than its own header"));
        // A packet that claims more than the response holds: the response decides.
        let mut packet = video(0x000A, false, 1, &h264_delta(4));
        packet[2..6].copy_from_slice(&5_000_000u32.to_be_bytes());
        assert_eq!(events(&response(1, "", &packet)), vec![Event::Frame { codec: Codec::H264, key: false, timestamp_ms: 1, data: h264_delta(4).into() }]);
    }

    #[test]
    fn the_requests_are_written_as_the_recording_server_expects_them() {
        let camera = "638bc8f1-cf28-4329-b8e6-5bba37bdb48f";
        assert_eq!(
            connect_xml(camera, "TOKEN#a&b<c#", Picture::Raw, true),
            "<?xml version=\"1.0\" encoding=\"utf-8\"?><methodcall><requestid>0</requestid><methodname>connect</methodname><username>a</username><password>a</password><cameraid>638bc8f1-cf28-4329-b8e6-5bba37bdb48f</cameraid><alwaysstdjpeg>no</alwaysstdjpeg><clientcapabilities><privacymask>yes</privacymask><privacymaskversion>2</privacymaskversion></clientcapabilities><connectparam>id=638bc8f1-cf28-4329-b8e6-5bba37bdb48f&amp;connectiontoken=TOKEN#a&amp;b&lt;c#</connectparam></methodcall>\r\n\r\n"
        );
        let jpeg = connect_xml(camera, "T", Picture::Jpeg { width: 640, height: 640 }, true);
        assert!(jpeg.contains("<alwaysstdjpeg>yes</alwaysstdjpeg><transcode><allframes>yes</allframes><width>640</width><height>640</height><keepaspectratio>yes</keepaspectratio><allowupsizing>no</allowupsizing></transcode><clientcapabilities><privacymask>yes</privacymask><privacymaskversion>2</privacymaskversion></clientcapabilities><connectparam>"));
        assert_eq!(live_xml(1, Picture::Raw, None), "<?xml version=\"1.0\" encoding=\"utf-8\"?><methodcall><requestid>1</requestid><methodname>live</methodname><compressionrate>100</compressionrate><sendinitialimage>yes</sendinitialimage><attributes framerate=\"full\" motiononly=\"no\"/></methodcall>\r\n\r\n");
        assert!(live_xml(1, Picture::Raw, Some((480, 270))).ends_with("<adaptivestreaming><resolution><widthhint>480</widthhint><heighthint>270</heighthint></resolution></adaptivestreaming></methodcall>\r\n\r\n"));
        assert!(live_xml(1, Picture::Jpeg { width: 640, height: 640 }, None).contains("<compressionrate>75</compressionrate>"));
        assert_eq!(update_xml(2, camera, "N&W"), "<?xml version=\"1.0\" encoding=\"utf-8\"?><methodcall><requestid>2</requestid><methodname>connectupdate</methodname><connectparam>id=638bc8f1-cf28-4329-b8e6-5bba37bdb48f&amp;connectiontoken=N&amp;W</connectparam></methodcall>\r\n\r\n");
        // Without the capability nothing is declared at all.
        let plain = connect_xml(camera, "T", Picture::Raw, false);
        assert!(!plain.to_lowercase().contains("privacymask") && !plain.contains("clientcapabilities"));
        assert!(!live_xml(1, Picture::Raw, Some((1, 1))).contains("clientcapabilities"));
    }

    #[tokio::test]
    async fn a_client_talks_to_a_recording_server_over_a_socket() {
        let (near, mut far) = tokio::io::duplex(64 * 1024);
        let server = tokio::spawn(async move {
            let mut asked = vec![0u8; 4096];
            let n = far.read(&mut asked).await.unwrap();
            assert!(String::from_utf8_lossy(&asked[..n]).contains("<methodname>connect</methodname>"));
            far.write_all(&reply("connect", true, "Success")).await.unwrap();
            let mut seen = String::new();
            while !seen.contains("</methodcall>\r\n\r\n") {
                let n = far.read(&mut asked).await.unwrap();
                seen.push_str(&String::from_utf8_lossy(&asked[..n]));
            }
            assert!(seen.contains("<requestid>1</requestid><methodname>live</methodname>"));
            far.write_all(&response(5, "", &video(0x000A, true, 5, &h264_key(640, 480, 2000)))).await.unwrap();
            let mut seen = String::new();
            while !seen.contains("</methodcall>\r\n\r\n") {
                let n = far.read(&mut asked).await.unwrap();
                seen.push_str(&String::from_utf8_lossy(&asked[..n]));
            }
            assert!(seen.contains("<requestid>2</requestid><methodname>connectupdate</methodname>") && seen.contains("connectiontoken=second"));
        });
        let mut client = Client::new(Box::new(near), "638bc8f1-cf28-4329-b8e6-5bba37bdb48f", Picture::Raw);
        assert_eq!(client.connect("first").await, Ok(Ok(())));
        client.live(None).await.unwrap();
        assert!(matches!(client.next().await, Event::Frame { key: true, timestamp_ms: 5, .. }));
        // Waiting for the next event can be given up and taken up again.
        assert!(tokio::time::timeout(Duration::from_millis(30), client.next()).await.is_err());
        client.update_token("second").await.unwrap();
        server.await.unwrap();
        assert!(matches!(client.next().await, Event::Closed(_)));
        assert!(matches!(client.next().await, Event::Closed(_)));
    }

    /// Two answers of a connection for recordings: a group of three pictures with a mask header,
    /// and a group of one. The times of the pictures are their own, not that of the group.
    fn recordings() -> (Vec<u8>, Vec<Event>) {
        let (key, delta) = (h264_key(1920, 1080, 900), h264_delta(200));
        let mut bytes = reply("connect", true, "Success");
        bytes.extend(group(1, 1000, 2000, 3000, "PrivacyMask: none\r\n", &[video(0x000A, true, 2000, &key), video(0x000A, false, 2033, &delta), video(0x000A, false, 2066, &delta)]));
        bytes.extend(group(2, 2000, 3000, 3000, "", &[video(0x000A, true, 3000, &key)]));
        bytes.extend(reply("connectupdate", true, ""));
        let frame = |key_frame: bool, time: u64| Event::Frame { codec: Codec::H264, key: key_frame, timestamp_ms: time, data: if key_frame { key.clone().into() } else { delta.clone().into() } };
        let expected = vec![
            Event::Reply { method: "connect".into(), connected: Some(true), reason: "Success".into() },
            Event::Position { request: 1, prev: 1000, current: 2000, next: 3000 },
            Event::Mask("none".into()),
            frame(true, 2000),
            frame(false, 2033),
            frame(false, 2066),
            Event::End,
            Event::Position { request: 2, prev: 2000, current: 3000, next: 3000 },
            frame(true, 3000),
            Event::End,
            Event::Reply { method: "connectupdate".into(), connected: Some(true), reason: String::new() },
        ];
        (bytes, expected)
    }

    #[test]
    fn a_group_of_pictures_is_read_wherever_the_bytes_are_cut() {
        let (bytes, expected) = recordings();
        for cut in 0..=bytes.len() {
            let mut framer = Framer { playback: true, ..Framer::default() };
            framer.feed(&bytes[..cut]);
            let mut seen = all(&mut framer);
            framer.feed(&bytes[cut..]);
            seen.extend(all(&mut framer));
            assert_eq!(seen, expected, "cut at {cut}");
        }
        for size in [1, 2, 3, 7, 33, 500] {
            let mut framer = Framer { playback: true, ..Framer::default() };
            let mut seen = vec![];
            for piece in bytes.chunks(size) {
                framer.feed(piece);
                seen.extend(all(&mut framer));
            }
            assert_eq!(seen, expected, "pieces of {size}");
        }
    }

    #[test]
    fn a_single_picture_of_a_recording_ends_its_reply_and_live_is_as_before() {
        // As JPEG the recording server sends one picture per request, with a length and no parts.
        let picture = jpeg(640, 360, 30);
        let bytes = format!("ImageResponse\r\nRequestId: 4\r\nPrev: 5\r\nCurrent: 6\r\nNext: 7\r\nContent-length: {}\r\nContent-type: image/jpeg\r\n\r\n", picture.len()).into_bytes();
        let mut framer = Framer { playback: true, ..Framer::default() };
        framer.feed(&[bytes.clone(), picture.clone()].concat());
        assert_eq!(all(&mut framer), vec![Event::Position { request: 4, prev: 5, current: 6, next: 7 }, Event::Jpeg { timestamp_ms: 6, data: picture.clone().into() }, Event::End]);
        // A live connection says nothing of positions, and a line of dashes means nothing to it.
        let mut live = [bytes, picture.clone()].concat();
        live.extend(b"--m01e2N864aE6895X49a7T8a01s--\r\n\r\n");
        assert_eq!(events(&live), vec![Event::Jpeg { timestamp_ms: 6, data: picture.into() }]);
        // A boundary that is too long or empty is no multipart reply; a part without a length holds nothing.
        let mut framer = Framer { playback: true, ..Framer::default() };
        framer.feed(b"ImageResponse\r\nRequestId: 9\r\nContent-type: multipart/related; boundary=B\r\n\r\n--B\r\nContent-type: x\r\n\r\n\r\n--B--\r\n\r\n");
        assert_eq!(all(&mut framer), vec![Event::Position { request: 9, prev: 0, current: 0, next: 0 }, Event::End]);
    }

    #[test]
    fn the_requests_for_recordings_declare_parts_and_never_ask_for_live() {
        let camera = "638bc8f1-cf28-4329-b8e6-5bba37bdb48f";
        let raw = connect_playback_xml(camera, "T&1", Picture::Raw, true);
        assert!(raw.contains("<alwaysstdjpeg>no</alwaysstdjpeg><clientcapabilities><multipartdata>yes</multipartdata><privacymask>yes</privacymask><privacymaskversion>2</privacymaskversion></clientcapabilities><connectparam>id=638bc8f1-cf28-4329-b8e6-5bba37bdb48f&amp;connectiontoken=T&amp;1</connectparam>"));
        let pictures = connect_playback_xml(camera, "T", Picture::Jpeg { width: 640, height: 640 }, true);
        assert!(pictures.contains("<alwaysstdjpeg>yes</alwaysstdjpeg>") && !pictures.contains("multipartdata") && pictures.contains("<clientcapabilities><privacymask>yes</privacymask><privacymaskversion>2</privacymaskversion></clientcapabilities><connectparam>"));
        // An export never says it masks pictures itself: a masked camera sends it no unmasked picture.
        let export = connect_playback_xml(camera, "T", Picture::Raw, false);
        assert!(export.contains("<clientcapabilities><multipartdata>yes</multipartdata></clientcapabilities>") && !export.contains("privacymask"));
        assert_eq!(goto_xml(3, 1796911697192), "<?xml version=\"1.0\" encoding=\"utf-8\"?><methodcall><requestid>3</requestid><methodname>goto</methodname><time>1796911697192</time></methodcall>\r\n\r\n");
        assert!(next_xml(4).contains("<requestid>4</requestid><methodname>next</methodname></methodcall>"));
        for xml in [raw, pictures, goto_xml(1, 1), next_xml(1)] {
            assert!(!xml.contains("<methodname>live<"));
        }
    }

    #[tokio::test]
    async fn a_client_reads_the_group_it_asked_for_and_passes_over_older_answers() {
        let (near, mut far) = tokio::io::duplex(64 * 1024);
        let key = h264_key(640, 480, 50);
        let packet = video(0x000A, true, 2000, &key);
        let server = tokio::spawn(async move {
            let mut asked = vec![0u8; 4096];
            let n = far.read(&mut asked).await.unwrap();
            assert!(String::from_utf8_lossy(&asked[..n]).contains("<multipartdata>yes</multipartdata>"));
            far.write_all(&reply("connect", true, "Success")).await.unwrap();
            let mut seen = String::new();
            while seen.matches("</methodcall>").count() < 2 {
                let n = far.read(&mut asked).await.unwrap();
                seen.push_str(&String::from_utf8_lossy(&asked[..n]));
            }
            assert!(seen.contains("<requestid>1</requestid><methodname>goto</methodname><time>500</time>") && seen.contains("<requestid>2</requestid><methodname>next</methodname>"));
            far.write_all(&group(1, 1000, 1000, 2000, "", &[video(0x000A, true, 1000, &h264_key(640, 480, 50))])).await.unwrap();
            far.write_all(&group(2, 1000, 2000, 2000, "PrivacyMask: none\r\n", &[packet])).await.unwrap();
        });
        let mut client = Client::playback(Box::new(near), "638bc8f1-cf28-4329-b8e6-5bba37bdb48f", Picture::Raw);
        assert_eq!(client.connect("t").await, Ok(Ok(())));
        assert_eq!(client.goto(500).await, Ok(1));
        let second = client.following().await.unwrap();
        let got = client.group(second, Duration::from_secs(5)).await.unwrap().unwrap();
        assert_eq!((got.request, got.prev, got.current, got.next, got.mask.as_deref()), (2, 1000, 2000, 2000, Some("none")));
        assert_eq!(got.pictures, vec![Event::Frame { codec: Codec::H264, key: true, timestamp_ms: 2000, data: key.into() }]);
        server.await.unwrap();
        assert!(client.group(3, Duration::from_secs(5)).await.is_err());
    }

    #[tokio::test]
    async fn a_group_of_pictures_that_never_ends_is_given_up_and_ends_the_connection() {
        let (near, mut far) = tokio::io::duplex(64 * 1024);
        tokio::spawn(async move {
            let _ = far.read(&mut [0u8; 4096]).await;
            let _ = far.write_all(&reply("connect", true, "Success")).await;
            // The head of a group and then parts without end: the line that ends the group never comes.
            let packet = video(0x000A, true, 1000, &h264_key(640, 480, 20));
            let part = [format!("\r\n--b\r\nContent-length: {}\r\n\r\n", packet.len()).into_bytes(), packet].concat();
            let _ = far.write_all(b"ImageResponse\r\nRequestId: 1\r\nPrev: 1000\r\nCurrent: 1000\r\nNext: 2000\r\nContent-type: multipart/related; boundary=b\r\n\r\n").await;
            while far.write_all(&part).await.is_ok() {}
        });
        let mut client = Client::playback(Box::new(near), "638bc8f1-cf28-4329-b8e6-5bba37bdb48f", Picture::Raw);
        assert_eq!(client.connect("t").await, Ok(Ok(())));
        let id = client.goto(1000).await.unwrap();
        let why = tokio::time::timeout(Duration::from_secs(20), client.group(id, Duration::from_secs(5))).await.expect("the group is given up").unwrap_err();
        assert!(why.contains("4096 pictures"), "{why}");
        // The connection is of no use after it: it says so at once.
        assert_eq!(client.group(id, Duration::from_secs(5)).await, Err(why));
    }

    #[tokio::test(start_paused = true)]
    async fn a_group_is_waited_for_while_its_pictures_come_and_given_up_after_silence_or_a_minute_in_all() {
        // Says what `plan` says, one step each: a number of pictures, each after a pause in seconds, then nothing.
        async fn asked(pauses: Vec<u64>, ends: bool) -> Result<Option<usize>, String> {
            let (near, mut far) = tokio::io::duplex(64 * 1024);
            tokio::spawn(async move {
                let _ = far.read(&mut [0u8; 4096]).await;
                let _ = far.write_all(&reply("connect", true, "Success")).await;
                let _ = far.read(&mut [0u8; 4096]).await;
                let packet = video(0x000A, true, 1000, &h264_key(640, 480, 20));
                let part = [format!("\r\n--b\r\nContent-length: {}\r\n\r\n", packet.len()).into_bytes(), packet].concat();
                for (i, pause) in pauses.iter().enumerate() {
                    tokio::time::sleep(Duration::from_secs(*pause)).await;
                    if i == 0 {
                        let _ = far.write_all(b"ImageResponse\r\nRequestId: 1\r\nPrev: 1000\r\nCurrent: 1000\r\nNext: 2000\r\nContent-type: multipart/related; boundary=b\r\n\r\n").await;
                    }
                    let _ = far.write_all(&part).await;
                }
                if ends {
                    let _ = far.write_all(b"\r\n--b--\r\n\r\n").await;
                }
                std::future::pending::<()>().await;
            });
            let mut client = Client::playback(Box::new(near), "638bc8f1-cf28-4329-b8e6-5bba37bdb48f", Picture::Raw);
            assert_eq!(client.connect("t").await, Ok(Ok(())));
            let id = client.goto(1000).await.unwrap();
            client.group(id, Duration::from_secs(5)).await.map(|g| g.map(|g| g.pictures.len()))
        }
        // Eight seconds, a picture every second: taken whole, though the silence allowed is five.
        assert_eq!(asked(vec![1; 8], true).await, Ok(Some(8)));
        // Nothing at all: no answer, which a recording server gives for a time without recordings.
        assert_eq!(asked(vec![], false).await, Ok(None));
        // Two pictures and then nothing: said as that.
        let began = tokio::time::Instant::now();
        assert_eq!(asked(vec![1, 1], false).await, Err(SILENT.to_string()));
        assert_eq!(began.elapsed().as_secs(), 7);
        // A picture every four seconds without end: a minute in all, long before the 4096 pictures.
        let began = tokio::time::Instant::now();
        assert_eq!(asked(vec![4; 100], true).await, Err(SILENT.to_string()));
        assert_eq!(began.elapsed(), GROUP_WITHIN);
    }

    #[test]
    fn bytes_that_are_no_protocol_at_all_never_panic_the_reader() {
        // Every header a hostile recording server could think of, cut everywhere: an error or nothing, never a panic.
        let nasty: [&[u8]; 12] = [
            b"ImageResponse\r\nContent-type: multipart/related; boundary=\r\n\r\n",
            b"ImageResponse\r\nContent-type: multipart/related; boundary=\"\xff\xfe\"\r\n\r\n--\xff\xfe\r\n\r\n--\xff\xfe--\r\n\r\n",
            b"--\r\n\r\n-\r\n\r\n",
            b"<\r\n\r\n<methodresponse><connected>\r\n\r\n<methodresponse></connected><connected>\r\n\r\n",
            b"<livepackage><statusitem id=\" value=\"1\r\n\r\n<livepackage><statusitem id=\"1\" value=\"\r\n\r\n<statusitem\r\n\r\n",
            b"<LIVEPACKAGE><STATUSITEM ID=\"\xc3\" VALUE=\"\xe9\"/>\r\n\r\n",
            b"I\r\n\r\nI:\r\n\r\n:\r\n\r\n",
            b"ImageResponse\r\nContent-length: 2\r\n\r\n\x00\x10",
            b"ImageResponse\r\nContent-length: 32\r\n\r\n\x00\x10\xff\xff\xff\xff\x00\x0a\xff\xff\xff\xff\xff\xff\xff\xff\xff\xff\xff\xff\xff\xff\xff\xff\xff\xff\xff\xff\xff\xff\xff\xff\xff\xff",
            b"ImageResponse\r\nContent-length: 33\r\n\r\n\x00\x10\x00\x00\x00\x00\x00\x0e\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00",
            b"ImageResponse\r\nContent-length: 3\r\n\r\n\xff\xd8\xff\r\n\r\n\r\n",
            b"\xff\xfe\xfd\r\n\r\n\x80<\r\n\r\n",
        ];
        for bytes in nasty {
            for playback in [false, true] {
                for cut in 0..=bytes.len() {
                    let mut framer = Framer { playback, ..Framer::default() };
                    framer.feed(&bytes[..cut]);
                    while let Ok(Some(_)) = framer.next() {}
                    framer.feed(&bytes[cut..]);
                    while let Ok(Some(_)) = framer.next() {}
                }
            }
        }
    }

    #[tokio::test]
    async fn a_refused_connect_gives_the_reason() {
        for (answer, expected) in [(reply("connect", false, "Security token invalid"), Ok(Err("Security token invalid".to_string()))), (reply("connect", false, ""), Ok(Err("authentication rejected".to_string())))] {
            let (near, mut far) = tokio::io::duplex(4096);
            tokio::spawn(async move {
                let _ = far.read(&mut [0u8; 4096]).await;
                let _ = far.write_all(&answer).await;
                let _ = far.read(&mut [0u8; 16]).await;
            });
            assert_eq!(Client::new(Box::new(near), "c", Picture::Raw).connect("t").await, expected);
        }
        // Closed before any answer.
        let (near, mut far) = tokio::io::duplex(4096);
        tokio::spawn(async move {
            let _ = far.read(&mut [0u8; 4096]).await;
        });
        assert!(Client::new(Box::new(near), "c", Picture::Raw).connect("t").await.is_err());
    }

    #[test]
    fn a_reason_with_letters_beyond_ascii_is_read_as_it_was_written() {
        let seen = events(&reply("connect", false, "Zugriff verweigert für Gerät"));
        assert!(matches!(&seen[..], [Event::Reply { connected: Some(false), reason, .. }] if reason == "Zugriff verweigert für Gerät"), "{seen:?}");
    }
}

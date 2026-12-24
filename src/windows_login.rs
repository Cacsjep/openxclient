//! A Milestone token for a Windows account (local or of a domain). Name and password never go as
//! form fields: Windows itself carries them through NTLM or Kerberos (`win::Handshake`, package
//! Negotiate) on the request for the token. Measured on 2026 R2: the grant `windows_credentials`
//! is answered at `/IDP/connect/token` of the management server; the gateway
//! (`/API/IDP/connect/token`) does not pass the handshake on.
//!
//! The server knows how far a handshake is by the connection it goes through, so the whole of it
//! goes through one connection, opened for it and closed after it: never one of the shared HTTP
//! client, where a request may get any connection, and where the next user would find one that
//! Windows has signed somebody in on.

use std::time::Duration;

use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::Value;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio_tungstenite::tungstenite::handshake::{client::Response, machine::TryParse};

use crate::win::{Handshake, UserToken, SEC_E_LOGON_DENIED};

pub const TOKEN_PATH: &str = "/IDP/connect/token";
/// As the shared HTTP client has them (milestone.rs).
const WITHIN: Duration = Duration::from_secs(60);
const CONNECT_WITHIN: Duration = Duration::from_secs(10);
/// The longest head and the longest body of an answer that are read.
const HEAD_AT_MOST: usize = 64 * 1024;
const BODY_AT_MOST: usize = 1024 * 1024;
/// NTLM takes two requests, Kerberos one or two.
const ROUNDS: usize = 4;

pub const WRONG: &str = "Wrong user name or password";
/// Every sentence about a Windows account that is not about its password starts so: shown as it is (`no_milestone` in api.rs).
pub const NO_ROLE: &str = "Milestone does not take this Windows account. It needs a role in Milestone.";
pub const NOT_OFFERED: &str = "The management server does not offer sign-in with Windows accounts.";
pub const NOT_CARRIED: &str = "Windows could not carry out the sign-in with this account";

pub struct Answer {
    pub status: u16,
    pub location: Option<String>,
    pub body: String,
}

pub enum Failed {
    /// No connection, or no answer in time: the causes, as text.
    Unreachable { timed_out: bool, why: String },
    /// Windows refused the account, with the sentence for its user.
    Refused(&'static str),
    /// Windows took the account, and Milestone gives it no token.
    NoRole,
    /// The exchange could not be made at all.
    Not(String),
}

fn gone(e: impl std::fmt::Display) -> Failed {
    Failed::Unreachable { timed_out: false, why: e.to_string() }
}

/// Whose Windows login a token is asked with.
pub enum Login {
    /// Typed at the sign-in: "DOMAIN\name" and the password.
    Typed { account: String, password: zeroize::Zeroizing<String> },
    /// Of a user who signed in with the ticket of their browser (`api/windows_signin.rs`): Windows
    /// passes it on as far as the domain lets this computer delegate.
    Held(std::sync::Arc<UserToken>),
}

/// Asks the management server at `base` for a token with a Windows account.
pub async fn ask(base: &str, login: Login, accept_untrusted: bool, form: &str) -> Result<Answer, Failed> {
    tokio::time::timeout(WITHIN, exchange(base, login, accept_untrusted, form)).await.unwrap_or(Err(Failed::Unreachable { timed_out: true, why: "no answer in time".into() }))
}

async fn exchange(base: &str, login: Login, accept_untrusted: bool, form: &str) -> Result<Answer, Failed> {
    let url = reqwest::Url::parse(&format!("{base}{TOKEN_PATH}")).map_err(gone)?;
    let host = url.host_str().unwrap_or_default().to_string();
    let (mut io, certificate) = tokio::time::timeout(CONNECT_WITHIN, crate::events::stream_to(&url, accept_untrusted)).await.map_err(|_| Failed::Unreachable { timed_out: true, why: "no answer in time".into() })?.map_err(gone)?;
    let head = format!("POST {} HTTP/1.1\r\nHost: {host}{}\r\nContent-Type: application/x-www-form-urlencoded\r\nContent-Length: {}\r\n", url.path(), url.port().map(|p| format!(":{p}")).unwrap_or_default(), form.len());
    let mut handshake = blocking(move || match login {
        Login::Typed { account, password } => Handshake::new(&account, &password, &host, certificate.as_deref()),
        Login::Held(token) => Handshake::as_user(&token, &host, certificate.as_deref()),
    })
    .await?;
    let mut said: Option<Vec<u8>> = None;
    for round in 0..ROUNDS {
        let (next, token) = blocking(move || handshake.step(said.as_deref()).map(|token| (handshake, token))).await?;
        handshake = next;
        io.write_all(format!("{head}Authorization: Negotiate {}\r\n\r\n{form}", STANDARD.encode(token)).as_bytes()).await.map_err(gone)?;
        let (answer, offered, closes) = read(&mut io).await?;
        if answer.status != 401 {
            return match answer.status {
                400 | 403 if oauth_error(&answer.body) => Err(Failed::NoRole),
                _ => Ok(answer),
            };
        }
        match offered {
            Offered::Word(word) if !handshake.done() && !closes => said = Some(word),
            // The handshake went on as far as it goes, and it was not enough. The page of the web server comes
            // with a wrong login; the identity server speaks JSON, and behind the web server.
            _ if handshake.done() || round > 0 => return Err(if oauth_error(&answer.body) { Failed::NoRole } else { Failed::Refused(why_refused(&answer.body)) }),
            _ => return Err(Failed::Not(NOT_OFFERED.into())),
        }
    }
    Err(Failed::Not(format!("{NOT_CARRIED}.")))
}

/// What SSPI does may ask a domain controller: not on a thread that serves requests.
async fn blocking<T: Send + 'static>(job: impl FnOnce() -> Result<T, i32> + Send + 'static) -> Result<T, Failed> {
    tokio::task::spawn_blocking(job).await.map_err(|_| Failed::Not(format!("{NOT_CARRIED}.")))?.map_err(|code| match code {
        SEC_E_LOGON_DENIED => Failed::Refused(WRONG),
        code => Failed::Not(format!("{NOT_CARRIED} ({code:#010x}).")),
    })
}

fn oauth_error(body: &str) -> bool {
    serde_json::from_str::<Value>(body).is_ok_and(|v| v["error"].is_string())
}

/// Why Windows refused, for the user. The web server writes the number of Windows into its page
/// only for a request from its own computer; from elsewhere every refusal looks the same.
fn why_refused(page: &str) -> &'static str {
    let low = page.to_ascii_lowercase();
    let says = |codes: &[&str]| codes.iter().any(|code| low.contains(code));
    if says(&["0xc0000234"]) {
        "This Windows account is locked after too many wrong passwords. Wait until Windows unlocks it."
    } else if says(&["0xc0000072"]) {
        "This Windows account is disabled."
    } else if says(&["0xc0000193"]) {
        "This Windows account has expired."
    } else if says(&["0xc0000071", "0xc0000224"]) {
        "The password of this Windows account has expired. Change it in Windows, then sign in."
    } else if says(&["0xc000006e", "0xc000006f", "0xc0000070", "0xc000015b"]) {
        "Windows does not allow this account to sign in at the management server."
    } else {
        WRONG
    }
}

enum Offered {
    /// The next word of the handshake.
    Word(Vec<u8>),
    Nothing,
}

/// One answer: what it is, the next word of the handshake, and whether the server closes the
/// connection after it. Read to its end, so that the next request finds the connection clean.
async fn read(io: &mut (impl tokio::io::AsyncRead + Unpin + ?Sized)) -> Result<(Answer, Offered, bool), Failed> {
    let mut seen: Vec<u8> = vec![];
    let (size, head) = loop {
        if let Some(found) = Response::try_parse(&seen).map_err(gone)? {
            break found;
        }
        if seen.len() > HEAD_AT_MOST || !more(io, &mut seen).await? {
            return Err(gone("the answer broke off"));
        }
    };
    let mut body = seen.split_off(size);
    let text = |name: &str| head.headers().get(name).and_then(|v| v.to_str().ok());
    let has = |name: &str, word: &str| text(name).is_some_and(|v| v.to_ascii_lowercase().contains(word));
    let mut closes = has("connection", "close");
    let body = if has("transfer-encoding", "chunked") {
        loop {
            if let Some(whole) = unchunked(&body)? {
                break whole;
            }
            if body.len() > BODY_AT_MOST || !more(io, &mut body).await? {
                return Err(gone("the answer broke off"));
            }
        }
    } else {
        let length = text("content-length").and_then(|v| v.trim().parse::<usize>().ok());
        closes |= length.is_none();
        while body.len() < length.unwrap_or(usize::MAX) {
            if body.len() > BODY_AT_MOST {
                return Err(gone("the answer is too long"));
            }
            if !more(io, &mut body).await? {
                if length.is_some() {
                    return Err(gone("the answer broke off"));
                }
                break;
            }
        }
        body
    };
    let word = head.headers().get_all("www-authenticate").iter().filter_map(|v| v.to_str().ok()).find_map(|v| v.strip_prefix("Negotiate ").and_then(|word| STANDARD.decode(word.trim()).ok()));
    let answer = Answer { status: head.status().as_u16(), location: text("location").map(str::to_string), body: String::from_utf8_lossy(&body).into_owned() };
    Ok((answer, word.map_or(Offered::Nothing, Offered::Word), closes))
}

async fn more(io: &mut (impl tokio::io::AsyncRead + Unpin + ?Sized), into: &mut Vec<u8>) -> Result<bool, Failed> {
    Ok(io.read_buf(into).await.map_err(gone)? > 0)
}

/// A body sent in pieces, put together once its last piece is there; None while it is not.
fn unchunked(raw: &[u8]) -> Result<Option<Vec<u8>>, Failed> {
    let (mut rest, mut out) = (raw, vec![]);
    loop {
        let Some(end) = rest.windows(2).position(|w| w == b"\r\n") else { return Ok(None) };
        let (line, after) = rest.split_at(end);
        let size = std::str::from_utf8(line).ok().and_then(|l| usize::from_str_radix(l.split(';').next().unwrap_or_default().trim(), 16).ok()).filter(|n| *n <= BODY_AT_MOST).ok_or_else(|| gone("the answer is no HTTP"))?;
        let after = after.get(2..).unwrap_or_default();
        if size == 0 {
            // No trailers are expected: an empty line ends it.
            return Ok(after.starts_with(b"\r\n").then_some(out));
        }
        let (Some(piece), Some(b"\r\n")) = (after.get(..size), after.get(size..size + 2)) else {
            return if after.len() < size + 2 { Ok(None) } else { Err(gone("the answer is no HTTP")) };
        };
        out.extend_from_slice(piece);
        rest = after.get(size + 2..).unwrap_or_default();
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::sync::{Arc, Mutex};

    /// The domain and the name in the last word of NTLM (they stand in it as they are).
    fn who(word: &[u8]) -> Option<(String, String)> {
        let at = word.windows(12).position(|w| w == b"NTLMSSP\0\x03\0\0\0")?;
        let text = |field: usize| {
            let n = u16::from_le_bytes([word[at + field], word[at + field + 1]]) as usize;
            let from = at + u32::from_le_bytes(word[at + field + 4..at + field + 8].try_into().unwrap()) as usize;
            String::from_utf16_lossy(&word[from..from + n].chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>())
        };
        Some((text(28), text(36)))
    }

    /// The web server in front of Milestone: its side of the handshake is Windows' own, and who is
    /// taken says `windows` (domain, name → what is answered). Everything else goes to `answer`.
    /// Counts the connections that brought a handshake and the whole requests it saw, as text.
    pub(crate) fn stand_in_with_windows(windows: impl Fn(&str, &str) -> (u16, String) + Send + Sync + 'static, answer: impl Fn(&str, &str) -> (u16, String) + Send + Sync + 'static) -> (String, Arc<Mutex<Vec<String>>>) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let (windows, answer, seen) = (Arc::new(windows), Arc::new(answer), Arc::new(Mutex::new(vec![])));
        let all = seen.clone();
        std::thread::spawn(move || {
            for (connection, stream) in listener.incoming().enumerate() {
                let (Ok(mut stream), windows, answer, all) = (stream, windows.clone(), answer.clone(), all.clone()) else { continue };
                std::thread::spawn(move || {
                    let mut server: Option<crate::win::AcceptSide> = None;
                    loop {
                        let (mut raw, mut buffer) = (vec![], [0u8; 4096]);
                        let (head, body) = loop {
                            let text = String::from_utf8_lossy(&raw).to_string();
                            if let Some((head, body)) = text.split_once("\r\n\r\n") {
                                let length = head.lines().find_map(|l| l.to_lowercase().strip_prefix("content-length:").and_then(|v| v.trim().parse::<usize>().ok())).unwrap_or(0);
                                if body.len() >= length {
                                    break (head.to_string(), body.to_string());
                                }
                            }
                            match stream.read(&mut buffer) {
                                Ok(n) if n > 0 => raw.extend_from_slice(&buffer[..n]),
                                _ => return,
                            }
                        };
                        if !head.starts_with(&format!("POST {TOKEN_PATH} ")) {
                            let (status, text) = answer(&head, &body);
                            let _ = stream.write_all(format!("HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}", text.len()).as_bytes());
                            return;
                        }
                        all.lock().unwrap().push(format!("{connection} {head}\n{body}"));
                        let word = head.lines().find_map(|l| l.strip_prefix("Authorization: Negotiate ")).and_then(|w| STANDARD.decode(w).ok()).unwrap_or_default();
                        let (status, offer, text) = match (who(&word), server.is_some()) {
                            (Some((domain, name)), true) => {
                                let (status, text) = windows(&domain, &name);
                                (status, "Negotiate".to_string(), text)
                            }
                            // The last word on a connection that did not see the first: Windows knows nothing of it.
                            (Some(_), false) => (401, "Negotiate".to_string(), "another connection".into()),
                            (None, _) => {
                                let back = server.get_or_insert_with(|| crate::win::AcceptSide::new(None).unwrap()).step(&word).unwrap().1;
                                (401, format!("Negotiate {}", STANDARD.encode(back)), "<html><title>401</title></html>".into())
                            }
                        };
                        // In pieces, as the identity server answers.
                        let (a, b) = text.split_at(text.len() / 2);
                        let pieces: String = [a, b].iter().filter(|p| !p.is_empty()).map(|p| format!("{:x}\r\n{p}\r\n", p.len())).collect();
                        let _ = stream.write_all(format!("HTTP/1.1 {status} X\r\nWWW-Authenticate: {offer}\r\nWWW-Authenticate: NTLM\r\nTransfer-Encoding: chunked\r\n\r\n{pieces}0\r\n\r\n").as_bytes());
                    }
                });
            }
        });
        (base, seen)
    }

    fn said(asked: Result<Answer, Failed>) -> String {
        match asked {
            Ok(a) => format!("{} {}", a.status, a.body),
            Err(Failed::Refused(s)) => format!("refused: {s}"),
            Err(Failed::NoRole) => "no role".into(),
            Err(Failed::Not(s)) => format!("not: {s}"),
            Err(Failed::Unreachable { why, .. }) => format!("unreachable: {why}"),
        }
    }

    const FORM: &str = "grant_type=windows_credentials&client_id=x";

    fn typed(account: &str, password: &str) -> Login {
        Login::Typed { account: account.into(), password: zeroize::Zeroizing::new(password.into()) }
    }

    #[tokio::test]
    async fn a_held_login_asks_as_its_user_and_the_thread_is_itself_again_afterwards() {
        // Within one computer Windows names nobody in the last word of a login of its own (a local
        // call): the stand-in takes whoever comes.
        let (base, _) = stand_in_with_windows(|_, _| (200, "token".into()), |_, _| (404, String::new()));
        let token = std::sync::Arc::new(UserToken::of_this_process());
        assert!(token.user().is_some_and(|(sid, name)| sid.starts_with("S-1-5-") && name.contains('\\')));
        assert_eq!(said(ask(&base, Login::Held(token), false, FORM).await), "200 token");
        let after = tokio::task::spawn_blocking(|| {
            let token = UserToken::of_this_process();
            let made = Handshake::as_user(&token, "localhost", None).is_ok();
            (made, crate::win::thread_acts_as_another())
        }).await.unwrap();
        assert_eq!(after, (true, false), "the thread acts as itself again");
    }

    #[tokio::test]
    async fn a_windows_account_gets_its_token_through_one_connection_and_its_password_is_never_sent() {
        let (base, seen) = stand_in_with_windows(|domain, name| if name == "anna" { (200, format!("token of {domain}/{name}")) } else { (401, "<html>0xc000006d</html>".into()) }, |_, _| (404, String::new()));
        assert_eq!(said(ask(&base, typed("DOMAIN\\anna", "Hand-Shake-5521"), false, FORM).await), "200 token of DOMAIN/anna");
        let requests = std::mem::take(&mut *seen.lock().unwrap());
        assert!(requests.len() == 2 && requests[0].split(' ').next() == requests[1].split(' ').next(), "{} requests", requests.len());
        assert!(requests.iter().all(|r| r.ends_with(FORM) && !r.contains("Hand-Shake-5521") && !r.contains("anna")));
        // Another sign-in never comes through a connection Windows has signed somebody in on.
        ask(&base, typed("DOMAIN\\anna", "x"), false, FORM).await.ok();
        assert_ne!(seen.lock().unwrap()[0].split(' ').next(), requests[0].split(' ').next());
        assert_eq!(said(ask(&base, typed(".\\nobody", "x"), false, FORM).await), format!("refused: {WRONG}"));
    }

    #[tokio::test]
    async fn each_refusal_windows_tells_apart_has_its_sentence_and_a_missing_role_is_no_wrong_password() {
        for (status, answer, expected) in [
            (401, "<html>0xC0000234</html>", "refused: This Windows account is locked after too many wrong passwords. Wait until Windows unlocks it."),
            (401, "<html>0xc0000072</html>", "refused: This Windows account is disabled."),
            (401, "<html>0xc0000193</html>", "refused: This Windows account has expired."),
            (401, "<html>0xc0000224</html>", "refused: The password of this Windows account has expired. Change it in Windows, then sign in."),
            (401, "<html>Unauthorized</html>", "refused: Wrong user name or password"),
            (400, "{\"error\":\"invalid_grant\"}", "no role"),
            (401, "{\"error\":\"invalid_client\"}", "no role"),
            (500, "boom", "500 boom"),
        ] {
            let (base, _) = stand_in_with_windows(move |_, _| (status, answer.into()), |_, _| (404, String::new()));
            assert_eq!(said(ask(&base, typed("DOMAIN\\anna", "x"), false, FORM).await), expected);
        }
    }

    #[tokio::test]
    async fn a_server_without_the_handshake_or_without_an_answer_is_told_as_that() {
        let plain = crate::recorders::tests::stand_in(|_, _| (401, "{\"error\":\"invalid_client\"}".into()));
        assert_eq!(said(ask(&plain, typed("DOMAIN\\anna", "x"), false, FORM).await), format!("not: {NOT_OFFERED}"));
        let moved = crate::recorders::tests::stand_in(|_, _| (404, "nothing here".into()));
        assert_eq!(said(ask(&moved, typed("DOMAIN\\anna", "x"), false, FORM).await), "404 nothing here");
        assert!(said(ask("http://127.0.0.1:1", typed("DOMAIN\\anna", "x"), false, FORM).await).starts_with("unreachable: "));
    }

    #[test]
    fn a_body_in_pieces_is_whole_only_with_its_last_piece_and_nonsense_is_refused() {
        let whole = |raw: &str| unchunked(raw.as_bytes()).map_err(|_| ()).map(|b| b.map(|b| String::from_utf8(b).unwrap()));
        assert_eq!(whole("3\r\nabc\r\n2;x=y\r\nde\r\n0\r\n\r\n"), Ok(Some("abcde".into())));
        for part in ["", "3", "3\r\nab", "3\r\nabc\r\n", "3\r\nabc\r\n0\r\n"] {
            assert_eq!(whole(part), Ok(None), "{part:?}");
        }
        for wrong in ["zz\r\n", "ffffffffffffffff\r\nabc", "2\r\nabcd\r\n"] {
            assert_eq!(whole(wrong), Err(()), "{wrong:?}");
        }
    }
}

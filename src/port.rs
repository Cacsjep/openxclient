//! The port of the page. `--listen` gives address and port; an administrator may set another port in the
//! page (setting `port`), which takes the place of that port and never of the address. The service changes
//! over while it runs: the new port is bound first, then served, then the old listener ends.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpListener};
use std::sync::atomic::{AtomicU16, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use axum_server::tls_rustls::RustlsConfig;
use serde::{Deserialize, Serialize};
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinSet;

use crate::store::Store;

/// The setting with the port of the page.
pub const KEY: &str = "port";

/// Ports no browser opens a page on ("bad ports" of the Fetch standard): a page moved there would be lost.
const CLOSED_TO_BROWSERS: [u16; 82] = [
    1, 7, 9, 11, 13, 15, 17, 19, 20, 21, 22, 23, 25, 37, 42, 43, 53, 69, 77, 79, 87, 95, 101, 102, 103, 104, 109, 110, 111, 113, 115, 117, 119, 123, 135, 137, 139, 143, 161, 179, 389, 427, 465, 512, 513, 514, 515, 526, 530, 531,
    532, 540, 548, 554, 556, 563, 587, 601, 636, 989, 990, 993, 995, 1719, 1720, 1723, 2049, 3659, 4045, 4190, 5060, 5061, 6000, 6566, 6665, 6666, 6667, 6668, 6669, 6679, 6697, 10080,
];

/// How long a connection may take to send the head of a request. The listener has no such limit of
/// its own: anybody could hold connections open that never ask for anything.
const HEAD_WITHIN: Duration = Duration::from_secs(30);
/// How long open requests are let go on when the service stops.
const CLOSE_WITHIN: Duration = Duration::from_secs(5);

/// What is stored. It counts only while `--listen` still has the port it was set in place of: another one
/// there (`PORT=...` of an upgrade) was said later, and holds.
#[derive(Serialize, Deserialize)]
struct Stored {
    port: u16,
    instead: u16,
}

/// A listener the service is to change over to, and who waits for it to be served.
pub struct Move {
    listener: TcpListener,
    served: oneshot::Sender<Result<(), String>>,
}

pub struct Port {
    /// What `--listen` says.
    given: SocketAddr,
    now: AtomicU16,
    /// Why the stored port is not the one that is served, as a sentence.
    missed: Mutex<Option<String>>,
    moves: mpsc::Sender<Move>,
    /// Held while the port is changed: one at a time.
    pub changing: tokio::sync::Mutex<()>,
}

/// Whether a port can be the one of the page: 1 to 65535, and one that browsers open.
pub fn checked(port: i64) -> Result<u16, String> {
    let port = u16::try_from(port).ok().filter(|p| *p > 0).ok_or("The port is a number from 1 to 65535.")?;
    if CLOSED_TO_BROWSERS.contains(&port) {
        return Err(format!("Browsers do not open pages on port {port}. Choose another one."));
    }
    Ok(port)
}

fn stored(store: &Store) -> Option<Stored> {
    store.setting(KEY).and_then(|text| serde_json::from_str(&text).ok())
}

/// The port that was set in the page, whether it is served or not.
pub fn set(store: &Store) -> Option<u16> {
    stored(store).map(|s| s.port)
}

/// Every listener of the page. Windows is asked for the address for this socket alone before it is bound:
/// otherwise a program started later could listen on `127.0.0.1:<port>` beside `0.0.0.0:<port>` and
/// answer what "localhost" opens. The rest is what `tokio::net::TcpListener::bind` does.
async fn bind(address: SocketAddr) -> std::io::Result<TcpListener> {
    let socket = if address.is_ipv4() { tokio::net::TcpSocket::new_v4()? } else { tokio::net::TcpSocket::new_v6()? };
    crate::win::exclusive_address(&socket)?;
    socket.bind(address)?;
    socket.listen(1024)?.into_std()
}

/// The same for a port set in the page, which nobody else may have on loopback alone either: Windows lets a
/// program listen on every address beside that one (measured on Windows 10 1809), and "localhost" would lead to it.
async fn bind_free(address: SocketAddr) -> std::io::Result<TcpListener> {
    if address.ip().is_unspecified() {
        for here in [IpAddr::from(Ipv4Addr::LOCALHOST), IpAddr::from(Ipv6Addr::LOCALHOST)] {
            if let Err(e) = bind(SocketAddr::new(here, address.port())).await {
                if e.kind() == std::io::ErrorKind::AddrInUse {
                    return Err(e);
                }
            }
        }
    }
    bind(address).await
}

fn why(port: u16, e: &std::io::Error) -> String {
    match e.kind() {
        std::io::ErrorKind::AddrInUse => format!("Port {port} is used by another program on the computer of the service."),
        std::io::ErrorKind::PermissionDenied => format!("Windows does not give port {port} to the service: it is reserved, or another program has it for itself alone."),
        _ => format!("Port {port} cannot be used: {e}"),
    }
}

/// The listener at the start: on the stored port, else on that of `--listen`, so that a port that was taken
/// meanwhile never leaves the service without a page.
pub async fn at_start(store: &Store, given: SocketAddr) -> Result<(TcpListener, Port, mpsc::Receiver<Move>), String> {
    let stored = stored(store);
    let (mut missed, mut listener) = (None, None);
    match stored {
        Some(s) if s.instead != given.port() => crate::info!("the port set in the page is not used: --listen has another port than when it was set stored={} set_in_place_of={} listen={}", s.port, s.instead, given.port()),
        Some(s) => match bind_free(SocketAddr::new(given.ip(), s.port)).await {
            Ok(bound) => listener = Some(bound),
            Err(e) => {
                crate::error!("the port set in the page cannot be used, the page is served on the port of --listen stored={} listen={} {}", s.port, given.port(), crate::log::kv("said", &e.to_string()));
                missed = Some(format!("The page is served on port {}, not on the port that was set. {}", given.port(), why(s.port, &e)));
            }
        },
        None => {}
    }
    let listener = match listener {
        Some(bound) => bound,
        None => bind(given).await.map_err(|e| format!("Cannot listen on {given}: {e}"))?,
    };
    let now = listener.local_addr().map_err(|e| format!("Cannot listen on {given}: {e}"))?.port();
    let (moves, coming) = mpsc::channel(1);
    Ok((listener, Port { given, now: AtomicU16::new(now), missed: Mutex::new(missed), moves, changing: Default::default() }, coming))
}

impl Port {
    /// The address the page is served at now.
    pub fn listen(&self) -> SocketAddr {
        SocketAddr::new(self.given.ip(), self.now.load(Ordering::Relaxed))
    }

    pub fn missed(&self) -> Option<String> {
        self.missed.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Another port, bound but not served yet, or the sentence why it cannot be had.
    pub async fn bound(&self, port: u16) -> Result<TcpListener, String> {
        bind_free(SocketAddr::new(self.given.ip(), port)).await.map_err(|e| why(port, &e))
    }

    /// Keeps `port` for the next start; nothing is kept when it is the one of `--listen`.
    pub fn keep(&self, store: &Store, port: u16) -> Result<(), String> {
        if port == self.given.port() {
            return store.try_forget_setting(KEY);
        }
        store.try_set_setting(KEY, &serde_json::json!(Stored { port, instead: self.given.port() }).to_string())
    }

    /// Serves on `listener` from now on and lets the old one end. An error when the service is stopping.
    pub async fn change_over(&self, listener: TcpListener) -> Result<(), String> {
        const STOPPING: &str = "The service is stopping.";
        let port = listener.local_addr().map_err(|e| e.to_string())?.port();
        let (served, answer) = oneshot::channel();
        self.moves.send(Move { listener, served }).await.map_err(|_| STOPPING)?;
        answer.await.map_err(|_| STOPPING)??;
        self.now.store(port, Ordering::Relaxed);
        Ok(())
    }

    /// The port that is served is the one that was wanted.
    pub fn settled(&self) {
        *self.missed.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }
}

/// The server with a limit for the head of a request: for the first one (HTTP/2 too) and for every later one of HTTP/1.
fn given_up_after<T>(server: axum_server::Server<SocketAddr, T>, wait: Duration) -> axum_server::Server<SocketAddr, T> {
    let mut server = server.first_request_timeout(wait);
    server.http_builder().http1().header_read_timeout(wait);
    server
}

type Door = axum_server::Handle<SocketAddr>;

/// Begins to serve `app` on `listener`.
fn open(doors: &mut JoinSet<std::io::Result<()>>, app: &axum::Router, listener: TcpListener, tls: Option<&RustlsConfig>) -> std::io::Result<Door> {
    let door = Door::new();
    let service = app.clone().into_make_service_with_connect_info::<SocketAddr>();
    match tls {
        None => doors.spawn(given_up_after(axum_server::from_tcp(listener)?, HEAD_WITHIN).handle(door.clone()).serve(service)),
        Some(tls) => doors.spawn(given_up_after(axum_server::from_tcp_rustls(listener, tls.clone())?, HEAD_WITHIN).handle(door.clone()).serve(service)),
    };
    Ok(door)
}

/// Serves until `stop`, changing over to another listener when one comes. The old one takes no connection from
/// then on and answers what it was asked; live, archive and PTZ sockets go on until they end by themselves.
pub async fn serve(app: axum::Router, first: TcpListener, tls: Option<RustlsConfig>, mut moves: mpsc::Receiver<Move>, stop: impl std::future::Future<Output = ()>) -> std::io::Result<()> {
    let mut running = JoinSet::new();
    let mut doors = vec![open(&mut running, &app, first, tls.as_ref())?];
    let mut cut_at = None; // set by the stop: what is open then is cut
    tokio::pin!(stop);
    loop {
        tokio::select! {
            () = &mut stop, if cut_at.is_none() => {
                cut_at = Some(tokio::time::Instant::now() + CLOSE_WITHIN);
                moves.close();
                for door in &doors {
                    door.graceful_shutdown(None);
                }
            }
            () = async { tokio::time::sleep_until(cut_at.unwrap_or_else(tokio::time::Instant::now)).await }, if cut_at.is_some() && !doors.is_empty() => {
                for door in doors.drain(..) {
                    door.shutdown();
                }
            }
            Some(next) = moves.recv(), if cut_at.is_none() => {
                let opened = open(&mut running, &app, next.listener, tls.as_ref());
                if let Ok(door) = &opened {
                    for old in &doors {
                        old.graceful_shutdown(None);
                    }
                    doors.retain(|old| old.connection_count() > 0);
                    doors.push(door.clone());
                }
                let _ = next.served.send(opened.map(|_| ()).map_err(|e| e.to_string())); // who asked waits for it
            }
            Some(ended) = running.join_next() => {
                ended.map_err(std::io::Error::other)??;
                if running.is_empty() {
                    return Ok(());
                }
            }
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::recorders::tests::temp_store;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    const HERE: IpAddr = IpAddr::V4(Ipv4Addr::LOCALHOST);

    /// A port nobody has at this moment.
    pub(crate) fn free() -> u16 {
        TcpListener::bind((HERE, 0)).unwrap().local_addr().unwrap().port()
    }

    async fn get(port: u16) -> std::io::Result<String> {
        let mut stream = tokio::net::TcpStream::connect((HERE, port)).await?;
        stream.write_all(b"GET / HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n").await?;
        let mut all = String::new();
        stream.read_to_string(&mut all).await?;
        Ok(all)
    }

    #[test]
    fn a_port_is_a_number_that_browsers_open() {
        for wrong in [0, -1, 65536, 4_000_000_000] {
            assert_eq!(checked(wrong).unwrap_err(), "The port is a number from 1 to 65535.");
        }
        assert_eq!(checked(6000).unwrap_err(), "Browsers do not open pages on port 6000. Choose another one.");
        assert_eq!((checked(443), checked(8443), checked(65535)), (Ok(443), Ok(8443), Ok(65535)));
    }

    #[tokio::test]
    async fn the_stored_port_takes_the_place_of_the_port_but_never_of_the_address() {
        let store = temp_store("port-start");
        let (given, wanted) = (SocketAddr::new(HERE, free()), free());
        let (_, port, _) = at_start(&store, given).await.unwrap();
        assert_eq!((port.listen(), port.missed()), (given, None));
        port.keep(&store, wanted).unwrap();
        let (listener, port, _) = at_start(&store, given).await.unwrap();
        assert_eq!((port.listen(), listener.local_addr().unwrap()), (SocketAddr::new(HERE, wanted), SocketAddr::new(HERE, wanted)));
        drop(listener);
        // Another port in --listen was said later (an upgrade with PORT=...): it holds.
        let other = SocketAddr::new(HERE, free());
        assert_eq!(at_start(&store, other).await.unwrap().1.listen(), other);
        // Back to the port of --listen: nothing is kept.
        port.keep(&store, given.port()).unwrap();
        assert_eq!(store.setting(KEY), None);
    }

    #[tokio::test]
    async fn a_stored_port_that_is_taken_leaves_the_page_on_the_port_of_listen() {
        let store = temp_store("port-taken");
        let given = SocketAddr::new(HERE, free());
        let taken = TcpListener::bind((HERE, 0)).unwrap();
        let wanted = taken.local_addr().unwrap().port();
        store.try_set_setting(KEY, &format!("{{\"port\":{wanted},\"instead\":{}}}", given.port())).unwrap();
        let (_, port, _) = at_start(&store, given).await.unwrap();
        assert_eq!(port.listen(), given);
        assert_eq!(port.missed().unwrap(), format!("The page is served on port {}, not on the port that was set. Port {wanted} is used by another program on the computer of the service.", given.port()));
        assert!(store.setting(KEY).is_some(), "the next start tries again");
        // What is stored is no port: as if nothing were.
        store.try_set_setting(KEY, "{\"port\":70000,\"instead\":1}").unwrap();
        assert!(at_start(&store, given).await.is_ok_and(|(_, port, _)| port.listen() == given && port.missed().is_none()));
    }

    #[tokio::test]
    async fn nobody_else_listens_on_localhost_beside_the_service() {
        // As the installed service listens: every address, here on a port nobody has.
        let ours = bind(SocketAddr::new(Ipv4Addr::UNSPECIFIED.into(), 0)).await.unwrap();
        let port = ours.local_addr().unwrap().port();
        // Another listener on the loopback address alone, as any program makes one: Windows refuses it.
        assert_eq!(TcpListener::bind((HERE, port)).map(|_| ()).map_err(|e| e.kind()), Err(std::io::ErrorKind::PermissionDenied));
        // The other way round the port counts as taken, with the sentence for that, before `bind_free` has looked.
        let other = TcpListener::bind((HERE, 0)).unwrap();
        let taken = other.local_addr().unwrap().port();
        let refused = bind(SocketAddr::new(Ipv4Addr::UNSPECIFIED.into(), taken)).await.unwrap_err();
        assert_eq!(why(taken, &refused), format!("Port {taken} is used by another program on the computer of the service."));
        // A stop and a start right after it: the port is there again at once.
        drop(ours);
        assert!(bind(SocketAddr::new(Ipv4Addr::UNSPECIFIED.into(), port)).await.is_ok());
    }

    #[tokio::test]
    async fn a_port_another_program_has_on_localhost_alone_is_taken() {
        let store = temp_store("port-localhost");
        let (_, port, _) = at_start(&store, SocketAddr::new(Ipv4Addr::UNSPECIFIED.into(), 0)).await.unwrap();
        let other = TcpListener::bind((HERE, 0)).unwrap();
        let taken = other.local_addr().unwrap().port();
        assert_eq!(port.bound(taken).await.unwrap_err(), format!("Port {taken} is used by another program on the computer of the service."));
        // So is the stored one at a start.
        port.keep(&store, taken).unwrap();
        let (_, again, _) = at_start(&store, SocketAddr::new(Ipv4Addr::UNSPECIFIED.into(), 0)).await.unwrap();
        assert!(again.listen().port() != taken && again.missed().is_some());
        drop(other);
        assert!(port.bound(taken).await.is_ok());
    }

    #[tokio::test]
    async fn the_service_changes_over_while_a_request_is_answered_and_back_again() {
        let store = temp_store("port-move");
        let (first, port, moves) = at_start(&store, SocketAddr::new(HERE, 0)).await.unwrap();
        let (old, new) = (port.listen().port(), free());
        let begun = std::sync::Arc::new(tokio::sync::Notify::new());
        let go_on = std::sync::Arc::new(tokio::sync::Notify::new());
        let (b, g) = (begun.clone(), go_on.clone());
        let slow = axum::routing::get(|| async move { b.notify_one(); g.notified().await; "whole" });
        let app = axum::Router::new().route("/slow", slow).fallback(|| async { "page" });
        let (stop, stopped) = oneshot::channel::<()>();
        let serving = tokio::spawn(serve(app, first, None, moves, async move { let _ = stopped.await; }));
        assert!(get(old).await.unwrap().ends_with("page"));
        // A request that is on its way while the port changes gets its answer.
        let mut asked = tokio::net::TcpStream::connect((HERE, old)).await.unwrap();
        asked.write_all(b"GET /slow HTTP/1.1\r\nHost: localhost\r\n\r\n").await.unwrap();
        begun.notified().await;
        port.change_over(port.bound(new).await.unwrap()).await.unwrap();
        assert_eq!(port.listen().port(), new);
        assert!(get(new).await.unwrap().ends_with("page"));
        tokio::time::timeout(Duration::from_secs(5), async { while get(old).await.is_ok() { tokio::time::sleep(Duration::from_millis(20)).await; } }).await.expect("the old port is let go");
        // Back, although the old listener still has that request.
        port.change_over(port.bound(old).await.unwrap()).await.unwrap();
        assert!(get(old).await.unwrap().ends_with("page"));
        go_on.notify_one();
        let mut answer = String::new();
        tokio::time::timeout(Duration::from_secs(5), asked.read_to_string(&mut answer)).await.expect("the connection ends").unwrap();
        assert!(answer.ends_with("whole"), "{answer}");
        stop.send(()).unwrap();
        tokio::time::timeout(Duration::from_secs(5), serving).await.expect("it stops").unwrap().unwrap();
        assert_eq!(port.change_over(port.bound(new).await.unwrap()).await.unwrap_err(), "The service is stopping.");
    }

    #[tokio::test]
    async fn the_stop_cuts_what_does_not_end_on_a_port_left_behind_too() {
        let store = temp_store("port-stop");
        let (first, port, moves) = at_start(&store, SocketAddr::new(HERE, 0)).await.unwrap();
        let begun = std::sync::Arc::new(tokio::sync::Notify::new());
        let b = begun.clone();
        let app = axum::Router::new().fallback(|| async move { b.notify_one(); std::future::pending::<()>().await });
        let (stop, stopped) = oneshot::channel::<()>();
        let serving = tokio::spawn(serve(app, first, None, moves, async move { let _ = stopped.await; }));
        let mut asked = tokio::net::TcpStream::connect(port.listen()).await.unwrap();
        asked.write_all(b"GET / HTTP/1.1\r\nHost: localhost\r\n\r\n").await.unwrap();
        begun.notified().await;
        port.change_over(port.bound(free()).await.unwrap()).await.unwrap();
        stop.send(()).unwrap();
        tokio::time::timeout(CLOSE_WITHIN * 2, serving).await.expect("it stops").unwrap().unwrap();
    }

    #[tokio::test]
    async fn a_connection_that_never_ends_the_head_of_its_request_is_closed() {
        let handle = Door::new();
        let server = given_up_after(axum_server::bind(SocketAddr::new(HERE, 0)), Duration::from_millis(200)).handle(handle.clone());
        tokio::spawn(server.serve(axum::Router::<()>::new().into_make_service()));
        let mut slow = tokio::net::TcpStream::connect(handle.listening().await.unwrap()).await.unwrap();
        slow.write_all(b"GET / HTTP/1.1\r\nHost: localhost\r\nX: ").await.unwrap();
        let mut said = vec![];
        tokio::time::timeout(Duration::from_secs(5), slow.read_to_end(&mut said)).await.expect("the connection is closed").ok();
    }
}

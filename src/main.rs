//! OpenXClient: an administration and viewing client for Milestone XProtect.
//! One process: it serves the web page, answers its API, and applies the work schedules in the background.

mod api;
mod archive;
mod assistant;
mod av1;
mod backup;
mod catalog;
mod certificates;
mod changes;
mod command;
mod connectors;
mod datafolder;
mod datastore;
mod dxf;
mod events;
mod export;
mod forums;
mod h26x;
mod imageserver;
mod iostatus;
mod lapse;
mod mip;
mod mobilestatus;
mod objectsearch;
mod live;
mod log;
mod mapdraw;
mod migrate;
mod metadata;
mod metasearch;
mod metatraits;
mod milestone;
mod models;
mod mslog_names;
mod mslogs;
mod onvifcheck;
mod points;
mod port;
mod privacy;
mod ptz;
mod recorders;
mod report;
mod rtspcheck;
mod shifts;
mod store;
mod sync;
mod sound;
mod soundtrack;
mod speak;
mod statistics;
mod subservice;
mod sysstatus;
mod tls;
mod wall;
mod xrules;
mod xsounds;
mod win;
mod windows_login;
mod xengine;
mod xhealth;
mod xhttp;
mod xmail;
mod xmeta;
mod xmodbus;
mod xmqtt;
mod xopcua;
mod xsnmp;
mod xprotect;
mod xrecord;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use axum::extract::Request;
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use rust_embed::RustEmbed;

use crate::api::AppState;
use crate::store::Store;
use crate::sync::{Conn, Worker};

/// The page. A release build carries it inside the binary; a debug build reads it from web/, so
/// a change shows on reload.
#[derive(RustEmbed)]
#[folder = "web/"]
struct Web;

async fn page(request: Request) -> Response {
    let path = request.uri().path().trim_start_matches('/');
    let path = if path.is_empty() { "index.html" } else { path };
    // The documentation has no folder index: its address without a file leads to its first page.
    if path == "docs" || path == "docs/" {
        return axum::response::Redirect::permanent("/docs/index.html").into_response();
    }
    match Web::get(path) {
        Some(file) => {
            // A browser keeps the file and asks before every use whether it is still this one: `no-cache`, never a time
            // it may use it unasked. The tag is the file's content, so after an update the new file comes at once.
            let etag = format!("\"{}\"", file.metadata.sha256_hash()[..16].iter().map(|b| format!("{b:02x}")).collect::<String>());
            let same = request.headers().get_all(header::IF_NONE_MATCH).iter().filter_map(|v| v.to_str().ok()).any(|asked| names(asked, &etag));
            let headers = [
                (header::ETAG, etag),
                (header::CACHE_CONTROL, "no-cache".to_string()),
                (header::CONTENT_SECURITY_POLICY, policy(path)),
                (header::X_CONTENT_TYPE_OPTIONS, "nosniff".to_string()),
            ];
            if same { (StatusCode::NOT_MODIFIED, headers).into_response() } else { (headers, [(header::CONTENT_TYPE, content_type(path))], file.data.into_owned()).into_response() }
        }
        None => (StatusCode::NOT_FOUND, "Not found").into_response(),
    }
}

/// The policy a file of the page is served with. A worker takes its policy from the answer of its own script, so the
/// one that runs a model (WebAssembly) is the only file that may compile it; the page's own policy stays without.
fn policy(path: &str) -> String {
    let page = "default-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: https:; frame-ancestors 'none'; base-uri 'none'; form-action 'self'";
    if path == "js/objects-worker.js" { format!("{page}; script-src 'self' 'wasm-unsafe-eval'") } else { page.to_string() }
}

/// Whether an `If-None-Match` names the tag: any of its list does, a weak form of it too (the comparison for GET of
/// RFC 9110, 13.1.2), and `*` stands for any file there is.
fn names(if_none_match: &str, etag: &str) -> bool {
    if_none_match.split(',').map(str::trim).any(|asked| asked == "*" || asked.strip_prefix("W/").unwrap_or(asked) == etag)
}

/// What a file of the page is served as. The manifest of the installable app has a type of
/// its own, which browsers ask for.
fn content_type(path: &str) -> String {
    if path.ends_with(".webmanifest") {
        return "application/manifest+json".to_string();
    }
    mime_guess::from_path(path).first_or_octet_stream().as_ref().to_string()
}

fn program_data() -> PathBuf {
    PathBuf::from(std::env::var("ProgramData").unwrap_or_else(|_| "C:\\ProgramData".into()))
}

/// Whether this build carries the documentation (the offline copy of the website in web\docs).
pub fn has_docs() -> bool {
    Web::get("docs/index.html").is_some()
}

/// Which page this build carries: the SHA-256 of all its files, shortened. Every answer says it, so
/// that a page that was open during an upgrade notices that it is the old one and loads itself anew.
pub static PAGE_BUILD: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
    let mut names: Vec<_> = Web::iter().filter(|name| !name.starts_with("docs/")).collect();
    names.sort();
    let mut all = ring::digest::Context::new(&ring::digest::SHA256);
    for name in names {
        all.update(name.as_bytes());
        all.update(&Web::get(&name).map(|file| file.metadata.sha256_hash()).unwrap_or_default());
    }
    all.finish().as_ref()[..8].iter().map(|b| format!("{b:02x}")).collect()
});

/// Where a setting of the start came from.
#[derive(Clone, Copy, PartialEq, Debug)]
enum From {
    Argument,
    Environment,
    /// The variable of before the product was renamed (`MC_…`): still read, and said in the log.
    OldEnvironment,
    Default,
}

/// `--name value` from the command line, else the environment variable `OXC_<NAME>`, else the
/// one of the earlier name `MC_<NAME>`, else the default.
fn setting(args: &[String], name: &str, env: &str, default: &str, read: impl Fn(&str) -> Option<String>) -> (String, From) {
    if let Some(value) = args.iter().position(|a| a == name).and_then(|i| args.get(i + 1).cloned()) {
        return (value, From::Argument);
    }
    if let Some(value) = read(&format!("OXC_{env}")) {
        return (value, From::Environment);
    }
    match read(&format!("MC_{env}")) {
        Some(value) => (value, From::OldEnvironment),
        None => (default.to_string(), From::Default),
    }
}

const SERVICE_NAME: &str = "OpenXClient";
/// The data folder, under `%ProgramData%`, unless another is chosen.
const DATA_FOLDER: &str = "OpenXClient";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!("openxclient [--listen 127.0.0.1:5290] [--data <folder>] [--http] [--reset-connection] [--reset-port] [--service] [--open [docs]]");
        println!("  --listen            address and port of the page (also OXC_LISTEN)");
        println!("  --data              folder of the database, the certificate and the log (also OXC_DATA; default %ProgramData%\\OpenXClient)");
        println!("  --http              serve without encryption, for development; the default is HTTPS with tls\\cert.pem and tls\\key.pem of the data folder");
        println!("  --reset-connection  forget the stored service account and end: the first setup is asked for again at the next start");
        println!("  --reset-port        forget the port set in the page and end: the port of --listen is used again at the next start");
        println!("  --open              open the page (or, with docs, the documentation) of the installed service in the browser; for its shortcuts");
        println!("  --service           run as the Windows service {SERVICE_NAME} (set by the installer)");
        return;
    }
    // Run by the installer, as SYSTEM, before the service starts. It takes no folder: only the
    // default one is ever prepared.
    if args.iter().any(|a| a == "--prepare-data") {
        let base = win::program_data().ok_or_else(|| "Windows does not say where ProgramData is".to_string());
        match base.and_then(|base| datafolder::prepare(&base.join(DATA_FOLDER), datafolder::ACCESS)) {
            Ok(said) => println!("{said}"),
            Err(said) => {
                eprintln!("{said}");
                std::process::exit(1);
            }
        }
        return;
    }
    if let Some(at) = args.iter().position(|a| a == "--open") {
        service::show(args.get(at + 1).is_some_and(|a| a == "docs"));
        return;
    }
    if args.iter().any(|a| a == "--service") {
        if let Err(e) = service::start() {
            eprintln!("Cannot run as a service: {e}. Start it without --service in a console.");
            std::process::exit(1);
        }
        return;
    }
    let stop = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    if let Err(e) = run_to_the_end(run(args, stop, || {})) {
        eprintln!("{e}");
        std::process::exit(1);
    }
}

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread().enable_all().build().expect("the runtime starts")
}

/// How long blocking work (a name lookup, a file) still running after the service has stopped is waited for. A
/// dropped runtime waits for it without end, and the service manager was told "stopping" all the while: an
/// upgrade gave up after 30 s and the process had to be ended by hand.
const LEFT_BEHIND_AFTER: std::time::Duration = std::time::Duration::from_secs(2);

/// Runs `work` on a runtime of its own and ends that runtime within `LEFT_BEHIND_AFTER`.
fn run_to_the_end<T>(work: impl std::future::Future<Output = T>) -> T {
    let runtime = runtime();
    let result = runtime.block_on(work);
    runtime.shutdown_timeout(LEFT_BEHIND_AFTER);
    result
}

/// Whether a run ends after what `--reset-connection` and `--reset-port` did. By hand it does: gone on,
/// it would serve the page of the service's data folder as whoever ran it (a first setup there seals
/// the password for that Windows account, which the service cannot read) beside a service that may
/// run. Under the service manager the start goes on.
fn ends_after_reset(args: &[String]) -> bool {
    let has = |flag: &str| args.iter().any(|a| a == flag);
    (has("--reset-connection") || has("--reset-port")) && !has("--service")
}

/// Serves until `stop` is done. An error is a sentence about why it could not start. `serving` is
/// called once, when the port is bound and everything the page needs is there.
async fn run(args: Vec<String>, stop: impl std::future::Future<Output = ()> + Send + 'static, serving: impl FnOnce()) -> Result<(), String> {
    let started = std::time::Instant::now();
    let env = |name: &str| std::env::var(name).ok();
    let (listen, listen_from) = setting(&args, "--listen", "LISTEN", "127.0.0.1:5290", env);
    let (data, data_from) = setting(&args, "--data", "DATA", &program_data().join(DATA_FOLDER).to_string_lossy(), env);
    let data = PathBuf::from(data);
    let plain = args.iter().any(|a| a == "--http");
    // A data folder that was deleted under the installed service comes back as the installer makes
    // it: one open to every user would be set aside at the next upgrade.
    if data_from == From::Default && args.iter().any(|a| a == "--service") {
        let _ = datafolder::make(&data, datafolder::ACCESS);
    }
    std::fs::create_dir_all(&data).map_err(|e| format!("Cannot create {}: {e}", data.display()))?;
    log::init(&data, log::Limits::default());
    log::catch_panics();
    let fail = |line: String| {
        crate::error!("the service cannot start {}", log::kv("said", &line));
        line
    };
    let version = env!("CARGO_PKG_VERSION");
    crate::info!(
        "starting OpenXClient version={version} build={} pid={} os=\"Windows {}\" arch={} {} {} {} service={}",
        if cfg!(debug_assertions) { "debug" } else { "release" },
        std::process::id(),
        win::os_version(),
        std::env::consts::ARCH,
        log::kv("computer", &std::env::var("COMPUTERNAME").unwrap_or_default()),
        log::kv("data", &data.to_string_lossy()),
        log::kv("listen", &format!("{}://{listen}", if plain { "http" } else { "https" })),
        args.iter().any(|a| a == "--service")
    );

    for (from, name) in [(listen_from, "LISTEN"), (data_from, "DATA")] {
        if from == From::OldEnvironment {
            crate::warn!("the environment variable MC_{name} has the name of before the product was renamed: it is still read, set OXC_{name} instead");
        }
    }
    // A restore that was confirmed: put in place before anything reads the database.
    let restored = backup::finish_restore(&data).map_err(fail)?;
    // An installation under the earlier name: a database of that name in this data folder gets
    // its new name where it is; and the folder the earlier service had by itself is copied into
    // the one this service has by itself (never into a folder that was chosen).
    let earlier = [Some(data.clone()), (data_from == From::Default).then(|| program_data().join(migrate::OLD_FOLDER))];
    let taken = earlier.into_iter().flatten().find_map(|old| migrate::take_over(&old, &data, &migrate::Checks::of_windows()));
    match &taken {
        Some(migrate::Taken::Done(said)) => crate::info!("{said}"),
        Some(migrate::Taken::Not(said)) => crate::warn!("{said}"),
        Some(migrate::Taken::Failed(said)) => crate::error!("{said}"),
        None => {}
    }

    // The data folder holds the key of the certificate and the sealed login of the service: said when others may read it.
    match win::readable_by_others(&data) {
        Ok(others) if !others.is_empty() => crate::warn!("the data folder can be read by others than SYSTEM, the Administrators and the account of the service {} {}", log::kv("folder", &data.to_string_lossy()), log::kv("readable_by", &others.join(", "))),
        Ok(_) => {}
        Err(e) => crate::warn!("who may read the data folder could not be told {}", log::kv("said", &e)),
    }
    let aside = datafolder::set_aside(&data);
    if let Some(newest) = aside.last() {
        crate::warn!("the installer found something it could not trust in the place of the data folder and set it aside: look at what is in it, then delete it {} count={}", log::kv("newest", newest), aside.len());
    }
    let store = Arc::new(Store::open(&data.join("openxclient.db")).map_err(fail)?);
    // The level and the bounds of the log as the settings have them, from the first line on.
    let limits = api::apply_log_settings(&store);
    log::set_limits(limits);
    let backups = backup::Backups::new(&data);
    if let Some(done) = restored {
        if done.ok {
            crate::info!("backup restored {}", log::kv("said", &done.said));
        } else {
            crate::error!("a backup could not be restored, the earlier database goes on {}", log::kv("said", &done.said));
        }
        store.audit(&done.who, "Backup restored", &done.said, done.ok);
        backups.state().restored = Some((done.ok, done.said));
    }
    if matches!(taken, Some(migrate::Taken::Done(_))) {
        if let Some(said) = migrate::first_setup_is_open(&store) {
            crate::error!("{said}");
        }
    }
    let (reset_connection, reset_port) = (args.iter().any(|a| a == "--reset-connection"), args.iter().any(|a| a == "--reset-port"));
    if reset_connection {
        store.forget_connection();
        // Not to be brought back by the data of an installation under the earlier name.
        store.set_setting(migrate::DONE, "the stored connection was removed from the command line");
        store.audit("", "Settings", "Stored connection removed from the command line", true);
        println!("The stored service account was removed.");
    }
    if reset_port {
        store.try_forget_setting(port::KEY).map_err(fail)?;
        store.audit("", "Port changed", "The port set in the page was removed from the command line", true);
        println!("The port set in the page was removed.");
    }
    if ends_after_reset(&args) {
        // The database is closed here, with what was removed written into its file.
        drop(store);
        crate::info!("ended after the reset from the command line connection={reset_connection} port={reset_port}");
        println!("Now start the service OpenXClient, or restart it if it is running: until then it goes on with what it had when it started.");
        if reset_connection {
            println!("Then open the page on this computer: it asks for the first setup.");
        }
        if reset_port {
            println!("The service then listens on the port it was installed with.");
        }
        return Ok(());
    }
    store.note_left_role_members();
    let address: std::net::SocketAddr = listen.parse().map_err(|_| fail(format!("'{listen}' is not an address like 0.0.0.0:5290")))?;
    let (listener, page_port, moves) = port::at_start(&store, address).await.map_err(fail)?;
    let address = page_port.listen();

    // The certificate of the page, before anything is served. A PFX file someone put into tls\ is taken first.
    let tls = if plain {
        None
    } else {
        // ring builds without extra tools on Windows; the other provider needs CMake and NASM.
        #[allow(deprecated)]
        let _ = rustls::crypto::ring::default_provider().install_default();
        match tls::take_dropped_pfx(&data) {
            Some(Ok(said)) => {
                crate::info!("{said}");
                store.audit("", "Certificate replaced", &said, true);
            }
            Some(Err(said)) => crate::error!("{said}"),
            None => {}
        }
        let (cert, key) = tls::ensure(&data).map_err(fail)?.inspect_new(|text| if text.contains("was not usable") { crate::warn!("{text}") } else { crate::info!("{text}") });
        match tls::current(&data) {
            Ok((info, self_made)) => crate::info!("certificate of the page {} {} self_signed={self_made} not_after={} days_left={} {}", log::kv("subject", &info.subject), log::kv("names", &info.names.join(",")), info.not_after.format("%Y-%m-%d"), (info.not_after - chrono::Utc::now()).num_days(), log::kv("sha256", &info.fingerprint)),
            Err(e) => crate::warn!("certificate of the page cannot be read {}", log::kv("said", &e)),
        }
        let config = axum_server::tls_rustls::RustlsConfig::from_pem_file(&cert, &key).await.map_err(|e| fail(format!("Cannot read the certificate {} and its key: {e}", cert.display())))?;
        Some(api::Tls { data: data.clone(), config })
    };
    let certificate = tls.as_ref().map(|t| t.config.clone());

    let conn = Arc::new(Conn::new(store.clone()));
    let worker = Arc::new(Worker::default());
    let recorders = Arc::new(recorders::Recorders::new(conn.clone(), store.clone()));
    let reports = Arc::new(report::Reports::new(data.join("reports"), store.clone(), conn.clone(), recorders.clone()));
    let live = live::Live::new(conn.clone(), recorders.clone(), store.clone());
    let wall = wall::Wall::new(store.clone(), conn.clone());
    let points = points::Points::new(store.clone());
    let connectors = connectors::Connectors::new(store.clone(), points.clone());
    let xrules = xengine::XRules::new(store.clone(), conn.clone(), recorders.clone(), wall.clone(), points.clone(), connectors.clone(), live.clone());
    if let Some(tls) = &tls {
        xrules.own_certificate(tls.data.clone());
    }
    let state = Arc::new(AppState {
        store: store.clone(),
        conn: conn.clone(),
        worker: worker.clone(),
        reports: reports.clone(),
        archive: archive::Archive::new(live.clone()),
        exports: export::Exports::new(live.clone(), data.join("exports")),
        sounds: sound::Sounds::new(live.clone()),
        speaks: speak::Speaks::new(live.clone()),
        searches: metasearch::Searches::new(live.clone()),
        object_searches: objectsearch::ObjectSearches::new(live.clone()),
        ptz: ptz::Ptz::new(live.clone()),
        wall,
        points,
        connectors,
        xrules,
        forums: forums::Hub::new(),
        live,
        recorders,
        sysstatus: sysstatus::SysStatus::default(),
        io: iostatus::IoStatus::default(),
        mobile: mobilestatus::MobileStatus::default(),
        mip: mip::Mip::default(),
        sessions: Mutex::new(HashMap::new()),
        signins: Default::default(),
        external: Default::default(),
        secure: !plain,
        tls,
        place: api::Place::new(data.clone(), page_port),
        statistics: Arc::new(statistics::Statistics::new(data.join("statistics.db"))),
        datastore: Arc::new(datastore::DataStore::new(data.join("datastorage.db"), datastore::Settings::read(&store).map_or(datastore::DEFAULT_DAYS, |s| s.days))),
        local_tiles: api::LocalTiles::new(&data),
        object_model: api::ObjectModel::new(&data),
        backups: Arc::new(backups),
        restart: Default::default(),
    });
    {
        let number = |key: &str, default: u64| store.setting(key).and_then(|v| v.trim().parse::<u64>().ok()).unwrap_or(default);
        let connection = store.connection();
        let (level, parts, _) = log::level();
        crate::info!(
            "settings {} {} live_max_streams={} live_max_viewers={} archive_max_sessions={} archive_max_per_user={} archive_max_cells={} exports_max_total_gb={} log_level={} {} log_file_mb={} log_keep_days={} log_total_mb={} milestone_parallel=6 permission_task_every_ms=1000",
            log::kv("milestone", connection.as_ref().map_or("(not set up)", |c| c.server_url.as_str())),
            log::kv("account", connection.as_ref().map_or("-", |c| c.username.as_str())),
            number("liveMaxStreams", live::Limits::default().max_upstreams as u64),
            number("liveMaxViewers", live::Limits::default().max_viewers as u64),
            number("archiveMaxSessions", archive::Limits::default().max_sessions as u64),
            number("archiveMaxPerUser", archive::Limits::default().max_per_user as u64),
            number("archiveMaxCells", archive::Limits::default().max_cells as u64),
            number("exportsMaxTotalGb", 20),
            level.word(),
            log::kv("log_detail_of", &parts.join(",")),
            limits.file_bytes / 1048576,
            limits.keep_days,
            limits.total_bytes / 1048576
        );
        if let Some(warning) = connection.as_ref().and_then(|c| api::unencrypted(&c.server_url)) {
            crate::warn!("{warning}");
        }
    }
    let running = state.clone();
    // The worker is what applies the work schedules. Should it ever die, the whole service goes down with
    // it, so that Windows starts it again, instead of a page that answers while nothing is applied.
    let working = tokio::spawn(worker.run(store, conn));
    tokio::spawn(async move {
        if let Err(e) = working.await {
            crate::error!("the worker stopped unexpectedly, ending the service so that it is started again {}", log::kv("said", &e.to_string()));
            std::process::exit(1);
        }
    });
    // Everything else that runs beside the requests is started again should it ever die (`log::background`).
    log::background("daily report", move || reports.clone().run());
    let app = state.clone();
    log::background("system status", move || sysstatus::run(app.clone()));
    let app = state.clone();
    log::background("statistics", move || statistics::run(app.clone()));
    let app = state.clone();
    log::background("data storage", move || datastore::run(app.clone()));
    let app = state.clone();
    log::background("XRules health", move || xengine::run_health(app.clone()));
    let app = state.clone();
    log::background("tidying", move || api::keep_tidy(app.clone()));
    let app = state.clone();
    log::background("check for a new release", move || api::updates::run(app.clone()));
    let (wall, rules) = (state.wall.clone(), state.xrules.clone());
    log::background("events of Milestone", move || wall.clone().run(rules.clone()));
    let xrules = state.xrules.clone();
    // Each of its parts is background work of its own.
    xrules.clone().run().await;
    let points = state.points.clone();
    let saving = points.clone();
    log::background("data points", move || saving.clone().run());
    let conn = state.conn.clone();
    log::background("configuration changes", move || changes::run(conn.clone()));
    let app = state.clone();
    log::background("mobile servers", move || mobilestatus::run(app.clone()));
    let app = state.clone();
    log::background("sub service", move || mip::run(app.clone()));
    let app = state.clone();
    log::background("automatic backup", move || backup::run(app.clone()));

    // A restore ends the service, orderly, so that it is started again with the restored data.
    let (restarting, ending) = (state.clone(), state.clone());
    // The router the assistant's tools are sent through: the same guard before the same routes, without the page. It
    // is handed to the requests of the served one only, so that no tool reaches the assistant again.
    let inside = api::guarded(api::routes(), &state).with_state(state.clone());
    let app = api::guarded(api::routes().fallback(page), &state).with_state(state).layer(axum::Extension(assistant::Inside(inside)));
    crate::debug!("assistant tools={} routes_that_are_none={}", assistant::tools::all().count(), assistant::tools::not_tools().count());
    let (close, closing) = tokio::sync::oneshot::channel::<()>();
    let (sockets_ended, sockets_end) = tokio::sync::oneshot::channel::<std::time::Instant>();
    tokio::spawn(async move {
        tokio::select! {
            _ = stop => {}
            _ = restarting.restart.now.notified() => {}
        }
        let sessions = running.sessions.lock().map(|s| s.len()).unwrap_or(0);
        crate::info!("stopping: asked to stop sessions={sessions} live={} archive_sessions={} exports={} wall={} {}", running.live.figures(), running.archive.open(), running.exports.figures(), running.wall.figures(), log::kv("requests_changing_something", &api::jobs_running().join(" | ")));
        let _ = close.send(());
        // The sockets end by themselves now, each through its own closing (a moving camera is told
        // to stop, a view gets its entry in Activity), while the listener lets its connections go.
        let asked = std::time::Instant::now();
        tokio::join!(running.ptz.close_all(SOCKETS_WAIT), running.archive.close_all(SOCKETS_WAIT), running.sounds.close_all(SOCKETS_WAIT), running.speaks.close_all(SOCKETS_WAIT), running.searches.close_all(SOCKETS_WAIT), running.object_searches.close_all(SOCKETS_WAIT), running.live.close_all(SOCKETS_WAIT), running.wall.close_all(SOCKETS_WAIT), running.xrules.close_all(SOCKETS_WAIT), running.forums.close_all(SOCKETS_WAIT), running.mobile.close_all(SOCKETS_WAIT), running.mip.close_all(SOCKETS_WAIT));
        let _ = sockets_ended.send(asked);
    });
    crate::info!("listening {} encrypted={}", log::kv("address", &format!("{}://{address}", if plain { "http" } else { "https" })), !plain);
    serving();
    let closing = async move {
        let _ = closing.await; // dropped only when the service ends
    };
    let served = port::serve(app, listener, certificate, moves, closing).await.map_err(|e| fail(format!("Cannot serve the page: {e}")));
    // Nobody is answered any more, but a change that is half way at Milestone is let to its end
    // (and to its entry in Activity) before everything is dropped.
    if served.is_ok() {
        let asked = tokio::time::timeout(SOCKETS_WAIT + std::time::Duration::from_secs(1), sockets_end).await.ok().and_then(Result::ok);
        api::finish_jobs(left_for_requests(asked.map(|at| at.elapsed()))).await;
    }
    // What was counted since the last save, when nobody is answered any more.
    points.persist();
    xrules.flush();
    crate::info!("stopped {} uptime_s={}", log::kv("clean", &served.is_ok().to_string()), started.elapsed().as_secs());
    // An error without "stopped": under the service manager Windows starts the service again (`service::end`).
    if served.is_ok() && ending.restart.asked.load(std::sync::atomic::Ordering::SeqCst) {
        return Err("The service ends to be started again with the restored data.".to_string());
    }
    served
}

/// How long the service takes to stop at most, from the moment it is asked: the sockets first,
/// then the requests that are still changing something get what is left of it. Windows Installer
/// waits 30 seconds for a service to stop and gives up an upgrade or a removal after that. How
/// long Windows waits for a service when the computer shuts down is not measured, and nothing here counts on it.
const STOP_WITHIN: std::time::Duration = std::time::Duration::from_secs(25);
/// How long it waits for the live, archive and PTZ sockets to end: a stop of a camera that times
/// out once (4 s) is tried again within it.
const SOCKETS_WAIT: std::time::Duration = std::time::Duration::from_secs(10);
/// What the service manager is told while the service stops: it is done within this.
const STOP_HINT: std::time::Duration = std::time::Duration::from_secs(30);
/// And while it starts: the next checkpoint comes within this (one is told every second).
const START_HINT: std::time::Duration = std::time::Duration::from_secs(30);

/// How long requests that are still changing something are waited for, when the sockets took
/// `passed` of the stop (None: they did not say that they ended).
fn left_for_requests(passed: Option<std::time::Duration>) -> std::time::Duration {
    STOP_WITHIN.saturating_sub(passed.unwrap_or(SOCKETS_WAIT + std::time::Duration::from_secs(1)))
}

/// Running under the Windows service manager: it starts the process, and its stop ends the server.
mod service {
    use std::ffi::OsString;
    use std::time::Duration;

    use windows_service::service::{ServiceControl, ServiceControlAccept, ServiceExitCode, ServiceState, ServiceStatus, ServiceType};
    use windows_service::service_control_handler::{self, ServiceControlHandlerResult};
    use windows_service::{define_windows_service, service_dispatcher};

    use super::SERVICE_NAME;

    define_windows_service!(ffi_main, service_main);

    /// The port the installed service listens on now, asked of Windows: the process the service manager names, and
    /// the port it listens on. So nothing has to be written down where a user can read it. Both are told to every
    /// user of the computer.
    fn port() -> Option<u16> {
        use windows_service::service::ServiceAccess;
        use windows_service::service_manager::{ServiceManager, ServiceManagerAccess};
        let manager = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT).ok()?;
        let process = manager.open_service(SERVICE_NAME, ServiceAccess::QUERY_STATUS).ok()?.query_status().ok()?.process_id?;
        crate::win::listening_ports(process).first().copied().filter(|port| *port > 0)
    }

    /// Opens the page (or the documentation) of the installed service in the browser of the user: what the entries
    /// in the Start menu and on the desktop run.
    pub fn show(docs: bool) {
        match port() {
            Some(port) => crate::win::open_address(&format!("https://localhost:{port}/{}", if docs { "docs/index.html" } else { "" })),
            None => crate::win::message(SERVICE_NAME, "The service OpenXClient is not running."),
        }
    }

    pub fn start() -> windows_service::Result<()> {
        service_dispatcher::start(SERVICE_NAME, ffi_main)
    }

    /// Where the service is, as the service manager is told it.
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub(super) enum Phase {
        /// Until the port is bound: "start pending", so whoever waits for the start (the installer) waits for the page.
        Starting,
        Running,
        /// A stop was asked.
        Stopping,
        Ended,
    }

    impl Phase {
        pub(super) fn told(self) -> ServiceState {
            match self {
                Phase::Starting => ServiceState::StartPending,
                Phase::Running => ServiceState::Running,
                Phase::Stopping => ServiceState::StopPending,
                Phase::Ended => ServiceState::Stopped,
            }
        }

        /// The page is served: running, unless a stop was asked meanwhile ("running" is never told after "stopping").
        pub(super) fn serves(self) -> Phase {
            if self == Phase::Starting { Phase::Running } else { self }
        }

        /// A stop was asked, at whatever moment before the end.
        pub(super) fn stops(self) -> Phase {
            if self == Phase::Ended { self } else { Phase::Stopping }
        }
    }

    /// How the process of the service ends.
    #[derive(Debug, PartialEq)]
    pub(super) enum End {
        /// "Stopped" is told, with this exit code.
        Stopped(u32),
        /// The process ends without telling "stopped": Windows takes that for a failure and runs the
        /// recovery actions of the installer (a restart after 30 s, twice a day).
        Died,
    }

    /// `ok`: how `run` ended; `at`: where the service was then. Whatever ends with an error without
    /// a stop having been asked is a death: a start that failed, and a page that stopped being served.
    pub(super) fn end(ok: bool, at: Phase) -> End {
        match (ok, at) {
            (true, _) => End::Stopped(0),
            (false, Phase::Stopping) => End::Stopped(1),
            (false, _) => End::Died,
        }
    }

    fn status(state: ServiceState, exit: u32, checkpoint: u32) -> ServiceStatus {
        ServiceStatus {
            service_type: ServiceType::OWN_PROCESS,
            current_state: state,
            controls_accepted: if state == ServiceState::Running { ServiceControlAccept::STOP | ServiceControlAccept::SHUTDOWN } else { ServiceControlAccept::empty() },
            exit_code: ServiceExitCode::Win32(exit),
            checkpoint,
            // Stopping waits for open connections and for changes that are half way (see `STOP_WITHIN`).
            wait_hint: match state {
                ServiceState::StopPending => super::STOP_HINT,
                ServiceState::StartPending => super::START_HINT,
                _ => Duration::from_secs(10),
            },
            process_id: None,
        }
    }

    fn service_main(_arguments: Vec<OsString>) {
        let (tx, rx) = tokio::sync::oneshot::channel::<()>();
        let tx = std::sync::Mutex::new(Some(tx));
        let handler = move |control| match control {
            ServiceControl::Stop | ServiceControl::Shutdown => {
                if let Some(tx) = tx.lock().ok().and_then(|mut t| t.take()) {
                    let _ = tx.send(());
                }
                ServiceControlHandlerResult::NoError
            }
            ServiceControl::Interrogate => ServiceControlHandlerResult::NoError,
            _ => ServiceControlHandlerResult::NotImplemented,
        };
        let Ok(handle) = service_control_handler::register(SERVICE_NAME, handler) else { return };
        // Where the service is: held while a state is told, so that none is told after one that follows it.
        let phase = std::sync::Arc::new(std::sync::Mutex::new(Phase::Starting));
        // The service manager (and an installer that waits for it) is told every second that the start, and later
        // the stop, goes on: taking over an earlier data folder or making a certificate may take a while.
        let pending = move |phase: std::sync::Arc<std::sync::Mutex<Phase>>, during: Phase| {
            std::thread::spawn(move || {
                for checkpoint in 1.. {
                    {
                        let phase = phase.lock().unwrap_or_else(|e| e.into_inner());
                        if *phase != during {
                            return;
                        }
                        let _ = handle.set_service_status(status(during.told(), 0, checkpoint));
                    }
                    std::thread::sleep(Duration::from_secs(1));
                }
            });
        };
        pending(phase.clone(), Phase::Starting);
        // The arguments of the process (not those of the start request) carry --listen and --data.
        let args: Vec<String> = std::env::args().skip(1).collect();
        let stopping = phase.clone();
        let stop = async move {
            let _ = rx.await;
            let asked = {
                let mut phase = stopping.lock().unwrap_or_else(|e| e.into_inner());
                *phase = phase.stops();
                *phase == Phase::Stopping
            };
            if asked {
                pending(stopping, Phase::Stopping);
            }
        };
        let served = phase.clone();
        let serving = move || {
            let mut phase = served.lock().unwrap_or_else(|e| e.into_inner());
            *phase = phase.serves();
            if *phase == Phase::Running {
                let _ = handle.set_service_status(status(ServiceState::Running, 0, 0));
            }
        };
        let result = super::run_to_the_end(super::run(args, stop, serving));
        let mut phase = phase.lock().unwrap_or_else(|e| e.into_inner());
        let ended = end(result.is_ok(), *phase);
        *phase = Phase::Ended;
        match ended {
            End::Stopped(exit) => {
                let _ = handle.set_service_status(status(ServiceState::Stopped, exit, 0));
            }
            // The reason is in the log already (`run` writes it, each line straight to the file). The helper
            // process of the sub service ends with this one: its job object closes with the process.
            End::Died => std::process::exit(1),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_file_of_the_page_has_a_tag_of_its_content_and_is_not_sent_again_to_who_has_it() {
        let ask = |path: &'static str, has: Option<String>| async move {
            let mut request = Request::builder().uri(path);
            if let Some(has) = has {
                request = request.header("If-None-Match", has);
            }
            let answer = page(request.body(axum::body::Body::empty()).unwrap()).await;
            let header = |name: &str| answer.headers().get(name).and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
            let (status, etag, cache, sniff, policy, kind) = (answer.status().as_u16(), header("etag"), header("cache-control"), header("x-content-type-options"), header("content-security-policy"), header("content-type"));
            let body = axum::body::to_bytes(answer.into_body(), usize::MAX).await.unwrap();
            (status, etag, [cache, sniff, policy, kind], body.len())
        };
        let (status, etag, said, size) = ask("/index.html", None).await;
        assert_eq!((status, said[0].as_str(), said[1].as_str(), said[3].as_str()), (200, "no-cache", "nosniff", "text/html"));
        assert!(etag.len() == 34 && etag.starts_with('"') && etag.ends_with('"') && size > 0 && said[2].contains("frame-ancestors 'none'"), "{etag}");
        assert_eq!(ask("/", None).await.1, etag, "the address of the page alone is the same file");
        // Who has it is told so, with the same headers and no body.
        for has in [etag.clone(), format!("W/{etag}"), format!("\"other\", {etag}"), "*".to_string()] {
            let again = ask("/index.html", Some(has.clone())).await;
            assert_eq!((again.0, &again.1, &again.2[..3], again.3), (304, &etag, &said[..3], 0), "{has}");
        }
        // Another file, or the tag of an earlier build: sent whole.
        for has in ["\"other\"".to_string(), etag.trim_matches('"').to_string(), String::new()] {
            assert_eq!(ask("/index.html", Some(has.clone())).await.0, 200, "{has}");
        }
        assert_ne!(ask("/app.css", None).await.1, etag);
        // Only the worker that runs a model may compile WebAssembly; the page's own policy has no word of scripts.
        assert!(!said[2].contains("script-src") && !said[2].contains("wasm"), "{}", said[2]);
        assert_eq!(policy("js/objects-worker.js"), format!("{}; script-src 'self' 'wasm-unsafe-eval'", said[2]));
        for other in ["index.html", "js/app.js", "js/objectsearch.js", "js/Objects-Worker.js"] {
            assert_eq!(policy(other), said[2], "{other}");
        }
        // What is not there is not there, whatever is asked.
        let none = ask("/no-such-file.js", Some("*".into())).await;
        assert_eq!((none.0, none.1.as_str()), (404, ""));
        assert!(names("\"a\" , W/\"b\"", "\"b\"") && !names("\"a\", \"bb\"", "\"b\"") && !names("", "\"b\""));
    }

    #[test]
    fn a_reset_by_hand_ends_the_program_and_one_under_the_service_manager_goes_on() {
        let ends = |args: &[&str]| ends_after_reset(&args.iter().map(|a| a.to_string()).collect::<Vec<_>>());
        assert!(ends(&["--reset-connection"]) && ends(&["--reset-port", "--data", "x"]) && ends(&["--reset-connection", "--reset-port"]));
        assert!(!ends(&["--reset-connection", "--service"]) && !ends(&["--service", "--reset-port"]));
        assert!(!ends(&[]) && !ends(&["--service"]) && !ends(&["--listen", "127.0.0.1:1"]));
    }

    #[test]
    fn the_end_of_the_service_does_not_wait_for_blocking_work_that_hangs() {
        let began = std::time::Instant::now();
        let answer = run_to_the_end(async {
            tokio::task::spawn_blocking(|| std::thread::sleep(std::time::Duration::from_secs(60)));
            7
        });
        assert_eq!(answer, 7);
        assert!(began.elapsed() < LEFT_BEHIND_AFTER + std::time::Duration::from_secs(3), "took {:?}", began.elapsed());
    }

    #[test]
    fn a_setting_comes_from_the_command_line_then_the_new_variable_then_the_old_one() {
        let args: Vec<String> = ["--listen", "0.0.0.0:1"].iter().map(|a| a.to_string()).collect();
        let both = |name: &str| Some(name.to_string());
        let old = |name: &str| name.starts_with("MC_").then(|| name.to_string());
        assert_eq!(setting(&args, "--listen", "LISTEN", "d", both), ("0.0.0.0:1".to_string(), From::Argument));
        assert_eq!(setting(&args, "--data", "DATA", "d", both), ("OXC_DATA".to_string(), From::Environment));
        assert_eq!(setting(&args, "--data", "DATA", "d", old), ("MC_DATA".to_string(), From::OldEnvironment));
        assert_eq!(setting(&args, "--data", "DATA", "d", |_| None), ("d".to_string(), From::Default));
    }

    #[test]
    fn the_service_is_running_only_once_it_serves_and_a_start_that_fails_is_a_death() {
        use service::{end, End, Phase};
        use windows_service::service::ServiceState;
        // Told until the port is bound: start pending, then running; a stop that came first stays one.
        assert_eq!((Phase::Starting.told(), Phase::Starting.serves().told()), (ServiceState::StartPending, ServiceState::Running));
        assert_eq!((Phase::Starting.stops().serves().told(), Phase::Running.stops().told(), Phase::Ended.stops().told(), Phase::Ended.serves().told()), (ServiceState::StopPending, ServiceState::StopPending, ServiceState::Stopped, ServiceState::Stopped));
        // An error without a stop having been asked ends the process without "stopped", so that Windows starts it again.
        assert_eq!((end(false, Phase::Starting), end(false, Phase::Running)), (End::Died, End::Died));
        // A stop that was asked is told as stopped, however it went; so is an end without an error.
        assert_eq!((end(true, Phase::Stopping), end(false, Phase::Stopping), end(true, Phase::Running)), (End::Stopped(0), End::Stopped(1), End::Stopped(0)));
        assert!(START_HINT > std::time::Duration::from_secs(1));
    }

    #[test]
    fn the_service_stops_within_what_windows_installer_waits_for() {
        let s = std::time::Duration::from_secs;
        // The sockets, then the requests: together never more than the bound, which is under the hint and the 30 seconds of the installer.
        assert!(SOCKETS_WAIT < STOP_WITHIN && STOP_WITHIN < STOP_HINT && STOP_HINT <= s(30));
        assert_eq!((left_for_requests(Some(s(0))), left_for_requests(Some(s(10))), left_for_requests(Some(s(40))), left_for_requests(None)), (s(25), s(15), s(0), s(14)));
    }

    #[test]
    fn the_page_can_be_installed_as_an_app() {
        assert_eq!(content_type("manifest.webmanifest"), "application/manifest+json");
        assert_eq!((content_type("icons/icon-192.png"), content_type("favicon.svg"), content_type("js/app.js").starts_with("text/javascript") || content_type("js/app.js").starts_with("application/javascript")), ("image/png".to_string(), "image/svg+xml".to_string(), true));
        // The manifest names what a browser asks of an installable page, and every icon it names is there.
        let manifest: serde_json::Value = serde_json::from_slice(&Web::get("manifest.webmanifest").expect("the manifest is part of the page").data).unwrap();
        assert_eq!((&manifest["name"], &manifest["start_url"], &manifest["display"]), (&serde_json::json!("OpenXClient"), &serde_json::json!("/"), &serde_json::json!("standalone")));
        let icons = manifest["icons"].as_array().unwrap();
        for size in ["192x192", "512x512"] {
            assert!(icons.iter().any(|i| i["sizes"] == size && i["type"] == "image/png" && i["purpose"] == "any"), "a PNG of {size}");
            assert!(icons.iter().any(|i| i["sizes"] == size && i["purpose"] == "maskable"), "a maskable icon of {size}");
        }
        for icon in icons {
            let file = Web::get(icon["src"].as_str().unwrap()).unwrap_or_else(|| panic!("{} is missing", icon["src"]));
            if icon["type"] == "image/png" {
                // A PNG says its size in its first chunk.
                let (w, h) = (u32::from_be_bytes(file.data[16..20].try_into().unwrap()), u32::from_be_bytes(file.data[20..24].try_into().unwrap()));
                assert_eq!(format!("{w}x{h}"), icon["sizes"].as_str().unwrap(), "{}", icon["src"]);
            }
        }
        let index = String::from_utf8(Web::get("index.html").unwrap().data.to_vec()).unwrap();
        assert!(index.contains("<link rel=\"manifest\" href=\"manifest.webmanifest\">") && index.contains("name=\"theme-color\""));
    }
}

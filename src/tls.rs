//! The certificate of the page. Without one, the first start makes a self-signed one, and makes a
//! new one before it runs out. A certificate that someone put there is never touched.
//! An administrator can put an own one there from the General page: checked first (it parses,
//! the key belongs to it, it is valid today), then put in place whole or not at all; the old
//! files stay as cert.pem.bak and key.pem.bak for 30 days, the way back at a start when the pair
//! in use is none, and the listener takes the new one without a restart.
//! The key is never returned, logged or written into Activity.

use std::net::{IpAddr, ToSocketAddrs};
use std::path::{Path, PathBuf};

use base64::Engine;
use chrono::{DateTime, Datelike, Duration, Local, NaiveDate, Utc};
use rcgen::{CertificateParams, DistinguishedName, DnType, KeyPair};
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};

/// How long a self-signed certificate is valid. Browsers refuse ones that run for much longer.
const VALID_DAYS: i64 = 820;
const RENEW_BEFORE_DAYS: i64 = 30;
/// The largest files an upload may bring: a chain of a few certificates, one key, one PFX.
pub const CERT_AT_MOST: usize = 256 * 1024;
pub const KEY_AT_MOST: usize = 64 * 1024;
pub const PFX_AT_MOST: usize = 1024 * 1024;

pub struct Files {
    cert: PathBuf,
    key: PathBuf,
    /// What happened, when a certificate was made.
    made: Option<String>,
}

impl Files {
    /// Calls `tell` when a new certificate was made, and gives the two paths.
    pub fn inspect_new(self, tell: impl FnOnce(&str)) -> (PathBuf, PathBuf) {
        if let Some(text) = &self.made {
            tell(text);
        }
        (self.cert, self.key)
    }
}

/// Addresses of this computer in a self-signed certificate: more are left out.
const ADDRESSES_AT_MOST: usize = 32;

/// The names the page is reached by: the loopback addresses, this computer's names and its addresses in the network.
fn names() -> Vec<String> {
    let mut all = vec!["localhost".to_string(), "127.0.0.1".to_string(), "::1".to_string()];
    let host = std::env::var("COMPUTERNAME").unwrap_or_default().to_lowercase();
    if !host.is_empty() {
        all.push(host.clone());
        let full = crate::win::full_computer_name().unwrap_or_default().to_lowercase();
        if full.starts_with(&format!("{host}.")) {
            all.push(full);
        }
        // Windows answers its own name with the addresses of all its network adapters.
        let found = (host.as_str(), 0).to_socket_addrs().map(|a| a.map(|a| a.ip()).collect()).unwrap_or_default();
        all.extend(addresses(found));
    }
    all
}

/// The addresses somebody may open the page by. IPv4 only: Windows gives itself new IPv6 addresses all the time.
fn addresses(found: Vec<IpAddr>) -> Vec<String> {
    let mut all: Vec<_> = found.into_iter().filter_map(|a| if let IpAddr::V4(a) = a { Some(a) } else { None }).filter(|a| !a.is_loopback() && !a.is_link_local() && !a.is_unspecified()).collect();
    all.sort();
    all.dedup();
    all.truncate(ADDRESSES_AT_MOST);
    all.iter().map(|a| a.to_string()).collect()
}

fn in_network(names: &[String]) -> bool {
    names.iter().any(|n| n.parse::<IpAddr>().is_ok_and(|a| !a.is_loopback()))
}

/// Whether the certificate in use is one of our own without any address of the network, as versions up to 1.5.0 made
/// them, while this computer has one: replaced at the start, once. An address that changes later is no reason: every
/// new certificate has to be trusted again on each computer.
fn lacks_addresses(data: &Path, now: &[String]) -> bool {
    paths(data).2.is_file() && in_network(now) && current_info(data).is_ok_and(|info| !in_network(&info.names))
}

fn paths(data: &Path) -> (PathBuf, PathBuf, PathBuf, PathBuf) {
    let dir = data.join("tls");
    (dir.join("cert.pem"), dir.join("key.pem"), dir.join("selfsigned.txt"), dir)
}

/// How long the pair before the current one is kept as cert.pem.bak and key.pem.bak: long enough
/// to notice a wrong certificate and to fall back at a start, not for ever (it holds a private key).
const BAK_DAYS: u64 = 30;

type Rename = fn(&Path, &Path) -> std::io::Result<()>;

fn move_file(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::rename(from, to)
}

fn wrong(what: &str, path: &Path, e: std::io::Error) -> String {
    format!("Cannot {what} {}: {e}", path.display())
}

fn beside(path: &Path, ending: &str) -> PathBuf {
    PathBuf::from(format!("{}.{ending}", path.display()))
}

/// A file with a private key is for the service and administrators only, whatever the folder
/// allows. Not being able to say so is a warning: the certificate is still put in place.
fn guard_key(path: &Path) {
    if !path.is_file() {
        return;
    }
    if let Err(e) = crate::win::restrict_to_service(path) {
        crate::warn!("the key file is not restricted to the service and administrators {} {}", crate::log::kv("file", &path.to_string_lossy()), crate::log::kv("said", &e));
    }
}

/// Whether a certificate (the first of its file) and a key, both PEM, belong together.
fn belong(cert: &[u8], key: &[u8]) -> bool {
    let Ok(certs) = CertificateDer::pem_slice_iter(cert).collect::<Result<Vec<_>, _>>() else { return false };
    let Ok(key) = PrivateKeyDer::from_pem_slice(key) else { return false };
    #[allow(deprecated)] // the provider main.rs installs
    let provider = rustls::crypto::ring::default_provider();
    !certs.is_empty() && rustls::sign::CertifiedKey::from_der(certs, key, &provider).is_ok()
}

fn pair_at(cert: &Path, key: &Path) -> bool {
    matches!((std::fs::read(cert), std::fs::read(key)), (Ok(c), Ok(k)) if belong(&c, &k))
}

/// Whether the self-signed certificate the mark stands for is about to run out.
fn due(mark: &Path, today: NaiveDate) -> bool {
    let last_day = std::fs::read_to_string(mark).ok().and_then(|text| NaiveDate::parse_from_str(text.trim(), "%Y-%m-%d").ok());
    mark.is_file() && last_day.map(|day| day - today < Duration::days(RENEW_BEFORE_DAYS)).unwrap_or(true)
}

/// A new self-signed certificate for these names with its key: (certificate, key, last day).
fn self_made(today: NaiveDate, names: &[String]) -> Result<(String, String, NaiveDate), String> {
    let wrong = |e: rcgen::Error| format!("Cannot make a certificate: {e}");
    let mut params = CertificateParams::new(names).map_err(wrong)?;
    let mut subject = DistinguishedName::new();
    // The longest name of the computer, which comes last of the names.
    let called = names.iter().rfind(|n| n.parse::<IpAddr>().is_err());
    subject.push(DnType::CommonName, called.cloned().unwrap_or_else(|| "localhost".into()));
    subject.push(DnType::OrganizationName, "OpenXClient (self-signed)");
    params.distinguished_name = subject;
    let (first, last) = (today - Duration::days(1), today + Duration::days(VALID_DAYS));
    params.not_before = rcgen::date_time_ymd(first.year(), first.month() as u8, first.day() as u8);
    params.not_after = rcgen::date_time_ymd(last.year(), last.month() as u8, last.day() as u8);
    let pair = KeyPair::generate().map_err(wrong)?;
    let made = params.self_signed(&pair).map_err(wrong)?;
    Ok((made.pem(), pair.serialize_pem(), last))
}

/// Puts a pair in place of the one in use, whole or not at all. Both are written beside the old
/// files first; the pair in use is copied to cert.pem.bak and key.pem.bak (an older .bak pair is
/// overwritten: only the pair before the current one is ever kept); then the key and the
/// certificate are renamed into place. When the second rename fails the key before is put back,
/// and no .new file is left whatever fails. Should the service die between the two renames, the
/// next start sees a pair that does not belong together and takes the .bak pair (`recover`).
fn swap(dir: &Path, cert_pem: &str, key_pem: &str, rename: Rename) -> Result<(), String> {
    let (cert, key) = (dir.join("cert.pem"), dir.join("key.pem"));
    let (cert_new, key_new) = (beside(&cert, "new"), beside(&key, "new"));
    let step = || -> Result<(), String> {
        std::fs::write(&cert_new, cert_pem).map_err(|e| wrong("write", &cert_new, e))?;
        std::fs::write(&key_new, key_pem).map_err(|e| wrong("write", &key_new, e))?;
        guard_key(&key_new);
        for now in [&cert, &key] {
            let kept = beside(now, "bak");
            if now.is_file() {
                std::fs::copy(now, &kept).map_err(|e| wrong("keep a copy of", now, e))?;
                // A copy keeps the time of its original: the days of a .bak count from now.
                let _ = std::fs::File::options().write(true).open(&kept).and_then(|f| f.set_modified(std::time::SystemTime::now()));
            } else {
                // Half of an older pair beside half of this one would be no pair to fall back to.
                let _ = std::fs::remove_file(&kept);
            }
        }
        guard_key(&beside(&key, "bak"));
        // The key first: the listener is given both from memory, nothing reads the files in between.
        rename(&key_new, &key).map_err(|e| wrong("replace", &key, e))?;
        if let Err(e) = rename(&cert_new, &cert) {
            let kept = beside(&key, "bak");
            let back = if kept.is_file() { std::fs::copy(&kept, &key).map(|_| ()) } else { std::fs::remove_file(&key) };
            return Err(format!("{}{}", wrong("replace", &cert, e), if back.is_err() { " The key before could not be put back either: the next start takes the pair kept as cert.pem.bak and key.pem.bak." } else { "" }));
        }
        guard_key(&key);
        Ok(())
    };
    let done = step();
    if done.is_err() {
        let _ = std::fs::remove_file(&cert_new);
        let _ = std::fs::remove_file(&key_new);
    }
    done
}

/// Sets or removes the mark by what the certificate in use is: one this service made is renewed
/// before it runs out, any other is never touched.
fn mark_as_it_is(data: &Path) {
    let (_, _, mark, _) = paths(data);
    match current_info(data) {
        Ok(info) if info.subject == info.issuer && info.issuer.contains("(self-signed)") => {
            let _ = std::fs::write(&mark, info.not_after.date_naive().to_string());
        }
        _ => {
            let _ = std::fs::remove_file(&mark);
        }
    }
}

/// The pair in use is no pair: a half is missing, or the key is not the key of the certificate
/// (a replace that was cut in the middle, or files someone put there). The service has to stay
/// reachable and nothing someone put there may be lost, so what is there is kept aside as
/// cert.pem.unused and key.pem.unused, never overwritten by a new certificate, and the pair
/// kept as .bak is taken when it is one. Says what was done; without a .bak pair the caller
/// makes a self-signed certificate.
fn recover(data: &Path) -> Result<String, String> {
    let (cert, key, mark, _) = paths(data);
    let what = match (cert.is_file(), key.is_file()) {
        (true, false) => "tls\\key.pem is missing",
        (false, true) => "tls\\cert.pem is missing",
        _ => "tls\\cert.pem and tls\\key.pem do not belong together or cannot be read",
    };
    // A name nothing has yet, the same for both halves: what was put aside before stays too.
    let ending = (1..).map(|n| if n == 1 { "unused".to_string() } else { format!("unused-{n}") }).find(|ending| !beside(&cert, ending).exists() && !beside(&key, ending).exists()).unwrap_or_default();
    for path in [&cert, &key] {
        if path.is_file() {
            let aside = beside(path, &ending);
            std::fs::rename(path, &aside).map_err(|e| wrong("put aside", path, e))?;
        }
    }
    guard_key(&beside(&key, &ending));
    let aside = format!("What was there is kept as cert.pem.{ending} and key.pem.{ending}.");
    let (cert_bak, key_bak) = (beside(&cert, "bak"), beside(&key, "bak"));
    if !pair_at(&cert_bak, &key_bak) {
        let _ = std::fs::remove_file(&mark);
        return Ok(format!("The certificate of the page was not usable: {what}, and no earlier pair is kept, so a self-signed certificate is made. {aside}"));
    }
    std::fs::copy(&key_bak, &key).map_err(|e| wrong("put back", &key, e))?;
    std::fs::copy(&cert_bak, &cert).map_err(|e| wrong("put back", &cert, e))?;
    guard_key(&key);
    mark_as_it_is(data);
    Ok(format!("The certificate of the page was not usable: {what}. The certificate before, kept as cert.pem.bak and key.pem.bak, is in use again. {aside}"))
}

/// The .bak pair goes when it is older than `BAK_DAYS`: it is the way back from a wrong
/// certificate, and the private key of a replaced certificate must not lie there for ever.
fn forget_old_bak(dir: &Path, now: std::time::SystemTime) {
    for name in ["cert.pem.bak", "key.pem.bak"] {
        let path = dir.join(name);
        let old = std::fs::metadata(&path).and_then(|m| m.modified()).ok().and_then(|at| now.duration_since(at).ok()).is_some_and(|age| age.as_secs() > BAK_DAYS * 86400);
        if old {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// Until when the pair before the current one is kept, when there is one: the page says so.
pub fn previous_kept_until(data: &Path) -> Option<DateTime<Utc>> {
    let at = std::fs::metadata(paths(data).3.join("cert.pem.bak")).and_then(|m| m.modified()).ok()?;
    Some(DateTime::<Utc>::from(at) + Duration::days(BAK_DAYS as i64))
}

/// Makes a self-signed certificate and puts it in place. Gives both as PEM and what to say.
fn renew(data: &Path, today: NaiveDate, names: &[String]) -> Result<(String, String, String), String> {
    let (cert, _, mark, dir) = paths(data);
    let (cert_pem, key_pem, last) = self_made(today, names)?;
    swap(&dir, &cert_pem, &key_pem, move_file)?;
    // The pair is in place: a mark that cannot be written must not make this a failure, or the
    // listener would go on with the certificate that is no longer on the disk.
    let unmarked = std::fs::write(&mark, last.to_string()).err().map(|e| {
        crate::warn!("the mark of the self-signed certificate was not written {} {}", crate::log::kv("file", &mark.to_string_lossy()), crate::log::kv("said", &e.to_string()));
        format!(". Its mark could not be written ({}): check the rights of that file", wrong("write", &mark, e))
    });
    Ok((cert_pem, key_pem, format!("Made a self-signed certificate for {} (valid until {last}): {}{}", names.join(", "), cert.display(), unmarked.unwrap_or_default())))
}

/// Makes sure tls\cert.pem and tls\key.pem exist in the data folder and belong together.
///
/// tls\selfsigned.txt marks a certificate this service made and holds its last day; only then is
/// it replaced when it is about to run out. Put your own cert.pem and key.pem there and delete
/// selfsigned.txt, and they are used as they are. A pair that is none (see `recover`) is put
/// aside, never overwritten. What a replace left half way (.new files) goes.
pub fn ensure(data: &Path) -> Result<Files, String> {
    ensure_for(data, &names())
}

fn ensure_for(data: &Path, names: &[String]) -> Result<Files, String> {
    let (cert, key, mark, dir) = paths(data);
    let today = Local::now().date_naive();
    std::fs::create_dir_all(&dir).map_err(|e| format!("Cannot create {}: {e}", dir.display()))?;
    for stray in ["cert.pem.new", "key.pem.new"] {
        let _ = std::fs::remove_file(dir.join(stray));
    }
    let mut said: Vec<String> = vec![];
    if (cert.is_file() || key.is_file()) && !pair_at(&cert, &key) {
        said.push(recover(data)?);
    }
    forget_old_bak(&dir, std::time::SystemTime::now());
    if !(cert.is_file() && key.is_file()) || due(&mark, today) {
        said.push(renew(data, today, names)?.2);
    } else if lacks_addresses(data, names) {
        said.push("The self-signed certificate of an earlier version named no address of this computer in the network and is replaced once: trust the new one on each computer that trusted it.".to_string());
        said.push(renew(data, today, names)?.2);
    }
    guard_key(&key);
    Ok(Files { cert, key, made: (!said.is_empty()).then(|| said.join(" ")) })
}

/// The new certificate and key as PEM, and what to say about them.
pub type Renewed = (Vec<u8>, Vec<u8>, String);

/// For the hourly timer: a self-signed certificate that is about to run out is replaced while the
/// service runs (None: nothing to do). Gives the new pair as PEM, for the listener, and what to
/// say. The .bak pair that is too old goes on the same occasion.
pub fn renew_if_due(data: &Path) -> Option<Result<Renewed, String>> {
    let (_, _, mark, dir) = paths(data);
    forget_old_bak(&dir, std::time::SystemTime::now());
    let today = Local::now().date_naive();
    due(&mark, today).then(|| renew(data, today, &names()).map(|(cert, key, said)| (cert.into_bytes(), key.into_bytes(), said)))
}

// ---------- an own certificate

/// What the page says about a certificate: of the first one of its file, the one browsers are shown.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Info {
    pub subject: String,
    pub issuer: String,
    /// The names and addresses it is valid for.
    pub names: Vec<String>,
    pub not_before: DateTime<Utc>,
    pub not_after: DateTime<Utc>,
    /// SHA-256 over the certificate, as browsers show it: "AB:CD:…".
    pub fingerprint: String,
    /// How many certificates the file holds: the certificate and the ones that vouch for it.
    pub chain: usize,
}

/// A certificate with its key, checked and ready to be written. `Debug` shows no key.
pub struct Checked {
    cert_pem: String,
    key_pem: String,
    pub info: Info,
}

impl std::fmt::Debug for Checked {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "Checked({}, {})", self.info.subject, self.info.fingerprint)
    }
}

fn pem(label: &str, der: &[u8]) -> String {
    let text = base64::engine::general_purpose::STANDARD.encode(der);
    let lines: Vec<&str> = text.as_bytes().chunks(64).map(|c| std::str::from_utf8(c).unwrap_or("")).collect();
    format!("-----BEGIN {label}-----\n{}\n-----END {label}-----\n", lines.join("\n"))
}

/// What one certificate says about itself.
pub(crate) fn info(der: &[u8], chain: usize) -> Result<Info, String> {
    use x509_parser::prelude::{FromDer, GeneralName, X509Certificate};
    let (_, cert) = X509Certificate::from_der(der).map_err(|_| "The certificate cannot be read: it is not an X.509 certificate.".to_string())?;
    let mut names = vec![];
    if let Ok(Some(san)) = cert.subject_alternative_name() {
        for name in &san.value.general_names {
            match name {
                GeneralName::DNSName(text) => names.push(text.to_lowercase()),
                GeneralName::IPAddress(bytes) => match bytes.len() {
                    4 => names.push(std::net::Ipv4Addr::new(bytes[0], bytes[1], bytes[2], bytes[3]).to_string()),
                    16 => names.push(std::net::Ipv6Addr::from(<[u8; 16]>::try_from(*bytes).unwrap_or_default()).to_string()),
                    _ => {}
                },
                _ => {}
            }
        }
    }
    // Without names of its own the common name is what an old certificate is valid for.
    if names.is_empty() {
        names.extend(cert.subject().iter_common_name().filter_map(|cn| cn.as_str().ok()).map(str::to_lowercase));
    }
    let time = |t: x509_parser::time::ASN1Time| DateTime::<Utc>::from_timestamp(t.timestamp(), 0).unwrap_or_default();
    let digest = ring::digest::digest(&ring::digest::SHA256, der);
    Ok(Info {
        subject: cert.subject().to_string(),
        issuer: cert.issuer().to_string(),
        names,
        not_before: time(cert.validity().not_before),
        not_after: time(cert.validity().not_after),
        fingerprint: digest.as_ref().iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(":"),
        chain,
    })
}

/// The check every own certificate goes through before anything is replaced: the key belongs to
/// the first certificate, and that one is valid at `now`.
fn checked(certs: Vec<CertificateDer<'static>>, key: PrivateKeyDer<'static>, now: DateTime<Utc>) -> Result<Checked, String> {
    let first = certs.first().ok_or("The file holds no certificate.")?;
    let info = info(first, certs.len())?;
    let cert_pem: String = certs.iter().map(|c| pem("CERTIFICATE", c)).collect();
    let key_pem = match &key {
        PrivateKeyDer::Pkcs8(k) => pem("PRIVATE KEY", k.secret_pkcs8_der()),
        PrivateKeyDer::Pkcs1(k) => pem("RSA PRIVATE KEY", k.secret_pkcs1_der()),
        PrivateKeyDer::Sec1(k) => pem("EC PRIVATE KEY", k.secret_sec1_der()),
        _ => return Err("This kind of key is not supported.".into()),
    };
    #[allow(deprecated)] // the provider main.rs installs
    let provider = rustls::crypto::ring::default_provider();
    match rustls::sign::CertifiedKey::from_der(certs, key, &provider) {
        Ok(_) => {}
        Err(rustls::Error::InconsistentKeys(_)) => return Err("The key does not belong to the certificate. The first certificate of the file must be the one of the key.".into()),
        Err(e) => return Err(format!("The key cannot be used: {e}. RSA, ECDSA (P-256, P-384) and Ed25519 keys are supported.")),
    }
    if now < info.not_before {
        return Err(format!("The certificate is not valid yet: it starts on {}.", info.not_before.format("%Y-%m-%d")));
    }
    if now > info.not_after {
        return Err(format!("The certificate has expired: it was valid until {}.", info.not_after.format("%Y-%m-%d")));
    }
    Ok(Checked { cert_pem, key_pem, info })
}

/// A certificate (with the ones that vouch for it, its own first) and its key, both as PEM text.
pub fn check_pem(cert: &str, key: &str, now: DateTime<Utc>) -> Result<Checked, String> {
    if cert.len() > CERT_AT_MOST || key.len() > KEY_AT_MOST {
        return Err("The file is too large for a certificate.".into());
    }
    let certs: Vec<CertificateDer<'static>> = CertificateDer::pem_slice_iter(cert.as_bytes()).collect::<Result<_, _>>().map_err(|_| "The certificate is not PEM text (-----BEGIN CERTIFICATE-----).".to_string())?;
    if certs.is_empty() {
        return Err("The certificate is not PEM text (-----BEGIN CERTIFICATE-----).".into());
    }
    if key.contains("ENCRYPTED") {
        return Err("The key is protected by a password. Take the password off, or upload the certificate as a PFX file with its password.".into());
    }
    let key = PrivateKeyDer::from_pem_slice(key.as_bytes()).map_err(|_| "The key is not PEM text (-----BEGIN PRIVATE KEY-----).".to_string())?;
    checked(certs, key, now)
}

/// A PFX or P12 file with its password: the key and its certificates out of it.
pub fn check_pfx(file: &[u8], password: &str, now: DateTime<Utc>) -> Result<Checked, String> {
    if file.len() > PFX_AT_MOST {
        return Err("The file is too large for a certificate.".into());
    }
    let store = p12_keystore::KeyStore::from_pkcs12(file, password, p12_keystore::Pkcs12ImportPolicy::Relaxed).map_err(|_| "The PFX file cannot be opened: the password is wrong, or it is not a PFX/P12 file.".to_string())?;
    let (_, chain) = store.private_key_chain().ok_or("The PFX file holds no certificate with its key.")?;
    let certs: Vec<CertificateDer<'static>> = chain.certs().iter().map(|c| CertificateDer::from(c.as_der().to_vec())).collect();
    let key = PrivateKeyDer::try_from(chain.key().as_der().to_vec()).map_err(|_| "The key in the PFX file cannot be read.".to_string())?;
    checked(certs, key, now)
}

/// Whether a certificate with these names is valid for `host` (a name or an address, as the
/// browser has it). "*.example.com" covers one label: "a.example.com", not "a.b.example.com".
pub fn covers(names: &[String], host: &str) -> bool {
    let host = host.trim_matches(['[', ']']).to_lowercase();
    if let Ok(ip) = host.parse::<std::net::IpAddr>() {
        return names.iter().any(|n| n.parse::<std::net::IpAddr>().is_ok_and(|x| x == ip));
    }
    names.iter().any(|n| match n.strip_prefix("*.") {
        Some(rest) => host.split_once('.').is_some_and(|(label, tail)| !label.is_empty() && tail == rest),
        None => *n == host,
    })
}

fn current_info(data: &Path) -> Result<Info, String> {
    let (cert, ..) = paths(data);
    let text = std::fs::read(&cert).map_err(|e| format!("Cannot read {}: {e}", cert.display()))?;
    let certs: Vec<CertificateDer<'static>> = CertificateDer::pem_slice_iter(&text).collect::<Result<_, _>>().map_err(|_| format!("{} is not PEM text.", cert.display()))?;
    let first = certs.first().ok_or_else(|| format!("{} holds no certificate.", cert.display()))?;
    info(first, certs.len())
}

/// The certificate in use, and whether this service made it itself.
pub fn current(data: &Path) -> Result<(Info, bool), String> {
    Ok((current_info(data)?, paths(data).2.is_file()))
}

/// What `recover` put aside goes when an administrator puts a certificate in place: until then
/// it is the only copy of what someone put there.
fn forget_unused(dir: &Path) {
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with("cert.pem.unused") || name.starts_with("key.pem.unused") {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// Writes a checked certificate and its key in place of the ones in use, whole or not at all
/// (`swap`): the old ones stay as cert.pem.bak and key.pem.bak for `BAK_DAYS` days. The mark of
/// a self-signed one goes. Gives both as PEM, for the listener.
pub fn install(data: &Path, new: &Checked) -> Result<(Vec<u8>, Vec<u8>), String> {
    let (_, _, mark, dir) = paths(data);
    std::fs::create_dir_all(&dir).map_err(|e| format!("Cannot create {}: {e}", dir.display()))?;
    swap(&dir, &new.cert_pem, &new.key_pem, move_file)?;
    let _ = std::fs::remove_file(&mark);
    forget_unused(&dir);
    Ok((new.cert_pem.clone().into_bytes(), new.key_pem.clone().into_bytes()))
}

/// Back to a certificate this service makes itself: the ones in use stay as cert.pem.bak and
/// key.pem.bak. Gives the new ones as PEM, for the listener.
pub fn self_signed_again(data: &Path) -> Result<(Vec<u8>, Vec<u8>), String> {
    let (.., dir) = paths(data);
    std::fs::create_dir_all(&dir).map_err(|e| format!("Cannot create {}: {e}", dir.display()))?;
    let (cert, key, _) = renew(data, Local::now().date_naive(), &names())?;
    forget_unused(&dir);
    Ok((cert.into_bytes(), key.into_bytes()))
}

/// At the start: a .pfx or .p12 file someone put into tls\ becomes the certificate of the page.
/// Its password is the first line of tls\pfx-password.txt (no such file: no password). The
/// password file is deleted whatever happens: a password must not stay lying there. When the
/// certificate was taken the PFX is deleted too: the key is in key.pem from then on. When it
/// cannot be taken, the certificate in use stays and the PFX is renamed to <name>.rejected, so
/// that it is not tried again at every start; the sentence says why.
pub fn take_dropped_pfx(data: &Path) -> Option<Result<String, String>> {
    let (.., dir) = paths(data);
    let file = std::fs::read_dir(&dir).ok()?.filter_map(|e| e.ok()).map(|e| e.path()).find(|p| p.is_file() && p.extension().and_then(|x| x.to_str()).is_some_and(|x| x.eq_ignore_ascii_case("pfx") || x.eq_ignore_ascii_case("p12")));
    let secret = dir.join("pfx-password.txt");
    let password = std::fs::read_to_string(&secret).unwrap_or_default();
    // The password goes whatever comes of it, also when no PFX file lies beside it (any more).
    let _ = std::fs::remove_file(&secret);
    let file = file?;
    let take = || -> Result<String, String> {
        // A file that was moved here keeps the rights it had, which may not name the service.
        let bytes = std::fs::read(&file).map_err(|e| if e.kind() == std::io::ErrorKind::PermissionDenied { format!("the account the service runs as ({}) may not read it: {e}. Copy the file into the folder instead of moving it there, or give that account the right to read it.", crate::win::process_account()) } else { format!("cannot read it: {e}.") })?;
        let password = password.trim_start_matches('\u{feff}').lines().next().unwrap_or("").trim_end_matches(['\r', '\n']);
        let new = check_pfx(&bytes, password, Utc::now())?;
        install(data, &new)?;
        let _ = std::fs::remove_file(&file);
        Ok(format!("Took the certificate out of {}: {}, valid until {}, SHA-256 {}. The PFX file and its password file were deleted; the certificate before is kept as cert.pem.bak and key.pem.bak for {BAK_DAYS} days.", file.display(), new.info.subject, new.info.not_after.format("%Y-%m-%d"), new.info.fingerprint))
    };
    Some(take().map_err(|e| {
        let aside = beside(&file, "rejected");
        let kept = if std::fs::rename(&file, &aside).is_ok() { format!("The file is kept as {} and is not tried again", aside.display()) } else { "The file could not be renamed and is tried again at the next start".to_string() };
        format!("The certificate in {} was not taken: {e} The certificate in use stays. {kept}; its password file was deleted. To try again, put the PFX file and pfx-password.txt there once more.", file.display())
    }))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("oxc-test-tls-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// A certificate for `names` that is valid from `from` days to `to` days around today, with its key: (cert PEM, key PEM, key DER).
    pub(crate) fn made(names: &[&str], from: i64, to: i64) -> (String, String, Vec<u8>) {
        #[allow(deprecated)]
        let _ = rustls::crypto::ring::default_provider().install_default();
        let mut params = CertificateParams::new(names.iter().map(|n| n.to_string()).collect::<Vec<_>>()).unwrap();
        let mut subject = DistinguishedName::new();
        subject.push(DnType::CommonName, names[0]);
        params.distinguished_name = subject;
        let today = Utc::now().date_naive();
        let (first, last) = (today + Duration::days(from), today + Duration::days(to));
        params.not_before = rcgen::date_time_ymd(first.year(), first.month() as u8, first.day() as u8);
        params.not_after = rcgen::date_time_ymd(last.year(), last.month() as u8, last.day() as u8);
        let pair = KeyPair::generate().unwrap();
        (params.self_signed(&pair).unwrap().pem(), pair.serialize_pem(), pair.serialize_der())
    }

    #[test]
    fn an_own_certificate_is_checked_before_anything_is_replaced() {
        let now = Utc::now();
        let (cert, key, _) = made(&["vms.example.com", "*.cams.example.com", "192.0.2.7"], -1, 30);
        let ok = check_pem(&cert, &key, now).unwrap();
        assert_eq!((ok.info.names.clone(), ok.info.chain, ok.info.subject.as_str()), (vec!["vms.example.com".to_string(), "*.cams.example.com".into(), "192.0.2.7".into()], 1, "CN=vms.example.com"));
        assert_eq!(ok.info.fingerprint.len(), 32 * 3 - 1);
        assert!(!format!("{ok:?}").contains("PRIVATE"), "the key is never printed");
        // The key of another certificate.
        let (_, other, _) = made(&["vms.example.com"], -1, 30);
        assert_eq!(check_pem(&cert, &other, now).unwrap_err(), "The key does not belong to the certificate. The first certificate of the file must be the one of the key.");
        // Expired, and not valid yet.
        let (old, old_key, _) = made(&["vms.example.com"], -30, -2);
        assert!(check_pem(&old, &old_key, now).unwrap_err().starts_with("The certificate has expired: it was valid until "));
        let (young, young_key, _) = made(&["vms.example.com"], 3, 30);
        assert!(check_pem(&young, &young_key, now).unwrap_err().starts_with("The certificate is not valid yet: it starts on "));
        // What is no certificate, no key, a key with a password, or too large.
        assert_eq!(check_pem("hello", &key, now).unwrap_err(), "The certificate is not PEM text (-----BEGIN CERTIFICATE-----).");
        assert_eq!(check_pem(&cert, "hello", now).unwrap_err(), "The key is not PEM text (-----BEGIN PRIVATE KEY-----).");
        assert!(check_pem(&cert, "-----BEGIN ENCRYPTED PRIVATE KEY-----\nAAAA\n-----END ENCRYPTED PRIVATE KEY-----\n", now).unwrap_err().starts_with("The key is protected by a password."));
        assert_eq!(check_pem(&"x".repeat(CERT_AT_MOST + 1), &key, now).unwrap_err(), "The file is too large for a certificate.");
        assert_eq!(check_pem(&cert, &cert, now).unwrap_err(), "The key is not PEM text (-----BEGIN PRIVATE KEY-----).");
        // A chain: the first certificate is the one that counts, and the key must be its key.
        let (second, _, _) = made(&["ca.example.com"], -1, 30);
        assert_eq!(check_pem(&format!("{cert}{second}"), &key, now).unwrap().info.chain, 2);
        assert!(check_pem(&format!("{second}{cert}"), &key, now).is_err());
    }

    #[test]
    fn a_pfx_file_gives_its_key_and_certificates_with_the_right_password_only() {
        let now = Utc::now();
        let (cert, key, key_der) = made(&["vms.example.com"], -1, 30);
        let der = CertificateDer::pem_slice_iter(cert.as_bytes()).next().unwrap().unwrap();
        let mut store = p12_keystore::KeyStore::new();
        let chain = p12_keystore::PrivateKeyChain::new(b"1".to_vec(), p12_keystore::PrivateKey::from_der(&key_der).unwrap(), [p12_keystore::Certificate::from_der(&der).unwrap()]);
        store.add_entry("page", p12_keystore::KeyStoreEntry::PrivateKeyChain(chain));
        let file = store.writer("s3cret").write().unwrap();
        let ok = check_pfx(&file, "s3cret", now).unwrap();
        assert_eq!(ok.info, check_pem(&cert, &key, now).unwrap().info);
        assert_eq!(check_pfx(&file, "wrong", now).unwrap_err(), "The PFX file cannot be opened: the password is wrong, or it is not a PFX/P12 file.");
        assert!(check_pfx(b"not a pfx", "", now).is_err() && check_pfx(&vec![0; PFX_AT_MOST + 1], "", now).is_err());
        // Dropped into tls\ with its password beside it: taken at the start, and both files go.
        let data = folder("pfx");
        ensure(&data).unwrap();
        // A password file without a PFX file beside it does not stay lying there.
        std::fs::create_dir_all(data.join("tls")).unwrap();
        std::fs::write(data.join("tls").join("pfx-password.txt"), "left behind").unwrap();
        assert!(take_dropped_pfx(&data).is_none() && !data.join("tls").join("pfx-password.txt").exists());
        std::fs::write(data.join("tls").join("own.PFX"), &file).unwrap();
        std::fs::write(data.join("tls").join("pfx-password.txt"), "wrong\r\n").unwrap();
        let said = take_dropped_pfx(&data).unwrap().unwrap_err();
        assert!(said.contains("was not taken") && said.contains("own.PFX.rejected") && !said.contains("wrong\r"), "{said}");
        assert!(current(&data).unwrap().1, "a file that cannot be taken changes nothing");
        // The password never stays lying there, and the file is not tried again at every start.
        assert!(!data.join("tls").join("pfx-password.txt").exists() && !data.join("tls").join("own.PFX").exists() && data.join("tls").join("own.PFX.rejected").is_file());
        assert!(take_dropped_pfx(&data).is_none());
        std::fs::write(data.join("tls").join("own.PFX"), &file).unwrap();
        std::fs::write(data.join("tls").join("pfx-password.txt"), "\u{feff}s3cret\r\n").unwrap();
        let said = take_dropped_pfx(&data).unwrap().unwrap();
        assert!(said.contains("CN=vms.example.com") && !said.contains("s3cret"), "{said}");
        assert_eq!(current(&data).unwrap(), (ok.info.clone(), false));
        assert!(!data.join("tls").join("own.PFX").exists() && !data.join("tls").join("pfx-password.txt").exists());
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn the_names_of_a_certificate_cover_a_host_or_not() {
        let names: Vec<String> = ["vms.example.com", "*.cams.example.com", "192.0.2.7", "::1"].iter().map(|n| n.to_string()).collect();
        for host in ["vms.example.com", "VMS.Example.com", "a.cams.example.com", "192.0.2.7", "[::1]", "::1"] {
            assert!(covers(&names, host), "{host}");
        }
        for host in ["example.com", "x.vms.example.com", "cams.example.com", "a.b.cams.example.com", "192.0.2.8", "localhost", ""] {
            assert!(!covers(&names, host), "{host}");
        }
    }

    #[test]
    fn replacing_keeps_the_old_files_and_going_back_makes_a_new_self_signed_one() {
        let data = folder("install");
        ensure(&data).unwrap();
        let (first, ours) = current(&data).unwrap();
        assert!(ours && first.issuer.contains("OpenXClient (self-signed)"));
        let old_key = std::fs::read(data.join("tls").join("key.pem")).unwrap();
        let (cert, key, _) = made(&["vms.example.com"], -1, 30);
        let new = check_pem(&cert, &key, Utc::now()).unwrap();
        let (cert_now, key_now) = install(&data, &new).unwrap();
        let (now, ours) = current(&data).unwrap();
        assert_eq!((now.clone(), ours), (new.info.clone(), false));
        assert_eq!((std::fs::read(data.join("tls").join("cert.pem")).unwrap(), std::fs::read(data.join("tls").join("key.pem")).unwrap()), (cert_now, key_now));
        assert_eq!(std::fs::read(data.join("tls").join("key.pem.bak")).unwrap(), old_key);
        assert!(data.join("tls").join("cert.pem.bak").is_file() && !data.join("tls").join("cert.pem.new").exists() && !data.join("tls").join("selfsigned.txt").exists());
        // An own certificate is left alone by the next start.
        assert!(ensure(&data).unwrap().made.is_none());
        assert_eq!(current(&data).unwrap().0, now);
        // Back: the own one is kept as .bak, and the mark is there again.
        self_signed_again(&data).unwrap();
        let (again, ours) = current(&data).unwrap();
        assert!(ours && again.fingerprint != now.fingerprint && again.fingerprint != first.fingerprint);
        assert!(std::fs::read_to_string(data.join("tls").join("cert.pem.bak")).unwrap().contains("BEGIN CERTIFICATE"));
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn a_half_certificate_swap_is_recovered_at_the_next_start() {
        let data = folder("half");
        let tls = data.join("tls");
        ensure(&data).unwrap();
        let first = current(&data).unwrap().0;
        let (cert, key, _) = made(&["vms.example.com"], -1, 30);
        install(&data, &check_pem(&cert, &key, Utc::now()).unwrap()).unwrap();
        // The service died between the two renames: the new key beside the certificate before.
        std::fs::copy(tls.join("cert.pem.bak"), tls.join("cert.pem")).unwrap();
        std::fs::write(tls.join("cert.pem.new"), "left half way").unwrap();
        let said = ensure(&data).unwrap().made.unwrap();
        assert!(said.contains("do not belong together") && said.contains("is in use again"), "{said}");
        assert_eq!(current(&data).unwrap(), (first.clone(), true), "the pair before, known as a self-signed one again");
        assert!(pair_at(&tls.join("cert.pem"), &tls.join("key.pem")) && !tls.join("cert.pem.new").exists());
        assert!(belong(cert.as_bytes(), &std::fs::read(tls.join("key.pem.unused")).unwrap()), "what was there is kept aside");
        assert!(ensure(&data).unwrap().made.is_none(), "and the start after that has nothing to say");
        // A half that is missing is the same case.
        std::fs::remove_file(tls.join("key.pem")).unwrap();
        assert!(ensure(&data).unwrap().made.unwrap().contains("key.pem is missing"));
        assert_eq!(current(&data).unwrap().0, first);
        // What was put aside the first time is still there: the second time took another name.
        assert!(belong(cert.as_bytes(), &std::fs::read(tls.join("key.pem.unused")).unwrap()) && tls.join("cert.pem.unused").is_file() && tls.join("cert.pem.unused-2").is_file());
        // A certificate someone put there without its key, and no pair to fall back to: it is
        // kept aside, not overwritten, and the page gets a self-signed one.
        let alone = folder("alone");
        std::fs::create_dir_all(alone.join("tls")).unwrap();
        std::fs::write(alone.join("tls").join("cert.pem"), &cert).unwrap();
        let said = ensure(&alone).unwrap().made.unwrap();
        assert!(said.contains("key.pem is missing") && said.contains("Made a self-signed certificate"), "{said}");
        assert_eq!(std::fs::read_to_string(alone.join("tls").join("cert.pem.unused")).unwrap(), cert);
        assert!(current(&alone).unwrap().1 && pair_at(&alone.join("tls").join("cert.pem"), &alone.join("tls").join("key.pem")));
        let _ = std::fs::remove_dir_all(&data);
        let _ = std::fs::remove_dir_all(&alone);
    }

    #[test]
    fn a_failing_rename_leaves_the_old_pair_in_place_and_no_new_file() {
        let data = folder("rename");
        let tls = data.join("tls");
        ensure(&data).unwrap();
        let before = (std::fs::read(tls.join("cert.pem")).unwrap(), std::fs::read(tls.join("key.pem")).unwrap());
        let (cert, key, _) = made(&["vms.example.com"], -1, 30);
        let no_cert: Rename = |from, to| if to.ends_with("cert.pem") { Err(std::io::Error::other("held by something")) } else { move_file(from, to) };
        let no_key: Rename = |_, _| Err(std::io::Error::other("held by something"));
        for rename in [no_cert, no_key] {
            let said = swap(&tls, &cert, &key, rename).unwrap_err();
            assert!(said.starts_with("Cannot replace ") && said.ends_with("held by something"), "{said}");
            assert_eq!((std::fs::read(tls.join("cert.pem")).unwrap(), std::fs::read(tls.join("key.pem")).unwrap()), before);
            assert!(!tls.join("cert.pem.new").exists() && !tls.join("key.pem.new").exists() && current(&data).unwrap().1);
        }
        assert!(ensure(&data).unwrap().made.is_none(), "nothing to recover");
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn a_self_signed_certificate_without_an_address_of_the_network_is_replaced_once_at_the_start() {
        let data = folder("addresses");
        let named = |more: &[&str]| -> Vec<String> { ["localhost", "127.0.0.1", "::1", "server", "server.vms.example"].iter().chain(more).map(|n| n.to_string()).collect() };
        let print = || current(&data).unwrap().0.fingerprint;
        ensure_for(&data, &named(&[])).unwrap();
        let old = print();
        assert!(ensure_for(&data, &named(&[])).unwrap().made.is_none(), "a computer without a network keeps it");
        let said = ensure_for(&data, &named(&["192.0.2.7"])).unwrap().made.unwrap();
        assert!(said.contains("replaced once"), "{said}");
        let (info, ours) = current(&data).unwrap();
        assert!(ours && info.fingerprint != old && info.subject.contains("server.vms.example"), "{info:?}");
        assert_eq!(info.names, named(&["192.0.2.7"]));
        assert!(previous_kept_until(&data).is_some());
        // Another address later is no reason, and neither is an own certificate without one.
        let new = print();
        assert!(ensure_for(&data, &named(&["198.51.100.9"])).unwrap().made.is_none());
        assert_eq!(print(), new);
        let (own, own_key, _) = made(&["vms.example"], -1, 300);
        install(&data, &check_pem(&own, &own_key, Utc::now()).unwrap()).unwrap();
        assert!(ensure_for(&data, &named(&["192.0.2.7"])).unwrap().made.is_none());
        assert_eq!(current(&data).unwrap().0.names, ["vms.example"]);
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn a_certificate_names_the_addresses_somebody_can_open() {
        let found = ["203.0.113.5", "127.0.0.1", "192.0.2.7", "169.254.3.4", "2001:db8::7", "192.0.2.7"].map(|a| a.parse().unwrap());
        assert_eq!(addresses(found.to_vec()), ["192.0.2.7", "203.0.113.5"]);
        let all = names();
        assert!(all.len() > 3 && all.iter().all(|n| CertificateParams::new(vec![n.clone()]).is_ok()));
    }

    #[test]
    fn a_self_signed_certificate_is_renewed_while_the_service_runs_and_the_pair_before_is_kept_thirty_days() {
        let data = folder("renew");
        let tls = data.join("tls");
        ensure(&data).unwrap();
        let first = current(&data).unwrap().0;
        assert!(renew_if_due(&data).is_none(), "not before its last thirty days");
        std::fs::write(tls.join("selfsigned.txt"), (Local::now().date_naive() + Duration::days(RENEW_BEFORE_DAYS - 1)).to_string()).unwrap();
        let (cert, key, said) = renew_if_due(&data).unwrap().unwrap();
        assert!(said.starts_with("Made a self-signed certificate for ") && belong(&cert, &key), "{said}");
        let (now, ours) = current(&data).unwrap();
        assert!(ours && now.fingerprint != first.fingerprint && std::fs::read(tls.join("cert.pem")).unwrap() == cert);
        assert!(renew_if_due(&data).is_none());
        // A mark that cannot be written is no failure: the new pair is in place and the listener gets it.
        let mark = tls.join("selfsigned.txt");
        std::fs::write(&mark, (Local::now().date_naive() + Duration::days(RENEW_BEFORE_DAYS - 1)).to_string()).unwrap();
        let mut rights = std::fs::metadata(&mark).unwrap().permissions();
        rights.set_readonly(true);
        std::fs::set_permissions(&mark, rights.clone()).unwrap();
        let (cert, key, said) = renew_if_due(&data).unwrap().unwrap();
        assert!(said.contains("Its mark could not be written") && belong(&cert, &key) && std::fs::read(tls.join("cert.pem")).unwrap() == cert, "{said}");
        #[allow(clippy::permissions_set_readonly_false)]
        rights.set_readonly(false);
        std::fs::set_permissions(&mark, rights).unwrap();
        // An own certificate is never renewed.
        let (own, own_key, _) = made(&["vms.example.com"], -1, 3);
        install(&data, &check_pem(&own, &own_key, Utc::now()).unwrap()).unwrap();
        assert!(renew_if_due(&data).is_none() && !current(&data).unwrap().1);
        // The pair before counts its days from the replace, and goes after thirty.
        let now = std::time::SystemTime::now();
        let until = previous_kept_until(&data).expect("a pair is kept") - Utc::now();
        assert!(until > Duration::days(29) && until <= Duration::days(30), "{until}");
        forget_old_bak(&tls, now + std::time::Duration::from_secs(29 * 86400));
        assert!(tls.join("cert.pem.bak").is_file() && tls.join("key.pem.bak").is_file());
        forget_old_bak(&tls, now + std::time::Duration::from_secs(31 * 86400));
        assert!(!tls.join("cert.pem.bak").exists() && !tls.join("key.pem.bak").exists() && previous_kept_until(&data).is_none());
        let _ = std::fs::remove_dir_all(&data);
    }
}

//! What is asked of Windows itself: keeping the service password (DPAPI, for the account the
//! service runs as), finding the SID of a Windows account, who may read a file or folder, and the
//! client's side of a sign-in with a Windows account (SSPI); MD5 for the digest login of cameras; and the job that ends child processes with this one.

use std::ffi::c_void;
use std::fs::File;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};

#[repr(C)]
struct Blob {
    len: u32,
    data: *mut u8,
}

const CRYPTPROTECT_UI_FORBIDDEN: u32 = 0x1;
const CRYPTPROTECT_LOCAL_MACHINE: u32 = 0x4;

#[link(name = "ws2_32")]
extern "system" {
    fn setsockopt(socket: usize, level: i32, name: i32, value: *const u8, len: i32) -> i32;
}

/// Asks Windows to give the address this socket is bound to next to this socket alone
/// (`SO_EXCLUSIVEADDRUSE`): set before the bind, no other socket can be bound to the same port on the
/// same or a more specific address, whoever asks and with whatever options.
pub fn exclusive_address(socket: &impl std::os::windows::io::AsRawSocket) -> std::io::Result<()> {
    const SOL_SOCKET: i32 = 0xffff;
    // winsock2.h: ((int)(~SO_REUSEADDR)), and SO_REUSEADDR is 4.
    const SO_EXCLUSIVEADDRUSE: i32 = !4;
    let on: i32 = 1;
    // The socket is open as long as it is borrowed, and the value is four bytes that live through the call.
    let said = unsafe { setsockopt(socket.as_raw_socket() as usize, SOL_SOCKET, SO_EXCLUSIVEADDRUSE, (&on as *const i32).cast(), std::mem::size_of::<i32>() as i32) };
    if said == 0 { Ok(()) } else { Err(std::io::Error::last_os_error()) }
}

#[link(name = "crypt32")]
extern "system" {
    fn CryptProtectData(data: *const Blob, description: *const u16, entropy: *const Blob, reserved: *mut c_void, prompt: *mut c_void, flags: u32, out: *mut Blob) -> i32;
    fn CryptUnprotectData(data: *const Blob, description: *mut *mut u16, entropy: *const Blob, reserved: *mut c_void, prompt: *mut c_void, flags: u32, out: *mut Blob) -> i32;
}

#[link(name = "kernel32")]
extern "system" {
    fn LocalFree(memory: *mut c_void) -> *mut c_void;
}

#[link(name = "advapi32")]
extern "system" {
    fn LookupAccountNameW(system: *const u16, account: *const u16, sid: *mut c_void, sid_len: *mut u32, domain: *mut u16, domain_len: *mut u32, kind: *mut u32) -> i32;
    fn LookupAccountSidW(system: *const u16, sid: *mut c_void, name: *mut u16, name_len: *mut u32, domain: *mut u16, domain_len: *mut u32, kind: *mut u32) -> i32;
    fn ConvertSidToStringSidW(sid: *mut c_void, text: *mut *mut u16) -> i32;
    fn GetSecurityInfo(handle: *mut c_void, kind: i32, info: u32, owner: *mut *mut c_void, group: *mut *mut c_void, dacl: *mut *mut c_void, sacl: *mut *mut c_void, descriptor: *mut *mut c_void) -> u32;
    fn SetSecurityInfo(handle: *mut c_void, kind: i32, info: u32, owner: *mut c_void, group: *mut c_void, dacl: *mut c_void, sacl: *mut c_void) -> u32;
    fn GetAce(acl: *mut c_void, index: u32, ace: *mut *mut c_void) -> i32;
    fn ConvertStringSecurityDescriptorToSecurityDescriptorW(text: *const u16, revision: u32, descriptor: *mut *mut c_void, size: *mut u32) -> i32;
    fn GetSecurityDescriptorDacl(descriptor: *mut c_void, present: *mut i32, dacl: *mut *mut c_void, defaulted: *mut i32) -> i32;
    fn OpenProcessToken(process: *mut c_void, access: u32, token: *mut *mut c_void) -> i32;
    fn GetTokenInformation(token: *mut c_void, class: u32, info: *mut c_void, len: u32, needed: *mut u32) -> i32;
    fn RegGetValueW(key: isize, path: *const u16, name: *const u16, flags: u32, kind: *mut u32, data: *mut u32, size: *mut u32) -> i32;
}

const SE_FILE_OBJECT: i32 = 1;
const OWNER_SECURITY_INFORMATION: u32 = 0x1;
const DACL_SECURITY_INFORMATION: u32 = 0x4;
const PROTECTED_DACL_SECURITY_INFORMATION: u32 = 0x8000_0000;
const SYSTEM: &str = "S-1-5-18";
const ADMINISTRATORS: &str = "S-1-5-32-544";
const EVERYONE: &str = "S-1-1-0";
/// The account of the service as it was named before the product was renamed
/// (`NT SERVICE\MilestoneCommander`). The SID of a service's own account is reckoned from the name
/// of the service alone, so it is the same on every computer (`sc showsid MilestoneCommander`).
pub const EARLIER_SERVICE: &str = "S-1-5-80-2291937873-2835175577-3589767730-56443977-1200309079";
/// The account the installer gives the service.
const INSTALLED_SERVICE: &str = "NT SERVICE\\OpenXClient";
/// The same account as a SID (`sc showsid OpenXClient`): known also while the service is not installed.
pub const INSTALLED_SERVICE_SID: &str = "S-1-5-80-648320517-2632945118-3040833745-1305625887-518170057";

#[link(name = "bcrypt")]
extern "system" {
    // learn.microsoft.com, bcrypt.h: BCryptHash, Windows 10 or newer.
    fn BCryptHash(algorithm: *mut c_void, secret: *const u8, secret_len: u32, input: *const u8, input_len: u32, output: *mut u8, output_len: u32) -> i32;
}

/// MD5, only because the digest login of cameras (HTTP and RTSP, RFC 2617) is made of it: not ours to choose, and never
/// used to protect anything of our own. Windows' own implementation.
pub fn md5(input: &[u8]) -> Option<[u8; 16]> {
    // The pseudo-handle of CNG for MD5, which needs no opening and no closing.
    const BCRYPT_MD5_ALG_HANDLE: usize = 0x21;
    let length = u32::try_from(input.len()).ok()?;
    let mut out = [0u8; 16];
    // SAFETY: no secret is given for a plain hash; input and output live through the call and have the lengths named.
    let status = unsafe { BCryptHash(BCRYPT_MD5_ALG_HANDLE as *mut c_void, null(), 0, input.as_ptr(), length, out.as_mut_ptr(), out.len() as u32) };
    (status >= 0).then_some(out)
}

#[repr(C)]
struct OsVersion {
    size: u32,
    major: u32,
    minor: u32,
    build: u32,
    platform: u32,
    service_pack: [u16; 128],
}

#[repr(C)]
#[derive(Default)]
struct MemoryCounters {
    size: u32,
    page_faults: u32,
    peak_working_set: usize,
    working_set: usize,
    quota_peak_paged: usize,
    quota_paged: usize,
    quota_peak_non_paged: usize,
    quota_non_paged: usize,
    pagefile: usize,
    peak_pagefile: usize,
}

#[link(name = "ntdll")]
extern "system" {
    fn RtlGetVersion(info: *mut OsVersion) -> i32;
}

#[link(name = "kernel32")]
extern "system" {
    fn GetCurrentProcess() -> *mut c_void;
    fn K32GetProcessMemoryInfo(process: *mut c_void, counters: *mut MemoryCounters, size: u32) -> i32;
    fn GetProcessTimes(process: *mut c_void, created: *mut u64, ended: *mut u64, kernel: *mut u64, user: *mut u64) -> i32;
    fn CloseHandle(handle: *mut c_void) -> i32;
    fn GetDriveTypeW(root: *const u16) -> u32;
    fn GetSystemWindowsDirectoryW(buffer: *mut u16, len: u32) -> u32;
    fn CreateDirectoryW(name: *const u16, security: *const SecurityAttributes) -> i32;
    fn CreateJobObjectW(security: *const SecurityAttributes, name: *const u16) -> *mut c_void;
    fn SetInformationJobObject(job: *mut c_void, class: i32, info: *const c_void, len: u32) -> i32;
    fn AssignProcessToJobObject(job: *mut c_void, process: *mut c_void) -> i32;
}

/// JOBOBJECT_EXTENDED_LIMIT_INFORMATION for 64 bits; only the flags are set.
#[repr(C)]
#[derive(Default)]
struct JobLimits {
    times: [i64; 2],
    flags: u32,
    working_set: [usize; 2],
    processes: u32,
    affinity: usize,
    priority: [u32; 2],
    io: [u64; 6],
    memory: [usize; 4],
}

/// Holds child processes: Windows ends them when this is dropped, and also when this process is killed, as its handles
/// close with it. So none stays behind that keeps a file of the program from being replaced.
pub struct Job(*mut c_void);

// SAFETY: a handle of the kernel may be used and closed from any thread.
unsafe impl Send for Job {}
// SAFETY: as above; nothing is changed through a shared reference but by the kernel.
unsafe impl Sync for Job {}

impl Job {
    pub fn new() -> std::io::Result<Job> {
        const EXTENDED_LIMITS: i32 = 9;
        const KILL_ON_JOB_CLOSE: u32 = 0x2000;
        // SAFETY: no name and no attributes are allowed; a handle that is null is an error.
        let handle = unsafe { CreateJobObjectW(null(), null()) };
        if handle.is_null() {
            return Err(std::io::Error::last_os_error());
        }
        let job = Job(handle);
        let limits = JobLimits { flags: KILL_ON_JOB_CLOSE, ..Default::default() };
        // SAFETY: `limits` has the layout and the size of the class it is given for.
        let ok = unsafe { SetInformationJobObject(job.0, EXTENDED_LIMITS, (&raw const limits).cast(), std::mem::size_of::<JobLimits>() as u32) } != 0;
        if ok { Ok(job) } else { Err(std::io::Error::last_os_error()) }
    }

    /// `process`: the handle of a child that is still held.
    pub fn take(&self, process: std::os::windows::io::RawHandle) -> std::io::Result<()> {
        // SAFETY: both handles are open for the length of the call.
        if unsafe { AssignProcessToJobObject(self.0, process.cast()) } != 0 { Ok(()) } else { Err(std::io::Error::last_os_error()) }
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        // SAFETY: the handle is the own one and closed once.
        unsafe { CloseHandle(self.0) };
    }
}

#[repr(C)]
struct SecurityAttributes {
    size: u32,
    descriptor: *mut c_void,
    inherit: i32,
}

#[repr(C)]
struct Guid(u32, u16, u16, [u8; 8]);

#[link(name = "shell32")]
extern "system" {
    fn SHGetKnownFolderPath(id: *const Guid, flags: u32, token: *mut c_void, path: *mut *mut u16) -> i32;
    fn ShellExecuteW(window: *mut c_void, verb: *const u16, file: *const u16, arguments: *const u16, folder: *const u16, show: i32) -> *mut c_void;
}

#[link(name = "user32")]
extern "system" {
    fn MessageBoxW(window: *mut c_void, text: *const u16, title: *const u16, kind: u32) -> i32;
}

#[link(name = "iphlpapi")]
extern "system" {
    fn GetExtendedTcpTable(table: *mut c_void, size: *mut u32, sorted: i32, family: u32, class: u32, reserved: u32) -> u32;
}

#[link(name = "ole32")]
extern "system" {
    fn CoTaskMemFree(memory: *mut c_void);
}

/// The TCP ports `process` listens on, as Windows tells every user: those of IPv4 first.
pub fn listening_ports(process: u32) -> Vec<u16> {
    let mut ports = vec![];
    const LISTENERS_WITH_PROCESS: u32 = 3;
    const NO_ERROR: u32 = 0;
    const INSUFFICIENT_BUFFER: u32 = 122;
    // IPv4 (MIB_TCPROW_OWNER_PID), then IPv6 (MIB_TCP6ROW_OWNER_PID): numbers of a row, where the port is and where the process.
    for (family, row, port, owner) in [(2u32, 6usize, 2usize, 5usize), (23, 14, 5, 13)] {
        let mut size = 64 * 1024u32;
        // The table may grow between two calls: asked again with the size Windows names, a few times.
        for _ in 0..5 {
            let mut table = vec![0u32; (size as usize).div_ceil(4)];
            size = (table.len() * 4) as u32;
            // SAFETY: `table` has the length that is passed, and the call writes at most that much.
            match unsafe { GetExtendedTcpTable(table.as_mut_ptr() as *mut c_void, &mut size, 0, family, LISTENERS_WITH_PROCESS, 0) } {
                NO_ERROR => {
                    let rows = table.first().map_or(0, |n| *n as usize);
                    // The port stands in the first two bytes, the larger one first.
                    ports.extend(table.get(1..).unwrap_or_default().chunks_exact(row).take(rows).filter(|r| r[owner] == process).map(|r| u16::from_be(r[port] as u16)));
                    break;
                }
                INSUFFICIENT_BUFFER => continue,
                _ => break,
            }
        }
    }
    ports
}

/// Opens an address in the browser of whoever runs this.
pub fn open_address(address: &str) {
    const SHOW_NORMAL: i32 = 1;
    // SAFETY: both texts end with a zero and live through the call.
    unsafe { ShellExecuteW(null_mut(), wide("open").as_ptr(), wide(address).as_ptr(), null(), null(), SHOW_NORMAL) };
}

/// A sentence in a window of its own, for what is started from a shortcut.
pub fn message(title: &str, sentence: &str) {
    const INFORMATION: u32 = 0x40;
    const IN_FRONT: u32 = 0x1_0000;
    // SAFETY: both texts end with a zero and live through the call.
    unsafe { MessageBoxW(null_mut(), wide(sentence).as_ptr(), wide(title).as_ptr(), INFORMATION | IN_FRONT) };
}

/// The version of Windows as it is, not as it tells programs that do not know it: "10.0.17763".
pub fn os_version() -> String {
    let mut info = OsVersion { size: std::mem::size_of::<OsVersion>() as u32, major: 0, minor: 0, build: 0, platform: 0, service_pack: [0; 128] };
    // SAFETY: `info` is a structure of the size it says, which the call fills.
    let ok = unsafe { RtlGetVersion(&mut info) } == 0;
    if ok { format!("{}.{}.{}", info.major, info.minor, info.build) } else { String::new() }
}

/// The memory of this process in bytes: (in use now, the most it used, committed).
pub fn process_memory() -> Option<(u64, u64, u64)> {
    let mut counters = MemoryCounters { size: std::mem::size_of::<MemoryCounters>() as u32, ..Default::default() };
    // SAFETY: the handle of the own process needs no closing; `counters` has the size it says.
    let ok = unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, counters.size) } != 0;
    ok.then_some((counters.working_set as u64, counters.peak_working_set as u64, counters.pagefile as u64))
}

/// The processor time this process used so far, kernel and user together, in seconds.
pub fn process_cpu_seconds() -> Option<f64> {
    let (mut created, mut ended, mut kernel, mut user) = (0u64, 0u64, 0u64, 0u64);
    // SAFETY: four FILETIMEs (64 bits each, in 100 ns) that the call fills; the handle of the own process needs no closing.
    let ok = unsafe { GetProcessTimes(GetCurrentProcess(), &mut created, &mut ended, &mut kernel, &mut user) } != 0;
    ok.then(|| (kernel + user) as f64 / 10_000_000.0)
}

/// `machine`: sealed so that every account of this computer can read it, as earlier versions did.
fn crypt(input: &[u8], protect: bool, machine: bool) -> Option<Vec<u8>> {
    let source = Blob { len: input.len() as u32, data: input.as_ptr() as *mut u8 };
    let mut out = Blob { len: 0, data: null_mut() };
    // SAFETY: `source` points at `input` for the length of the call; `out` is filled by the system
    // with memory that is copied and then freed with LocalFree, as the API asks.
    unsafe {
        let ok = if protect {
            CryptProtectData(&source, null(), null(), null_mut(), null_mut(), CRYPTPROTECT_UI_FORBIDDEN | if machine { CRYPTPROTECT_LOCAL_MACHINE } else { 0 }, &mut out)
        } else {
            CryptUnprotectData(&source, null_mut(), null(), null_mut(), null_mut(), CRYPTPROTECT_UI_FORBIDDEN, &mut out)
        };
        if ok == 0 || out.data.is_null() {
            return None;
        }
        let bytes = std::slice::from_raw_parts(out.data, out.len as usize).to_vec();
        LocalFree(out.data as *mut c_void);
        Some(bytes)
    }
}

/// Encrypts for the account this process runs as, on this computer: no other account can read
/// it again. Needs the profile of the account, which Windows loads for a service.
pub fn protect(plain: &[u8]) -> Option<Vec<u8>> {
    crypt(plain, true, false)
}

/// As earlier versions sealed: for every account of this computer. Only to test the way over.
#[cfg(test)]
pub fn protect_for_machine(plain: &[u8]) -> Option<Vec<u8>> {
    crypt(plain, true, true)
}

/// Reads what `protect` sealed, and what an earlier version sealed for the whole computer.
pub fn unprotect(sealed: &[u8]) -> Option<Vec<u8>> {
    crypt(sealed, false, false)
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

fn text(buffer: &[u16]) -> String {
    let end = buffer.iter().position(|c| *c == 0).unwrap_or(buffer.len());
    String::from_utf16_lossy(&buffer[..end])
}

/// Finds a Windows account ("DOMAIN\user" or "user@domain") as this computer sees it.
/// Answers (SID, "DOMAIN\name", name).
pub fn resolve_account(account: &str) -> Result<(String, String, String), String> {
    let name = wide(account.trim());
    let mut sid = vec![0u8; 256];
    let mut sid_len = sid.len() as u32;
    let mut domain = vec![0u16; 512];
    let mut domain_len = domain.len() as u32;
    let mut kind = 0u32;
    // SAFETY: every buffer is passed with its real length, and the system writes at most that much.
    unsafe {
        if LookupAccountNameW(null(), name.as_ptr(), sid.as_mut_ptr() as *mut c_void, &mut sid_len, domain.as_mut_ptr(), &mut domain_len, &mut kind) == 0 {
            return Err(format!("{}: {}", account.trim(), std::io::Error::last_os_error()));
        }
        let sid_string = sid_text(sid.as_mut_ptr() as *mut c_void).ok_or_else(|| format!("{}: {}", account.trim(), std::io::Error::last_os_error()))?;

        // The account as the system writes it, which may differ from what was typed.
        let mut real = vec![0u16; 512];
        let mut real_len = real.len() as u32;
        let mut real_domain = vec![0u16; 512];
        let mut real_domain_len = real_domain.len() as u32;
        if LookupAccountSidW(null(), sid.as_mut_ptr() as *mut c_void, real.as_mut_ptr(), &mut real_len, real_domain.as_mut_ptr(), &mut real_domain_len, &mut kind) == 0 {
            return Ok((sid_string, account.trim().to_string(), account.trim().to_string()));
        }
        let (user, dom) = (text(&real), text(&real_domain));
        let full = if dom.is_empty() { user.clone() } else { format!("{dom}\\{user}") };
        Ok((sid_string, full, user))
    }
}

// ---------- signing in with a Windows account (SSPI)

/// What SSPI gives for credentials and for a context: two numbers, freed by `Handshake`.
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct SecHandle(usize, usize);

#[repr(C)]
struct SecBuffer {
    len: u32,
    kind: u32,
    data: *mut c_void,
}

#[repr(C)]
struct SecBuffers {
    version: u32,
    count: u32,
    buffers: *mut SecBuffer,
}

/// SEC_WINNT_AUTH_IDENTITY_W: the typed login.
#[repr(C)]
struct AuthIdentity {
    user: *const u16,
    user_len: u32,
    domain: *const u16,
    domain_len: u32,
    password: *const u16,
    password_len: u32,
    flags: u32,
}

#[link(name = "secur32")]
extern "system" {
    fn AcquireCredentialsHandleW(principal: *const u16, package: *const u16, usage: u32, logon_id: *const c_void, identity: *const c_void, get_key: *const c_void, get_key_argument: *const c_void, credentials: *mut SecHandle, expiry: *mut i64) -> i32;
    fn InitializeSecurityContextW(credentials: *const SecHandle, context: *const SecHandle, target: *const u16, asked: u32, reserved: u32, representation: u32, input: *const SecBuffers, reserved2: u32, new_context: *mut SecHandle, output: *mut SecBuffers, got: *mut u32, expiry: *mut i64) -> i32;
    fn DeleteSecurityContext(context: *const SecHandle) -> i32;
    fn FreeCredentialsHandle(credentials: *const SecHandle) -> i32;
}

const SECPKG_CRED_OUTBOUND: u32 = 2;
const SECBUFFER_TOKEN: u32 = 2;
const SECBUFFER_CHANNEL_BINDINGS: u32 = 14;
const ISC_REQ_CONNECTION: u32 = 0x800;
const SEC_I_CONTINUE_NEEDED: i32 = 0x0009_0312;
/// SSPI's "the logon attempt failed": said here when the domain itself was asked (Kerberos).
pub const SEC_E_LOGON_DENIED: i32 = 0x8009_030C_u32 as i32;
/// No token of Negotiate is longer (its `cbMaxToken` is 48000).
const LONGEST_TOKEN: usize = 64 * 1024;

/// The client's side of one sign-in with a Windows account, by the package Negotiate: Kerberos
/// where a domain offers it, else NTLM. Every word of it is made by Windows; `step` gives what is
/// sent next. With the login that was typed, never with the account of this process.
pub struct Handshake {
    credentials: SecHandle,
    context: Option<SecHandle>,
    target: Vec<u16>,
    /// SEC_CHANNEL_BINDINGS: ties the sign-in to the TLS connection it goes through.
    binding: Option<Vec<u8>>,
    done: bool,
}

/// "DOMAIN\name" as SSPI takes it: (domain, name). ".\name" is an account of the management
/// server: no domain is named, and that server looks among its own. "name@domain" stays whole.
fn domain_and_name(account: &str) -> (&str, &str) {
    match account.split_once('\\') {
        Some((".", name)) => ("", name),
        Some((domain, name)) => (domain, name),
        None => ("", account),
    }
}

impl Handshake {
    /// `host`: the server as the address names it. `certificate`: the hash of its certificate
    /// ("tls-server-end-point", RFC 5929) when the connection is encrypted.
    pub fn new(account: &str, password: &str, host: &str, certificate: Option<&[u8]>) -> Result<Handshake, i32> {
        let (domain, name) = domain_and_name(account);
        let (user, domain): (Vec<u16>, Vec<u16>) = (name.encode_utf16().collect(), domain.encode_utf16().collect());
        // Room for the whole password before a letter is written: a buffer that grew would leave a copy behind.
        let mut secret = zeroize::Zeroizing::new(Vec::<u16>::with_capacity(password.len()));
        secret.extend(password.encode_utf16());
        const UNICODE: u32 = 2;
        let identity = AuthIdentity { user: user.as_ptr(), user_len: user.len() as u32, domain: domain.as_ptr(), domain_len: domain.len() as u32, password: secret.as_ptr(), password_len: secret.len() as u32, flags: UNICODE };
        Handshake::with(&identity as *const AuthIdentity as *const c_void, host, certificate)
    }

    /// With the account of this process: only for the tests, which know no password.
    #[cfg(test)]
    pub fn of_this_process(host: &str, certificate: Option<&[u8]>) -> Result<Handshake, i32> {
        Handshake::with(null(), host, certificate)
    }

    fn with(identity: *const c_void, host: &str, certificate: Option<&[u8]>) -> Result<Handshake, i32> {
        let mut credentials = SecHandle::default();
        let mut expiry = 0i64;
        // SAFETY: the texts end with a zero, `identity` is null or points at an AuthIdentity whose
        // texts live in the caller for the length of the call, which copies them.
        let code = unsafe { AcquireCredentialsHandleW(null(), wide("Negotiate").as_ptr(), SECPKG_CRED_OUTBOUND, null(), identity, null(), null(), &mut credentials, &mut expiry) };
        if code != 0 {
            return Err(code);
        }
        Ok(Handshake { credentials, context: None, target: wide(&format!("HTTP/{host}")), binding: certificate.map(channel_binding), done: false })
    }

    /// Whether this side has said all it has to say.
    pub fn done(&self) -> bool {
        self.done
    }

    /// Takes what the server answered (nothing at the start) and gives what is sent next. It may
    /// ask a domain controller: call it where blocking is fine.
    pub fn step(&mut self, said: Option<&[u8]>) -> Result<Vec<u8>, i32> {
        let mut input: Vec<SecBuffer> = vec![];
        if let Some(said) = said {
            input.push(SecBuffer { len: said.len() as u32, kind: SECBUFFER_TOKEN, data: said.as_ptr() as *mut c_void });
        }
        if let Some(binding) = &self.binding {
            input.push(SecBuffer { len: binding.len() as u32, kind: SECBUFFER_CHANNEL_BINDINGS, data: binding.as_ptr() as *mut c_void });
        }
        let given = SecBuffers { version: 0, count: input.len() as u32, buffers: input.as_mut_ptr() };
        let mut token = vec![0u8; LONGEST_TOKEN];
        let mut out = SecBuffer { len: token.len() as u32, kind: SECBUFFER_TOKEN, data: token.as_mut_ptr() as *mut c_void };
        let mut output = SecBuffers { version: 0, count: 1, buffers: &mut out };
        let (mut context, mut got, mut expiry) = (self.context.unwrap_or_default(), 0u32, 0i64);
        // SAFETY: every buffer is named with its real length and lives through the call; the
        // context is the one the call before gave, or none at the start, as the API asks.
        let code = unsafe {
            InitializeSecurityContextW(&self.credentials, self.context.as_ref().map_or(null(), |c| c as *const SecHandle), self.target.as_ptr(), ISC_REQ_CONNECTION, 0, 0, if input.is_empty() { null() } else { &given }, 0, &mut context, &mut output, &mut got, &mut expiry)
        };
        if code != 0 && code != SEC_I_CONTINUE_NEEDED {
            return Err(code);
        }
        self.context = Some(context);
        self.done = code == 0;
        let len = (out.len as usize).min(token.len());
        token.truncate(len);
        Ok(token)
    }
}

impl Drop for Handshake {
    fn drop(&mut self) {
        // SAFETY: both were given by SSPI to this value alone and are freed once.
        unsafe {
            if let Some(context) = &self.context {
                DeleteSecurityContext(context);
            }
            FreeCredentialsHandle(&self.credentials);
        }
    }
}

/// SEC_CHANNEL_BINDINGS with the hash of the server's certificate: eight numbers, of which only
/// the length and the place of the data are used here, then the data.
fn channel_binding(certificate: &[u8]) -> Vec<u8> {
    const HEAD: u32 = 32;
    let data = [b"tls-server-end-point:", certificate].concat();
    let mut out = vec![0u8; 24];
    out.extend((data.len() as u32).to_le_bytes());
    out.extend(HEAD.to_le_bytes());
    out.extend(data);
    out
}

/// The server's side of the same, with the account of this process: a browser that signs in with
/// its Windows login (`api/windows_signin.rs`), and the stand-in of the management server in tests.
pub struct AcceptSide {
    credentials: SecHandle,
    context: Option<SecHandle>,
    binding: Option<Vec<u8>>,
}

#[link(name = "secur32")]
extern "system" {
    fn AcceptSecurityContext(credentials: *const SecHandle, context: *const SecHandle, input: *const SecBuffers, asked: u32, representation: u32, new_context: *mut SecHandle, output: *mut SecBuffers, got: *mut u32, expiry: *mut i64) -> i32;
    fn QueryContextAttributesW(context: *const SecHandle, attribute: u32, buffer: *mut c_void) -> i32;
    fn FreeContextBuffer(buffer: *mut c_void) -> i32;
    fn QuerySecurityContextToken(context: *const SecHandle, token: *mut *mut c_void) -> i32;
}

#[link(name = "advapi32")]
extern "system" {
    fn ImpersonateLoggedOnUser(token: *mut c_void) -> i32;
    fn RevertToSelf() -> i32;
}

/// SSPI's "the handle is not valid": a handshake asked for what it does not have yet.
const SEC_E_INVALID_HANDLE: i32 = 0x8009_0301_u32 as i32;
/// SSPI's "no impersonation is allowed for this context".
const SEC_E_NO_IMPERSONATION: i32 = 0x8009_030B_u32 as i32;

impl AcceptSide {
    pub fn new(certificate: Option<&[u8]>) -> Result<AcceptSide, i32> {
        const SECPKG_CRED_INBOUND: u32 = 1;
        let (mut credentials, mut expiry) = (SecHandle::default(), 0i64);
        // SAFETY: as in `Handshake::with`.
        let code = unsafe { AcquireCredentialsHandleW(null(), wide("Negotiate").as_ptr(), SECPKG_CRED_INBOUND, null(), null(), null(), null(), &mut credentials, &mut expiry) };
        if code != 0 {
            return Err(code);
        }
        Ok(AcceptSide { credentials, context: None, binding: certificate.map(channel_binding) })
    }

    /// (whether the client is who it says, what is answered), or why it is not taken. It may ask a
    /// domain controller: call it where blocking is fine.
    pub fn step(&mut self, said: &[u8]) -> Result<(bool, Vec<u8>), i32> {
        let mut input = vec![SecBuffer { len: said.len() as u32, kind: SECBUFFER_TOKEN, data: said.as_ptr() as *mut c_void }];
        if let Some(binding) = &self.binding {
            input.push(SecBuffer { len: binding.len() as u32, kind: SECBUFFER_CHANNEL_BINDINGS, data: binding.as_ptr() as *mut c_void });
        }
        let given = SecBuffers { version: 0, count: input.len() as u32, buffers: input.as_mut_ptr() };
        let mut token = vec![0u8; LONGEST_TOKEN];
        let mut out = SecBuffer { len: token.len() as u32, kind: SECBUFFER_TOKEN, data: token.as_mut_ptr() as *mut c_void };
        let mut output = SecBuffers { version: 0, count: 1, buffers: &mut out };
        let (mut context, mut got, mut expiry) = (self.context.unwrap_or_default(), 0u32, 0i64);
        // SAFETY: as in `Handshake::step`.
        let code = unsafe { AcceptSecurityContext(&self.credentials, self.context.as_ref().map_or(null(), |c| c as *const SecHandle), &given, ISC_REQ_CONNECTION, 0, &mut context, &mut output, &mut got, &mut expiry) };
        if code != 0 && code != SEC_I_CONTINUE_NEEDED {
            return Err(code);
        }
        self.context = Some(context);
        token.truncate((out.len as usize).min(LONGEST_TOKEN));
        Ok((code == 0, token))
    }

    /// The package the two sides agreed on ("Kerberos", "NTLM"), once the handshake has begun.
    pub fn package(&self) -> Option<String> {
        const SECPKG_ATTR_NEGOTIATION_INFO: u32 = 12;
        #[repr(C)]
        struct PackageInfo {
            capabilities: u32,
            version: u16,
            rpc_id: u16,
            max_token: u32,
            name: *const u16,
            comment: *const u16,
        }
        #[repr(C)]
        struct NegotiationInfo {
            package: *mut PackageInfo,
            state: u32,
        }
        let context = self.context.as_ref()?;
        let mut info = NegotiationInfo { package: null_mut(), state: 0 };
        // SAFETY: the context is this handshake's; Windows fills `info` with a buffer of its own,
        // whose name ends with a zero, and that buffer is given back once.
        unsafe {
            if QueryContextAttributesW(context, SECPKG_ATTR_NEGOTIATION_INFO, &mut info as *mut NegotiationInfo as *mut c_void) != 0 || info.package.is_null() {
                return None;
            }
            let name = (*info.package).name;
            let found = if name.is_null() { String::new() } else { text_at(name) };
            FreeContextBuffer(info.package as *mut c_void);
            Some(found)
        }
    }

    /// The Windows login of the client, once the handshake is done.
    pub fn token(&self) -> Result<UserToken, i32> {
        let context = self.context.as_ref().ok_or(SEC_E_INVALID_HANDLE)?;
        let mut token: *mut c_void = null_mut();
        // SAFETY: the context is this handshake's; the handle Windows gives is owned by the UserToken.
        let code = unsafe { QuerySecurityContextToken(context, &mut token) };
        if code != 0 || token.is_null() {
            return Err(if code != 0 { code } else { SEC_E_INVALID_HANDLE });
        }
        Ok(UserToken(token))
    }
}

impl Drop for AcceptSide {
    fn drop(&mut self) {
        // SAFETY: as in `Handshake::drop`.
        unsafe {
            if let Some(context) = &self.context {
                DeleteSecurityContext(context);
            }
            FreeCredentialsHandle(&self.credentials);
        }
    }
}

/// The Windows login of a user who signed in with the ticket of their browser: the session keeps it,
/// in memory only, to renew its Milestone token (`Handshake::as_user`). Closed when dropped.
pub struct UserToken(*mut c_void);

// SAFETY: a token handle may be used and closed from any thread; nothing here changes it.
unsafe impl Send for UserToken {}
// SAFETY: as above.
unsafe impl Sync for UserToken {}

impl UserToken {
    /// (SID, "DOMAIN\name") of the login.
    pub fn user(&self) -> Option<(String, String)> {
        token_user(self.0)
    }

    /// The login of this process, for the tests.
    #[cfg(test)]
    pub fn of_this_process() -> UserToken {
        const TOKEN_QUERY: u32 = 0x8;
        const TOKEN_DUPLICATE: u32 = 0x2;
        const TOKEN_IMPERSONATE: u32 = 0x4;
        let mut token: *mut c_void = null_mut();
        // SAFETY: the handle is owned by the UserToken.
        assert_ne!(unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY | TOKEN_DUPLICATE | TOKEN_IMPERSONATE, &mut token) }, 0);
        UserToken(token)
    }
}

impl Drop for UserToken {
    fn drop(&mut self) {
        // SAFETY: the handle is this value's alone and closed once.
        unsafe {
            CloseHandle(self.0);
        }
    }
}

/// While it lives, this thread acts as the user of a token; at its end it is this process again,
/// also when what came between panicked. A thread that kept a user's login would serve the next
/// request with it: where Windows cannot take it back, the process ends.
struct ActingAs;

impl ActingAs {
    fn begin(token: &UserToken) -> Result<ActingAs, i32> {
        // SAFETY: the handle is a valid token for the life of `token`.
        if unsafe { ImpersonateLoggedOnUser(token.0) } == 0 {
            return Err(SEC_E_NO_IMPERSONATION);
        }
        Ok(ActingAs)
    }
}

impl Drop for ActingAs {
    fn drop(&mut self) {
        // SAFETY: no arguments; it ends the impersonation of this thread.
        if unsafe { RevertToSelf() } == 0 {
            crate::error!("Windows did not end acting as a signed-in user: the service stops");
            std::process::abort();
        }
    }
}

impl Handshake {
    /// With the login of a user who signed in with their browser (`UserToken`). Windows takes the
    /// login when the credentials are acquired: only that call acts as the user. What it may reach
    /// is what the domain allows this computer to delegate to (constrained delegation).
    pub fn as_user(token: &UserToken, host: &str, certificate: Option<&[u8]>) -> Result<Handshake, i32> {
        let acting = ActingAs::begin(token)?;
        let made = Handshake::with(null(), host, certificate);
        drop(acting);
        made
    }
}

/// Whether this thread acts as somebody else now, for the tests.
#[cfg(test)]
pub fn thread_acts_as_another() -> bool {
    #[link(name = "advapi32")]
    extern "system" {
        fn OpenThreadToken(thread: *mut c_void, access: u32, as_self: i32, token: *mut *mut c_void) -> i32;
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentThread() -> *mut c_void;
    }
    let mut token: *mut c_void = null_mut();
    // SAFETY: a pseudo handle of this thread; a token that is given is closed again.
    unsafe {
        if OpenThreadToken(GetCurrentThread(), 0x8, 1, &mut token) == 0 {
            return false;
        }
        CloseHandle(token);
    }
    true
}

// ---------- who may read a file or folder

/// The text Windows left at an address.
///
/// # Safety
/// `at` points at a text that ends with a zero.
unsafe fn text_at(at: *const u16) -> String {
    let mut len = 0;
    while *at.add(len) != 0 {
        len += 1;
    }
    String::from_utf16_lossy(std::slice::from_raw_parts(at, len))
}

/// A SID as text ("S-1-5-18").
///
/// # Safety
/// `sid` points at a valid SID.
unsafe fn sid_text(sid: *mut c_void) -> Option<String> {
    let mut out: *mut u16 = null_mut();
    if ConvertSidToStringSidW(sid, &mut out) == 0 || out.is_null() {
        return None;
    }
    let found = text_at(out);
    LocalFree(out as *mut c_void);
    Some(found)
}

/// "DOMAIN\name" of a SID, or the SID as text when this computer has no name for it.
///
/// # Safety
/// `sid` points at a valid SID.
unsafe fn account_of(sid: *mut c_void) -> String {
    let (mut name, mut domain) = (vec![0u16; 512], vec![0u16; 512]);
    let (mut name_len, mut domain_len, mut kind) = (name.len() as u32, domain.len() as u32, 0u32);
    if LookupAccountSidW(null(), sid, name.as_mut_ptr(), &mut name_len, domain.as_mut_ptr(), &mut domain_len, &mut kind) == 0 {
        return sid_text(sid).unwrap_or_default();
    }
    let (user, dom) = (text(&name), text(&domain));
    if dom.is_empty() { user } else { format!("{dom}\\{user}") }
}

/// The account this process runs as: (SID, "DOMAIN\name").
fn process_user() -> Option<(String, String)> {
    const TOKEN_QUERY: u32 = 0x8;
    // SAFETY: the token is closed again.
    unsafe {
        let mut token: *mut c_void = null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return None;
        }
        let found = token_user(token);
        CloseHandle(token);
        found
    }
}

/// The user of a token: (SID, "DOMAIN\name").
fn token_user(token: *mut c_void) -> Option<(String, String)> {
    const TOKEN_USER: u32 = 1;
    // SAFETY: `token` is a valid token that may be queried; the buffer is 8-aligned and as long as it says, and
    // Windows puts a pointer to the SID (inside the buffer) at its start.
    unsafe {
        let mut buffer = [0u64; 32];
        let mut needed = 0u32;
        if GetTokenInformation(token, TOKEN_USER, buffer.as_mut_ptr() as *mut c_void, std::mem::size_of_val(&buffer) as u32, &mut needed) == 0 {
            return None;
        }
        let sid = *(buffer.as_ptr() as *const *mut c_void);
        Some((sid_text(sid)?, account_of(sid)))
    }
}

/// The name of the account this process runs as ("NT SERVICE\OpenXClient"), for sentences.
pub fn process_account() -> String {
    process_user().map(|(_, name)| name).unwrap_or_default()
}

const READ_CONTROL: u32 = 0x2_0000;
const WRITE_DAC: u32 = 0x4_0000;

/// Opens a file or folder to see who may what (and what `access` adds). `itself`: a link is opened,
/// not what it leads to.
fn opened(path: &Path, access: u32, itself: bool) -> std::io::Result<File> {
    const BACKUP_SEMANTICS: u32 = 0x0200_0000; // without it no folder is opened
    const OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    std::fs::OpenOptions::new().access_mode(READ_CONTROL | access).custom_flags(BACKUP_SEMANTICS | if itself { OPEN_REPARSE_POINT } else { 0 }).open(path)
}

/// Opens what stands at `path` itself, never what a link leads to, for questions and a change of
/// its access list: everything asked of the handle is about one and the same thing, whatever
/// somebody puts at the path meanwhile.
pub fn open_itself(path: &Path) -> std::io::Result<File> {
    opened(path, WRITE_DAC, true)
}

/// `opened` to ask only, with the path in the error.
fn seen(path: &Path) -> Result<File, String> {
    opened(path, 0, false).map_err(|e| format!("{}: {e}", path.display()))
}

/// The security descriptor of an open file or folder; `with` gets its owner and its DACL (either may be null).
fn security<T>(file: &File, info: u32, with: impl FnOnce(*mut c_void, *mut c_void) -> T) -> Result<T, String> {
    let (mut owner, mut dacl, mut descriptor): (*mut c_void, *mut c_void, *mut c_void) = (null_mut(), null_mut(), null_mut());
    // SAFETY: the handle is open while `file` lives. Windows fills the pointers, which point into
    // `descriptor`; it is freed after use.
    unsafe {
        let code = GetSecurityInfo(file.as_raw_handle(), SE_FILE_OBJECT, info, &mut owner, null_mut(), &mut dacl, null_mut(), &mut descriptor);
        if code != 0 {
            return Err(std::io::Error::from_raw_os_error(code as i32).to_string());
        }
        let out = with(owner, dacl);
        LocalFree(descriptor);
        Ok(out)
    }
}

const READS: u32 = 0x1 | 0x8000_0000 | 0x1000_0000; // FILE_READ_DATA (in FILE_GENERIC_READ), GENERIC_READ, GENERIC_ALL
/// Writing into a file, putting a file or folder into a folder, deleting from it, making a link of
/// an empty folder (writing attributes is enough for that), and changing who may: FILE_WRITE_DATA /
/// FILE_ADD_FILE, FILE_APPEND_DATA / FILE_ADD_SUBDIRECTORY, FILE_WRITE_EA, FILE_DELETE_CHILD,
/// FILE_WRITE_ATTRIBUTES, DELETE, WRITE_DAC, WRITE_OWNER, GENERIC_WRITE, GENERIC_ALL.
const WRITES: u32 = 0x2 | 0x4 | 0x10 | 0x40 | 0x100 | 0x1_0000 | 0x4_0000 | 0x8_0000 | 0x4000_0000 | 0x1000_0000;

/// (SID, account) of everyone but SYSTEM, the Administrators and this process's own account that
/// the access list of `path` lets read.
fn readers(path: &Path) -> Result<Vec<(String, String)>, String> {
    allowed(&seen(path)?, READS, &[])
}

/// (SID, account) of everyone the access list of `file` allows something of `mask`, apart from
/// SYSTEM, the Administrators, this process's own account and `also`.
fn allowed(file: &File, mask_asked: u32, also: &[&str]) -> Result<Vec<(String, String)>, String> {
    const ALLOWED: u8 = 0; // ACCESS_ALLOWED_ACE_TYPE
    const ALLOWED_IF: u8 = 9; // ACCESS_ALLOWED_CALLBACK_ACE_TYPE: the same layout, with a condition
    // Creator owner, creator group and owner rights stand for whoever makes or owns a file.
    let own = process_user().map(|(sid, _)| sid).unwrap_or_default();
    let fine = |sid: &str| [SYSTEM, ADMINISTRATORS, "S-1-3-0", "S-1-3-1", "S-1-3-4"].contains(&sid) || sid == own || also.contains(&sid);
    security(file, DACL_SECURITY_INFORMATION, |_, dacl| {
        // No access list at all lets everyone do everything.
        if dacl.is_null() {
            return vec![(EVERYONE.to_string(), "Everyone".to_string())];
        }
        let mut found: Vec<(String, String)> = vec![];
        // SAFETY: an ACL starts with revision (1 byte), a spare byte, its size and its number of
        // entries (2 bytes each); an allowing entry is type, flags, size (2), mask (4), then the SID.
        unsafe {
            let count = *(dacl as *const u16).add(2);
            for i in 0..u32::from(count) {
                let mut ace: *mut c_void = null_mut();
                if GetAce(dacl, i, &mut ace) == 0 || ace.is_null() {
                    continue;
                }
                let kind = *(ace as *const u8);
                let mask = *(ace as *const u32).add(1);
                if (kind != ALLOWED && kind != ALLOWED_IF) || mask & mask_asked == 0 {
                    continue;
                }
                let sid = (ace as *mut u8).add(8) as *mut c_void;
                let Some(text) = sid_text(sid) else { continue };
                if !fine(&text) && !found.iter().any(|f| f.0 == text) {
                    found.push((text, account_of(sid)));
                }
            }
        }
        found
    })
}

/// The accounts, apart from SYSTEM, the Administrators and the account this process runs as, that
/// the access list of a file or folder lets read it. Entries that only pass on to what is inside
/// a folder count too: they are who reads the files in it.
pub fn readable_by_others(path: &Path) -> Result<Vec<String>, String> {
    Ok(readers(path)?.into_iter().map(|(sid, name)| if name.is_empty() { sid } else { name }).collect())
}

/// The accounts, apart from SYSTEM, the Administrators, the account this process runs as and
/// `also` (SIDs), that the access list of a file or folder lets write to it, put something into
/// it or change who may.
pub fn writable_by_others(path: &Path, also: &[&str]) -> Result<Vec<String>, String> {
    writers(&seen(path)?, also)
}

/// `writable_by_others` of what is open already.
pub fn writers(file: &File, also: &[&str]) -> Result<Vec<String>, String> {
    Ok(allowed(file, WRITES, also)?.into_iter().map(|(sid, name)| if name.is_empty() { sid } else { name }).collect())
}

/// Whether a file or folder belongs to SYSTEM, to the Administrators, to the account this
/// process runs as or to one of `also` (SIDs): nobody else can have put it there.
pub fn owned_by_system_administrators_or_me(path: &Path, also: &[&str]) -> Result<bool, String> {
    owned(&seen(path)?, also)
}

/// `owned_by_system_administrators_or_me` of what is open already.
pub fn owned(file: &File, also: &[&str]) -> Result<bool, String> {
    let own = process_user().map(|(sid, _)| sid).unwrap_or_default();
    // SAFETY: the owner is a valid SID while the descriptor lives, which is for the closure.
    security(file, OWNER_SECURITY_INFORMATION, |owner, _| !owner.is_null() && unsafe { sid_text(owner) }.is_some_and(|sid| sid == SYSTEM || sid == ADMINISTRATORS || sid == own || also.contains(&sid.as_str())))
}

/// Whether a Windows service of this name is there and not stopped. None when the service
/// manager does not say.
pub fn service_runs(name: &str) -> Option<bool> {
    use windows_service::service::{ServiceAccess, ServiceState};
    use windows_service::service_manager::{ServiceManager, ServiceManagerAccess};
    const NO_SUCH_SERVICE: i32 = 1060;
    let manager = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT).ok()?;
    match manager.open_service(name, ServiceAccess::QUERY_STATUS) {
        Ok(service) => service.query_status().ok().map(|status| status.current_state != ServiceState::Stopped),
        Err(windows_service::Error::Winapi(e)) if e.raw_os_error() == Some(NO_SUCH_SERVICE) => Some(false),
        Err(_) => None,
    }
}

/// The access list `restrict_to_service` sets: SYSTEM, the Administrators, the account this
/// process runs as (`own`, a SID) and the account of the installed service where it is another.
fn restricted(flags: &str, own: &str, installed: Option<&str>) -> String {
    let mut sddl = format!("D:P(A;{flags};FA;;;SY)(A;{flags};FA;;;BA)");
    for sid in [Some(own), installed].into_iter().flatten() {
        if sid != SYSTEM && sid != ADMINISTRATORS && !sddl.contains(&format!(";{sid})")) {
            sddl.push_str(&format!("(A;{flags};FA;;;{sid})"));
        }
    }
    sddl
}

/// Leaves a file (or a folder with what is in it) to SYSTEM, the Administrators and the account
/// this process runs as, and to nobody else: nothing is inherited from the folder above any more.
/// Run by hand on a computer that has the service installed (a key made anew), the account of that service is named too: it must still read what it finds at its start.
pub fn restrict_to_service(path: &Path) -> Result<(), String> {
    let flags = if path.is_dir() { "OICI" } else { "" };
    let Some((own, _)) = process_user() else { return Err("Windows does not say which account the service runs as".into()) };
    // Windows knows the account only while the service is installed.
    let installed = resolve_account(INSTALLED_SERVICE).ok().map(|(sid, _, _)| sid);
    let sddl = restricted(flags, &own, installed.as_deref());
    opened(path, WRITE_DAC, false).and_then(|file| set_access(&file, &sddl)).map_err(|e| format!("{}: {e}", path.display()))
}

/// Windows' form of a security descriptor written as text, for the length of `with`.
fn described<T>(sddl: &str, with: impl FnOnce(*mut c_void) -> std::io::Result<T>) -> std::io::Result<T> {
    let sddl = wide(sddl);
    let mut descriptor: *mut c_void = null_mut();
    // SAFETY: the text ends with a zero; the descriptor is made by Windows and freed after use.
    unsafe {
        if ConvertStringSecurityDescriptorToSecurityDescriptorW(sddl.as_ptr(), 1, &mut descriptor, null_mut()) == 0 {
            return Err(std::io::Error::last_os_error());
        }
        let out = with(descriptor);
        LocalFree(descriptor);
        out
    }
}

/// Gives an open file or folder the access list of `sddl` and nothing inherited. Windows hands it
/// on to what is in a folder and inherits from it, but not through links (measured on Windows 10 1809).
pub fn set_access(file: &File, sddl: &str) -> std::io::Result<()> {
    described(sddl, |descriptor| {
        let (mut present, mut defaulted, mut dacl) = (0i32, 0i32, null_mut());
        // SAFETY: the handle is open while `file` lives; the DACL points into the descriptor.
        let code = unsafe {
            if GetSecurityDescriptorDacl(descriptor, &mut present, &mut dacl, &mut defaulted) == 0 || present == 0 {
                return Err(std::io::ErrorKind::InvalidInput.into());
            }
            SetSecurityInfo(file.as_raw_handle(), SE_FILE_OBJECT, DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION, null_mut(), null_mut(), dacl, null_mut())
        };
        if code == 0 { Ok(()) } else { Err(std::io::Error::from_raw_os_error(code as i32)) }
    })
}

/// Makes a folder that has the access list of `sddl` from its first moment. One that exists is an error.
pub fn create_folder(path: &Path, sddl: &str) -> std::io::Result<()> {
    let name = wide(&path.to_string_lossy());
    described(sddl, |descriptor| {
        let security = SecurityAttributes { size: std::mem::size_of::<SecurityAttributes>() as u32, descriptor, inherit: 0 };
        // SAFETY: the name ends with a zero; name, structure and descriptor live for the call.
        if unsafe { CreateDirectoryW(name.as_ptr(), &security) } == 0 { Err(std::io::Error::last_os_error()) } else { Ok(()) }
    })
}

/// Which .NET Framework 4 the computer has: the number `Release` of its setup (461808 is 4.7.2); none where there is none.
pub fn dotnet_framework() -> Option<u32> {
    const LOCAL_MACHINE: isize = 0x8000_0002_u32 as i32 as isize; // as winreg.h makes it: a sign goes along
    const DWORD_ONLY: u32 = 0x10;
    let (path, name) = (wide("SOFTWARE\\Microsoft\\NET Framework Setup\\NDP\\v4\\Full"), wide("Release"));
    let (mut release, mut size) = (0u32, size_of::<u32>() as u32);
    // SAFETY: the texts end with a zero, and the buffer is as long as it says.
    let answer = unsafe { RegGetValueW(LOCAL_MACHINE, path.as_ptr(), name.as_ptr(), DWORD_ONLY, null_mut(), &mut release, &mut size) };
    (answer == 0).then_some(release)
}

/// `%ProgramData%` as Windows has it, not as the environment says: an installer may hand on the
/// environment of whoever started it. Windows itself puts the variable SystemDrive into its
/// answer (measured on Windows 10 1809), so that one is set right first.
pub fn program_data() -> Option<PathBuf> {
    const PROGRAM_DATA: Guid = Guid(0x62AB_5D82, 0xFDC1, 0x4DC3, [0xA9, 0xDD, 0x07, 0x0D, 0x1D, 0x49, 0x5D, 0x97]);
    const DONT_VERIFY: u32 = 0x4000;
    let mut windows = vec![0u16; 512];
    // SAFETY: the buffer is as long as it says.
    if unsafe { GetSystemWindowsDirectoryW(windows.as_mut_ptr(), windows.len() as u32) } == 0 {
        return None;
    }
    std::env::set_var("SystemDrive", text(&windows).get(..2)?);
    let mut found: *mut u16 = null_mut();
    // SAFETY: Windows fills the pointer with a text that ends with a zero; it is copied and freed as the API asks.
    unsafe {
        let ok = SHGetKnownFolderPath(&PROGRAM_DATA, DONT_VERIFY, null_mut(), &mut found) == 0 && !found.is_null();
        let path = ok.then(|| PathBuf::from(text_at(found)));
        CoTaskMemFree(found as *mut c_void);
        path
    }
}

/// Whether a drive letter is a network drive.
pub fn drive_is_remote(letter: char) -> bool {
    const DRIVE_REMOTE: u32 = 4;
    let root = wide(&format!("{letter}:\\"));
    // SAFETY: `root` ends with a zero and lives for the call.
    unsafe { GetDriveTypeW(root.as_ptr()) == DRIVE_REMOTE }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn md5_is_that_of_the_known_vectors() {
        // The vectors of RFC 1321; the digest example of RFC 2617, made of it, is tested in rtspcheck.rs.
        let hex = |text: &str| md5(text.as_bytes()).unwrap().iter().map(|b| format!("{b:02x}")).collect::<String>();
        assert_eq!(hex(""), "d41d8cd98f00b204e9800998ecf8427e");
        assert_eq!(hex("abc"), "900150983cd24fb0d6963f7d28e17f72");
        assert_eq!(hex("Mufasa:testrealm@host.com:Circle Of Life"), "939e7578ed9e3c518a452acee763bce9");
    }

    #[test]
    fn the_ports_a_process_listens_on_are_found_by_the_process() {
        for address in ["127.0.0.1:0", "[::1]:0"] {
            let Ok(listener) = std::net::TcpListener::bind(address) else { continue }; // a computer without IPv6
            let mut other = std::process::Command::new("ping").args(["-n", "30", "127.0.0.1"]).stdout(std::process::Stdio::null()).spawn().unwrap();
            let ours = listening_ports(std::process::id());
            let none = listening_ports(other.id());
            other.kill().unwrap();
            other.wait().unwrap();
            assert!(none.is_empty(), "a program that listens nowhere: {none:?}");
            assert!(ours.contains(&listener.local_addr().unwrap().port()), "{address}: {ours:?}");
        }
    }

    fn temp(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("oxc-win-{name}-{}", std::process::id()))
    }

    fn icacls(path: &Path, grant: &str) -> bool {
        std::process::Command::new("icacls").arg(path).args(["/grant", grant]).output().is_ok_and(|o| o.status.success())
    }

    #[test]
    fn a_folder_that_everyone_may_read_names_everyone() {
        let dir = temp("readers");
        std::fs::create_dir_all(&dir).unwrap();
        // Whatever the access list of this computer's temporary folder is: it is read.
        let before = readers(&dir).unwrap();
        assert!(readable_by_others(&dir).is_ok());
        assert!(readable_by_others(&dir.join("not-there")).is_err());
        // Without icacls, or without the right to change the list, the rest cannot be shown.
        if icacls(&dir, "*S-1-1-0:(OI)(CI)(R)") {
            let after = readers(&dir).unwrap();
            assert!(after.iter().any(|(sid, name)| sid == EVERYONE && !name.is_empty()), "{before:?} {after:?}");
            assert_eq!(readable_by_others(&dir).unwrap().len(), after.len());
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_restricted_file_is_left_to_the_service_and_the_administrators() {
        let file = temp("key.pem");
        std::fs::write(&file, b"key").unwrap();
        let opened = icacls(&file, "*S-1-1-0:(R)");
        assert!(!opened || !readers(&file).unwrap().is_empty());
        restrict_to_service(&file).unwrap();
        // Nobody else is on the list, nothing comes from the folder above, and we still read it.
        // (On a computer where the service is installed its own account is named too: that is the point.)
        let others = readers(&file).unwrap();
        assert!(others.iter().all(|(sid, _)| sid.starts_with("S-1-5-80-")), "{others:?}");
        assert_eq!(std::fs::read(&file).unwrap(), b"key");
        let count = security(&seen(&file).unwrap(), DACL_SECURITY_INFORMATION, |_, dacl| unsafe { *(dacl as *const u16).add(2) }).unwrap();
        assert!((2..=4).contains(&count), "{count} entries");
        // The account of the installed service is named beside the one of a run by hand, once.
        let (hand, service) = ("S-1-5-21-1-2-3-1001", INSTALLED_SERVICE_SID);
        assert_eq!(restricted("", hand, Some(service)), format!("D:P(A;;FA;;;SY)(A;;FA;;;BA)(A;;FA;;;{hand})(A;;FA;;;{service})"));
        assert_eq!(restricted("OICI", service, Some(service)), format!("D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;FA;;;{service})"));
        assert_eq!(restricted("", SYSTEM, None), "D:P(A;;FA;;;SY)(A;;FA;;;BA)");
        assert!(restrict_to_service(&temp("not-there")).is_err());
        let _ = std::fs::remove_file(file);
    }

    #[test]
    fn the_owner_of_a_file_is_read() {
        let file = temp("owner.txt");
        std::fs::write(&file, b"x").unwrap();
        // An elevated administrator's files belong to the Administrators, everyone else's to themselves:
        // either way a file this run made counts as its own.
        assert_eq!(owned_by_system_administrators_or_me(&file, &[]), Ok(true));
        assert!(owned_by_system_administrators_or_me(&temp("not-there"), &[]).is_err());
        // The Windows folder was made by the system.
        assert!(std::env::var_os("SystemRoot").map(PathBuf::from).is_none_or(|w| owned_by_system_administrators_or_me(&w.join("System32").join("kernel32.dll"), &[]).is_ok()));
        let _ = std::fs::remove_file(file);
    }

    #[test]
    fn what_is_sealed_for_the_account_or_for_the_computer_is_read_again() {
        assert!(!process_account().is_empty());
        let sealed = protect(b"secret").unwrap();
        assert_eq!(unprotect(&sealed).as_deref(), Some(&b"secret"[..]));
        assert_eq!(unprotect(&protect_for_machine(b"old").unwrap()).as_deref(), Some(&b"old"[..]));
        assert_eq!(unprotect(b"not sealed at all"), None);
    }

    #[test]
    fn who_else_may_write_into_a_folder_is_told() {
        let dir = temp("writers");
        std::fs::create_dir_all(&dir).unwrap();
        let before = writable_by_others(&dir, &[]).unwrap();
        assert!(writable_by_others(&dir.join("not-there"), &[]).is_err());
        // Reading alone is no writing; putting files into it is. Without icacls this cannot be shown.
        if icacls(&dir, "*S-1-5-11:(OI)(CI)(RX)") {
            assert_eq!(writable_by_others(&dir, &[]).unwrap(), before, "who only reads does not write");
        }
        if icacls(&dir, "*S-1-1-0:(CI)(WD)") {
            let after = allowed(&seen(&dir).unwrap(), WRITES, &[]).unwrap();
            assert!(after.iter().any(|(sid, _)| sid == EVERYONE), "{before:?} {after:?}");
            assert!(!allowed(&seen(&dir).unwrap(), WRITES, &[EVERYONE]).unwrap().iter().any(|(sid, _)| sid == EVERYONE), "an account that is named as fine is not told");
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_service_manager_says_whether_a_service_runs() {
        assert_eq!(service_runs("oxc-no-service-of-this-name"), Some(false));
        // The service every Windows runs; where the manager does not say, nothing is claimed.
        assert_ne!(service_runs("RpcSs"), Some(false));
        // The accounts of both names are the ones Windows reckons from the name of the service.
        for (name, sid) in [("MilestoneCommander", EARLIER_SERVICE), ("OpenXClient", INSTALLED_SERVICE_SID)] {
            if let Ok(out) = std::process::Command::new("sc").args(["showsid", name]).output() {
                let said = String::from_utf8_lossy(&out.stdout).to_string();
                assert!(!said.contains("S-1-5-80-") || said.contains(sid), "{said}");
            }
        }
    }

    #[test]
    fn the_account_is_told_apart_from_its_domain_and_a_dot_is_the_server_itself() {
        assert_eq!(domain_and_name("DOMAIN\\anna"), ("DOMAIN", "anna"));
        assert_eq!(domain_and_name(".\\anna"), ("", "anna"));
        assert_eq!(domain_and_name("anna@corp.example"), ("", "anna@corp.example"));
        let binding = channel_binding(&[7; 32]);
        assert_eq!((binding.len(), &binding[24..28], &binding[28..32], &binding[32..53]), (32 + 21 + 32, &53u32.to_le_bytes()[..], &32u32.to_le_bytes()[..], &b"tls-server-end-point:"[..]));
    }

    #[test]
    fn a_handshake_goes_back_and_forth_and_an_account_nobody_has_is_refused() {
        fn run(mut client: Handshake, mut server: AcceptSide) -> Result<(), i32> {
            let mut answer: Option<Vec<u8>> = None;
            for _ in 0..6 {
                let said = client.step(answer.as_deref())?;
                let (taken, back) = server.step(&said)?;
                if taken {
                    return Ok(());
                }
                answer = Some(back);
            }
            panic!("it never ends");
        }
        assert_eq!(run(Handshake::of_this_process("localhost", Some(&[1; 32])).unwrap(), AcceptSide::new(Some(&[1; 32])).unwrap()), Ok(()));
        let nobody = format!(".\\oxc-{}", &uuid::Uuid::new_v4().simple().to_string()[..12]);
        assert!(run(Handshake::new(&nobody, "not a password of anybody", "localhost", None).unwrap(), AcceptSide::new(None).unwrap()).is_err());
    }

    #[test]
    fn the_drive_of_windows_is_not_a_network_drive() {
        assert!(!drive_is_remote(std::env::var("SystemDrive").ok().and_then(|d| d.chars().next()).unwrap_or('C')));
    }
}

//! What is asked of Windows itself: keeping the service password (DPAPI, for the account the
//! service runs as), finding the SID of a Windows account, who may read a file or folder, and the
//! client's side of a sign-in with a Windows account (SSPI); MD5 for the digest login of cameras; the job that ends child processes with this one;
//! and drawing into a picture in memory (GDI).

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
    fn CertCreateCertificateContext(encoding: u32, der: *const u8, len: u32) -> *const c_void;
    fn CertFreeCertificateContext(certificate: *const c_void) -> i32;
    fn CertGetCertificateChain(engine: *mut c_void, certificate: *const c_void, time: *const c_void, more: *mut c_void, para: *const ChainPara, flags: u32, reserved: *mut c_void, chain: *mut *const c_void) -> i32;
    fn CertFreeCertificateChain(chain: *const c_void);
    fn CertVerifyCertificateChainPolicy(policy: usize, chain: *const c_void, para: *const ChainPolicyPara, status: *mut ChainPolicyStatus) -> i32;
}

/// CERT_CHAIN_PARA in its first form: no usage asked of the chain itself.
#[repr(C)]
struct ChainPara {
    size: u32,
    usage: UsageMatch,
}

/// CERT_USAGE_MATCH.
#[repr(C)]
struct UsageMatch {
    kind: u32,
    usage: Usages,
}

/// CTL_USAGE.
#[repr(C)]
struct Usages {
    count: u32,
    list: *mut c_void,
}

/// CERT_CHAIN_POLICY_PARA.
#[repr(C)]
struct ChainPolicyPara {
    size: u32,
    flags: u32,
    extra: *mut c_void,
}

/// CERT_CHAIN_POLICY_STATUS.
#[repr(C)]
struct ChainPolicyStatus {
    size: u32,
    error: u32,
    chain: i32,
    element: i32,
    extra: *mut c_void,
}

/// SSL_EXTRA_CERT_CHAIN_POLICY_PARA: the chain is that of a server of this name.
#[repr(C)]
struct SslPolicyPara {
    size: u32,
    auth_type: u32,
    checks: u32,
    server_name: *const u16,
}

/// Whether Windows trusts this certificate (DER) as that of the server `host`, for the account the service runs as:
/// a chain to a root it trusts, in time, for a server, with that name in it. The same question a TLS connection asks,
/// for a certificate that comes another way (OPC UA). Err is the sentence why not. Nothing is asked of the network:
/// no revocation check, no issuer fetched from an address in the certificate, no root fetched from Windows Update.
pub fn certificate_trusted(der: &[u8], host: &str) -> Result<(), String> {
    const X509_AND_PKCS7: u32 = 0x0001_0001;
    const CERT_CHAIN_POLICY_SSL: usize = 4;
    const AUTHTYPE_SERVER: u32 = 2;
    // CERT_CHAIN_CACHE_ONLY_URL_RETRIEVAL, CERT_CHAIN_DISABLE_AUTH_ROOT_AUTO_UPDATE, CERT_CHAIN_DISABLE_AIA.
    const OFFLINE: u32 = 0x4 | 0x100 | 0x2000;
    let no_certificate = || "What the server sent is not a certificate.".to_string();
    let len = u32::try_from(der.len()).map_err(|_| no_certificate())?;
    let name = wide(host);
    // SAFETY: `der` lives through the first call, which copies it; the context and the chain are freed on every way
    // out; the structures and `name` live through the calls that read them and carry their own sizes.
    let error = unsafe {
        let certificate = CertCreateCertificateContext(X509_AND_PKCS7, der.as_ptr(), len);
        if certificate.is_null() {
            return Err(no_certificate());
        }
        let para = ChainPara { size: std::mem::size_of::<ChainPara>() as u32, usage: UsageMatch { kind: 0, usage: Usages { count: 0, list: null_mut() } } };
        let mut chain: *const c_void = null();
        if CertGetCertificateChain(null_mut(), certificate, null(), null_mut(), &para, OFFLINE, null_mut(), &mut chain) == 0 || chain.is_null() {
            CertFreeCertificateContext(certificate);
            return Err("Windows could not check the certificate of the server.".to_string());
        }
        let mut ssl = SslPolicyPara { size: std::mem::size_of::<SslPolicyPara>() as u32, auth_type: AUTHTYPE_SERVER, checks: 0, server_name: name.as_ptr() };
        let policy = ChainPolicyPara { size: std::mem::size_of::<ChainPolicyPara>() as u32, flags: 0, extra: &mut ssl as *mut SslPolicyPara as *mut c_void };
        let mut status = ChainPolicyStatus { size: std::mem::size_of::<ChainPolicyStatus>() as u32, error: 0, chain: 0, element: 0, extra: null_mut() };
        let asked = CertVerifyCertificateChainPolicy(CERT_CHAIN_POLICY_SSL, chain, &policy, &mut status);
        CertFreeCertificateChain(chain);
        CertFreeCertificateContext(certificate);
        if asked == 0 {
            return Err("Windows could not check the certificate of the server.".to_string());
        }
        status.error
    };
    match error {
        0 => Ok(()),
        // CERT_E_UNTRUSTEDROOT, CERT_E_CHAINING, TRUST_E_CERT_SIGNATURE
        0x800B_0109 | 0x800B_010A | 0x8009_6004 => Err("Windows does not trust the certificate of the server: it is signed by itself or by an authority this computer does not know.".to_string()),
        // CERT_E_CN_NO_MATCH
        0x800B_010F => Err("The certificate of the server is not for the host of the address.".to_string()),
        // CERT_E_EXPIRED, CERT_E_VALIDITYPERIODNESTING
        0x800B_0101 | 0x800B_0102 => Err("The certificate of the server is not valid now: it is over or not yet begun.".to_string()),
        // CERT_E_WRONG_USAGE
        0x800B_0110 => Err("The certificate of the server is not one for a server.".to_string()),
        other => Err(format!("Windows does not accept the certificate of the server (0x{other:08X}).")),
    }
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

#[link(name = "kernel32")]
extern "system" {
    fn GetComputerNameExW(kind: i32, buffer: *mut u16, len: *mut u32) -> i32;
}

/// The full DNS name of this computer (`server.vms.example`), the plain name where it has no domain. Asked of Windows:
/// the variable USERDNSDOMAIN belongs to somebody who signed in, a service has none.
pub fn full_computer_name() -> Option<String> {
    let mut buffer = [0u16; 512];
    let mut len = buffer.len() as u32;
    // SAFETY: `len` is the room of the buffer in characters. 3 is ComputerNameDnsFullyQualified.
    let ok = unsafe { GetComputerNameExW(3, buffer.as_mut_ptr(), &mut len) };
    Some(text(&buffer)).filter(|name| ok != 0 && !name.is_empty())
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

// ---------- the users and groups Windows lists (learn.microsoft.com: lmaccess.h, lmjoin.h, dsgetdc.h, lmapibuf.h)

#[link(name = "netapi32")]
extern "system" {
    fn NetQueryDisplayInformation(server: *const u16, level: u32, index: u32, entries: u32, preferred: u32, returned: *mut u32, buffer: *mut *mut c_void) -> u32;
    fn NetGetDisplayInformationIndex(server: *const u16, level: u32, prefix: *const u16, index: *mut u32) -> u32;
    fn NetLocalGroupEnum(server: *const u16, level: u32, buffer: *mut *mut c_void, preferred: u32, read: *mut u32, total: *mut u32, resume: *mut usize) -> u32;
    fn NetGetJoinInformation(server: *const u16, name: *mut *mut u16, status: *mut u32) -> u32;
    fn DsGetDcNameW(computer: *const u16, domain: *const u16, guid: *const c_void, site: *const u16, flags: u32, info: *mut *mut DcInfo) -> u32;
    fn NetApiBufferFree(buffer: *mut c_void) -> u32;
}

/// NET_DISPLAY_USER.
#[repr(C)]
struct DisplayUser {
    name: *const u16,
    comment: *const u16,
    flags: u32,
    full_name: *const u16,
    user_id: u32,
    next_index: u32,
}

/// NET_DISPLAY_GROUP.
#[repr(C)]
struct DisplayGroup {
    name: *const u16,
    comment: *const u16,
    group_id: u32,
    attributes: u32,
    next_index: u32,
}

/// LOCALGROUP_INFO_1.
#[repr(C)]
struct LocalGroup {
    name: *const u16,
    comment: *const u16,
}

/// DOMAIN_CONTROLLER_INFOW: only the name is read.
#[repr(C)]
struct DcInfo {
    name: *const u16,
    address: *const u16,
    address_type: u32,
    guid: [u32; 4],
    domain: *const u16,
    forest: *const u16,
    flags: u32,
    site: *const u16,
    client_site: *const u16,
}

const ERROR_MORE_DATA: u32 = 234;
const MAX_PREFERRED_LENGTH: u32 = u32::MAX;
/// lmaccess.h: the account is disabled.
const UF_ACCOUNTDISABLE: u32 = 0x2;
/// NETSETUP_JOIN_STATUS, the fourth of its values: joined to a domain.
const NET_SETUP_DOMAIN_NAME: u32 = 3;

/// A user or a group as Windows lists it.
pub struct Listed {
    pub name: String,
    pub about: String,
    pub group: bool,
    pub off: bool,
}

/// The users (level 1) or global groups (level 3) of a server whose names begin with `prefix`, in the order Windows keeps
/// them, into `out` until it holds more than `most`. Windows gives at most 100 a call.
fn displayed(server: *const u16, level: u32, prefix: &str, most: usize, out: &mut Vec<Listed>) -> Result<(), String> {
    let begins = prefix.to_lowercase();
    let mut index = 0u32;
    if !prefix.is_empty() {
        let wanted = wide(prefix);
        // SAFETY: both texts end with a zero and live through the call; the index is written into a number of ours.
        if unsafe { NetGetDisplayInformationIndex(server, level, wanted.as_ptr(), &mut index) } != 0 {
            return Ok(()); // nothing begins with it, or follows it
        }
    }
    // Each call brings up to 100: the number of calls has an end even if Windows never said "no more".
    for _ in 0..=most / 100 + 1 {
        let mut count = 0u32;
        let mut buffer: *mut c_void = null_mut();
        // SAFETY: Windows allocates the buffer and says how many entries it holds; it is freed below, also after "more data".
        let said = unsafe { NetQueryDisplayInformation(server, level, index, 100, MAX_PREFERRED_LENGTH, &mut count, &mut buffer) };
        if buffer.is_null() {
            return if said == 0 || said == ERROR_MORE_DATA { Ok(()) } else { Err(std::io::Error::from_raw_os_error(said as i32).to_string()) };
        }
        let mut over = said != ERROR_MORE_DATA || count == 0;
        if said == 0 || said == ERROR_MORE_DATA {
            for i in 0..count as usize {
                // SAFETY: the buffer holds `count` entries of the structure of this level, and their texts live until it is freed.
                let (one, next) = unsafe {
                    if level == 1 {
                        let e = &*(buffer as *const DisplayUser).add(i);
                        let full = text_at(e.full_name);
                        (Listed { name: text_at(e.name), about: if full.is_empty() { text_at(e.comment) } else { full }, group: false, off: e.flags & UF_ACCOUNTDISABLE != 0 }, e.next_index)
                    } else {
                        let e = &*(buffer as *const DisplayGroup).add(i);
                        (Listed { name: text_at(e.name), about: text_at(e.comment), group: true, off: false }, e.next_index)
                    }
                };
                index = next;
                if !one.name.to_lowercase().starts_with(&begins) || out.len() > most {
                    over = true;
                    break;
                }
                out.push(one);
            }
        }
        // SAFETY: the buffer came from the call above and is not used after this.
        unsafe { NetApiBufferFree(buffer) };
        if said != 0 && said != ERROR_MORE_DATA {
            return Err(std::io::Error::from_raw_os_error(said as i32).to_string());
        }
        if over {
            break;
        }
    }
    Ok(())
}

/// The local groups of this computer whose names begin with `prefix`, into `out` until it holds more than `most`.
fn local_groups(prefix: &str, most: usize, out: &mut Vec<Listed>) -> Result<(), String> {
    let begins = prefix.to_lowercase();
    let mut resume = 0usize;
    for _ in 0..64 {
        let (mut count, mut total) = (0u32, 0u32);
        let mut buffer: *mut c_void = null_mut();
        // SAFETY: Windows allocates the buffer and says how many entries it holds; it is freed below, also after "more data".
        let said = unsafe { NetLocalGroupEnum(null(), 1, &mut buffer, MAX_PREFERRED_LENGTH, &mut count, &mut total, &mut resume) };
        if !buffer.is_null() {
            if said == 0 || said == ERROR_MORE_DATA {
                for i in 0..count as usize {
                    // SAFETY: the buffer holds `count` entries of LOCALGROUP_INFO_1, and their texts live until it is freed.
                    let one = unsafe {
                        let e = &*(buffer as *const LocalGroup).add(i);
                        Listed { name: text_at(e.name), about: text_at(e.comment), group: true, off: false }
                    };
                    if one.name.to_lowercase().starts_with(&begins) && out.len() <= most {
                        out.push(one);
                    }
                }
            }
            // SAFETY: the buffer came from the call above and is not used after this.
            unsafe { NetApiBufferFree(buffer) };
        }
        if said != ERROR_MORE_DATA {
            return if said == 0 { Ok(()) } else { Err(std::io::Error::from_raw_os_error(said as i32).to_string()) };
        }
    }
    Ok(())
}

/// The users and groups whose names begin with `prefix` (all, for an empty one), by name, at most `most` of them, and
/// whether there are more. Without a `server`: of this computer, with its local groups. Of a server (a domain
/// controller, as `domain_controller` names it): its users and global groups; the calls go over the network and have
/// no time limit of their own, so whoever calls this sets one.
pub fn list_accounts(server: Option<&str>, prefix: &str, most: usize) -> Result<(Vec<Listed>, bool), String> {
    let name = server.map(wide);
    let at = name.as_ref().map_or(null(), |n| n.as_ptr());
    let mut found = vec![];
    displayed(at, 1, prefix, most, &mut found)?;
    let mut groups = vec![];
    if server.is_some() {
        displayed(at, 3, prefix, most, &mut groups)?;
    } else {
        local_groups(prefix, most, &mut groups)?;
    }
    found.append(&mut groups);
    found.retain(|a| !a.name.is_empty());
    found.sort_by_key(|a| a.name.to_lowercase());
    let more = found.len() > most;
    found.truncate(most);
    Ok((found, more))
}

/// The domain this computer is joined to, by its short name; none for a computer of a workgroup.
pub fn joined_domain() -> Option<String> {
    let mut name: *mut u16 = null_mut();
    let mut status = 0u32;
    // SAFETY: Windows allocates the name, which is read and freed here.
    unsafe {
        if NetGetJoinInformation(null(), &mut name, &mut status) != 0 || name.is_null() {
            return None;
        }
        let domain = text_at(name);
        NetApiBufferFree(name as *mut c_void);
        (status == NET_SETUP_DOMAIN_NAME && !domain.is_empty()).then_some(domain)
    }
}

/// A domain controller of a domain, by the name Windows finds it under, without the backslashes in front.
pub fn domain_controller(domain: &str) -> Result<String, String> {
    let wanted = wide(domain);
    let mut info: *mut DcInfo = null_mut();
    // SAFETY: the domain's name ends with a zero; Windows allocates the answer, which is read and freed here.
    unsafe {
        let said = DsGetDcNameW(null(), wanted.as_ptr(), null(), null(), 0, &mut info);
        // Read only through a reference that exists: an answer of success without one is an error too.
        let Some(found) = (if said == 0 { info.as_ref() } else { None }) else {
            return Err(std::io::Error::from_raw_os_error(said as i32).to_string());
        };
        let name = text_at(found.name);
        NetApiBufferFree(info as *mut c_void);
        let name = name.trim_start_matches('\\').to_string();
        if name.is_empty() { Err("Windows named no domain controller".to_string()) } else { Ok(name) }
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

/// The server's side of the same, with the account of this process, for tests.
#[cfg(test)]
pub struct AcceptSide {
    credentials: SecHandle,
    context: Option<SecHandle>,
    binding: Option<Vec<u8>>,
}

#[cfg(test)]
#[link(name = "secur32")]
extern "system" {
    fn AcceptSecurityContext(credentials: *const SecHandle, context: *const SecHandle, input: *const SecBuffers, asked: u32, representation: u32, new_context: *mut SecHandle, output: *mut SecBuffers, got: *mut u32, expiry: *mut i64) -> i32;
}

#[cfg(test)]
impl AcceptSide {
    pub fn new(certificate: Option<&[u8]>) -> AcceptSide {
        const SECPKG_CRED_INBOUND: u32 = 1;
        let (mut credentials, mut expiry) = (SecHandle::default(), 0i64);
        // SAFETY: as in `Handshake::with`.
        let code = unsafe { AcquireCredentialsHandleW(null(), wide("Negotiate").as_ptr(), SECPKG_CRED_INBOUND, null(), null(), null(), null(), &mut credentials, &mut expiry) };
        assert_eq!(code, 0);
        AcceptSide { credentials, context: None, binding: certificate.map(channel_binding) }
    }

    /// (whether the client is who it says, what is answered), or why it is not taken.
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
        token.truncate(out.len as usize);
        Ok((code == 0, token))
    }
}

#[cfg(test)]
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

// ---------- who may read a file or folder

/// The text Windows left at an address; empty where it left none.
///
/// # Safety
/// `at` is null or points at a text that ends with a zero.
unsafe fn text_at(at: *const u16) -> String {
    if at.is_null() {
        return String::new();
    }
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
    const TOKEN_USER: u32 = 1;
    // SAFETY: the token is closed again; the buffer is 8-aligned and as long as it says, and
    // Windows puts a pointer to the SID (inside the buffer) at its start.
    unsafe {
        let mut token: *mut c_void = null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return None;
        }
        let mut buffer = [0u64; 32];
        let mut needed = 0u32;
        let ok = GetTokenInformation(token, TOKEN_USER, buffer.as_mut_ptr() as *mut c_void, std::mem::size_of_val(&buffer) as u32, &mut needed) != 0;
        CloseHandle(token);
        if !ok {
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

#[repr(C)]
struct BitmapHeader {
    size: u32,
    width: i32,
    height: i32,
    planes: u16,
    bits: u16,
    compression: u32,
    image_size: u32,
    across: i32,
    down: i32,
    used: u32,
    important: u32,
}

#[repr(C)]
struct LogBrush {
    style: u32,
    color: u32,
    hatch: usize,
}

#[repr(C)]
struct GdiPoint {
    x: i32,
    y: i32,
}

#[repr(C)]
struct GdiSize {
    x: i32,
    y: i32,
}

#[link(name = "gdi32")]
extern "system" {
    fn CreateCompatibleDC(dc: *mut c_void) -> *mut c_void;
    fn DeleteDC(dc: *mut c_void) -> i32;
    fn CreateDIBSection(dc: *mut c_void, header: *const BitmapHeader, usage: u32, bits: *mut *mut c_void, section: *mut c_void, offset: u32) -> *mut c_void;
    fn SelectObject(dc: *mut c_void, object: *mut c_void) -> *mut c_void;
    fn DeleteObject(object: *mut c_void) -> i32;
    fn GetStockObject(which: i32) -> *mut c_void;
    fn CreateSolidBrush(color: u32) -> *mut c_void;
    fn ExtCreatePen(style: u32, width: u32, brush: *const LogBrush, count: u32, pattern: *const u32) -> *mut c_void;
    fn CreateRectRgn(left: i32, top: i32, right: i32, bottom: i32) -> *mut c_void;
    fn SelectClipRgn(dc: *mut c_void, region: *mut c_void) -> i32;
    fn SetPolyFillMode(dc: *mut c_void, mode: i32) -> i32;
    fn SetMiterLimit(dc: *mut c_void, limit: f32, before: *mut f32) -> i32;
    fn PolyPolygon(dc: *mut c_void, points: *const GdiPoint, counts: *const i32, polygons: i32) -> i32;
    fn PolyPolyline(dc: *mut c_void, points: *const GdiPoint, counts: *const u32, lines: u32) -> i32;
    fn CreateFontW(height: i32, width: i32, escapement: i32, orientation: i32, weight: i32, italic: u32, underline: u32, strike: u32, charset: u32, out_precision: u32, clip_precision: u32, quality: u32, pitch: u32, face: *const u16) -> *mut c_void;
    fn SetTextCharacterExtra(dc: *mut c_void, extra: i32) -> i32;
    fn GetTextExtentPoint32W(dc: *mut c_void, text: *const u16, len: i32, size: *mut GdiSize) -> i32;
    fn SetBkMode(dc: *mut c_void, mode: i32) -> i32;
    fn TextOutW(dc: *mut c_void, x: i32, y: i32, text: *const u16, len: i32) -> i32;
    fn BeginPath(dc: *mut c_void) -> i32;
    fn EndPath(dc: *mut c_void) -> i32;
    fn StrokePath(dc: *mut c_void) -> i32;
    fn FillPath(dc: *mut c_void) -> i32;
    fn GdiFlush() -> i32;
}

/// The side of the largest canvas: a block of map tiles drawn three times as large.
const CANVAS_AT_MOST: u32 = 4096;

/// A brush, pen, font or region of our own, deleted when it goes.
struct Gdi(*mut c_void);

impl Drop for Gdi {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: Made by us, and no longer selected: who selects it holds a `Chosen`, which goes first.
            unsafe { DeleteObject(self.0) };
        }
    }
}

/// An object selected into a device context for as long as this lives.
struct Chosen {
    dc: *mut c_void,
    before: *mut c_void,
}

impl Chosen {
    fn new(dc: *mut c_void, object: *mut c_void) -> Chosen {
        // SAFETY: Both are live handles: the context of a canvas and an object its caller holds.
        Chosen { dc, before: unsafe { SelectObject(dc, object) } }
    }
}

impl Drop for Chosen {
    fn drop(&mut self) {
        // SAFETY: Puts back what was selected before, in the same context.
        unsafe { SelectObject(self.dc, self.before) };
    }
}

/// How a name is written: the height of its em in pixels, the weight, and the room added between letters.
#[derive(Clone, Copy, PartialEq)]
pub struct Font {
    pub height: i32,
    pub weight: i32,
    pub spacing: i32,
}

/// The colours of a name (0xRRGGBB) and the width of the ring around its letters, 0 for none.
#[derive(Clone, Copy)]
pub struct Ink {
    pub color: u32,
    pub halo: u32,
    pub halo_width: u32,
}

/// A picture in memory that GDI draws into; no window and no screen, so a service may use it. The raw
/// pointers keep it on the thread that made it.
pub struct Canvas {
    dc: *mut c_void,
    bitmap: *mut c_void,
    before: *mut c_void,
    bits: *mut u8,
    side: u32,
    /// The font last used and its angle: a name is measured word by word with the same one.
    font: Option<(Font, i32, Gdi)>,
}

/// 0xRRGGBB as GDI wants it (0x00BBGGRR).
fn colorref(rgb: u32) -> u32 {
    ((rgb & 0xff) << 16) | (rgb & 0xff00) | ((rgb >> 16) & 0xff)
}

/// The points of all parts in a row and the length of each, without parts GDI cannot draw (under 2 points).
fn flattened(parts: &[Vec<(i32, i32)>]) -> (Vec<GdiPoint>, Vec<u32>) {
    let mut points = Vec::new();
    let mut counts = Vec::new();
    for part in parts {
        let Ok(len) = i32::try_from(part.len()) else { continue };
        if len >= 2 {
            counts.push(len.unsigned_abs());
            points.extend(part.iter().map(|&(x, y)| GdiPoint { x, y }));
        }
    }
    (points, counts)
}

impl Canvas {
    /// A square picture of `side` pixels, 4 bytes each (blue, green, red, unused), rows from the top.
    pub fn new(side: u32) -> std::io::Result<Canvas> {
        if side == 0 || side > CANVAS_AT_MOST {
            return Err(std::io::Error::other("no picture of this size"));
        }
        // SAFETY: A context in memory, as the screen's would be.
        let dc = unsafe { CreateCompatibleDC(null_mut()) };
        if dc.is_null() {
            return Err(std::io::Error::last_os_error());
        }
        // From here `drop` frees what has been made, also when a later step fails.
        let mut canvas = Canvas { dc, bitmap: null_mut(), before: null_mut(), bits: null_mut(), side, font: None };
        // A negative height: the first row is the top one. `side` is at most `CANVAS_AT_MOST`.
        let header = BitmapHeader { size: std::mem::size_of::<BitmapHeader>() as u32, width: side as i32, height: -(side as i32), planes: 1, bits: 32, compression: 0, image_size: 0, across: 0, down: 0, used: 0, important: 0 };
        let mut bits: *mut c_void = null_mut();
        // SAFETY: The header lives through the call; 32 bits without compression needs no colour table.
        let bitmap = unsafe { CreateDIBSection(dc, &header, 0, &mut bits, null_mut(), 0) };
        if bitmap.is_null() || bits.is_null() {
            return Err(std::io::Error::last_os_error());
        }
        canvas.bitmap = bitmap;
        canvas.bits = bits.cast();
        // SAFETY: The bitmap was made just now and is selected nowhere else.
        canvas.before = unsafe { SelectObject(dc, bitmap) };
        // SAFETY: Settings of our own context: transparent text background (1), miter joins cut at 2 as the map styles expect.
        unsafe {
            SetBkMode(dc, 1);
            SetMiterLimit(dc, 2.0, null_mut());
        }
        Ok(canvas)
    }

    fn bytes(&self) -> usize {
        self.side as usize * self.side as usize * 4
    }

    /// Every pixel in one colour.
    pub fn fill(&mut self, rgb: u32) {
        // SAFETY: GDI has finished drawing before the memory is touched; the section has exactly `bytes()` bytes.
        let pixels = unsafe {
            GdiFlush();
            std::slice::from_raw_parts_mut(self.bits, self.bytes())
        };
        let [_, r, g, b] = rgb.to_be_bytes();
        pixels.as_chunks_mut::<4>().0.fill([b, g, r, 0]);
    }

    /// What is drawn from now on stays inside this rectangle (left, top, right, bottom).
    pub fn clip(&mut self, (left, top, right, bottom): (i32, i32, i32, i32)) {
        // SAFETY: The context keeps a copy of the region, so ours is deleted right after.
        let region = Gdi(unsafe { CreateRectRgn(left, top, right, bottom) });
        if !region.0.is_null() {
            // SAFETY: A live region into our own context.
            unsafe { SelectClipRgn(self.dc, region.0) };
        }
    }

    /// No clipping any more.
    pub fn unclip(&mut self) {
        // SAFETY: A null region takes the clipping away.
        unsafe { SelectClipRgn(self.dc, null_mut()) };
    }

    /// Fills the rings together, a ring inside another being a hole.
    pub fn polygons(&mut self, rings: &[Vec<(i32, i32)>], rgb: u32) {
        let (points, counts) = flattened(rings);
        let Ok(many) = i32::try_from(counts.len()) else { return };
        // `flattened` took no part longer than i32 holds.
        let counts: Vec<i32> = counts.iter().map(|&c| c as i32).collect();
        // SAFETY: A brush of one colour; null when GDI has none left.
        let brush = Gdi(unsafe { CreateSolidBrush(colorref(rgb)) });
        if many == 0 || brush.0.is_null() {
            return;
        }
        // SAFETY: The null pen (8) is a stock object: no outline, and it is never deleted.
        let _pen = Chosen::new(self.dc, unsafe { GetStockObject(8) });
        let _brush = Chosen::new(self.dc, brush.0);
        // SAFETY: The counts add up to the number of points, and both slices live through the call. 1 is ALTERNATE.
        unsafe {
            SetPolyFillMode(self.dc, 1);
            PolyPolygon(self.dc, points.as_ptr(), counts.as_ptr(), many);
        }
    }

    /// A geometric pen: solid, `width` pixels, with flat or round ends and mitred or round corners.
    fn pen(width: u32, rgb: u32, round_caps: bool, round_joins: bool) -> Gdi {
        let brush = LogBrush { style: 0, color: colorref(rgb), hatch: 0 };
        let style = 0x0001_0000 | if round_caps { 0 } else { 0x200 } | if round_joins { 0 } else { 0x2000 };
        // SAFETY: The brush description lives through the call; a solid pen takes no pattern.
        Gdi(unsafe { ExtCreatePen(style, width.max(1), &brush, 0, null()) })
    }

    /// Draws several lines with one pen.
    pub fn lines(&mut self, lines: &[Vec<(i32, i32)>], width: u32, rgb: u32, round_caps: bool, round_joins: bool) {
        let (points, counts) = flattened(lines);
        let Ok(many) = u32::try_from(counts.len()) else { return };
        let pen = Canvas::pen(width, rgb, round_caps, round_joins);
        if many == 0 || pen.0.is_null() {
            return;
        }
        let _pen = Chosen::new(self.dc, pen.0);
        // SAFETY: The counts add up to the number of points, and both slices live through the call.
        unsafe { PolyPolyline(self.dc, points.as_ptr(), counts.as_ptr(), many) };
    }

    /// The font in "Segoe UI", turned by `angle` (tenths of a degree, against the clock).
    fn font(&mut self, font: Font, angle: i32) -> *mut c_void {
        if let Some((had, turned, made)) = &self.font {
            if *had == font && *turned == angle {
                return made.0;
            }
        }
        let face = wide("Segoe UI");
        // SAFETY: A negative height asks for the em, not the line. 1 is DEFAULT_CHARSET, 7 OUT_TT_ONLY_PRECIS: only
        // an outline font can be turned and drawn as a path. The face name ends in a zero.
        let made = Gdi(unsafe { CreateFontW(-font.height, 0, angle, angle, font.weight, 0, 0, 0, 1, 7, 0, 0, 0, face.as_ptr()) });
        let handle = made.0;
        self.font = Some((font, angle, made));
        handle
    }

    /// Width and height of a line of text in this font, not turned; nothing when it cannot be measured.
    pub fn text_size(&mut self, text: &str, font: &Font) -> (i32, i32) {
        let units: Vec<u16> = text.encode_utf16().collect();
        let handle = self.font(*font, 0);
        let Ok(len) = i32::try_from(units.len()) else { return (0, 0) };
        if handle.is_null() {
            return (0, 0);
        }
        let _font = Chosen::new(self.dc, handle);
        let mut size = GdiSize { x: 0, y: 0 };
        // SAFETY: The length is the slice's own; `size` is ours.
        let ok = unsafe {
            SetTextCharacterExtra(self.dc, font.spacing);
            GetTextExtentPoint32W(self.dc, units.as_ptr(), len, &mut size)
        };
        if ok == 0 {
            (0, 0)
        } else {
            (size.x, size.y)
        }
    }

    /// Writes a line of text whose upper left corner (before turning) is at `x`, `y`, turned around that
    /// point, the ring first and the letters over it.
    pub fn text(&mut self, (x, y): (i32, i32), angle: i32, text: &str, font: &Font, ink: Ink) {
        let units: Vec<u16> = text.encode_utf16().collect();
        let handle = self.font(*font, angle);
        let Ok(len) = i32::try_from(units.len()) else { return };
        if handle.is_null() || len == 0 {
            return;
        }
        let dc = self.dc;
        let _font = Chosen::new(dc, handle);
        // SAFETY: The outline of the letters as a path: the length is the slice's own. A failed path draws nothing.
        let outline = || unsafe {
            SetTextCharacterExtra(dc, font.spacing);
            BeginPath(dc);
            TextOutW(dc, x, y, units.as_ptr(), len);
            EndPath(dc);
        };
        if ink.halo_width > 0 {
            let pen = Canvas::pen(ink.halo_width, ink.halo, true, true);
            if !pen.0.is_null() {
                let _pen = Chosen::new(dc, pen.0);
                outline();
                // SAFETY: Strokes and forgets the path just made.
                unsafe { StrokePath(dc) };
            }
        }
        // SAFETY: A brush of one colour for the letters.
        let brush = Gdi(unsafe { CreateSolidBrush(colorref(ink.color)) });
        if brush.0.is_null() {
            return;
        }
        let _brush = Chosen::new(dc, brush.0);
        outline();
        // SAFETY: 2 is WINDING, as outline fonts mean their contours; fills and forgets the path.
        unsafe {
            SetPolyFillMode(dc, 2);
            FillPath(dc);
        }
    }

    /// The picture as drawn so far.
    pub fn pixels(&mut self) -> &[u8] {
        // SAFETY: GDI has finished drawing before the memory is read; the section has exactly `bytes()` bytes and
        // lives as long as the canvas, which is borrowed.
        unsafe {
            GdiFlush();
            std::slice::from_raw_parts(self.bits, self.bytes())
        }
    }
}

impl Drop for Canvas {
    fn drop(&mut self) {
        // SAFETY: The font is not selected (each call puts back what was there); the bitmap is taken out of the
        // context before both are deleted.
        unsafe {
            if !self.bitmap.is_null() {
                SelectObject(self.dc, self.before);
                DeleteObject(self.bitmap);
            }
            DeleteDC(self.dc);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_certificate_windows_does_not_know_is_not_trusted_and_what_is_no_certificate_is_said_so() {
        let key = rcgen::KeyPair::generate().unwrap();
        let own = rcgen::CertificateParams::new(vec!["plc.example".to_string()]).unwrap().self_signed(&key).unwrap();
        let why = certificate_trusted(own.der(), "plc.example").unwrap_err();
        assert!(why.starts_with("Windows does not trust the certificate of the server"), "{why}");
        assert_eq!(certificate_trusted(b"not a certificate", "plc.example").unwrap_err(), "What the server sent is not a certificate.");
        assert_eq!(certificate_trusted(&[], "plc.example").unwrap_err(), "What the server sent is not a certificate.");
    }

    #[test]
    fn the_accounts_of_this_computer_are_listed_by_name_and_a_search_gives_those_that_begin_with_it() {
        let (all, more) = list_accounts(None, "", 300).unwrap();
        assert!(!all.is_empty() && !more, "a computer has users and groups, and not hundreds");
        assert!(all.iter().any(|a| a.group) && all.iter().any(|a| !a.group));
        assert!(all.windows(2).all(|w| w[0].name.to_lowercase() <= w[1].name.to_lowercase()));
        // Every name is one Windows finds: what the dialog asks next.
        for a in all.iter().take(5) {
            assert!(resolve_account(&a.name).is_ok(), "{}", a.name);
        }
        let user = all.iter().find(|a| !a.group).unwrap();
        let begins: String = user.name.chars().take(2).collect::<String>().to_uppercase();
        let (found, _) = list_accounts(None, &begins, 300).unwrap();
        assert!(found.iter().any(|a| a.name == user.name) && found.iter().all(|a| a.name.to_uppercase().starts_with(&begins)), "{begins}");
        assert!(found.len() < all.len());
        // More than may be listed: cut, and said so.
        let (some, more) = list_accounts(None, "", 2).unwrap();
        assert!(some.len() == 2 && more);
        assert!(list_accounts(None, "\u{1}no such account", 300).unwrap().0.is_empty());
    }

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
        assert_eq!(run(Handshake::of_this_process("localhost", Some(&[1; 32])).unwrap(), AcceptSide::new(Some(&[1; 32]))), Ok(()));
        let nobody = format!(".\\oxc-{}", &uuid::Uuid::new_v4().simple().to_string()[..12]);
        assert!(run(Handshake::new(&nobody, "not a password of anybody", "localhost", None).unwrap(), AcceptSide::new(None)).is_err());
    }

    #[test]
    fn the_drive_of_windows_is_not_a_network_drive() {
        assert!(!drive_is_remote(std::env::var("SystemDrive").ok().and_then(|d| d.chars().next()).unwrap_or('C')));
    }
}

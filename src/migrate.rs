//! The data of an installation under the earlier name of the product ("Milestone Commander").
//! Its folder `%ProgramData%\MilestoneCommander` is copied into the folder of this one, at a
//! start that finds nothing of its own yet: the database (with the settings, so the stored
//! connection, the bounds of the log, user groups, work schedules, views and Activity), the
//! certificate and the reports. The old folder is read only and left as it is: nothing is moved
//! or deleted there, so an earlier build can still be started. A data folder that was chosen
//! (`--data`) and holds `commander.db` is taken over where it is: the database is copied to its
//! new name beside the old one.
//!
//! The stored password of the service account comes along as it was sealed. Whether this
//! account can unseal it is the store's to say when it reads it (`Store::connection`): one sealed
//! for the whole computer is sealed anew, one sealed for another account leads to the first setup.

use std::path::{Path, PathBuf};

/// The folder of the earlier name, under `%ProgramData%`, and its Windows service.
pub const OLD_FOLDER: &str = "MilestoneCommander";
pub const OLD_SERVICE: &str = "MilestoneCommander";
const OLD_DB: &str = "commander.db";
const NEW_DB: &str = "openxclient.db";
/// The setting that says the take-over is done with: written into the copy before it gets its
/// name, and by `--reset-connection`, so that what was taken (or given up on purpose) is not
/// taken again.
pub const DONE: &str = "takenOver";
/// What is taken from `tls\`: the pair in use, the pair before it and the mark of a self-signed
/// one. Never a PFX with its password (the start would install it as the certificate of the
/// page), and nothing that was put aside.
const FROM_TLS: [&str; 5] = ["cert.pem", "key.pem", "cert.pem.bak", "key.pem.bak", "selfsigned.txt"];

/// How a take-over ended, each with its line for the log.
#[derive(Debug, PartialEq)]
pub enum Taken {
    /// Done: INFO.
    Done(String),
    /// Not begun, and why: WARN. The next start looks again.
    Not(String),
    /// Begun and given up, or held back by something that has to be put right: ERROR. What was
    /// copied is removed again, and the next start tries again.
    Failed(String),
}

/// What Windows is asked about a file or folder before it is read. A folder under
/// `%ProgramData%` can be made by anybody, and a database, a write-ahead log or a certificate
/// of somebody else would bring a management server, work schedules and a key of their choosing.
pub struct Checks<'a> {
    /// Whether it belongs to SYSTEM, the Administrators, this account or the account of the earlier service.
    pub owner: &'a dyn Fn(&Path) -> Result<bool, String>,
    /// Who else may write to it or put something into it.
    pub writers: &'a dyn Fn(&Path) -> Result<Vec<String>, String>,
    /// Whether the service of the earlier name runs; None when the service manager does not say.
    pub earlier_service_runs: &'a dyn Fn() -> Option<bool>,
}

impl Checks<'static> {
    pub fn of_windows() -> Checks<'static> {
        Checks {
            owner: &|path| crate::win::owned_by_system_administrators_or_me(path, &[crate::win::EARLIER_SERVICE]),
            writers: &|path| crate::win::writable_by_others(path, &[crate::win::EARLIER_SERVICE]),
            earlier_service_runs: &|| crate::win::service_runs(OLD_SERVICE),
        }
    }
}

/// Why something stops a take-over: `Refused` before anything of it is used (WARN), `Broke`
/// for a copy that did not get through (ERROR).
enum Stop {
    Refused(String),
    Broke(String),
}

/// A link to somewhere else (a junction, a symbolic link): what it shows was not put here.
fn is_link(path: &Path) -> bool {
    use std::os::windows::fs::MetadataExt;
    const REPARSE_POINT: u32 = 0x400;
    std::fs::symlink_metadata(path).is_ok_and(|m| m.file_attributes() & REPARSE_POINT != 0)
}

impl Checks<'_> {
    /// Whether a file or folder may be read from: not a link, put there by somebody trusted, and
    /// nobody else may change it.
    fn trusted(&self, path: &Path) -> Result<(), Stop> {
        if is_link(path) {
            return Err(Stop::Refused(format!("{} is a link to somewhere else, so it is not read", path.display())));
        }
        match (self.owner)(path) {
            Ok(true) => {}
            Ok(false) => return Err(Stop::Refused(format!("{} does not belong to SYSTEM, to the Administrators or to the account of the service, so it is not read", path.display()))),
            Err(e) => return Err(Stop::Refused(e)),
        }
        match (self.writers)(path) {
            Ok(others) if others.is_empty() => Ok(()),
            Ok(others) => Err(Stop::Refused(format!("{} can be changed by {}, so it is not read", path.display(), others.join(", ")))),
            Err(e) => Err(Stop::Refused(e)),
        }
    }
}

fn beside(path: &Path, end: &str) -> PathBuf {
    PathBuf::from(format!("{}{end}", path.display()))
}

/// Whether the database of this name says that there is nothing to take over any more: a
/// take-over that was done, a stored connection, or data of its own. A database that only came
/// to be because the service started (after a take-over that failed) says none of it.
fn settled(db: &Path) -> bool {
    if std::fs::symlink_metadata(db).is_err() {
        return false;
    }
    // What cannot be asked is left alone.
    let Ok(open) = rusqlite::Connection::open(db) else { return true };
    [format!("SELECT count(*) FROM settings WHERE key IN ('connection', '{DONE}')"), "SELECT count(*) FROM groups".into(), "SELECT count(*) FROM work_schedules".into(), "SELECT count(*) FROM views".into()].iter().any(|sql| open.query_row(sql, [], |r| r.get::<_, i64>(0)).map(|n| n > 0).unwrap_or(true))
}

/// Copies the data of the earlier name from `old` into `new` (the same folder: only the database
/// gets its new name). None when there is nothing to do: no old database, or this installation
/// has its own already (`settled`).
pub fn take_over(old: &Path, new: &Path, checks: &Checks) -> Option<Taken> {
    let (from, to) = (old.join(OLD_DB), new.join(NEW_DB));
    let not = |why: String| format!("the data of the installation under the earlier name was not taken over {} {}", crate::log::kv("from", &old.to_string_lossy()), crate::log::kv("said", &why));
    match std::fs::symlink_metadata(&from) {
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return None,
        // A folder of the earlier name that this account may not look into.
        Err(e) => return (!settled(&to)).then(|| Taken::Not(not(format!("{} cannot be read: {e}", from.display())))),
    }
    if settled(&to) {
        return None;
    }
    let in_place = old == new;
    // The folder that was chosen is the one the service writes into anyway; one it only reads from is looked at.
    let looked_at: Vec<&Path> = if in_place { vec![from.as_path()] } else { vec![old, from.as_path()] };
    for path in looked_at {
        if let Err(Stop::Refused(why) | Stop::Broke(why)) = checks.trusted(path) {
            return Some(Taken::Not(not(why)));
        }
    }
    if let Err(e) = std::fs::File::open(&from) {
        return Some(Taken::Not(not(format!("{} cannot be read: {e}", from.display()))));
    }
    // Both would lock and unlock users for the work schedules, each by its own list of locks.
    if (checks.earlier_service_runs)() == Some(true) {
        return Some(Taken::Failed(not(format!("the Windows service {OLD_SERVICE} of the earlier name is running, and two services would apply the work schedules. Stop it and remove it, then start this service again"))));
    }
    let mut made = Made::default();
    Some(match copy(old, new, in_place, checks, &mut made) {
        Ok((files, reports)) if in_place => Taken::Done(format!("the database of the earlier name in this data folder was taken over: copied to {NEW_DB}, {OLD_DB} is left as it is {} certificate_files={files} reports={reports}", crate::log::kv("folder", &new.to_string_lossy()))),
        Ok((files, reports)) => Taken::Done(format!("the data of the installation under the earlier name was taken over: copied, the old folder is left as it is {} {} database=true certificate_files={files} reports={reports}", crate::log::kv("from", &old.to_string_lossy()), crate::log::kv("to", &new.to_string_lossy()))),
        Err(stop) => {
            made.undo(new);
            match stop {
                Stop::Refused(why) => Taken::Not(not(why)),
                Stop::Broke(why) => Taken::Failed(not(format!("{why}. What was copied was removed again; the next start tries again"))),
            }
        }
    })
}

/// What a take-over wrote, to take it away again when it does not get to its end.
#[derive(Default)]
struct Made {
    files: Vec<PathBuf>,
    folders: Vec<PathBuf>,
}

impl Made {
    fn undo(&self, new: &Path) {
        for end in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(beside(&new.join(format!("{NEW_DB}.taking")), end));
        }
        self.files.iter().for_each(|file| drop(std::fs::remove_file(file)));
        // The innermost first; one that holds something of this installation stays.
        self.folders.iter().rev().for_each(|folder| drop(std::fs::remove_dir(folder)));
    }

    fn folder(&mut self, path: &Path) -> Result<(), Stop> {
        let mut missing = vec![];
        let mut at = Some(path);
        while let Some(dir) = at.filter(|dir| !dir.exists()) {
            missing.push(dir.to_path_buf());
            at = dir.parent();
        }
        std::fs::create_dir_all(path).map_err(|e| Stop::Broke(format!("Cannot create {}: {e}", path.display())))?;
        self.folders.extend(missing.into_iter().rev());
        Ok(())
    }

    /// Copies a file to where there is none yet: a file that is there stays, it is this installation's own.
    fn file(&mut self, from: &Path, to: &Path) -> Result<bool, Stop> {
        if to.exists() {
            return Ok(false);
        }
        self.files.push(to.to_path_buf());
        std::fs::copy(from, to).map(|_| true).map_err(|e| Stop::Broke(format!("Cannot copy {}: {e}", from.display())))
    }
}

/// The database first, under a name of its own until it was read and found whole; then the
/// certificate and the reports; the name of the database last. It is what says "done": a
/// take-over that stopped before leaves nothing behind and is begun anew at the next start.
fn copy(old: &Path, new: &Path, in_place: bool, checks: &Checks, made: &mut Made) -> Result<(usize, usize), Stop> {
    let wrong = |what: &str, path: &Path, e: std::io::Error| Stop::Broke(format!("Cannot {what} {}: {e}", path.display()));
    made.folder(new)?;
    let taking = new.join(format!("{NEW_DB}.taking"));
    for end in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(beside(&taking, end));
    }
    // With its write-ahead log: a copy taken while the old program wrote may not be whole, and
    // what was written last is in the log alone. The log is read like the database, so it must
    // be as much to be trusted.
    let (from, from_wal) = (old.join(OLD_DB), beside(&old.join(OLD_DB), "-wal"));
    std::fs::copy(&from, &taking).map_err(|e| wrong("copy", &from, e))?;
    if std::fs::symlink_metadata(&from_wal).is_ok() {
        checks.trusted(&from_wal)?;
        std::fs::copy(&from_wal, beside(&taking, "-wal")).map_err(|e| wrong("copy", &from_wal, e))?;
    }
    whole(&taking).map_err(Stop::Broke)?;

    let (mut files, mut reports) = (0, 0);
    if !in_place {
        let (tls, to_tls) = (old.join("tls"), new.join("tls"));
        if tls.is_dir() && !is_link(&tls) {
            checks.trusted(&tls)?;
            for name in FROM_TLS {
                let file = tls.join(name);
                if !file.is_file() || is_link(&file) {
                    continue;
                }
                checks.trusted(&file)?;
                made.folder(&to_tls)?;
                let copied = made.file(&file, &to_tls.join(name))?;
                files += usize::from(copied);
                // The private key (and the one before it) is for the service alone, as tls.rs leaves it.
                if copied && name.starts_with("key.pem") {
                    if let Err(e) = crate::win::restrict_to_service(&to_tls.join(name)) {
                        crate::warn!("the key of the certificate could not be restricted to the service {}", crate::log::kv("said", &e));
                    }
                }
            }
        }
        reports = copy_folder(&old.join("reports"), &new.join("reports"), checks, made)?;
    }

    // Nothing of a database that only came to be at a start after a take-over that failed is kept: its log least of all.
    let to = new.join(NEW_DB);
    for end in ["-wal", "-shm"] {
        match std::fs::remove_file(beside(&to, end)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(wrong("remove", &beside(&to, end), e)),
            _ => {}
        }
    }
    std::fs::rename(&taking, &to).map_err(|e| wrong("name", &to, e))?;
    Ok((files, reports))
}

/// Opens the copy, has SQLite look at every page, writes down that the take-over is done and
/// folds the write-ahead log into the file.
fn whole(db: &Path) -> Result<(), String> {
    let said = |e: rusqlite::Error| format!("The copy of the database cannot be read: {e}");
    let open = rusqlite::Connection::open(db).map_err(said)?;
    let check: String = open.query_row("PRAGMA quick_check", [], |r| r.get(0)).map_err(said)?;
    if check != "ok" {
        return Err(format!("The copy of the database is not whole: {check}"));
    }
    open.execute_batch("CREATE TABLE IF NOT EXISTS settings(key TEXT PRIMARY KEY, value TEXT NOT NULL)").map_err(said)?;
    open.execute("INSERT INTO settings(key, value) VALUES(?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value", rusqlite::params![DONE, chrono::Utc::now().to_rfc3339()]).map_err(said)?;
    open.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(())).map_err(said)?;
    open.execute_batch("PRAGMA journal_mode=DELETE").map_err(said)?;
    open.close().map_err(|(_, e)| said(e))
}

/// Copies the files of a folder and of the folders in it; answers how many. Files that exist
/// stay. Links are passed by; a file or folder of somebody else stops the take-over.
fn copy_folder(from: &Path, to: &Path, checks: &Checks, made: &mut Made) -> Result<usize, Stop> {
    if !from.is_dir() || is_link(from) {
        return Ok(0);
    }
    checks.trusted(from)?;
    made.folder(to)?;
    let mut count = 0;
    for entry in std::fs::read_dir(from).map_err(|e| Stop::Broke(format!("Cannot read {}: {e}", from.display())))?.flatten() {
        let (path, target) = (entry.path(), to.join(entry.file_name()));
        if is_link(&path) {
            continue;
        }
        if path.is_dir() {
            count += copy_folder(&path, &target, checks, made)?;
        } else if !target.exists() {
            checks.trusted(&path)?;
            count += usize::from(made.file(&path, &target)?);
        }
    }
    Ok(count)
}

/// After a take-over: the line for a stored service account that came along and that this
/// account cannot unseal. The service asks for the first setup then, with the data of the
/// earlier installation in place, and takes it from whoever sits at this computer.
pub fn first_setup_is_open(store: &crate::store::Store) -> Option<String> {
    (store.setting("connection").is_some() && store.connection().is_none()).then(|| "the data of the installation under the earlier name was taken over, but its stored service account cannot be read by the account this service runs as: the first setup is asked for again, and whoever sits at this computer can do it, with the user groups, work schedules, views and Activity of the earlier installation in place. Do the first setup now, at https://localhost".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::UserGroup;
    use crate::store::Store;

    fn folders(name: &str) -> (std::path::PathBuf, std::path::PathBuf) {
        let base = std::env::temp_dir().join(format!("oxc-migrate-{name}-{}", uuid::Uuid::new_v4().simple()));
        (base.join("MilestoneCommander"), base.join("OpenXClient"))
    }

    /// An installation of the earlier name as it lies on the disk after a stop that was not clean:
    /// part of what was written is still in the write-ahead log.
    fn earlier(old: &Path) {
        std::fs::create_dir_all(old.join("tls")).unwrap();
        std::fs::create_dir_all(old.join("reports").join("20261201-060000")).unwrap();
        std::fs::create_dir_all(old.join("exports")).unwrap();
        for (file, text) in [("tls\\cert.pem", "CERT"), ("tls\\key.pem", "KEY"), ("tls\\key.pem.bak", "OLDKEY"), ("tls\\cert.pem.new", "HALF"), ("tls\\selfsigned.txt", "2028-01-01"), ("tls\\cert.pem.unused", "ASIDE"), ("tls\\site.pfx", "PFX"), ("tls\\site.p12", "P12"), ("tls\\pfx-password.txt", "secret"), ("tls\\old.pfx.rejected", "NO"), ("reports\\20261201-060000\\roles-and-users.pdf", "PDF"), ("exports\\x.mkv", "VIDEO"), ("commander.log", "a line")] {
            std::fs::write(old.join(file), text).unwrap();
        }
        let store = Store::open(&old.join(OLD_DB)).unwrap();
        store.set_setting("connection", "{\"serverUrl\":\"https://vms.example\",\"username\":\"service\",\"password\":\"u1:c2VhbGVk\"}");
        store.set_setting("logLimits", "{\"fileMb\":5,\"keepDays\":7,\"totalMb\":50}");
        store.set_setting("shiftLocked", "[\"anna\"]");
        store.audit("boss", "Group saved", "Night", true);
        // Kept open while it is copied: the log is not folded in, as after a process that was ended.
        let wal = std::path::PathBuf::from(format!("{}-wal", old.join(OLD_DB).display()));
        assert!(std::fs::metadata(&wal).map(|m| m.len() > 0).unwrap_or(false), "the settings are in the write-ahead log");
        let copy_of = |from: &Path, to: &Path| std::fs::copy(from, to).unwrap();
        let aside = old.join("aside");
        std::fs::create_dir_all(&aside).unwrap();
        copy_of(&old.join(OLD_DB), &aside.join(OLD_DB));
        copy_of(&wal, &aside.join("commander.db-wal"));
        drop(store);
        // Put back as they were while it ran.
        copy_of(&aside.join(OLD_DB), &old.join(OLD_DB));
        copy_of(&aside.join("commander.db-wal"), &wal);
        std::fs::remove_dir_all(aside).unwrap();
    }

    fn listed(dir: &Path) -> Vec<(String, Vec<u8>)> {
        let mut all = vec![];
        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            if entry.path().is_dir() {
                all.extend(listed(&entry.path()));
            } else if !entry.file_name().to_string_lossy().ends_with("-shm") {
                all.push((entry.path().to_string_lossy().to_string(), std::fs::read(entry.path()).unwrap()));
            }
        }
        all.sort();
        all
    }

    const FINE: Checks<'static> = Checks { owner: &|_| Ok(true), writers: &|_| Ok(vec![]), earlier_service_runs: &|| Some(false) };

    fn done(taken: Option<Taken>) -> String {
        match taken {
            Some(Taken::Done(said)) => said,
            other => panic!("not taken: {other:?}"),
        }
    }

    fn not(taken: Option<Taken>) -> String {
        match taken {
            Some(Taken::Not(said)) => said,
            other => panic!("not refused: {other:?}"),
        }
    }

    fn failed(taken: Option<Taken>) -> String {
        match taken {
            Some(Taken::Failed(said)) => said,
            other => panic!("not failed: {other:?}"),
        }
    }

    /// Nothing but (at most) empty folders.
    fn empty(dir: &Path) -> bool {
        !dir.exists() || listed(dir).is_empty()
    }

    #[test]
    fn the_data_of_the_earlier_name_is_copied_once_and_the_old_folder_is_left_as_it_was() {
        let (old, new) = folders("copy");
        earlier(&old);
        let before = listed(&old);
        let said = done(take_over(&old, &new, &FINE));
        assert!(said.starts_with("the data of the installation under the earlier name was taken over: copied, the old folder is left as it is from=") && said.ends_with("database=true certificate_files=4 reports=1"), "{said}");
        assert_eq!(listed(&old), before, "nothing of the old folder changed");
        // The database under its new name, with what was only in the write-ahead log.
        let store = Store::open(&new.join(NEW_DB)).unwrap();
        assert_eq!(store.setting("connection").as_deref(), Some("{\"serverUrl\":\"https://vms.example\",\"username\":\"service\",\"password\":\"u1:c2VhbGVk\"}"));
        assert_eq!((store.setting("logLimits").as_deref(), store.setting("shiftLocked").as_deref()), (Some("{\"fileMb\":5,\"keepDays\":7,\"totalMb\":50}"), Some("[\"anna\"]")));
        assert_eq!(store.audit_page("Night", 0, 10).1, 1);
        assert!(store.setting(DONE).is_some(), "it says that it was taken over");
        // The login came along as it was sealed, and this account cannot unseal it: said, once.
        assert!(first_setup_is_open(&store).is_some_and(|line| line.contains("whoever sits at this computer")));
        store.forget_connection();
        assert_eq!(first_setup_is_open(&store), None);
        drop(store);
        // The certificate and the reports; not what was half written, the exports or the log,
        // and never a PFX, its password or what was put aside.
        let read = |file: &str| std::fs::read_to_string(new.join(file)).ok();
        assert_eq!((read("tls\\cert.pem").as_deref(), read("tls\\key.pem").as_deref(), read("tls\\key.pem.bak").as_deref(), read("tls\\selfsigned.txt").as_deref(), read("reports\\20261201-060000\\roles-and-users.pdf").as_deref()), (Some("CERT"), Some("KEY"), Some("OLDKEY"), Some("2028-01-01"), Some("PDF")));
        let in_tls: Vec<String> = std::fs::read_dir(new.join("tls")).unwrap().flatten().map(|e| e.file_name().to_string_lossy().to_string()).collect();
        assert_eq!(in_tls.len(), 4, "{in_tls:?}");
        assert!(!new.join("exports").exists() && !new.join("commander.log").exists() && !new.join("commander.db").exists());
        assert!(!new.join("openxclient.db.taking").exists() && !new.join("openxclient.db.taking-wal").exists());
        // Once: with a database of its own nothing is taken again, whatever the old folder holds by then.
        std::fs::write(old.join("tls\\cert.pem"), "LATER").unwrap();
        assert!(take_over(&old, &new, &FINE).is_none());
        assert_eq!(read("tls\\cert.pem").as_deref(), Some("CERT"));
        let _ = std::fs::remove_dir_all(old.parent().unwrap());
    }

    #[test]
    fn nothing_is_taken_without_an_old_database_or_from_a_folder_of_somebody_else() {
        let (old, new) = folders("refused");
        assert!(take_over(&old, &new, &FINE).is_none(), "no old folder");
        std::fs::create_dir_all(&old).unwrap();
        assert!(take_over(&old, &new, &FINE).is_none(), "an old folder without a database");
        earlier(&old);
        // Anybody can make a folder under %ProgramData%: one that is not the system's, an administrator's or the service's own is not read.
        let said = not(take_over(&old, &new, &Checks { owner: &|_| Ok(false), ..FINE }));
        assert!(said.starts_with("the data of the installation under the earlier name was not taken over from=") && said.contains("does not belong to SYSTEM, to the Administrators or to the account of the service, so it is not read"), "{said}");
        assert!(not(take_over(&old, &new, &Checks { owner: &|_| Err("Windows does not say".into()), ..FINE })).contains("Windows does not say"));
        assert!(!new.exists(), "nothing was written");
        // Each thing that is read is looked at by itself: the folder, the database, its write-ahead
        // log (it is replayed into the copy), a file of the certificate, a report and its folder.
        for planted in ["commander.db", "commander.db-wal", "tls", "key.pem", "reports", "20261201-060000", "roles-and-users.pdf"] {
            let said = not(take_over(&old, &new, &Checks { owner: &|path| Ok(path.file_name().is_none_or(|name| name != planted)), ..FINE }));
            assert!(said.contains(planted) && said.contains("does not belong to"), "{planted}: {said}");
            assert!(empty(&new), "{planted}: what was copied before it was looked at is gone again");
        }
        // A folder others may put files into is no place to read from, whoever owns it.
        let said = not(take_over(&old, &new, &Checks { writers: &|path| Ok(if path.ends_with("MilestoneCommander") { vec!["BUILTIN\\Users".into()] } else { vec![] }), ..FINE }));
        assert!(said.contains("can be changed by BUILTIN\\Users, so it is not read"), "{said}");
        assert!(not(take_over(&old, &new, &Checks { writers: &|path| Ok(if path.ends_with("cert.pem") { vec!["Everyone".into()] } else { vec![] }), ..FINE })).contains("cert.pem can be changed by Everyone"));
        assert!(empty(&new));
        let _ = std::fs::remove_dir_all(old.parent().unwrap());
    }

    #[test]
    fn a_link_in_the_old_folder_is_not_followed() {
        let (old, new) = folders("links");
        earlier(&old);
        // Somewhere else on the disk, shown inside the reports and as the folder of the certificate.
        let elsewhere = old.parent().unwrap().join("elsewhere");
        std::fs::create_dir_all(&elsewhere).unwrap();
        std::fs::write(elsewhere.join("secret.txt"), "not a report").unwrap();
        let junction = |at: &Path, to: &Path| std::process::Command::new("cmd").args(["/C", "mklink", "/J"]).arg(at).arg(to).output().is_ok_and(|o| o.status.success());
        if !junction(&old.join("reports").join("linked"), &elsewhere) {
            // Without the right to make one there is nothing to show.
            let _ = std::fs::remove_dir_all(old.parent().unwrap());
            return;
        }
        assert!(is_link(&old.join("reports").join("linked")) && !is_link(&old.join("reports")));
        assert!(done(take_over(&old, &new, &FINE)).ends_with("certificate_files=4 reports=1"));
        assert!(!new.join("reports").join("linked").exists());
        // The old folder itself as a link: nothing of it is read.
        let (linked, fresh) = (old.parent().unwrap().join("LinkedOld"), old.parent().unwrap().join("Fresh"));
        assert!(junction(&linked, &old));
        assert!(not(take_over(&linked, &fresh, &FINE)).contains("is a link to somewhere else, so it is not read"));
        assert!(!fresh.exists());
        let _ = std::fs::remove_dir(&linked);
        let _ = std::fs::remove_dir(old.join("reports").join("linked"));
        let _ = std::fs::remove_dir_all(old.parent().unwrap());
    }

    #[test]
    fn a_take_over_that_fails_leaves_nothing_behind_and_is_tried_again_at_the_next_start() {
        let (old, new) = folders("again");
        earlier(&old);
        // The reports cannot be copied: where their folder would go, this installation has a file.
        std::fs::create_dir_all(new.join("reports")).unwrap();
        std::fs::write(new.join("reports").join("20261201-060000"), "in the way").unwrap();
        let said = failed(take_over(&old, &new, &FINE));
        assert!(said.contains("Cannot create") && said.ends_with("the next start tries again\""), "{said}");
        assert!(!new.join("tls").exists() && !new.join(NEW_DB).exists() && !new.join("openxclient.db.taking").exists(), "the certificate and the database that were copied before are gone again");
        // The start goes on with a database of its own, which asks for the first setup.
        let own = Store::open(&new.join(NEW_DB)).unwrap();
        assert!(own.connection().is_none());
        own.audit("", "Certificate replaced", "written at any start", true);
        drop(own);
        assert!(matches!(take_over(&old, &new, &FINE), Some(Taken::Failed(_))), "tried again, and failing again");
        // What was in the way is gone: the next start takes everything, over the database that only a start made.
        drop(Store::open(&new.join(NEW_DB)).unwrap());
        std::fs::remove_file(new.join("reports").join("20261201-060000")).unwrap();
        assert!(done(take_over(&old, &new, &FINE)).ends_with("certificate_files=4 reports=1"));
        let store = Store::open(&new.join(NEW_DB)).unwrap();
        assert_eq!((store.setting("shiftLocked").as_deref(), store.audit_page("Night", 0, 10).1, store.audit_page("Certificate replaced", 0, 10).1), (Some("[\"anna\"]"), 1, 0));
        drop(store);
        assert!(take_over(&old, &new, &FINE).is_none());
        let _ = std::fs::remove_dir_all(old.parent().unwrap());
    }

    #[test]
    fn an_installation_that_is_set_up_or_has_data_of_its_own_takes_nothing_over() {
        for (name, write) in [("connection", &(|s: &Store| s.set_setting("connection", "{\"serverUrl\":\"https://vms.example\"}")) as &dyn Fn(&Store)), ("reset", &(|s: &Store| s.set_setting(DONE, "given up from the command line")) as &dyn Fn(&Store)), ("group", &(|s: &Store| s.save_group(&mut UserGroup { name: "Night".into(), ..Default::default() })) as &dyn Fn(&Store))] {
            let (old, new) = folders(&format!("own-{name}"));
            earlier(&old);
            let own = Store::open(&new.join(NEW_DB)).unwrap();
            write(&own);
            drop(own);
            assert!(take_over(&old, &new, &FINE).is_none(), "{name}");
            assert!(!new.join("tls").exists(), "{name}");
            let _ = std::fs::remove_dir_all(old.parent().unwrap());
        }
    }

    #[test]
    fn a_database_that_is_not_whole_is_not_taken_and_the_start_goes_on_without_it() {
        let (old, new) = folders("broken");
        std::fs::create_dir_all(old.join("tls")).unwrap();
        std::fs::write(old.join("tls\\cert.pem"), "CERT").unwrap();
        std::fs::write(old.join(OLD_DB), b"this is no database at all, only a file of that name, long enough to be looked at").unwrap();
        let said = failed(take_over(&old, &new, &FINE));
        assert!(said.contains("The copy of the database"), "{said}");
        assert!(empty(&new), "neither a database nor the certificate was left behind");
        // The service starts with a database of its own then, and asks for the first setup.
        assert!(Store::open(&new.join(NEW_DB)).unwrap().connection().is_none());
        let _ = std::fs::remove_dir_all(old.parent().unwrap());
    }

    #[test]
    fn a_chosen_data_folder_with_the_database_of_the_earlier_name_is_taken_over_where_it_is() {
        let (folder, _) = folders("in-place");
        earlier(&folder);
        let before = listed(&folder);
        let said = done(take_over(&folder, &folder, &FINE));
        assert!(said.starts_with("the database of the earlier name in this data folder was taken over: copied to openxclient.db, commander.db is left as it is folder="), "{said}");
        let store = Store::open(&folder.join(NEW_DB)).unwrap();
        assert_eq!((store.setting("shiftLocked").as_deref(), store.audit_page("Night", 0, 10).1), (Some("[\"anna\"]"), 1));
        drop(store);
        // Everything that was there is there as it was; only the database of the new name came to it.
        let after: Vec<_> = listed(&folder).into_iter().filter(|(name, _)| !name.contains(NEW_DB)).collect();
        assert_eq!(after, before);
        assert!(take_over(&folder, &folder, &FINE).is_none());
        // The database of somebody else is not taken there either.
        let (other, _) = folders("in-place-refused");
        earlier(&other);
        assert!(not(take_over(&other, &other, &Checks { owner: &|path| Ok(path.is_dir()), ..FINE })).contains("commander.db does not belong to"));
        assert!(!other.join(NEW_DB).exists());
        for base in [folder, other] {
            let _ = std::fs::remove_dir_all(base.parent().unwrap());
        }
    }

    #[test]
    fn nothing_is_taken_while_the_service_of_the_earlier_name_runs_or_from_a_database_that_cannot_be_read() {
        let (old, new) = folders("running");
        earlier(&old);
        let said = failed(take_over(&old, &new, &Checks { earlier_service_runs: &|| Some(true), ..FINE }));
        assert!(said.contains("the Windows service MilestoneCommander of the earlier name is running, and two services would apply the work schedules"), "{said}");
        assert!(!new.exists());
        // Where the service manager does not say, the take-over goes on.
        assert!(matches!(take_over(&old, &new, &Checks { earlier_service_runs: &|| None, ..FINE }), Some(Taken::Done(_))));
        // A database this account may not read: said, not passed over in silence. Without icacls it cannot be shown.
        let (locked, fresh) = folders("locked");
        earlier(&locked);
        let icacls = |how: &str, whom: &str| std::process::Command::new("icacls").arg(locked.join(OLD_DB)).args([how, whom]).output().is_ok_and(|o| o.status.success());
        if icacls("/deny", "*S-1-1-0:(RD)") {
            let said = not(take_over(&locked, &fresh, &FINE));
            assert!(said.contains("commander.db cannot be read"), "{said}");
            assert!(!fresh.exists());
            icacls("/remove:d", "*S-1-1-0");
        }
        for base in [old, locked] {
            let _ = std::fs::remove_dir_all(base.parent().unwrap());
        }
    }

    #[test]
    fn the_checks_of_windows_take_what_this_run_made_and_refuse_what_others_may_change() {
        let (old, new) = folders("windows");
        earlier(&old);
        let windows = Checks { earlier_service_runs: &|| Some(false), ..Checks::of_windows() };
        if std::process::Command::new("icacls").arg(&old).args(["/grant", "*S-1-1-0:(CI)(WD)"]).output().is_ok_and(|o| o.status.success()) {
            let said = not(take_over(&old, &new, &windows));
            assert!(said.contains("can be changed by") && said.contains("so it is not read"), "{said}");
            let _ = std::process::Command::new("icacls").arg(&old).args(["/remove:g", "*S-1-1-0"]).output();
        }
        // The folders of a test are the account's own, under its own profile.
        if (windows.writers)(&old).is_ok_and(|others| others.is_empty()) {
            assert!(matches!(take_over(&old, &new, &windows), Some(Taken::Done(_))));
        }
        let _ = std::fs::remove_dir_all(old.parent().unwrap());
    }
}

//! The data folder as the installer leaves it (`openxclient.exe --prepare-data`, run as SYSTEM
//! before the service starts). Every user may make a folder under `%ProgramData%`: one that stands
//! there already is used only when nobody but the system can have made it or can change it. Any
//! other is renamed, with nothing in it changed or deleted, and a new one is made.

use std::fs::File;
use std::path::{Path, PathBuf};

use crate::win;

/// SYSTEM and the Administrators (everything) and the account of the service (modify), handed on
/// to what is in the folder; nothing inherited from `%ProgramData%`.
pub const ACCESS: &str = "D:PAI(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;0x1301bf;;;S-1-5-80-648320517-2632945118-3040833745-1305625887-518170057)";
/// Follows the name of the folder in the name of one that was set aside, before the time.
const ASIDE: &str = ".set-aside-";
/// How often a folder that somebody holds open or puts back is tried again, and how long after.
const TRIES: usize = 10;
const AGAIN: std::time::Duration = std::time::Duration::from_millis(200);

/// What stands where the data folder belongs.
enum Found {
    Nothing,
    /// A folder to use, open.
    Trusted(File),
    /// Something else, and why it is not used.
    Other(String),
}

fn look(path: &Path) -> Found {
    let file = match win::open_itself(path) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Found::Nothing,
        Err(e) => return Found::Other(format!("it cannot be looked at: {e}")),
    };
    match distrust(&file) {
        Ok(None) => Found::Trusted(file),
        Ok(Some(why)) | Err(why) => Found::Other(why),
    }
}

/// Why this is no folder to use, None when it is one. All of it is asked of one open handle, so
/// nobody can show a folder to one question and a link to the next.
fn distrust(file: &File) -> Result<Option<String>, String> {
    use std::os::windows::fs::MetadataExt;
    const REPARSE_POINT: u32 = 0x400;
    let about = file.metadata().map_err(|e| e.to_string())?;
    if about.file_attributes() & REPARSE_POINT != 0 {
        return Ok(Some("it is a link to somewhere else".into()));
    }
    if !about.is_dir() {
        return Ok(Some("it is a file".into()));
    }
    if !win::owned(file, &[win::INSTALLED_SERVICE_SID])? {
        return Ok(Some("it does not belong to SYSTEM, to the Administrators or to the account of the service".into()));
    }
    let others = win::writers(file, &[win::INSTALLED_SERVICE_SID])?;
    Ok((!others.is_empty()).then(|| format!("it can be changed by {}", others.join(", "))))
}

/// Makes the folder with its rights, so there is no moment in which somebody else could put
/// something into it or another in its place. Then they are set once more: only so Windows notes
/// on what is made in it that its rights come from the folder (measured on Windows 10 1809).
pub fn make(path: &Path, access: &str) -> std::io::Result<()> {
    win::create_folder(path, access)?;
    win::set_access(&win::open_itself(path)?, access)
}

/// Leaves a folder at `path` that only those of `access` may use: the one that is there when it
/// can be trusted, else a new one. Answers what was done, in a sentence.
pub fn prepare(path: &Path, access: &str) -> Result<String, String> {
    let mut aside = String::new();
    let mut last = String::new();
    for _ in 0..TRIES {
        match look(path) {
            Found::Trusted(folder) => {
                win::set_access(&folder, access).map_err(|e| format!("The rights of the data folder {} cannot be set: {e}", path.display()))?;
                return Ok(format!("{aside}{} is ready", path.display()));
            }
            // Who was quicker is found by the next look.
            Found::Nothing => match make(path, access) {
                Ok(()) => return Ok(format!("{aside}{} was made", path.display())),
                Err(e) => last = format!("it cannot be made: {e}"),
            },
            Found::Other(why) => {
                let name = free_name(path);
                // Renames a link itself, never what it leads to.
                match std::fs::rename(path, &name) {
                    Ok(()) => {
                        aside.push_str(&format!("{} was set aside as {}, because {why}. ", path.display(), name.display()));
                        last = "somebody puts another one there again and again".into();
                        continue;
                    }
                    Err(e) => last = format!("{why}, and it cannot be renamed: {e}"),
                }
            }
        }
        std::thread::sleep(AGAIN);
    }
    Err(format!("{aside}The data folder {} cannot be prepared: {last}", path.display()))
}

/// `<folder>.set-aside-<yyyyMMdd-HHmmss>`, with a number when that is taken.
fn free_name(path: &Path) -> PathBuf {
    let name = format!("{}{ASIDE}{}", path.display(), chrono::Local::now().format("%Y%m%d-%H%M%S"));
    let mut free = PathBuf::from(&name);
    let mut n = 1;
    while std::fs::symlink_metadata(&free).is_ok() {
        n += 1;
        free = PathBuf::from(format!("{name}-{n}"));
    }
    free
}

/// The names of what was set aside beside this data folder, oldest first.
pub fn set_aside(path: &Path) -> Vec<String> {
    let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else { return vec![] };
    let start = format!("{}{ASIDE}", name.to_string_lossy());
    let mut found: Vec<String> = std::fs::read_dir(parent).into_iter().flatten().flatten().map(|entry| entry.file_name().to_string_lossy().to_string()).filter(|name| name.starts_with(&start)).collect();
    found.sort();
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A folder that stands for %ProgramData%: the account of the tests may do everything, every
    /// user may put something into it, as into the real one.
    struct Base(PathBuf);

    impl Base {
        fn new(name: &str) -> Base {
            let base = std::env::temp_dir().join(format!("oxc-data-{name}-{}", uuid::Uuid::new_v4().simple()));
            std::fs::create_dir_all(&base).unwrap();
            icacls(&base, &["/inheritance:r", "/grant:r", &format!("*{}:(OI)(CI)F", me()), "/grant", "*S-1-5-32-545:(OI)(CI)RX", "/grant", "*S-1-5-32-545:(CI)(WD,AD,WEA,WA)"]);
            Base(base)
        }

        fn data(&self) -> PathBuf {
            self.0.join("OpenXClient")
        }

        /// Somewhere else on the disk, with a file in it.
        fn foreign(&self) -> PathBuf {
            let foreign = self.0.join("foreign");
            std::fs::create_dir_all(&foreign).unwrap();
            std::fs::write(foreign.join("file.txt"), "foreign").unwrap();
            foreign
        }

        /// The only thing that was set aside.
        fn aside(&self) -> PathBuf {
            let all = set_aside(&self.data());
            assert_eq!(all.len(), 1, "{all:?}");
            self.0.join(&all[0])
        }
    }

    impl Drop for Base {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// The account of the tests, as a SID.
    fn me() -> String {
        win::resolve_account(&win::process_account()).unwrap().0
    }

    /// What the installer gives. It runs as SYSTEM; here the account of the tests stands for it.
    fn access() -> String {
        format!("{ACCESS}(A;OICI;FA;;;{})", me())
    }

    fn icacls(path: &Path, more: &[&str]) -> String {
        let out = std::process::Command::new("icacls").arg(path).args(more).output().unwrap();
        assert!(out.status.success(), "{out:?}");
        String::from_utf8_lossy(&out.stdout).to_string()
    }

    /// Who may what on a folder and on files in it, as Windows says it.
    fn rights(folder: &Path, files: &[&str]) -> Vec<String> {
        std::iter::once(icacls(folder, &[])).chain(files.iter().map(|file| icacls(&folder.join(file), &[]))).collect()
    }

    fn junction(at: &Path, to: &Path) {
        assert!(std::process::Command::new("cmd").args(["/C", "mklink", "/J"]).arg(at).arg(to).output().unwrap().status.success());
    }

    fn trusted(path: &Path) -> bool {
        matches!(look(path), Found::Trusted(_))
    }

    #[test]
    fn a_first_installation_makes_the_folder_with_its_rights_and_sets_nothing_aside() {
        assert!(ACCESS.contains(win::INSTALLED_SERVICE_SID));
        let base = Base::new("first");
        let said = prepare(&base.data(), &access()).unwrap();
        assert!(said.ends_with("OpenXClient was made"), "{said}");
        assert!(trusted(&base.data()));
        assert_eq!(win::writable_by_others(&base.data(), &[]).unwrap().len(), 1, "the account of the service and nobody from the folder above");
        assert!(set_aside(&base.data()).is_empty());
    }

    #[test]
    fn an_upgrade_or_a_repair_keeps_the_folder_the_installer_made_and_everything_in_it() {
        let base = Base::new("upgrade");
        let data = base.data();
        prepare(&data, &access()).unwrap();
        std::fs::create_dir(data.join("tls")).unwrap();
        std::fs::write(data.join("openxclient.db"), "data").unwrap();
        std::fs::write(data.join("tls\\key.pem"), "key").unwrap();
        win::restrict_to_service(&data.join("tls\\key.pem")).unwrap();
        let all = ["openxclient.db", "tls", "tls\\key.pem"];
        let before = rights(&data, &all);
        for _ in 0..2 {
            let said = prepare(&data, &access()).unwrap();
            assert!(said.ends_with("OpenXClient is ready") && !said.contains("set aside"), "{said}");
        }
        assert!(set_aside(&data).is_empty());
        assert_eq!(std::fs::read_to_string(data.join("openxclient.db")).unwrap(), "data");
        assert_eq!(rights(&data, &all), before);
    }

    #[test]
    fn a_folder_left_to_the_administrators_by_hand_is_kept_and_gets_the_account_of_the_service() {
        let base = Base::new("by-hand");
        let database = base.data().join("openxclient.db");
        std::fs::create_dir(base.data()).unwrap();
        std::fs::write(&database, "data").unwrap();
        // Others may read it: no reason to set it aside, but it ends.
        icacls(&base.data(), &["/inheritance:r", "/grant:r", "*S-1-5-32-544:(OI)(CI)F", "/grant:r", &format!("*{}:(OI)(CI)F", me()), "/grant:r", "*S-1-5-32-545:(OI)(CI)RX"]);
        assert_eq!(win::readable_by_others(&database).unwrap().len(), 1);
        assert!(prepare(&base.data(), &access()).unwrap().ends_with("is ready"));
        assert_eq!(std::fs::read_to_string(&database).unwrap(), "data");
        for path in [base.data(), database] {
            assert_eq!((win::writable_by_others(&path, &[]).unwrap().len(), win::writable_by_others(&path, &[win::INSTALLED_SERVICE_SID]).unwrap().len()), (1, 0), "the account of the service came to it");
            assert_eq!(win::readable_by_others(&path).unwrap(), win::writable_by_others(&path, &[]).unwrap(), "and nobody else is left");
        }
    }

    #[test]
    fn a_folder_others_may_write_to_is_set_aside_with_everything_in_it() {
        let base = Base::new("planted");
        let foreign = base.foreign();
        // As any user leaves it: the rights of %ProgramData%, and a link where the service will write.
        std::fs::create_dir(base.data()).unwrap();
        std::fs::write(base.data().join("openxclient.db"), "planted").unwrap();
        junction(&base.data().join("tls"), &foreign);
        let before = rights(&foreign, &["file.txt"]);
        let said = prepare(&base.data(), &access()).unwrap();
        assert!(said.contains("was set aside as") && said.contains("because it can be changed by") && said.ends_with("was made"), "{said}");
        assert!(trusted(&base.data()) && std::fs::read_dir(base.data()).unwrap().next().is_none(), "a new folder, empty");
        assert_eq!(std::fs::read_to_string(base.aside().join("openxclient.db")).unwrap(), "planted");
        assert!(base.aside().join("tls").join("file.txt").exists());
        assert_eq!(rights(&foreign, &["file.txt"]), before);
    }

    #[test]
    fn a_link_or_a_file_in_its_place_is_set_aside_itself() {
        let base = Base::new("link");
        // What it leads to could be trusted by itself: the link is not.
        let foreign = base.foreign();
        icacls(&foreign, &["/inheritance:r", "/grant:r", &format!("*{}:(OI)(CI)F", me())]);
        assert!(trusted(&foreign));
        junction(&base.data(), &foreign);
        let before = rights(&foreign, &["file.txt"]);
        let said = prepare(&base.data(), &access()).unwrap();
        assert!(said.contains("because it is a link to somewhere else"), "{said}");
        assert!(trusted(&base.data()) && !base.data().join("file.txt").exists());
        assert_eq!(rights(&foreign, &["file.txt"]), before, "what it leads to is where and as it was");
        assert!(base.aside().join("file.txt").exists(), "the link has the new name");

        let base = Base::new("file");
        std::fs::write(base.data(), "a file").unwrap();
        assert!(prepare(&base.data(), &access()).unwrap().contains("because it is a file"));
        assert!(trusted(&base.data()));
        assert_eq!(std::fs::read_to_string(base.aside()).unwrap(), "a file");
    }

    #[test]
    fn a_folder_of_somebody_else_is_not_trusted_even_if_nobody_else_may_write_to_it() {
        use std::os::windows::fs::OpenOptionsExt;
        // The folder of Windows belongs to its own installer (READ_CONTROL; FILE_FLAG_BACKUP_SEMANTICS opens folders).
        let windows = std::fs::OpenOptions::new().access_mode(0x2_0000).custom_flags(0x0200_0000).open(std::env::var("SystemRoot").unwrap()).unwrap();
        let why = distrust(&windows).unwrap().unwrap();
        assert!(why.starts_with("it does not belong to SYSTEM"), "{why}");
    }

    #[test]
    fn rights_handed_on_from_the_folder_do_not_go_through_a_link_in_it() {
        let base = Base::new("deeper");
        let foreign = base.foreign();
        prepare(&base.data(), &access()).unwrap();
        std::fs::write(base.data().join("own.txt"), "own").unwrap();
        // Only the account of the service could have put it there.
        junction(&base.data().join("exports"), &foreign);
        let before = rights(&foreign, &["file.txt"]);
        // Another list than before, so that there is something to hand on.
        prepare(&base.data(), &format!("{}(A;OICI;FR;;;BU)", access())).unwrap();
        assert_eq!(win::readable_by_others(&base.data().join("own.txt")).unwrap().len(), 2);
        assert_eq!(rights(&foreign, &["file.txt"]), before);
    }

    #[test]
    fn a_folder_that_cannot_be_renamed_ends_the_installation_with_the_reason() {
        let base = Base::new("held");
        std::fs::create_dir(base.data()).unwrap();
        let held = File::create(base.data().join("held.txt")).unwrap();
        let said = prepare(&base.data(), &access()).unwrap_err();
        assert!(said.starts_with("The data folder ") && said.contains("cannot be prepared: it can be changed by") && said.contains("and it cannot be renamed: "), "{said}");
        assert!(base.data().join("held.txt").exists() && set_aside(&base.data()).is_empty(), "nothing was changed");
        drop(held);
        assert!(prepare(&base.data(), &access()).is_ok());
    }

    #[test]
    fn a_name_of_something_set_aside_is_not_used_twice() {
        let base = Base::new("names");
        let first = free_name(&base.data());
        std::fs::create_dir(&first).unwrap();
        let second = free_name(&base.data());
        assert_ne!(first, second);
        std::fs::create_dir(&second).unwrap();
        std::fs::create_dir(base.0.join("OpenXClient.other")).unwrap();
        assert_eq!(set_aside(&base.data()).len(), 2);
    }

    #[test]
    fn the_default_folder_does_not_come_from_the_environment() {
        let before = std::env::var_os("SystemDrive");
        std::env::set_var("SystemDrive", "C:\\somewhere");
        let found = win::program_data().unwrap();
        assert_eq!(std::env::var_os("SystemDrive"), before);
        assert!(found.is_dir() && !found.to_string_lossy().contains("somewhere"), "{}", found.display());
    }
}

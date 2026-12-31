//! What a person allowed for the next starts too, of what lets something out of this computer.
//!
//! Each yes is a small file in this user's folder for this computer only, which is neither copied to
//! other computers nor among the settings. It says which computer and which user it is from, so one that
//! came from elsewhere means nothing here. Only a click makes one: nothing that is saved, merged or
//! repaired can.

use serde_json::{Value, json};
use std::fs::{self, File};
use std::io::{Error, ErrorKind, Read as _, Result, Write as _};
use std::path::{Path, PathBuf};

/// The folders of the files, one in the other.
const FOLDERS: [&str; 2] = ["ras-commander-desktop", "allowed"];

/// What could not be done, and with which file or folder.
pub type Failed = (PathBuf, Error);

/// What this user of this computer allowed.
#[derive(Debug, Clone)]
pub struct Consents {
    /// Where programs keep what belongs to this user on this computer only.
    local: PathBuf,
    computer: String,
    user: String,
}

impl Consents {
    /// `None` where there is no such folder, or no name to tell this computer or user by.
    #[cfg(windows)]
    pub fn of_this_user() -> Option<Self> {
        let local = PathBuf::from(std::env::var_os("LOCALAPPDATA")?);
        let computer = winsafe::GetComputerName().ok()?;
        let user = winsafe::GetUserName().ok()?;
        local
            .is_absolute()
            .then(|| Self::new(local, &computer, &user))
    }

    #[cfg(not(windows))]
    pub fn of_this_user() -> Option<Self> {
        None
    }

    pub fn new(local: PathBuf, computer: &str, user: &str) -> Self {
        // Windows doesn't tell them apart by their capitals.
        let (computer, user) = (computer.to_lowercase(), user.to_lowercase());
        Self {
            local,
            computer,
            user,
        }
    }

    fn yes(&self, what: &str) -> Value {
        json!({"allows": what, "computer": self.computer, "user": self.user})
    }

    fn folders(&self) -> [PathBuf; 2] {
        let program = self.local.join(FOLDERS[0]);
        let files = program.join(FOLDERS[1]);
        [program, files]
    }

    /// The files about something, whoever they are from. There are none behind a link, and a link is
    /// none.
    fn files(&self, what: &str) -> std::result::Result<Vec<PathBuf>, Failed> {
        let folders = self.folders();
        for folder in &folders {
            match fs::symlink_metadata(folder) {
                Ok(m) if m.is_dir() => {}
                Err(e) if e.kind() != ErrorKind::NotFound => return Err((folder.clone(), e)),
                _ => return Ok(vec![]),
            }
        }
        let [_, folder] = folders;
        let about = |name: &str| name.split('.').next() == Some(what);
        let entries = fs::read_dir(&folder).and_then(Iterator::collect::<Result<Vec<_>>>);
        let entries = entries.map_err(|e| (folder, e))?;
        let files = entries.iter().filter(|e| {
            e.file_name().to_str().is_some_and(about) && e.file_type().is_ok_and(|t| t.is_file())
        });
        Ok(files.map(fs::DirEntry::path).collect())
    }

    /// Whether it was allowed here by this user, and not taken back since.
    pub fn is_on(&self, what: &str) -> bool {
        let yes = self.yes(what);
        let files = self.files(what).unwrap_or_default();
        files
            .iter()
            .any(|f| alone(f) && read(f).is_ok_and(|said| said == yes))
    }

    /// Keeps a yes in a file of its own, which it returns.
    pub fn give(&self, what: &str) -> std::result::Result<PathBuf, Failed> {
        let at = |path: &Path| {
            let path = path.to_owned();
            move |e| (path, e)
        };
        let folders = self.folders();
        for folder in &folders {
            match fs::create_dir(folder) {
                Err(e) if e.kind() != ErrorKind::AlreadyExists => return Err((folder.clone(), e)),
                _ => {}
            }
            let real = fs::symlink_metadata(folder).map_err(at(folder))?.is_dir();
            if !real {
                let e = Error::other("this is not a folder, or a link to another one");
                return Err((folder.clone(), e));
            }
        }
        let mut id = [0; 16];
        getrandom::fill(&mut id).map_err(|e| (folders[1].clone(), Error::other(e)))?;
        let id = u128::from_le_bytes(id);
        let file = folders[1].join(format!("{what}.{id:032x}.json"));
        let text = self.yes(what).to_string();
        let written = File::create_new(&file).and_then(|mut f| {
            f.write_all(text.as_bytes())?;
            f.sync_all()
        });
        written.map_err(|e| {
            let _ = fs::remove_file(&file);
            (file.clone(), e)
        })?;
        Ok(file)
    }

    /// Takes back every yes to it from this user here, also from other windows.
    pub fn withdraw(&self, what: &str) -> std::result::Result<(), Failed> {
        let mut done = Ok(());
        for file in self.files(what)? {
            // What is damaged or from elsewhere means nothing here. What can't be read may.
            let own = |said: Value| said["computer"] == self.computer && said["user"] == self.user;
            if read(&file).map_or(true, own) {
                done = done.and(take_back(&file));
            }
        }
        done
    }
}

/// Takes back one yes: the click it is from came to nothing. Any other click has another file.
pub fn take_back(file: &Path) -> std::result::Result<(), Failed> {
    match fs::remove_file(file) {
        Err(e) if e.kind() != ErrorKind::NotFound => Err((file.to_owned(), e)),
        _ => Ok(()),
    }
}

/// What a file says, or nothing when it is damaged.
fn read(file: &Path) -> Result<Value> {
    let mut text = Vec::new();
    File::open(file)?.take(4096).read_to_end(&mut text)?;
    Ok(serde_json::from_slice(&text).unwrap_or_default())
}

/// Whether the file has no other name anywhere else.
#[cfg(windows)]
fn alone(file: &Path) -> bool {
    use winsafe::{HFILE, co};
    let share = co::FILE_SHARE::READ | co::FILE_SHARE::WRITE | co::FILE_SHARE::DELETE;
    let normal = co::FILE_ATTRIBUTE::NORMAL;
    let there = co::DISPOSITION::OPEN_EXISTING;
    let read = co::GENERIC::READ;
    let open = |f| HFILE::CreateFile(f, read, Some(share), None, there, normal, None, None, None);
    let open = file.to_str().and_then(|f| open(f).ok());
    open.and_then(|(f, _)| f.GetFileInformationByHandle().ok())
        .is_some_and(|i| i.nNumberOfLinks == 1)
}

#[cfg(not(windows))]
fn alone(file: &Path) -> bool {
    use std::os::unix::fs::MetadataExt as _;
    fs::metadata(file).is_ok_and(|m| m.nlink() == 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAP: &str = "street-map";

    /// A new folder of a user, and what "user" allowed on "PC" there.
    fn root(name: &str) -> (PathBuf, Consents) {
        let dir = std::env::temp_dir().join(format!("ras-gui-yes-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        (dir.clone(), Consents::new(dir, "PC", "user"))
    }

    #[test]
    fn a_yes_counts_for_the_user_and_computer_it_is_from_until_it_is_taken_back() {
        let (dir, here) = root("one");
        let (other_dir, elsewhere) = root("two");
        assert!(!here.is_on(MAP));
        here.withdraw(MAP).unwrap();
        let file = here.give(MAP).unwrap();
        assert!(here.is_on(MAP) && Consents::new(dir.clone(), "pc", "USER").is_on(MAP));
        assert!(!here.is_on("street") && !here.is_on("agent-access"));
        assert!(!elsewhere.is_on(MAP), "another folder of the user");

        // The file or the whole folder, copied to another computer or user, and any other text.
        let there = elsewhere.give("agent-access").unwrap();
        let copy = there.with_file_name(file.file_name().unwrap());
        fs::copy(&file, &copy).unwrap();
        assert!(elsewhere.is_on(MAP), "the same user and computer");
        for (computer, user) in [("PC2", "user"), ("PC", "user2")] {
            let other = Consents::new(other_dir.clone(), computer, user);
            assert!(!other.is_on(MAP), "{computer}, {user}");
            other.withdraw(MAP).unwrap();
            assert!(copy.exists(), "a file from elsewhere was removed");
            // It is no obstacle either.
            let own = other.give(MAP).unwrap();
            assert!(other.is_on(MAP));
            other.withdraw(MAP).unwrap();
            assert!(copy.exists() && !own.exists() && !other.is_on(MAP));
        }
        let whole = fs::read_to_string(&file).unwrap();
        let more = whole.replace('}', r#","only":"p01"}"#);
        let agent = whole.replace(MAP, "agent-access");
        for text in ["", "{}", "true", &whole[..whole.len() - 1], &more, &agent] {
            fs::write(&copy, text).unwrap();
            assert!(!elsewhere.is_on(MAP), "{text}");
        }
        fs::remove_file(&copy).unwrap();
        fs::create_dir(&copy).unwrap();
        assert!(!elsewhere.is_on(MAP));
        elsewhere.withdraw(MAP).unwrap();
        assert!(copy.exists());

        here.withdraw(MAP).unwrap();
        assert!(!here.is_on(MAP) && !file.exists());
        for dir in [dir, other_dir] {
            fs::remove_dir_all(dir).unwrap();
        }
    }

    #[test]
    fn a_click_that_came_to_nothing_takes_back_its_own_yes_only() {
        let (dir, here) = root("clicks");
        let first = here.give(MAP).unwrap();
        let second = here.give(MAP).unwrap();
        take_back(&first).unwrap();
        assert!(here.is_on(MAP) && second.exists());
        // An off is for all windows. The first click has nothing left to take back after it.
        here.give(MAP).unwrap();
        here.withdraw(MAP).unwrap();
        assert!(!here.is_on(MAP));
        let third = here.give(MAP).unwrap();
        take_back(&second).unwrap();
        assert!(here.is_on(MAP) && third.exists());
        fs::remove_dir_all(dir).unwrap();
    }

    fn link_folder(link: &Path, to: &Path) {
        #[cfg(windows)]
        {
            // A junction needs no rights.
            let mut cmd = std::process::Command::new("cmd");
            let done = cmd.args(["/d", "/c", "mklink", "/J"]).args([link, to]);
            assert!(done.output().unwrap().status.success());
        }
        #[cfg(not(windows))]
        std::os::unix::fs::symlink(to, link).unwrap();
    }

    #[test]
    fn a_link_says_nothing_and_nothing_is_made_or_removed_behind_one() {
        let (dir, here) = root("links");
        let file = here.give(MAP).unwrap();
        // Another name of the same file.
        let kept = dir.join("kept");
        fs::hard_link(&file, &kept).unwrap();
        assert!(!here.is_on(MAP));
        here.withdraw(MAP).unwrap();
        assert!(kept.exists() && !file.exists());
        #[cfg(windows)]
        let linked = std::os::windows::fs::symlink_file(&kept, &file);
        #[cfg(not(windows))]
        let linked = std::os::unix::fs::symlink(&kept, &file);
        // Not every user of Windows may make one.
        if linked.is_ok() {
            assert!(!here.is_on(MAP));
            here.withdraw(MAP).unwrap();
            assert!(file.symlink_metadata().is_ok());
            fs::remove_file(&file).unwrap();
        }

        let given = here.give(MAP).unwrap();
        for folder in here.folders().iter().rev() {
            assert!(here.is_on(MAP));
            let away = dir.join("away");
            fs::rename(folder, &away).unwrap();
            link_folder(folder, &away);
            assert!(given.exists() && !here.is_on(MAP));
            here.withdraw(MAP).unwrap();
            assert!(given.exists());
            let (at, _) = here.give(MAP).unwrap_err();
            assert_eq!(&at, folder);
            #[cfg(windows)]
            fs::remove_dir(folder).unwrap();
            #[cfg(not(windows))]
            fs::remove_file(folder).unwrap();
            fs::rename(&away, folder).unwrap();
        }
        assert!(here.is_on(MAP));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_yes_that_cannot_be_kept_or_taken_back_is_told_with_its_place() {
        let (dir, here) = root("no folder");
        let [program, _] = here.folders();
        fs::write(&program, "").unwrap();
        assert_eq!(here.give(MAP).unwrap_err().0, program);
        assert!(!here.is_on(MAP));
        here.withdraw(MAP).unwrap();
        fs::remove_file(&program).unwrap();
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt as _;
            let file = here.give(MAP).unwrap();
            // Held by another program: it can be read or not, and not removed.
            for share in [1, 0] {
                let mut held = File::options();
                let held = held.read(true).share_mode(share).open(&file).unwrap();
                assert_eq!(here.withdraw(MAP).unwrap_err().0, file);
                assert_eq!(take_back(&file).unwrap_err().0, file);
                drop(held);
                assert!(here.is_on(MAP));
            }
            // Some drives keep a file that is marked as read-only, and this one does not.
            let mut marks = fs::metadata(&file).unwrap().permissions();
            marks.set_readonly(true);
            fs::set_permissions(&file, marks).unwrap();
            here.withdraw(MAP).unwrap();
            assert!(!file.exists());
        }
        fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn this_user_has_a_folder_for_this_computer_only() {
        let here = Consents::of_this_user().unwrap();
        let roaming = PathBuf::from(std::env::var_os("APPDATA").unwrap());
        assert!(here.local.is_dir() && here.local != roaming);
        assert!(!here.computer.is_empty() && !here.user.is_empty());
    }
}

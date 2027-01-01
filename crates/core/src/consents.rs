//! How a person left agent access and the street map, which let something out of this computer.
//!
//! One small file for both, in this user's folder for this computer only. It is not among the settings,
//! so nothing that is saved, merged or repaired there turns one on. It names the computer and the user:
//! a copy of it means nothing where the names are others. The folder itself is trusted.

use crate::attempt::{lock, replace};
use serde::{Deserialize, Serialize};
use std::fs::{self, TryLockError};
use std::io::{ErrorKind, Result};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Consent {
    AgentAccess,
    StreetMap,
}

/// What the file says.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Left {
    computer: String,
    user: String,
    pub agent_access: bool,
    pub street_map: bool,
}

#[derive(Debug, Clone)]
pub struct Consents {
    pub file: PathBuf,
    /// Both off, with the names of this computer and user.
    off: Left,
}

impl Consents {
    /// `None` where there is no such folder, or no name to tell this computer or user by.
    pub fn of_this_user() -> Option<Self> {
        let names = ["LOCALAPPDATA", "COMPUTERNAME", "USERNAME"];
        let [local, computer, user] = names.map(|name| std::env::var(name).ok());
        Some(Self::new(Path::new(&local?), &computer?, &user?))
    }

    pub fn new(local: &Path, computer: &str, user: &str) -> Self {
        Self {
            file: local.join("ras-commander-desktop").join("allowed.json"),
            off: Left {
                // Windows doesn't tell them apart by their capitals.
                computer: computer.to_lowercase(),
                user: user.to_lowercase(),
                agent_access: false,
                street_map: false,
            },
        }
    }

    /// How the last saved click on each left it. Both are off with no file, or with one from elsewhere.
    pub fn left(&self) -> Result<Left> {
        let text = match fs::read(&self.file) {
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(self.off.clone()),
            text => text?,
        };
        let left: Left = serde_json::from_slice(&text)?;
        let own = left.computer == self.off.computer && left.user == self.off.user;
        Ok(if own { left } else { self.off.clone() })
    }

    /// Saves a click on one of the two. Clicks at the same moment count in the order of the lock. The file
    /// is the old or the new one at any moment. If it can't be read, the other switch is saved as off.
    pub fn set(&self, what: Consent, on: bool) -> Result<()> {
        #[cfg(test)]
        tests::pause("clicked", &self.file);
        fs::create_dir_all(self.file.parent().unwrap_or(&self.file))?;
        // Only for another window in the middle of the same small write.
        let end = Instant::now() + Duration::from_secs(1);
        let _turn = loop {
            match lock(&self.file) {
                Err(TryLockError::WouldBlock) if Instant::now() < end => {
                    std::thread::sleep(Duration::from_millis(20));
                }
                turn => break turn?,
            }
        };
        let mut left = self.left().unwrap_or_else(|_| self.off.clone());
        match what {
            Consent::AgentAccess => left.agent_access = on,
            Consent::StreetMap => left.street_map = on,
        }
        replace(&self.file, &left)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::process::{Child, Command};

    const STEPS: [&str; 4] = ["clicked", "begun", "flushed", "renamed"];
    const BOTH: [Consent; 2] = [Consent::AgentAccess, Consent::StreetMap];

    /// Holds a process that was started for that at a step, until it is ended or released.
    pub(crate) fn pause(step: &str, file: &Path) {
        if std::env::var("CONSENT_STOPS").as_deref() == Ok(step)
            && file.file_name().is_some_and(|n| n == "allowed.json")
        {
            fs::write(file.with_file_name("ready"), step).unwrap();
            wait("release", || file.with_file_name("release").exists());
        }
    }

    fn wait(what: &str, done: impl Fn() -> bool) {
        let end = Instant::now() + Duration::from_secs(40);
        while !done() {
            assert!(Instant::now() < end, "{what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// A new folder of a user, and what is kept there for "user" on "PC".
    fn root(name: &str) -> (PathBuf, Consents) {
        let dir = std::env::temp_dir().join(format!("ras-gui-left-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        (dir.clone(), Consents::new(&dir, "PC", "user"))
    }

    fn on(kept: &Consents) -> [bool; 2] {
        let left = kept.left().unwrap();
        [left.agent_access, left.street_map]
    }

    /// The click of another process, which stops at a step if one is named.
    fn click(dir: &Path, what: usize, on: bool, stop: &str) -> Child {
        let mut c = Command::new(std::env::current_exe().unwrap());
        c.args([
            "--exact",
            "consents::tests::a_click_in_a_process_of_its_own",
        ])
        .env("CONSENT_CLICK", dir)
        .env("CONSENT_WHAT", format!("{what} {on}"))
        .env("CONSENT_STOPS", stop)
        .stdout(std::process::Stdio::null());
        c.spawn().unwrap()
    }

    /// Does nothing in an ordinary run.
    #[test]
    fn a_click_in_a_process_of_its_own() {
        let Some(dir) = std::env::var_os("CONSENT_CLICK") else {
            return;
        };
        let what = std::env::var("CONSENT_WHAT").unwrap();
        let (what, on) = what.split_once(' ').unwrap();
        let kept = Consents::new(Path::new(&dir), "PC", "user");
        let what = BOTH[what.parse::<usize>().unwrap()];
        kept.set(what, on == "true").unwrap();
    }

    /// Clicks with each of these at the same time, in folders of their own.
    fn each<T: Sync>(name: &str, all: &[T], test: impl Fn(&T, &Path, &Consents) + Sync) {
        for (n, some) in all.chunks(6).enumerate() {
            std::thread::scope(|s| {
                for (i, one) in some.iter().enumerate() {
                    let (dir, kept) = root(&format!("{name}-{n}-{i}"));
                    let test = &test;
                    s.spawn(move || {
                        test(one, &dir, &kept);
                        fs::remove_dir_all(&dir).unwrap();
                    });
                }
            });
        }
    }

    #[test]
    fn of_two_processes_the_one_that_comes_to_the_lock_last_counts() {
        let bools = [false, true];
        let mut all = Vec::new();
        for step in STEPS {
            for (first, second) in bools.into_iter().flat_map(|a| bools.map(|b| (a, b))) {
                all.extend([0, 1].map(|other| (step, first, second, other)));
            }
        }
        each("order", &all, |&(step, first, second, other), dir, kept| {
            let case = format!("{step}: {first}, then {second} on {other}");
            // Both are the other way round before.
            kept.set(BOTH[0], !first).unwrap();
            kept.set(BOTH[1], !second).unwrap();
            let beside = |name| kept.file.with_file_name(name);
            let mut a = click(dir, 0, first, step);
            wait(&case, || beside("ready").exists());
            let mut b = click(dir, other, second, "");
            let before = step == "clicked";
            if before {
                assert!(b.wait().unwrap().success(), "{case}");
            } else {
                std::thread::sleep(Duration::from_millis(150));
                assert!(b.try_wait().unwrap().is_none(), "{case}: it did not wait");
            }
            fs::write(beside("release"), "").unwrap();
            assert!(a.wait().unwrap().success(), "{case}");
            assert!(b.wait().unwrap().success(), "{case}");
            let now = match (other, before) {
                (0, true) => [first, !second],
                (0, false) => [second, !second],
                _ => [first, second],
            };
            assert_eq!(on(kept), now, "{case}");
        });
    }

    #[test]
    fn a_process_that_ends_at_any_step_leaves_the_old_or_the_new_state() {
        let all: Vec<_> = STEPS
            .iter()
            .flat_map(|s| [(*s, false), (*s, true)])
            .collect();
        each("end", &all, |&(step, to), dir, kept| {
            kept.set(BOTH[0], !to).unwrap();
            kept.set(BOTH[1], true).unwrap();
            let mut a = click(dir, 0, to, step);
            wait(step, || kept.file.with_file_name("ready").exists());
            a.kill().unwrap();
            a.wait().unwrap();
            let now = if step == "renamed" { to } else { !to };
            assert_eq!(on(kept), [now, true], "{step}");
            // It is in nobody's way.
            kept.set(BOTH[0], to).unwrap();
            assert_eq!(on(kept), [to, true], "{step}");
        });
    }

    #[test]
    fn both_are_off_until_a_click_and_where_the_names_are_others() {
        let (dir, kept) = root("names");
        // What an earlier trial of this program left.
        let old = kept.file.with_file_name("allowed");
        fs::create_dir_all(&old).unwrap();
        for what in ["agent-access", "street-map"] {
            let yes = format!(r#"{{"allows":"{what}","computer":"pc","user":"user"}}"#);
            fs::write(old.join(format!("{what}.0.json")), yes).unwrap();
        }
        assert_eq!(on(&kept), [false; 2]);
        for (n, what) in BOTH.into_iter().enumerate() {
            kept.set(what, true).unwrap();
            assert_eq!(on(&kept), [true, n == 1]);
        }
        assert_eq!(on(&Consents::new(&dir, "pc", "USER")), [true; 2]);
        for (computer, user) in [("PC2", "user"), ("PC", "user2")] {
            let (there, _) = root("copy");
            let other = Consents::new(&there, computer, user);
            fs::create_dir_all(other.file.parent().unwrap()).unwrap();
            fs::copy(&kept.file, &other.file).unwrap();
            assert_eq!(on(&other), [false; 2], "{computer}, {user}");
            other.set(Consent::StreetMap, true).unwrap();
            assert_eq!(on(&other), [false, true], "{computer}, {user}");
            fs::remove_dir_all(there).unwrap();
        }
        kept.set(Consent::AgentAccess, false).unwrap();
        assert_eq!(on(&kept), [false, true]);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_file_that_cannot_be_read_says_so_and_the_next_click_writes_it_anew() {
        let (dir, kept) = root("damaged");
        kept.set(Consent::AgentAccess, true).unwrap();
        let whole = fs::read_to_string(&kept.file).unwrap();
        let no_user = whole.replace("user", "other");
        for text in ["", "{}", "true", &whole[..whole.len() - 2], &no_user] {
            fs::write(&kept.file, text).unwrap();
            assert!(kept.left().is_err(), "{text}");
            kept.set(Consent::StreetMap, true).unwrap();
            assert_eq!(on(&kept), [false, true], "{text}");
        }
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_click_that_cannot_be_written_changes_nothing() {
        let (dir, kept) = root("held");
        let folder = kept.file.parent().unwrap();
        fs::write(folder, "").unwrap();
        assert!(kept.set(Consent::StreetMap, true).is_err());
        fs::remove_file(folder).unwrap();

        kept.set(Consent::StreetMap, true).unwrap();
        let turn = lock(&kept.file).unwrap();
        let start = Instant::now();
        let e = kept.set(Consent::StreetMap, false).unwrap_err();
        let waited = start.elapsed().as_secs_f32();
        assert_eq!(e.kind(), ErrorKind::WouldBlock);
        assert!((1.0..2.0).contains(&waited), "{waited} s");
        assert_eq!(on(&kept), [false, true]);
        drop(turn);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt as _;
            // Held by another program, which lets others read it or not.
            for share in [1, 0] {
                let mut held = fs::File::options();
                let held = held.read(true).share_mode(share).open(&kept.file).unwrap();
                assert!(kept.set(Consent::StreetMap, false).is_err());
                assert_eq!(kept.left().is_ok(), share == 1);
                drop(held);
                assert_eq!(on(&kept), [false, true]);
            }
            let names = fs::read_dir(folder).unwrap().flatten();
            let names: Vec<_> = names.map(|e| e.file_name()).collect();
            assert_eq!(names, ["allowed.json", "allowed.lock"]);
        }
        kept.set(Consent::StreetMap, false).unwrap();
        assert_eq!(on(&kept), [false; 2]);
        fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn this_user_has_a_folder_for_this_computer_only() {
        let here = Consents::of_this_user().unwrap();
        let local = PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap());
        assert!(here.file.starts_with(&local));
        assert_ne!(Some(local.into()), std::env::var_os("APPDATA"));
        assert!(!here.off.computer.is_empty() && !here.off.user.is_empty());
    }
}

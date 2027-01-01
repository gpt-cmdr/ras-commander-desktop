//! What a run of the solver and a job of HEC-RAS have in common, so that they are found again after the
//! window that started them was ended by force.
//!
//! A record travels with the project. Only the note in the user's own settings lets this program look
//! for a process, and the window that holds the note's lock looks after it.

use serde::{Deserialize, Serialize};
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub(crate) use windows::{alone, find, host, identify, mark, move_new, names, watch};

#[cfg(not(windows))]
mod other;
#[cfg(not(windows))]
pub(crate) use other::{alone, find, host, identify, mark, move_new, names, watch};

/// Shown for something that was going on and isn't in the hands of this window.
pub(crate) const UNKNOWN: &str =
    "The program ended while this was running. How it ended isn't known.";
pub(crate) const UNCONFIRMED: &str =
    "The program cannot tell whether this run is still going. How it ended isn't known here.";
pub(crate) const OTHER_WINDOW: &str =
    "This run is in another window and will appear here when it closes.";
pub(crate) const OTHER_COPY: &str =
    "This run started in another copy of this project. How it ended isn't known here.";
pub(crate) const SETTLED: &str =
    "You confirmed that this run has stopped. How it ended isn't known.";
pub(crate) const LOST: &str = "The program lost track of this run. Press F5 to check on it.";
pub(crate) const NO_HOST: &str = "The computer's name could not be read.";
pub(crate) const NO_NOTES: &str = "The settings folder is unavailable.";
pub(crate) const NO_LOCK: &str = "The program could not reserve this run in your settings.";

pub(crate) fn elsewhere(computer: &str) -> String {
    format!("This run started on {computer}. How it ended isn't known.")
}

pub(crate) fn not_noted(e: std::io::Error) -> String {
    let why = reason(e);
    format!("This run could not be noted in your settings. {why}")
}

pub(crate) fn this_session_only(why: &str) -> String {
    format!("The plan is free to run for this session only. {why}")
}

/// A process, told from a later one that Windows gives the same number.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub(crate) struct Identity {
    pub pid: u32,
    pub created: u64,
    pub program: PathBuf,
}

#[cfg_attr(
    not(windows),
    expect(dead_code, reason = "processes are looked for on Windows")
)]
pub(crate) enum EndState {
    Gone,
    Live,
    Exited(i32, bool),
}

/// What a window wants of something that goes on.
#[derive(Default)]
pub(crate) struct Control {
    pub stop: AtomicBool,
    pub denied: AtomicBool,
    pub closing: AtomicBool,
}

pub(crate) fn lock(path: &Path) -> Result<Arc<fs::File>, fs::TryLockError> {
    let file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path.with_extension("lock"))
        .map_err(fs::TryLockError::Error)?;
    file.try_lock()?;
    Ok(Arc::new(file))
}

/// The number of a new attempt.
pub(crate) fn new_key() -> Result<String, String> {
    random()
        .map(|n| format!("{n:032x}"))
        .map_err(|e| e.to_string())
}

/// The place of an attempt's note. The number may come from a project, so it has to be one.
pub(crate) fn note_path(key: &str, notes: &Path) -> Option<PathBuf> {
    (!notes.as_os_str().is_empty() && key.len() == 32 && key.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| notes.join(key))
}

/// Refuses a file or folder that a link or junction leads out of its parent.
pub(crate) fn inside(dir: &Path) -> std::io::Result<()> {
    let real = dir.canonicalize()?;
    let parent = dir
        .parent()
        .ok_or(std::io::ErrorKind::InvalidInput)?
        .canonicalize()?;
    // A folder in the cloud is none, although Windows marks it in a similar way.
    let linked = fs::symlink_metadata(dir)?.is_symlink();
    if real.parent() != Some(&parent) || linked {
        return Err(std::io::Error::other(format!(
            "{} leads to another folder",
            dir.display()
        )));
    }
    Ok(())
}

/// The same for this one and those it is in, `deep` of them in all.
pub(crate) fn way(path: &Path, deep: usize) -> std::io::Result<()> {
    path.ancestors().take(deep).try_for_each(inside)
}

pub(crate) fn reason(e: std::io::Error) -> String {
    use std::io::ErrorKind;
    match e.kind() {
        ErrorKind::PermissionDenied => {
            "Access was denied. Check that you can write to the folder.".into()
        }
        ErrorKind::StorageFull => "The drive is full.".into(),
        _ => e
            .to_string()
            .split(" (os error")
            .next()
            .unwrap_or_default()
            .to_owned(),
    }
}

/// What tells a file from any other that could have its name: drive, number, size and last change.
pub type Mark = [u64; 4];

/// Writes a file under another name first, so that there is never half of it.
pub(crate) fn replace(path: &Path, data: &impl Serialize) -> std::io::Result<()> {
    replace_bytes(path, &serde_json::to_vec_pretty(data)?)
}

pub(crate) fn replace_bytes(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let part = path.with_extension(format!(
        "{:032x}.part",
        random().map_err(|e| std::io::Error::other(e.to_string()))?
    ));
    let mut file = fs::File::create_new(&part)?;
    #[cfg(test)]
    crate::consents::tests::pause("begun", path);
    let result = file.write_all(bytes).and_then(|()| file.sync_all());
    drop(file);
    #[cfg(test)]
    crate::consents::tests::pause("flushed", path);
    let result = result
        .and_then(|_| fs::rename(&part, path))
        .inspect_err(|_| {
            let _ = fs::remove_file(part);
        });
    #[cfg(test)]
    crate::consents::tests::pause("renamed", path);
    result
}

/// Saves the record in an attempt's folder, which is `deep` folders below the project's.
pub(crate) fn save(folder: &Path, deep: usize, record: &impl Serialize) -> Result<(), String> {
    way(folder, deep)
        .and_then(|_| replace(&folder.join("run.json"), record))
        .map_err(|e| format!("The record of this run could not be saved. {}", reason(e)))
}

pub(crate) fn random() -> Result<u128, getrandom::Error> {
    let mut bytes = [0; 16];
    getrandom::fill(&mut bytes)?;
    Ok(u128::from_le_bytes(bytes))
}

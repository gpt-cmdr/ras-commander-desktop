//! HEC-RAS runs on Windows only, and a solver is found again only there.

use super::{Control, EndState, Identity};
use std::ffi::OsStr;
use std::path::Path;

pub(crate) fn host() -> Option<String> {
    Some(std::env::var("HOSTNAME").unwrap_or_default())
}

/// The user and the computer, as far as the system says it.
pub(crate) fn names() -> [Option<String>; 2] {
    [
        None,
        std::fs::read_to_string("/proc/sys/kernel/hostname").ok(),
    ]
}

pub(crate) fn identify(_: u32) -> Option<Identity> {
    None
}

pub(crate) fn move_new(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::hard_link(from, to)?;
    std::fs::remove_file(from)
}

pub(crate) fn mark(path: &Path) -> std::io::Result<super::Mark> {
    use std::os::unix::fs::MetadataExt as _;
    let f = path.metadata()?;
    let time = f.mtime() as u64 * 1_000_000_000 + f.mtime_nsec() as u64;
    Ok([f.dev(), f.ino(), f.len(), time])
}

/// A turn in a folder. One window has it at a time, until it lets go or ends.
pub(crate) fn alone(folder: &Path) -> std::io::Result<std::fs::File> {
    let folder = std::fs::File::open(folder)?;
    folder.try_lock()?;
    Ok(folder)
}

pub(crate) fn find(_: &[&OsStr], _: Option<&Path>) -> Result<Option<Identity>, ()> {
    Err(())
}

pub(crate) fn watch(_: &Identity, _: Option<&Control>) -> Result<EndState, ()> {
    Err(())
}

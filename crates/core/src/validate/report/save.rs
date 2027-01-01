//! Puts a report in its place, whole or not at all. It takes the place of no file but the one that the
//! person agreed to.
use crate::attempt::{self, Mark};
use std::fs::{self, File};
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// Where a report goes, and which file it may replace there.
#[derive(Debug, Clone)]
pub struct Target {
    path: PathBuf,
    old: Option<Mark>,
}

/// The file that has this name now. To be asked as soon as the file dialog has answered, because its
/// question was about this file and no later one.
pub fn there(path: &Path) -> Option<Mark> {
    attempt::mark(path).ok()
}

impl Target {
    /// Nothing but a page is ever written, whatever is asked for.
    pub fn new(path: PathBuf, old: Option<Mark>) -> Self {
        let html = path.extension();
        if html.is_some_and(|e| e.eq_ignore_ascii_case("html")) {
            return Self { path, old };
        }
        let mut path = path.into_os_string();
        path.push(".html");
        // Nobody was asked about this name.
        Self {
            path: path.into(),
            old: None,
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    fn name(&self) -> String {
        name(&self.path)
    }

    /// Whether there is a file to replace, or what is against this name.
    pub fn free(&self) -> Result<bool, String> {
        if self.name().encode_utf16().count() > 255 {
            return Err("The name is too long. Choose a shorter one.".into());
        }
        let Ok(now) = self.path.symlink_metadata() else {
            return Ok(false);
        };
        match self.old {
            None => Err(self.taken()),
            Some(_) if there(&self.path) != self.old => Err(self.another()),
            // It could be moved away all the same.
            Some(_) if now.permissions().readonly() => {
                Err(self.said(io::ErrorKind::PermissionDenied.into()))
            }
            Some(_) => Ok(true),
        }
    }

    fn taken(&self) -> String {
        format!("{} is there already. Choose another name.", self.name())
    }

    fn another(&self) -> String {
        format!(
            "{} is there already, and it isn't the file that you chose to replace. Choose another name.",
            self.name()
        )
    }

    fn open_elsewhere(&self) -> String {
        format!(
            "The report wasn't saved: another program has {} open. Close it there, or choose another name.",
            self.name()
        )
    }

    /// Why a report wasn't saved, in one sentence.
    fn said(&self, e: io::Error) -> String {
        if held(&self.path) {
            return self.open_elsewhere();
        }
        format!("The report wasn't saved. {}", attempt::reason(e))
    }

    /// A name beside the report's that nothing has. It says what the file is if the program ends by force.
    fn beside(&self, what: &str) -> Result<PathBuf, String> {
        let random = attempt::random();
        let random = random.map_err(|e| self.said(io::Error::other(e.to_string())))?;
        let name = format!("{what} report {:08x}.tmp", random as u32);
        Ok(self.path.with_file_name(name))
    }

    /// `None` if it was stopped. Otherwise the report is saved, and this says what is left beside it, which
    /// is usually nothing.
    pub fn save(&self, html: &str, stop: &AtomicBool) -> Result<Option<String>, String> {
        self.free()?;
        let said = |e| self.said(e);
        let new = self.beside("unfinished")?;
        let mut file = File::create_new(&new).map_err(said)?;
        let written = file.write_all(html.as_bytes());
        let written = written.and_then(|()| file.sync_all()).map_err(said);
        drop(file);
        let result = written.and_then(|()| self.put(&new, stop));
        if let Ok(Some(_)) = result {
            return result;
        }
        match (removed(&new), result) {
            (left, Err(why)) => Err(why + &left),
            (left, Ok(_)) if !left.is_empty() => Err(format!("The report wasn't saved.{left}")),
            _ => Ok(None),
        }
    }

    /// Nothing is ever written over another file, so two windows need no turns: each step is one move to a
    /// name that is free, and what a move has taken is looked at afterwards.
    fn put(&self, new: &Path, stop: &AtomicBool) -> Result<Option<String>, String> {
        #[cfg(test)]
        tests::pause("written");
        let replace = self.free()?;
        #[cfg(test)]
        tests::pause("looked");
        if stop.load(Ordering::Relaxed) {
            return Ok(None);
        }
        let old = if replace { self.take()? } else { None };
        #[cfg(test)]
        tests::pause("taken");
        if let Err(e) = patiently(|| attempt::move_new(new, &self.path)) {
            let why = match e.kind() {
                io::ErrorKind::AlreadyExists => self.taken(),
                _ => self.said(e),
            };
            return Err(why + &old.map_or_else(String::new, |old| self.back(&old.file)));
        }
        #[cfg(test)]
        tests::pause("placed");
        Ok(Some(old.map_or_else(String::new, |old| removed(&old.file))))
    }

    /// Takes the file that has the name now out of the way. It stays there only if it is the one that the
    /// person agreed to, and nobody writes in it until it is gone.
    fn take(&self) -> Result<Option<Old>, String> {
        let file = self.beside("replaced")?;
        match attempt::move_new(&self.path, &file) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(self.said(e)),
        }
        match patiently(|| unwritten(&file)) {
            Ok(_held) if there(&file) == self.old => Ok(Some(Old { file, _held })),
            Ok(_) => Err(self.another() + &self.back(&file)),
            Err(e) => {
                let back = self.back(&file);
                let why = if in_use(&e) {
                    self.open_elsewhere()
                } else {
                    self.said(e)
                };
                Err(why + &back)
            }
        }
    }

    /// Gives a file its name back, unless another one has it by now.
    fn back(&self, old: &Path) -> String {
        match patiently(|| attempt::move_new(old, &self.path)) {
            Ok(()) => String::new(),
            Err(_) => format!(" The file that was there is kept as {}.", name(old)),
        }
    }
}

/// The page that is being replaced, under its other name.
struct Old {
    file: PathBuf,
    _held: File,
}

/// Opens a file so that nobody can write in it. It can still be moved and removed. This fails while
/// somebody has it open for writing, whose next words would be lost with it.
fn unwritten(file: &Path) -> io::Result<File> {
    let mut options = File::options();
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt as _;
        // FILE_SHARE_READ and FILE_SHARE_DELETE.
        options.share_mode(0x1 | 0x4);
    }
    options.read(true).open(file)
}

fn name(path: &Path) -> String {
    let name = path.file_name().unwrap_or_default();
    name.to_string_lossy().into_owned()
}

/// A check for viruses or an index can have a new file open for a moment.
fn patiently<T>(step: impl Fn() -> io::Result<T>) -> io::Result<T> {
    use io::ErrorKind::{AlreadyExists, NotFound};
    let end = Instant::now() + Duration::from_secs(2);
    loop {
        match step() {
            Err(e) if !matches!(e.kind(), AlreadyExists | NotFound) && Instant::now() < end => {
                std::thread::sleep(Duration::from_millis(20));
            }
            result => return result,
        }
    }
}

/// Removes a file of ours, or says that it is still there.
fn removed(file: &Path) -> String {
    match patiently(|| fs::remove_file(file)) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => {
            format!(" {} is left in the folder. You can delete it.", name(file))
        }
        _ => String::new(),
    }
}

/// Whether another program keeps a file from being replaced. Windows itself says only that access is denied.
#[cfg(windows)]
fn held(path: &Path) -> bool {
    use std::os::windows::fs::OpenOptionsExt as _;
    // DELETE, which a new file in its place needs.
    let file = File::options().access_mode(0x1_0000).open(path);
    file.is_err_and(|e| in_use(&e))
}

/// ERROR_SHARING_VIOLATION.
fn in_use(e: &io::Error) -> bool {
    cfg!(windows) && e.raw_os_error() == Some(32)
}

#[cfg(not(windows))]
fn held(_: &Path) -> bool {
    false
}

#[cfg(test)]
#[path = "save_tests.rs"]
mod tests;

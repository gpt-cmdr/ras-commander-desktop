//! Puts a report in its place, whole or not at all. It takes the place of no file but the one that the
//! person agreed to.
use crate::attempt::{self, Mark};
use std::fs::{self, File};
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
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
        let name = self.path.file_name().unwrap_or_default();
        name.to_string_lossy().into_owned()
    }

    /// Whether there is a file to replace, or what is against this name.
    pub fn free(&self) -> Result<bool, String> {
        if self.name().encode_utf16().count() > 255 {
            return Err("The name is too long. Choose a shorter one.".into());
        }
        if self.path.symlink_metadata().is_err() {
            return Ok(false);
        }
        match self.old {
            None => Err(self.taken()),
            Some(_) if there(&self.path) == self.old => Ok(true),
            Some(_) => Err(format!(
                "{} is there already, and it isn't the file that you chose to replace. Choose another name.",
                self.name()
            )),
        }
    }

    fn taken(&self) -> String {
        format!("{} is there already. Choose another name.", self.name())
    }

    /// Why a report wasn't saved, in one sentence.
    fn said(&self, e: io::Error) -> String {
        if held(&self.path) {
            return format!(
                "The report wasn't saved: another program has {} open. Close it there, or choose another name.",
                self.name()
            );
        }
        format!("The report wasn't saved. {}", attempt::reason(e))
    }

    pub fn save(&self, html: &str) -> Result<(), String> {
        self.free()?;
        let said = |e| self.said(e);
        let random = attempt::random().map_err(|e| said(io::Error::other(e.to_string())))?;
        let name = format!("unfinished report {:08x}.tmp", random as u32);
        let new = self.path.with_file_name(name);
        let mut file = File::create_new(&new).map_err(said)?;
        let written = file.write_all(html.as_bytes());
        let written = written.and_then(|()| file.sync_all()).map_err(said);
        drop(file);
        let result = written.and_then(|()| self.put(&new));
        if result.is_err() {
            let _ = fs::remove_file(new);
        }
        result
    }

    fn put(&self, new: &Path) -> Result<(), String> {
        #[cfg(test)]
        tests::pause("written");
        // Two windows that may replace the same file take turns. The second one finds another file.
        let _turn = self.old.map(|_| self.turn()).transpose()?;
        let replace = self.free()?;
        #[cfg(test)]
        tests::pause("looked");
        if replace {
            return fs::rename(new, &self.path).map_err(|e| self.said(e));
        }
        attempt::move_new(new, &self.path).map_err(|e| match e.kind() {
            io::ErrorKind::AlreadyExists => self.taken(),
            _ => self.said(e),
        })
    }

    fn turn(&self) -> Result<File, String> {
        let end = Instant::now() + Duration::from_secs(5);
        let folder = self.path.parent().unwrap_or(Path::new("."));
        loop {
            match attempt::alone(folder) {
                Ok(turn) => return Ok(turn),
                Err(_) if Instant::now() < end => std::thread::sleep(Duration::from_millis(20)),
                Err(_) => {
                    return Err("Another report is being saved in this folder. Try again.".into());
                }
            }
        }
    }
}

/// Whether another program keeps a file from being replaced. Windows itself says only that access is denied.
#[cfg(windows)]
fn held(path: &Path) -> bool {
    use std::os::windows::fs::OpenOptionsExt as _;
    // DELETE, which a new file in its place needs, and ERROR_SHARING_VIOLATION.
    let file = File::options().access_mode(0x1_0000).open(path);
    file.is_err_and(|e| e.raw_os_error() == Some(32))
}

#[cfg(not(windows))]
fn held(_: &Path) -> bool {
    false
}

#[cfg(test)]
#[path = "save_tests.rs"]
mod tests;

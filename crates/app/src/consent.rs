//! What lets something out of this computer: agent access and the street map. Each is on exactly while
//! its empty file is there, beside the settings. Only a click makes one, so nothing that is saved,
//! merged or repaired can turn one on. `street_map` and `no_street_map` in the settings are from earlier
//! versions, which asked in another way, and say nothing any more.

use super::settings::Settings;
use super::{App, Notice};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

/// The name of the file, and what it is called in the window.
pub(super) struct Consent(&'static str, &'static str);

pub(super) const AGENT_ACCESS: Consent = Consent("agent-access", "Agent access");
pub(super) const STREET_MAP: Consent = Consent("street-map", "The street map");

impl Consent {
    fn file(&self, settings: &Settings) -> Option<PathBuf> {
        let settings = settings.file.as_ref()?;
        Some(settings.with_file_name("on").join(self.0))
    }

    pub(super) fn is_on(&self, settings: &Settings) -> bool {
        self.file(settings).is_some_and(|f| f.is_file())
    }
}

impl App {
    /// A click on one of the two. `act` does it in this window and tells whether it is on then. Off
    /// counts for the next start before anything else is done.
    pub(super) fn consents(&mut self, to: Consent, on: bool, act: impl FnOnce(&mut Self) -> bool) {
        let file = to.file(&self.settings);
        let mut kept = Ok(());
        if let Some(file) = file.as_ref().filter(|_| !on) {
            kept = delete(file);
        }
        if act(self)
            && let Some(file) = file.as_ref().filter(|_| on)
        {
            kept = make(file);
        }
        let (Err(e), Some(file)) = (kept, file) else {
            return;
        };
        let (what, file) = (to.1, file.display());
        let said = if on {
            format!(
                "{what} is on in this window only and will be off at the next start, because {file} \
                 could not be made: {e}"
            )
        } else {
            format!(
                "{what} is off in this window but will be on at the next start, unless you delete \
                 the file {file}. It could not be deleted: {e}"
            )
        };
        self.report(Notice::General, said);
    }
}

fn make(file: &Path) -> std::io::Result<()> {
    if file.is_file() {
        return Ok(());
    }
    std::fs::create_dir_all(file.parent().unwrap_or(file))?;
    std::fs::File::create(file).map(drop)
}

fn delete(file: &Path) -> std::io::Result<()> {
    let gone = || match std::fs::remove_file(file) {
        Err(e) if e.kind() != ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    };
    gone().or_else(|_| {
        // Some drives keep a file that is marked as read-only.
        let mut marks = std::fs::metadata(file)?.permissions();
        #[expect(clippy::permissions_set_readonly_false, reason = "it is deleted next")]
        marks.set_readonly(false);
        std::fs::set_permissions(file, marks)?;
        gone()
    })
}

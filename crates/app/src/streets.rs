//! Whether the street map is on. Its tiles tell another server where the model is, so this is not
//! kept with the other choices, but as a file beside them: it is on while that is there. The click
//! makes or deletes it at once, and nothing that is saved later can turn it on again.

use std::io::ErrorKind;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

const SECOND: Duration = Duration::from_secs(1);
/// How long tiles may be asked for after the file was looked for and found.
const COUNTS: Duration = Duration::from_secs(5);

#[derive(Clone, Default)]
pub struct Streets {
    /// Empty without a folder for the choices.
    file: PathBuf,
    /// Until when tiles may be asked for. `None` once it is off.
    until: Arc<Mutex<Option<Instant>>>,
}

fn lock(until: &Mutex<Option<Instant>>) -> MutexGuard<'_, Option<Instant>> {
    until.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Streets {
    pub fn new(file: PathBuf) -> Self {
        let until = Arc::default();
        let new = Self { file, until };
        new.watch(Instant::now());
        new
    }

    pub fn on(&self) -> bool {
        lock(&self.until).is_some_and(|until| Instant::now() < until)
    }

    /// Looks for the file every second, as another window can delete it. The folder can be slow, so
    /// the window doesn't wait for that. Without an answer the street map is off.
    fn watch(&self, until: Instant) {
        *lock(&self.until) = Some(until);
        let (file, until) = (self.file.clone(), Arc::downgrade(&self.until));
        let look = move || {
            let asked = Instant::now();
            let there = file.exists();
            let Some(until) = until.upgrade() else {
                return false;
            };
            let mut until = lock(&until);
            // It can have been turned off here meanwhile.
            *until = until.and(there.then_some(asked + COUNTS));
            until.is_some()
        };
        std::thread::spawn(move || {
            while look() {
                std::thread::sleep(SECOND);
            }
        });
    }

    /// Makes or deletes the file. Where that fails, the choice is for this window only.
    pub fn turn(&mut self, on: bool) -> Result<(), String> {
        // A picture that is being drawn for an agent has the old one.
        *lock(&self.until) = None;
        self.until = Arc::default();
        let unsaved = |so: &str| {
            let text = format!("This choice could not be saved: the street map is {so}.");
            Err(text)
        };
        if !on {
            return match std::fs::remove_file(&self.file) {
                Err(e) if e.kind() != ErrorKind::NotFound => {
                    unsaved("off in this window only, and on again at the next start")
                }
                _ => Ok(()),
            };
        }
        let folder = self.file.parent().map_or(Ok(()), std::fs::create_dir_all);
        let made = folder.and_then(|()| std::fs::write(&self.file, ""));
        if made.is_ok() || self.file.exists() {
            self.watch(Instant::now() + COUNTS);
            return Ok(());
        }
        // Nobody looks for the file, so this ends with the window.
        *lock(&self.until) = Some(Instant::now() + 1_000_000_000 * SECOND);
        unsaved("on only until this window closes")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A network folder can stop answering while another window turns the street map off.
    #[test]
    fn an_old_answer_does_not_keep_the_street_map_on() {
        let streets = Streets::default();
        for (seconds, on) in [(0, true), (3, true), (6, false)] {
            let asked = Instant::now().checked_sub(seconds * SECOND).unwrap();
            *lock(&streets.until) = Some(asked + COUNTS);
            assert_eq!(streets.on(), on, "{seconds} s");
        }
    }
}

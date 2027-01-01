//! DSS and restart files that HEC-RAS writes into its copy of the project, beside the results.

use super::outside::{one_case, shown};
use crate::attempt::{reason, way};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::io::Result;
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

/// Lies beside results when something HEC-RAS wrote with them could not be kept, and says what.
const NOT_KEPT: &str = "not kept.txt";

/// Lies beside results or prepared files when HEC-RAS showed messages while it made them.
const MESSAGES: &str = "messages of HEC-RAS.txt";

/// Lies beside results and says which run they are of ([`super::runs`]).
pub(super) const RUN: &str = "run.json";

/// The size and the time.
type State = (u64, Option<Duration>);

/// Noted with the job, so that a later window can go on with it.
#[derive(Default, Serialize, Deserialize)]
pub(super) struct Extras {
    pub copy: PathBuf,
    /// The files the plans say they write: where in the copy, and the names they have in the project.
    written: HashMap<PathBuf, String>,
    known: HashMap<PathBuf, State>,
    /// What is to lie beside the results of a plan and does not yet: where it is, and where it goes. The next
    /// plan doesn't begin before that, so it is always of one plan.
    #[serde(default)]
    pub late: Vec<(PathBuf, PathBuf)>,
    /// What HEC-RAS showed while it worked on the plan that just ended.
    #[serde(skip)]
    pub messages: Vec<String>,
}

fn is(path: &Path, extension: &str) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case(extension))
}

fn name(path: &Path) -> String {
    let name = path.file_name().unwrap_or_default();
    name.to_string_lossy().into_owned()
}

/// Virus scanners and HEC-RAS itself can still have a file open for a moment.
pub(super) fn patient<T>(mut once: impl FnMut() -> Result<T>) -> Result<T> {
    let mut tries = 0;
    loop {
        match once() {
            // Access denied, in use, or a part of it locked.
            Err(e) if tries < 20 && matches!(e.raw_os_error(), Some(5 | 32 | 33)) => {
                tries += 1;
                std::thread::sleep(Duration::from_millis(100));
            }
            result => return result,
        }
    }
}

/// Moves a file, or copies it: others can have it open for reading.
pub(super) fn take(from: &Path, to: &Path, stays: bool) -> Result<()> {
    // Under its name it is always whole. An earlier window can have been ended on the way.
    let part = to.with_extension("part");
    let _ = fs::remove_file(&part);
    patient(|| {
        if !stays && fs::rename(from, to).is_ok() {
            return Ok(());
        }
        if fs::copy(from, &part)? != fs::metadata(from)?.len() {
            return Err(std::io::ErrorKind::UnexpectedEof.into());
        }
        // The first one is removed soon, and the computer can lose its power.
        fs::File::options().write(true).open(&part)?.sync_all()?;
        fs::rename(&part, to)
    })
    .inspect_err(|_| {
        let _ = fs::remove_file(&part);
    })
}

/// Nothing when there is no such file.
fn state(path: &Path) -> Option<State> {
    let about = fs::metadata(path).ok().filter(|a| a.is_file())?;
    let time = about.modified().ok();
    let time = time.and_then(|t| t.duration_since(UNIX_EPOCH).ok());
    Some((about.len(), time))
}

impl Extras {
    /// Before HEC-RAS starts.
    pub fn new(copy: &Path, written: HashMap<PathBuf, String>) -> Self {
        let written = written.into_iter();
        let mut extras = Self {
            copy: copy.to_owned(),
            written: written.map(|(p, name)| (one_case(&p), name)).collect(),
            known: HashMap::new(),
            late: Vec::new(),
            messages: Vec::new(),
        };
        extras.known = extras.now();
        extras
    }

    fn now(&self) -> HashMap<PathBuf, State> {
        let here = fs::read_dir(&self.copy).into_iter().flatten().flatten();
        let here = here.map(|e| one_case(&e.path()));
        here.filter(|p| is(p, "dss") || is(p, "rst"))
            .chain(self.written.keys().cloned())
            .filter_map(|p| state(&p).map(|state| (p, state)))
            .collect()
    }

    /// Leaves out what a plan wrote that failed. It is not a result, and not one of the next plan.
    pub fn skip(&mut self) {
        self.known = self.now();
    }

    /// Keeps what HEC-RAS wrote since the plan before this one. A plan to come may read it, so only
    /// the last one takes it out of the copy. The results count without what can't be kept yet.
    pub fn keep(&mut self, to: &Path, last: bool) -> Result<()> {
        let now = self.now();
        let mut new: Vec<&PathBuf> = now
            .iter()
            // HEC-RAS also touches DSS files it only reads.
            .filter(|(path, state)| match self.known.get(*path) {
                Some(before) => {
                    before != *state && (self.written.contains_key(*path) || is(path, "rst"))
                }
                None => true,
            })
            .map(|(path, _)| path)
            .collect();
        new.sort();
        let mut used = Vec::new();
        for path in new {
            // As written on disk, not in one case.
            let real = path
                .canonicalize()
                .map_or_else(|_| name(path), |p| name(&p));
            let wanted = self.written.get(path).unwrap_or(&real);
            let mut names = std::iter::once(wanted.clone())
                .chain((2..).map(|n| format!("{n}-{wanted}")))
                .map(|n| to.join(n));
            // These are written last.
            let taken = |p: &Path| {
                let same = |own: &str| name(p).eq_ignore_ascii_case(own);
                // A window that was ended on the way can have kept this one, or another of that name.
                let other = state(p).is_some_and(|there| there != now[path]);
                other
                    || used.contains(&one_case(p))
                    || same(NOT_KEPT)
                    || same(MESSAGES)
                    || same(RUN)
            };
            let new = names.find(|p| !taken(p)).unwrap_or_default();
            used.push(one_case(&new));
            self.late.push((path.clone(), new));
        }
        self.known = now;
        let noted = self.bring(!last);
        self.keep_messages(to)?;
        noted
    }

    /// Takes what is late to the results, and writes down beside them what still can't be taken.
    pub fn bring(&mut self, stays: bool) -> Result<()> {
        let Some((_, first)) = self.late.first() else {
            return Ok(());
        };
        let note = first.with_file_name(NOT_KEPT);
        let (copy, folder) = (one_case(&self.copy), shown(&self.copy));
        // Without its drive nobody knows whether something is still there.
        let there = self.copy.parent().is_some_and(Path::is_dir);
        let (mut late, mut waits, mut text) = (self.late.clone(), false, String::new());
        late.retain(|(from, to)| {
            let gone = there && matches!(from.try_exists(), Ok(false));
            // A link can have come into the copy since, and lead even into the project.
            let below = from.strip_prefix(&copy);
            let deep = below.map_or(usize::MAX, |p| p.components().count() + 1);
            let why = match way(from, deep).and_then(|()| take(from, to, stays)) {
                Ok(()) => return false,
                // An earlier window that was ended on the way can have moved it.
                Err(_) if gone && to.is_file() => return false,
                Err(_) if gone => format!("It was in {folder} and is not there any more."),
                Err(e) => {
                    let why = reason(e);
                    let why = why.trim_end_matches('.');
                    format!("{why}. It is still in {folder}. F5 tries again.")
                }
            };
            waits |= !gone;
            text += &format!("{}: {why}\n", name(to));
            true
        });
        match text.as_str() {
            "" => match patient(|| fs::remove_file(&note)) {
                Err(e) if note.is_file() => return Err(e),
                _ => {}
            },
            text => fs::write(&note, text)?,
        }
        self.late = late.into_iter().filter(|_| waits).collect();
        Ok(())
    }

    /// Waits for nothing any more, and returns the copy.
    pub fn leave(&mut self) -> PathBuf {
        for (_, to) in self.late.drain(..) {
            let _ = fs::remove_file(to.with_file_name(NOT_KEPT));
        }
        std::mem::take(&mut self.copy)
    }

    pub fn keep_messages(&self, to: &Path) -> Result<()> {
        if self.messages.is_empty() {
            return Ok(());
        }
        fs::write(to.join(MESSAGES), self.messages.join("\n"))
    }
}

/// The files HEC-RAS wrote with results that it made for this program, such as DSS and restart files.
pub(crate) fn beside(results: &Path) -> Vec<PathBuf> {
    let folder = results.parent().and_then(|p| fs::read_dir(p).ok());
    let files = folder.into_iter().flatten().flatten().map(|e| e.path());
    let ours = |p: &PathBuf| {
        let extension = p.extension().unwrap_or_default().to_string_lossy();
        let numbered = matches!(extension.as_bytes(), [b'b' | b'B' | b'x' | b'X', n @ ..]
            if n.len() == 2 && n.iter().all(u8::is_ascii_digit));
        numbered
            || p == results
            || [NOT_KEPT, MESSAGES, RUN, crate::snapshots::ERROR_FILE].contains(&name(p).as_str())
    };
    let mut files: Vec<_> = files.filter(|p| !ours(p)).collect();
    files.sort();
    files
}

/// Whether the folder of a run holds more than the notes of this program.
pub(super) fn has_files(folder: &Path) -> bool {
    let files = fs::read_dir(folder).into_iter().flatten().flatten();
    let notes = [NOT_KEPT, RUN, crate::snapshots::ERROR_FILE];
    let mut files = files.map(|e| e.path()).filter(|p| p.is_file());
    files.any(|p| !is(&p, "part") && !notes.contains(&name(&p).as_str()))
}

/// What HEC-RAS wrote with results and could not be kept, with the reason, one in a line.
pub(crate) fn not_kept(results: &Path) -> Option<String> {
    note(results, NOT_KEPT)
}

/// What HEC-RAS showed while it made these results or prepared files, one message in a line.
pub(crate) fn messages(results: &Path) -> Option<String> {
    note(results, MESSAGES)
}

fn note(results: &Path, name: &str) -> Option<String> {
    let text = fs::read_to_string(results.with_file_name(name)).ok()?;
    Some(text.trim_end().to_owned())
}

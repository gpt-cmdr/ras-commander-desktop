//! DSS and restart files that HEC-RAS writes into its copy of the project, beside the results.

use super::outside::one_case;
use crate::attempt::way;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::io::Result;
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

/// Lies beside results when something HEC-RAS wrote with them could not be kept, and says what.
const NOT_KEPT: &str = "not kept.txt";

/// Lies beside results or prepared files when HEC-RAS showed messages while it made them.
pub(super) const MESSAGES: &str = "messages of HEC-RAS.txt";

/// Lies beside results and says which run they are of ([`super::runs`]).
pub(super) const RUN: &str = "run.json";

/// The size and the time.
pub(super) type State = (u64, Option<Duration>);

/// Noted with the job, so that a later window can go on with it.
#[derive(Default, Serialize, Deserialize)]
pub(super) struct Extras {
    pub copy: PathBuf,
    /// The files the plans say they write: where in the copy, and the names they have in the project.
    written: HashMap<PathBuf, String>,
    known: HashMap<PathBuf, State>,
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
    // Under its name it is always whole.
    let part = to.with_extension("part");
    patient(|| {
        if !stays && fs::rename(from, to).is_ok() {
            return Ok(());
        }
        fs::copy(from, &part)?;
        // The first one is removed soon, and the computer can lose its power.
        fs::File::options().write(true).open(&part)?.sync_all()?;
        fs::rename(&part, to)
    })
    .inspect_err(|_| {
        let _ = fs::remove_file(&part);
    })
}

/// Nothing when there is no such file.
pub(super) fn state(path: &Path) -> Option<State> {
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
    /// the last one takes it out of the copy. What can't be kept is written down beside the rest:
    /// the results count without it.
    pub fn keep(&mut self, to: &Path, last: bool) -> Result<()> {
        let now = self.now();
        let copy = one_case(&self.copy);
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
        let mut lost = String::new();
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
            // A link can have come into the copy since, and lead even into the project.
            let below = path.strip_prefix(&copy);
            let deep = below.map_or(usize::MAX, |p| p.components().count() + 1);
            if let Err(e) = way(path, deep).and_then(|()| take(path, &new, !last)) {
                lost.push_str(&format!("{wanted} ({e})\n"));
            }
        }
        self.known = now;
        let noted = match lost.as_str() {
            "" => Ok(()),
            lost => fs::write(to.join(NOT_KEPT), lost),
        };
        self.keep_messages(to)?;
        noted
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

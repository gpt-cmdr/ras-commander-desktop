//! DSS and restart files that HEC-RAS writes into its copy of the project, beside the results.

use super::outside::one_case;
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

/// Moves a file, or copies it. Virus scanners and HEC-RAS itself can still have it open for a moment,
/// and others can have it open for reading.
pub(super) fn take(from: &Path, to: &Path, stays: bool) -> Result<()> {
    // Under its name it is always whole.
    let part = to.with_extension("part");
    let once = || {
        if !stays && fs::rename(from, to).is_ok() {
            return Ok(());
        }
        fs::copy(from, &part)?;
        fs::rename(&part, to)
    };
    let mut tries = 0;
    loop {
        let result = once();
        // Access denied, in use, or a part of it locked.
        let busy = |e: &std::io::Error| matches!(e.raw_os_error(), Some(5 | 32 | 33));
        match result {
            Err(e) if tries < 20 && busy(&e) => {
                tries += 1;
                std::thread::sleep(Duration::from_millis(100));
            }
            Err(e) => {
                let _ = fs::remove_file(&part);
                return Err(e);
            }
            Ok(()) => return Ok(()),
        }
    }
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
            .filter_map(|p| {
                let about = fs::metadata(&p).ok().filter(|a| a.is_file())?;
                let time = about.modified().ok();
                let time = time.and_then(|t| t.duration_since(UNIX_EPOCH).ok());
                Some((p, (about.len(), time)))
            })
            .collect()
    }

    /// Leaves out what a plan wrote that failed. It is not a result, and not one of the next plan.
    pub fn skip(&mut self) {
        self.known = self.now();
    }

    /// Keeps what HEC-RAS wrote since the plan before this one. A plan to come may read it, so only
    /// the last one takes it out of the copy. What can't be kept is written down beside the rest:
    /// the results count without it. A window that was ended meanwhile may have kept some of it.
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
                let other = if last {
                    p.exists()
                } else {
                    used.contains(&one_case(p))
                };
                other || same(NOT_KEPT) || same(MESSAGES) || same(RUN)
            };
            let new = names.find(|p| !taken(p)).unwrap_or_default();
            used.push(one_case(&new));
            if let Err(e) = take(path, &new, !last) {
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
        numbered || p == results || [NOT_KEPT, MESSAGES, RUN].contains(&name(p).as_str())
    };
    let mut files: Vec<_> = files.filter(|p| !ours(p)).collect();
    files.sort();
    files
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

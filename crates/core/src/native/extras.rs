//! DSS and restart files that HEC-RAS writes into its copy of the project, beside the results.

use super::geometry::arrive;
use super::outside::{one_case, shown};
use super::{DEEP, NativeRun, NotKept, Task, make_folder, not_yet, same};
use crate::attempt::{reason, way};
use crate::engine::Status;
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
    /// What is not beside the results of its plan yet, of all plans so far.
    #[serde(default)]
    pub late: Vec<Late>,
    /// Whether everything else has arrived. The notes of earlier versions don't say that.
    #[serde(default)]
    pub noted: bool,
    /// Whether a person was told that files stay in the copy. Nothing is taken out of it then.
    #[serde(default)]
    pub left: bool,
    /// Whether this window has just tried to keep what is late.
    #[serde(skip)]
    pub tried: bool,
    /// What HEC-RAS showed while it worked on the plan that just ended.
    #[serde(skip)]
    pub messages: Vec<String>,
}

/// A file that HEC-RAS wrote with the results of a plan.
#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Late {
    pub from: PathBuf,
    /// Its place in the folder of the run.
    pub to: PathBuf,
    /// As it was when HEC-RAS had finished the plan. Nothing when nobody noted that.
    made: Option<State>,
    /// Why it is not in its place.
    pub why: String,
}

impl Late {
    pub fn name(&self) -> String {
        name(&self.to)
    }

    /// The same, with the reason.
    pub fn text(&self) -> String {
        format!("{} ({})", self.name(), self.why.trim_end_matches('.'))
    }

    /// Whether it is in its place already.
    pub fn there(&self) -> bool {
        match (self.made, self.from.try_exists()) {
            // A window that was ended on the way moved it.
            (Some((_, time)), Ok(false)) => time.is_some() && state(&self.to) == self.made,
            (Some(_), _) => same(&self.from, &self.to),
            (None, _) => self.to.parent().is_some_and(|f| holds(f, &self.from)),
        }
    }

    /// Puts it there. Nothing is replaced, and only what HEC-RAS left is moved.
    fn bring(&self, copy: &Path, stays: bool) -> std::result::Result<(), NotKept> {
        make_folder(self.to.parent().unwrap_or(&self.to))?;
        if self.there() {
            return Ok(());
        }
        let from = shown(&self.from);
        if matches!(self.from.try_exists(), Ok(false)) {
            return Err(NotKept::NotYet(format!(
                "{from}: it is not there any more."
            )));
        }
        if self.made.is_none() {
            return Err(NotKept::NotYet(format!(
                "{from}: an earlier version of this program did not note whether it was kept."
            )));
        }
        // HEC-RAS can still have it open at the first try, and its time is set when that is over.
        if state(&self.from) != self.made && !(self.why.is_empty() && self.as_long()) {
            return Err(NotKept::NotYet(format!(
                "{from}: it was changed after HEC-RAS had finished the plan."
            )));
        }
        // A link can have come into the copy since, and lead even into the project.
        let below = self.from.strip_prefix(copy);
        let deep = below.map_or(usize::MAX, |p| p.components().count() + 1);
        way(&self.from, deep).map_err(|e| not_yet(&self.from, e))?;
        arrive(&self.from, &self.to, stays)
    }

    fn as_long(&self) -> bool {
        let size = |s: Option<State>| s.map(|(size, _)| size);
        size(state(&self.from)) == size(self.made)
    }
}

/// Writes beside the results what of them is late.
pub(super) fn write_down<'a>(folder: &Path, late: impl Iterator<Item = &'a Late>) -> Result<()> {
    let text: String = late.map(|l| l.text() + "\n").collect();
    let note = folder.join(NOT_KEPT);
    if text.is_empty() && !note.exists() {
        return Ok(());
    }
    way(folder, DEEP)?;
    match text.as_str() {
        "" => patient(|| fs::remove_file(&note)),
        text => fs::write(note, text),
    }
}

/// Whether a file with the same in it is in a folder.
fn holds(folder: &Path, file: &Path) -> bool {
    let mut files = fs::read_dir(folder).into_iter().flatten().flatten();
    files.any(|f| same(file, &f.path()))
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
            noted: true,
            ..Self::default()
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
    pub fn skip(&mut self, to: &Path) {
        self.known = self.now();
        self.late.retain(|l| l.to.parent() != Some(to));
    }

    /// Notes what HEC-RAS wrote since the plan before this one, and where that goes.
    pub fn note(&mut self, to: &Path) {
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
        let mut used: Vec<_> = self.late.iter().map(|l| one_case(&l.to)).collect();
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
                used.contains(&one_case(p)) || same(NOT_KEPT) || same(MESSAGES) || same(RUN)
            };
            let new = names.find(|p| !taken(p)).unwrap_or_default();
            used.push(one_case(&new));
            self.late.push(Late {
                from: self.named(path),
                to: new,
                made: Some(now[path]),
                why: String::new(),
            });
        }
        self.known = now;
    }

    /// A file of the copy as a person knows it, not in one case.
    fn named(&self, path: &Path) -> PathBuf {
        let below = path.strip_prefix(one_case(&self.copy));
        let named = below.map_or_else(|_| path.to_owned(), |p| self.copy.join(p));
        let real = path.canonicalize().map(|p| name(&p));
        let real = real.ok().filter(|n| n.eq_ignore_ascii_case(&name(path)));
        real.map_or(named.clone(), |n| named.with_file_name(n))
    }

    /// Notes what may be late of the runs of a job from an earlier version, which did not say what had
    /// arrived. The newest run is the first. What belongs to a plan that failed is no result.
    pub fn look(&mut self, project: &Path, runs: &[NativeRun]) {
        let mut found: Vec<_> = self.now().into_keys().map(|p| self.named(&p)).collect();
        // The project's own were only copied.
        found.retain(|p| {
            let own = p.strip_prefix(&self.copy).map(|p| project.join(p));
            !own.is_ok_and(|own| same(p, &own)) && self.late.iter().all(|l| l.from != *p)
        });
        found.sort();
        if runs.is_empty() && !found.is_empty() {
            // Nobody knows what they are.
            return;
        }
        (self.noted, self.tried) = (true, false);
        let good = |r: &&NativeRun| r.status() == Status::Written && r.task == Task::Compute;
        let good: Vec<&Path> = runs.iter().filter(good).map(|r| &*r.folder).collect();
        let Some((last, others)) = good.split_first() else {
            return;
        };
        found.retain(|p| !others.iter().any(|f| holds(f, p)));
        self.late.extend(found.into_iter().map(|from| Late {
            to: last.join(from.file_name().unwrap_or_default()),
            from,
            made: None,
            why: String::new(),
        }));
    }

    /// Keeps what HEC-RAS wrote since the plan before this one. A plan to come may read it, so only
    /// the last one takes it out of the copy. The results count without what can't be kept yet.
    pub fn keep(&mut self, to: &Path, last: bool) -> Result<()> {
        self.note(to);
        let noted = self.bring(!last, None);
        self.keep_messages(to)?;
        noted
    }

    /// Puts what is late in its place, and writes down beside the results what still isn't there. What
    /// belongs to results that wait themselves comes with them.
    pub fn bring(&mut self, stays: bool, waits: Option<&Path>) -> Result<()> {
        self.tried = true;
        let late = std::mem::take(&mut self.late).into_iter();
        let (with_results, before): (Vec<_>, Vec<_>) =
            late.partition(|l| waits.is_some() && l.to.parent() == waits);
        self.late = with_results;
        for l in &before {
            // Of two plans that wrote into one file, only the later one can have it.
            let shared = before.iter().filter(|o| o.from == l.from).count() > 1;
            if let Err(NotKept::NotYet(why) | NotKept::Useless(why)) =
                l.bring(&self.copy, stays || shared || self.left)
            {
                let mut late = l.clone();
                if l.why.is_empty() && l.as_long() {
                    late.made = state(&l.from);
                }
                late.why = why;
                self.late.push(late);
            }
        }
        let mut noted = Ok(());
        let mut folders: Vec<_> = before.iter().filter_map(|l| l.to.parent()).collect();
        folders.dedup();
        for folder in folders {
            let of = |l: &&Late| l.to.parent() == Some(folder);
            if let Err(e) = write_down(folder, self.late.iter().filter(of)) {
                let why = format!("{}: {}", shown(&folder.join(NOT_KEPT)), reason(e));
                // It would go on saying that they are missing.
                if !self.late.iter().any(|l| of(&l)) {
                    let of = before.iter().filter(of).cloned();
                    self.late.extend(of.map(|l| Late {
                        why: why.clone(),
                        ..l
                    }));
                }
                noted = Err(std::io::Error::other(why));
            }
        }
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

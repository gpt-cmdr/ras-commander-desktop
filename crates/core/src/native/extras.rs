//! DSS and restart files that HEC-RAS writes into its copy of the project, beside the results.

use super::outside::{one_case, shown};
use super::{DEEP, NativeRun, plan_number, same};
use crate::attempt::{move_new, reason, replace_bytes, way};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::io::{ErrorKind, Result};
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

/// Lies beside results when something HEC-RAS wrote with them could not be kept, and says what.
const NOT_KEPT: &str = "not kept.txt";

/// What a person can do about them. The folder stands below it.
const STAYS: &str = "What HEC-RAS wrote is still in the folder below. Copy what you need from there. You \
                     can delete that folder when no plan is running or waiting in HEC-RAS.";

/// Lies beside results or prepared files when HEC-RAS showed messages while it made them.
pub(super) const MESSAGES: &str = "messages of HEC-RAS.txt";

/// Lies beside results and says which run they are of ([`super::runs`]).
pub(super) const RUN: &str = "run.json";

/// The size and the time.
pub(super) type State = (u64, Option<Duration>);
type Files = HashMap<PathBuf, State>;

/// Noted with the job, so that a later window can go on with it.
#[derive(Default, Serialize, Deserialize)]
pub(super) struct Extras {
    pub copy: PathBuf,
    /// The files the plans say they write: where in the copy, and the names they have in the project.
    written: HashMap<PathBuf, String>,
    known: Files,
    /// The same from before HEC-RAS started. The notes of earlier versions don't have it.
    began: Option<Files>,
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

/// Copies a file under a name that is made new. What has that name can be a link to another file.
pub(super) fn copy_new(from: &Path, to: &Path) -> Result<()> {
    fs::remove_file(to).or_else(|e| match e.kind() {
        ErrorKind::NotFound => Ok(()),
        // Somebody can still read what was copied at the last try.
        _ => Err(e),
    })?;
    fs::File::create_new(to)?;
    fs::copy(from, to)?;
    // The first one is removed soon, and the computer can lose its power.
    fs::File::options().write(true).open(to)?.sync_all()
}

/// Moves a file, or copies it: others can have it open for reading. `put` gives it its name.
pub(super) fn take(
    from: &Path,
    to: &Path,
    stays: bool,
    put: fn(&Path, &Path) -> Result<()>,
) -> Result<()> {
    // Under its name it is always whole.
    let part = to.with_extension("part");
    patient(|| {
        if !stays && put(from, to).is_ok() {
            return Ok(());
        }
        copy_new(from, &part)?;
        #[cfg(all(test, windows))]
        super::crash_tests::pause(&format!("part of {}", name(from)), from);
        put(&part, to)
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
            ..Self::default()
        };
        extras.known = extras.now();
        extras.began = Some(extras.known.clone());
        extras
    }

    pub fn now(&self) -> Files {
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

    /// Which of the files that are there `now` HEC-RAS wrote since then.
    fn wrote(&self, now: &Files, since: &Files) -> Vec<PathBuf> {
        // HEC-RAS also touches DSS files it only reads.
        let result = |p: &PathBuf| self.written.contains_key(p) || is(p, "rst");
        let new = now.iter().filter(|(p, state)| {
            let before = since.get(*p);
            before.is_none_or(|before| before != *state && result(p))
        });
        let mut new: Vec<_> = new.map(|(p, _)| p.clone()).collect();
        new.sort();
        new
    }

    /// Whether all that HEC-RAS wrote is with these runs too. The files themselves say so, or nobody.
    pub fn with(&self, now: &Files, runs: &[NativeRun]) -> bool {
        match (fs::read_dir(&self.copy), &self.began) {
            (Err(e), _) => e.kind() == ErrorKind::NotFound,
            (Ok(_), Some(began)) => {
                let mut wrote = self.wrote(now, began).into_iter();
                // One plan's restart file is no proof for that of another.
                let of = |r: &NativeRun, p: &Path| number(p).is_none_or(|n| n == r.plan);
                wrote.all(|p| runs.iter().any(|r| of(r, &p) && holds(&r.folder, &p)))
            }
            (Ok(_), None) => false,
        }
    }

    /// Whether a run says that files are in the copy, or can say so in what can't be read now.
    pub fn named_by(&self, run: &NativeRun) -> bool {
        match fs::read_to_string(run.folder.join(NOT_KEPT)) {
            Ok(told) => told.contains(&shown(&self.copy)),
            Err(e) => e.kind() != ErrorKind::NotFound,
        }
    }

    /// Says beside the results that files are in the copy, and which could not be kept.
    pub fn tell(&self, to: &Path, lost: &str) -> Result<()> {
        let (note, copy) = (to.join(NOT_KEPT), shown(&self.copy));
        let told = match fs::read_to_string(&note) {
            Err(e) if e.kind() == ErrorKind::NotFound => String::new(),
            told => told?,
        };
        if told.contains(&copy) {
            return Ok(());
        }
        way(to, DEEP)?;
        replace_bytes(&note, format!("{told}{lost}{STAYS}\n{copy}\n").as_bytes())
    }

    /// Keeps what HEC-RAS wrote since the plan before this one. A plan to come may read it, so only
    /// the last one takes it out of the copy. The results count without what can't be kept. `again` when
    /// a window was ended after it had begun with this: nobody knows then whose the rest is by now.
    pub fn keep(&mut self, plan: &Path, to: &Path, last: bool, again: bool) -> Result<()> {
        let now = self.now();
        let copy = one_case(&self.copy);
        let mut new = self.wrote(&now, &self.known);
        // One of another plan was written once more since that had ended. It stays where it is.
        new.retain(|p| number(p).is_none_or(|n| n == plan_number(plan)));
        let rest = again && new.iter().any(|p| !holds(to, p));
        if again {
            new.clear();
        }
        let mut lost = String::new();
        let mut used = Vec::new();
        for path in &new {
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
            // A link can have come into the copy since, and lead even into the project.
            let below = path.strip_prefix(&copy);
            let deep = below.map_or(usize::MAX, |p| p.components().count() + 1);
            if let Err(e) = way(path, deep).and_then(|()| take(path, &new, !last, move_new)) {
                let why = match e.raw_os_error() {
                    Some(32 | 33) => "another program has it open".into(),
                    _ => reason(e),
                };
                let why = why.trim_end_matches('.');
                lost.push_str(&format!("{wanted} could not be kept: {why}.\n"));
            }
        }
        self.known = now;
        let noted = match rest || !lost.is_empty() {
            true => self.tell(to, &lost),
            false => Ok(()),
        };
        self.keep_messages(to)?;
        noted
    }

    pub fn keep_messages(&self, to: &Path) -> Result<()> {
        if self.messages.is_empty() {
            return Ok(());
        }
        replace_bytes(&to.join(MESSAGES), self.messages.join("\n").as_bytes())
    }
}

/// The plan in the name of a restart file, such as `p07` in `M.p07.02JAN2000 0000.rst`.
fn number(restart: &Path) -> Option<String> {
    let name = name(restart).to_ascii_lowercase();
    let plan = |s: &&str| s.len() == 3 && s.starts_with('p') && s[1..].parse::<u8>().is_ok();
    let plan = name.rsplit('.').find(plan).filter(|_| is(restart, "rst"));
    plan.map(str::to_owned)
}

/// Whether a file with the same in it is in a folder, and a plan's restart file under its own name. A link
/// can lead back to that very file.
fn holds(folder: &Path, file: &Path) -> bool {
    let files = fs::read_dir(folder).into_iter().flatten().flatten();
    let named = |p: &Path| number(file).is_none() || one_case(p).file_name() == file.file_name();
    let mut files = files.filter(|f| f.file_type().is_ok_and(|t| t.is_file()) && named(&f.path()));
    way(folder, DEEP).is_ok() && files.any(|f| same(file, &f.path()))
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

/// What HEC-RAS wrote with results and could not be kept, with the reason, one in a line, and where it is.
pub(crate) fn not_kept(results: &Path) -> Option<String> {
    let note = results.with_file_name(NOT_KEPT);
    match fs::read_to_string(&note) {
        Ok(text) => Some(text.trim_end().to_owned()),
        Err(e) if e.kind() == ErrorKind::NotFound => None,
        // Something is missing then, and nobody knows what.
        Err(e) => Some(format!(
            "Not everything that HEC-RAS wrote could be kept. What is missing stands in a file that can't \
             be read now: {}. Press F5 to try again.\n{}",
            reason(e).trim_end_matches('.'),
            shown(&note)
        )),
    }
}

/// What HEC-RAS showed while it made these results or prepared files, one message in a line.
pub(crate) fn messages(results: &Path) -> Option<String> {
    let text = fs::read_to_string(results.with_file_name(MESSAGES)).ok()?;
    Some(text.trim_end().to_owned())
}

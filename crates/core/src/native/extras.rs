//! DSS and restart files that HEC-RAS writes into its copy of the project, beside the results.

use super::outside::one_case;
use std::collections::HashMap;
use std::fs;
use std::io::Result;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

type State = (u64, Option<SystemTime>);

pub(super) struct Extras {
    pub copy: PathBuf,
    /// The files the plans say they write: where in the copy, and the names they have in the project.
    written: HashMap<PathBuf, String>,
    known: HashMap<PathBuf, State>,
}

fn is(path: &Path, extension: &str) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case(extension))
}

fn name(path: &Path) -> String {
    let name = path.file_name().unwrap_or_default();
    name.to_string_lossy().into_owned()
}

impl Extras {
    /// Before HEC-RAS starts.
    pub fn new(copy: &Path, project: &Path, written: HashMap<PathBuf, String>) -> Self {
        let mut written: HashMap<_, _> = written
            .into_iter()
            .map(|(path, name)| (one_case(&path), name))
            .collect();
        // This is what `DSS File=dss` means.
        let own = name(&project.with_extension("dss"));
        written.entry(one_case(&copy.join(&own))).or_insert(own);
        let mut extras = Self {
            copy: copy.to_owned(),
            written,
            known: HashMap::new(),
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
                Some((p, (about.len(), about.modified().ok())))
            })
            .collect()
    }

    /// Keeps what HEC-RAS wrote since the plan before this one. A plan to come may read it, so only
    /// the last one takes it out of the copy.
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
        for path in new {
            // As written on disk, not in one case.
            let real = path
                .canonicalize()
                .map_or_else(|_| name(path), |p| name(&p));
            let name = self.written.get(path).unwrap_or(&real);
            let mut names = std::iter::once(name.clone())
                .chain((2..).map(|n| format!("{n}-{name}")))
                .map(|n| to.join(n));
            let new = names.find(|p| !p.exists()).unwrap_or_default();
            if last {
                fs::rename(path, new)?;
            } else {
                fs::copy(path, new)?;
            }
        }
        self.known = now;
        Ok(())
    }
}

/// The DSS and restart files kept with results that HEC-RAS made for this program.
pub(crate) fn beside(results: &Path) -> Vec<PathBuf> {
    let folder = results.parent().and_then(|p| fs::read_dir(p).ok());
    let files = folder.into_iter().flatten().flatten().map(|e| e.path());
    let mut files: Vec<_> = files.filter(|p| is(p, "dss") || is(p, "rst")).collect();
    files.sort();
    files
}

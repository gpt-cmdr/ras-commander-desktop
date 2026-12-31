//! What HEC-RAS computed for this program, as a list of runs.

use super::{STOPPED, extras, made_dir, new_name, plan_number};
use crate::engine::{Status, stamp};
use crate::prepared;
use serde::{Deserialize, Serialize};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

const FILE: &str = extras::RUN;

/// A plan that HEC-RAS computed, or failed to. Kept as `run.json` beside the results.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NativeRun {
    schema: String,
    /// `p04`
    pub plan: String,
    /// The version. Empty for results from before this was kept.
    pub hec_ras: String,
    /// Milliseconds since 1970.
    pub started_ms: u64,
    /// When the project was copied for it: milliseconds since 1970. Later edits are not in it.
    pub read_ms: u64,
    pub seconds: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result_sha256: Option<[u8; 32]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result_hash_issue: Option<crate::validate::HashIssue>,
    /// Why it made no results.
    error: Option<String>,
    /// Its results file, when all of it is there.
    #[serde(skip)]
    pub output: Option<PathBuf>,
    /// Why the results file that is there does not count.
    #[serde(skip)]
    not_read: Option<String>,
    /// What HEC-RAS showed meanwhile, one message in a line.
    #[serde(skip)]
    pub messages: Option<String>,
    /// What else it wrote that could not be kept, one in a line.
    #[serde(skip)]
    pub not_kept: Option<String>,
    #[serde(skip)]
    pub snapshot_error: Option<String>,
    #[serde(skip)]
    pub folder: PathBuf,
}

pub(super) fn now_ms() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.map_or(0, |d| d.as_millis().try_into().unwrap_or(u64::MAX))
}

/// A run that is going on.
pub(super) struct Going {
    run: NativeRun,
    plan: PathBuf,
    since: Instant,
}

impl Going {
    pub fn new(plan: &Path, hec_ras: &str, read_ms: u64) -> Self {
        Self {
            run: NativeRun {
                schema: NativeRun::SCHEMA.into(),
                plan: plan_number(plan),
                hec_ras: hec_ras.into(),
                started_ms: now_ms(),
                read_ms,
                seconds: None,
                result_sha256: None,
                result_hash_issue: None,
                error: None,
                output: None,
                not_read: None,
                messages: None,
                not_kept: None,
                snapshot_error: None,
                folder: PathBuf::new(),
            },
            plan: plan.to_owned(),
            since: Instant::now(),
        }
    }

    /// Keeps a run that made no results, with the reason.
    pub fn failed(&self, runs_dir: &Path, why: &str) {
        let folder = new_name(runs_dir, &self.plan);
        if std::fs::create_dir(&folder).is_ok() {
            let mut run = self.run.clone();
            run.error = Some(why.into());
            run.seconds = Some(self.since.elapsed().as_secs_f64());
            run.note(&folder);
        }
    }

    pub fn finished(&self, path: &Path, cancel: &std::sync::atomic::AtomicBool) -> NativeRun {
        let mut run = self.run.clone();
        run.seconds = Some(self.since.elapsed().as_secs_f64());
        match crate::validate::result_hash(path, cancel) {
            Ok(digest) => run.result_sha256 = Some(digest),
            Err(issue) => run.result_hash_issue = Some(issue),
        }
        run
    }
}

impl NativeRun {
    pub(crate) const SCHEMA: &str = "ras-commander-desktop-hec-ras-run/v1";

    /// The results count without a record too, so a write failure never fails a run.
    pub(super) fn note(&self, folder: &Path) {
        // Under another name first, so that there is never half a record.
        let part = folder.join("run.json.part");
        if let Ok(text) = serde_json::to_string_pretty(self)
            && std::fs::write(&part, text).is_ok()
        {
            let _ = std::fs::rename(&part, folder.join(FILE));
        }
    }

    pub(crate) fn parse(bytes: &[u8]) -> Option<Self> {
        let run: Self = serde_json::from_slice(bytes).ok()?;
        (run.schema == Self::SCHEMA).then_some(run)
    }

    /// `p04-20261230T172912.867Z`. A plan is computed once at a time, so no two have the same.
    pub fn name(&self) -> String {
        let (second, ms) = (self.started_ms / 1000, self.started_ms % 1000);
        let second = stamp(second);
        format!("{}-{}.{ms:03}Z", self.plan, second.trim_end_matches('Z'))
    }

    pub fn status(&self) -> Status {
        match &self.error {
            None => Status::Written,
            Some(e) if e == STOPPED => Status::Cancelled,
            Some(_) => Status::Failed,
        }
    }

    /// Why there are no results to look at.
    pub fn why(&self) -> Option<&str> {
        let gone = "Its results file is not there any more.";
        let gone = self.output.is_none().then_some(gone);
        let not_read = self.not_read.as_deref();
        self.error.as_deref().or(not_read).or(gone)
    }

    /// The run in a folder, when it is of the project with the file name `stem`: several can be in one
    /// folder, and their runs too.
    fn read(folder: PathBuf, stem: &OsStr) -> Option<Self> {
        let name = folder.file_name()?.to_str()?.to_owned();
        // `M.p04-1798649210867`
        let (plan, ms) = name.rsplit_once('-')?;
        let of = Path::new(plan).file_stem()?;
        if !of.eq_ignore_ascii_case(stem) {
            return None;
        }
        let output = Some(folder.join(format!("{plan}.hdf"))).filter(|p| p.is_file());
        let record = folder.join(FILE);
        let bytes = crate::engine::run_bytes(&record).ok();
        let mut run = match bytes.and_then(|b| Self::parse(&b)) {
            Some(run) => run,
            // Results from before this was kept, or a record that can't be read. Prepared files are no run.
            None if output.is_some() || record.exists() => {
                let ms = ms.parse().ok()?;
                let unknown = "Its run.json can't be read, so nobody knows how it ended.";
                Self {
                    started_ms: ms,
                    error: output.is_none().then(|| unknown.into()),
                    ..Going::new(Path::new(plan), "", ms).run
                }
            }
            None => return None,
        };
        if let Some(results) = &output {
            run.messages = extras::messages(results);
            run.not_kept = extras::not_kept(results);
        }
        // What the files are named after counts, whatever the record says.
        run.plan = plan_number(Path::new(plan));
        run.not_read = output.as_deref().and_then(|p| prepared::whole(p).err());
        run.output = output.filter(|_| run.not_read.is_none());
        run.snapshot_error = crate::snapshots::Store::problem_in(&folder);
        run.folder = folder;
        Some(run)
    }
}

/// What HEC-RAS computed for a project through this program, newest first.
pub fn runs(runs_dir: &Path, project: &Path) -> Vec<NativeRun> {
    let stem = project.file_stem().unwrap_or_default();
    let folders = std::fs::read_dir(made_dir(runs_dir)).into_iter().flatten();
    let folders = folders.flatten().map(|e| e.path());
    let mut runs: Vec<NativeRun> = folders.filter_map(|f| NativeRun::read(f, stem)).collect();
    runs.sort_by(|a, b| b.folder.cmp(&a.folder));
    runs.sort_by_key(|r| std::cmp::Reverse(r.started_ms));
    runs
}

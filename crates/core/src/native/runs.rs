//! What HEC-RAS did for this program, as a list of runs.

use super::{DEEP, STOPPED, Task, companions, extras, made_dir, plan_number};
use crate::attempt::{self, Identity};
use crate::engine::{Status, stamp};
use crate::prepared;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const FILE: &str = extras::RUN;

/// A plan that HEC-RAS computes or prepares, from before it starts. Kept as `run.json` beside the
/// results.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NativeRun {
    schema: String,
    /// `p04`
    pub plan: String,
    #[serde(default)]
    pub task: Task,
    /// Not there in results from before a record began with the run.
    #[serde(default)]
    pub(super) status: Option<Status>,
    /// The version. Empty for results from before this was kept.
    pub hec_ras: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mesh_kept: Option<bool>,
    /// When HEC-RAS began with it, or before that when it was asked for: milliseconds since 1970.
    pub started_ms: u64,
    /// When the project was copied for it: milliseconds since 1970. Later edits are not in it.
    pub read_ms: u64,
    pub seconds: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result_sha256: Option<[u8; 32]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result_hash_issue: Option<crate::validate::HashIssue>,
    /// Why there are no results.
    pub(super) error: Option<String>,
    /// Whether HEC-RAS finished it and a person left its files where they were made. Its status says
    /// failed, which earlier versions of this program know.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(super) left: bool,
    /// The attempt, its computer and its process, and what a later version of this program wrote.
    #[serde(flatten)]
    pub(super) extra: Map<String, Value>,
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
    /// Whether a window looks after it, or this one will.
    #[serde(skip)]
    pub other_window: bool,
    /// Whether HEC-RAS has finished it, and only something in the way of its files keeps them where they
    /// were made.
    #[serde(skip)]
    pub waits: bool,
    /// What of this record could not be saved, and why.
    #[serde(skip)]
    pub unsaved: Option<String>,
}

pub(super) fn now_ms() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.map_or(0, |d| d.as_millis().try_into().unwrap_or(u64::MAX))
}

/// The record in a folder.
pub(super) fn record(folder: &Path) -> Option<NativeRun> {
    let bytes = crate::engine::run_bytes(&folder.join(FILE)).ok()?;
    let mut run = NativeRun::parse(&bytes)?;
    run.folder = folder.to_owned();
    Some(run)
}

/// How it stands with a run, for all that tell a person or an agent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// HEC-RAS has finished it, and something is in the way of its files.
    NotKeptYet,
    /// HEC-RAS has finished it, and a person left its files where they were made. Or the results are there
    /// and another file is not.
    NotKept,
    Ended(Status),
}

impl From<Status> for Outcome {
    fn from(status: Status) -> Self {
        Self::Ended(status)
    }
}

impl NativeRun {
    pub(crate) const SCHEMA: &str = "ras-commander-desktop-hec-ras-run/v1";

    pub(crate) fn parse(bytes: &[u8]) -> Option<Self> {
        let mut run: Self = serde_json::from_slice(bytes).ok()?;
        // An earlier version of this program can have finished the run since, and kept this.
        run.left &= run.status() == Status::Failed;
        (run.schema == Self::SCHEMA).then_some(run)
    }

    fn new(plan: &Path, hec_ras: &str, task: Task, ms: u64) -> Self {
        Self {
            mesh_kept: None,
            schema: Self::SCHEMA.into(),
            plan: plan_number(plan),
            task,
            status: None,
            hec_ras: hec_ras.into(),
            started_ms: ms,
            read_ms: ms,
            seconds: None,
            result_sha256: None,
            result_hash_issue: None,
            error: None,
            left: false,
            extra: Map::new(),
            output: None,
            not_read: None,
            messages: None,
            not_kept: None,
            snapshot_error: None,
            folder: PathBuf::new(),
            other_window: false,
            waits: false,
            unsaved: None,
        }
    }

    pub(super) fn starting(
        plan: &Path,
        hec_ras: &str,
        task: Task,
        attempt: &str,
        computer: &str,
    ) -> Self {
        let mut run = Self::new(plan, hec_ras, task, now_ms());
        run.status = Some(Status::Starting);
        // What an earlier version of this program says about it.
        run.error = Some(attempt::UNKNOWN.into());
        run.extra.insert("attempt".into(), json!(attempt));
        run.extra.insert("computer".into(), json!(computer));
        run
    }

    pub(super) fn process(&mut self, id: &Identity) {
        self.extra.insert("pid".into(), json!(id.pid));
        self.extra.insert("created".into(), json!(id.created));
        self.extra.insert("program".into(), json!(id.program));
    }

    /// A window that takes over hears of the start again, also when the end is in the record.
    pub(super) fn running(&mut self, ms: u64) {
        if !self.extra.contains_key("ended") {
            (self.status, self.started_ms) = (Some(Status::Running), ms);
        }
    }

    pub(super) fn end(&mut self, status: Status, why: Option<&str>, ms: Option<u64>) {
        self.status = Some(status);
        self.error = why.map(Into::into);
        self.left = false;
        self.seconds = ms.map(|ms| ms.saturating_sub(self.started_ms) as f64 / 1000.0);
        self.extra.insert("ended".into(), json!(true));
    }

    pub(super) fn settled(&mut self) {
        self.end(Status::Unknown, Some(attempt::SETTLED), None);
        let now = now_ms() / 1000;
        self.extra
            .insert("settled_by_person_unix".into(), json!(now));
    }

    pub(super) fn attempt(&self) -> Option<&str> {
        self.extra.get("attempt")?.as_str()
    }

    /// Whether it is of the job with this number.
    pub fn is_of(&self, job: &str) -> bool {
        !job.is_empty() && self.attempt().is_some_and(|a| a.starts_with(job))
    }

    pub(super) fn computer(&self) -> Option<&str> {
        self.extra.get("computer")?.as_str()
    }

    /// Whether nobody has said how it ended, so that it may still be going.
    pub fn unresolved(&self) -> bool {
        self.status == Some(Status::Unknown)
            && !self.waits
            && self.attempt().is_some()
            && !self.extra.contains_key("ended")
    }

    pub fn recorded_inputs(&self) -> bool {
        self.extra.contains_key("model_files")
    }
    pub fn same_model(&self, model: &crate::native::Texts) -> Option<Result<(), String>> {
        model.matches(&self.extra)
    }

    pub fn same_attempt(&self, other: &Self) -> bool {
        self.folder == other.folder && self.attempt() == other.attempt()
    }

    /// `p04-20261230T172912.867Z`. A plan is computed once at a time, so no two have the same.
    pub fn name(&self) -> String {
        let (second, ms) = (self.started_ms / 1000, self.started_ms % 1000);
        let second = stamp(second);
        format!("{}-{}.{ms:03}Z", self.plan, second.trim_end_matches('Z'))
    }

    pub fn status(&self) -> Status {
        match (self.status, &self.error) {
            (Some(status), _) => status,
            (None, None) => Status::Written,
            (None, Some(e)) if e == STOPPED => Status::Cancelled,
            (None, Some(_)) => Status::Failed,
        }
    }

    pub fn outcome(&self) -> Outcome {
        match self.status() {
            _ if self.waits => Outcome::NotKeptYet,
            _ if self.left => Outcome::NotKept,
            Status::Written if self.not_kept.is_some() => Outcome::NotKept,
            status => status.into(),
        }
    }

    /// Why there are no results to look at.
    pub fn why(&self) -> Option<&str> {
        let gone = "Its results file is not there any more.";
        let gone = self.output.is_none().then_some(gone);
        let not_read = self.not_read.as_deref();
        self.error.as_deref().or(not_read).or(gone)
    }

    /// The same as its folder has it now.
    pub(super) fn again(&self) -> Option<Self> {
        let name = self.folder.file_name()?.to_str()?;
        let stem = Path::new(name.rsplit_once('-')?.0).file_stem()?;
        Self::read(self.folder.clone(), stem)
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
        let there = |e: &str| Some(folder.join(format!("{plan}{e}"))).filter(|p| p.is_file());
        let output = there(".hdf");
        let not_read = output.as_deref().and_then(|p| prepared::whole(p).err());
        let whole = output.is_some() && not_read.is_none();
        let mut run = match record(&folder) {
            Some(run) => run,
            // Results from before this was kept, or a record that can't be read. Prepared files are no run.
            None if output.is_some() || folder.join(FILE).exists() => {
                let mut run = Self::new(Path::new(plan), "", Task::Compute, ms.parse().ok()?);
                if folder.join(FILE).exists() && !whole {
                    let why = "The record of this run can't be read, so nobody knows how it ended.";
                    (run.status, run.error) = (Some(Status::Unknown), Some(why.into()));
                }
                run
            }
            None => return None,
        };
        if matches!(run.status, Some(Status::Starting | Status::Running)) {
            // The results come last, so they count although the record doesn't say it yet.
            let good = match run.task {
                // Only the complete record can tie a geometry file to its inputs.
                Task::Geometry => false,
                Task::Prepare => there(".tmp.hdf").is_some_and(|made| {
                    let project = folder.ancestors().nth(DEEP);
                    companions(&folder, &project.unwrap_or(&folder).join(plan))
                        .is_ok_and(|c| prepared::problem(&made, &c).is_none())
                }),
                Task::Compute => whole,
            };
            (run.status, run.error) = match good {
                true => (Some(Status::Written), None),
                false => (Some(Status::Unknown), Some(attempt::UNKNOWN.into())),
            };
        }
        if let Some(results) = &output {
            run.messages = extras::messages(results);
        }
        run.not_kept = extras::not_kept(&folder.join(FILE));
        // What the files are named after counts, whatever the record says.
        run.plan = plan_number(Path::new(plan));
        // A file that was put there is not the results of a run that has none.
        run.output = output.filter(|_| whole && run.status() != Status::Failed);
        run.not_read = not_read;
        run.snapshot_error = crate::snapshots::Store::problem_in(&folder);
        run.folder = folder;
        Some(run)
    }
}

/// What HEC-RAS did for a project through this program, newest first. Prepared files and geometry tables
/// are among them: only [`super::look`] knows whether they wait for something.
pub fn runs(runs_dir: &Path, project: &Path) -> Vec<NativeRun> {
    let stem = project.file_stem().unwrap_or_default();
    let folders = std::fs::read_dir(made_dir(runs_dir)).into_iter().flatten();
    let folders = folders.flatten().map(|e| e.path());
    let mut runs: Vec<_> = folders.filter_map(|f| NativeRun::read(f, stem)).collect();
    runs.sort_by(|a, b| b.folder.cmp(&a.folder));
    runs.sort_by_key(|r| std::cmp::Reverse(r.started_ms));
    runs
}

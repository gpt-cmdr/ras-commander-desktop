//! What HEC-RAS computed for this program, as a list of runs.

use super::{extras, made_dir, plan_number};
use crate::engine::stamp;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

const FILE: &str = extras::RUN;
const SCHEMA: &str = "ras-commander-desktop-hec-ras-run/v1";

/// A plan that HEC-RAS computed, or failed to. Kept as `run.json` beside the results.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NativeRun {
    schema: String,
    /// `p04`
    pub plan: String,
    /// The version. Empty for results from before this was kept.
    pub hec_ras: String,
    pub started_unix: u64,
    /// When the project was copied for it: milliseconds since 1970. Later edits are not in it.
    pub read_ms: u64,
    pub seconds: Option<f64>,
    /// Why there are no results.
    pub error: Option<String>,
    #[serde(skip)]
    pub output: Option<PathBuf>,
    /// What HEC-RAS showed meanwhile, one message in a line.
    #[serde(skip)]
    pub messages: Option<String>,
    /// What else it wrote that could not be kept, one in a line.
    #[serde(skip)]
    pub not_kept: Option<String>,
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
    since: Instant,
}

impl Going {
    pub fn new(plan: &Path, hec_ras: &str, read_ms: u64) -> Self {
        Self {
            run: NativeRun {
                schema: SCHEMA.into(),
                plan: plan_number(plan),
                hec_ras: hec_ras.into(),
                started_unix: now_ms() / 1000,
                read_ms,
                seconds: None,
                error: None,
                output: None,
                messages: None,
                not_kept: None,
                folder: PathBuf::new(),
            },
            since: Instant::now(),
        }
    }

    /// Writes down how it ended. The results count without this too, so it never fails a run.
    pub fn note(&self, folder: &Path, error: Option<&str>) {
        let run = NativeRun {
            seconds: Some(self.since.elapsed().as_secs_f64()),
            error: error.map(Into::into),
            ..self.run.clone()
        };
        if let Ok(text) = serde_json::to_string_pretty(&run) {
            let _ = std::fs::write(folder.join(FILE), text);
        }
    }
}

impl NativeRun {
    /// The name an agent asks for it by.
    pub fn name(&self) -> String {
        format!("{}-{}", self.plan, stamp(self.started_unix))
    }

    fn read(folder: PathBuf) -> Option<Self> {
        let name = folder.file_name()?.to_str()?.to_owned();
        // `M.p04-1798649210867`
        let (plan, ms) = name.rsplit_once('-')?;
        let output = Some(folder.join(format!("{plan}.hdf"))).filter(|p| p.is_file());
        let text = std::fs::read_to_string(folder.join(FILE)).ok();
        let kept = text.and_then(|t| serde_json::from_str(&t).ok());
        let mut run: Self = match kept {
            Some(run) => run,
            // Results from before this was kept.
            None => {
                let ms = ms.parse().ok()?;
                output.as_ref()?;
                Self {
                    started_unix: ms / 1000,
                    ..Going::new(Path::new(plan), "", ms).run
                }
            }
        };
        if let Some(results) = &output {
            run.messages = extras::messages(results);
            run.not_kept = extras::not_kept(results);
        }
        run.output = output;
        run.folder = folder;
        Some(run)
    }
}

/// What HEC-RAS computed for a project through this program, newest first.
pub(crate) fn runs(runs_dir: &Path) -> Vec<NativeRun> {
    let folders = std::fs::read_dir(made_dir(runs_dir)).into_iter().flatten();
    let folders = folders.flatten().map(|e| e.path());
    let mut runs: Vec<NativeRun> = folders.filter_map(NativeRun::read).collect();
    runs.sort_by(|a, b| b.folder.cmp(&a.folder));
    runs.sort_by_key(|r| std::cmp::Reverse(r.started_unix));
    runs
}

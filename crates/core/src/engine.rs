//! Runs the `fast-unsteady` executable.
//!
//! The engine runs as a child process, not as a linked library: a crash or an out-of-memory stays
//! the child's, Cancel can stop it at any time, and the GUI works with any engine build (oneMKL,
//! faer or CUDA) without being rebuilt.

mod recovery;
use crate::attempt::{self, Control, inside, reason, way};
use crate::native::read_to_end;
use crate::progress::{self, Course, Progress, Standing};
use crate::project::Companions;
use crate::refusals;
use crate::stage::{Stage, contents};
#[cfg(windows)]
pub(crate) use recovery::other_solver;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub const EXE_ENV: &str = "FAST_UNSTEADY_EXE";

/// The engine says what it can do without reading any model.
const DESCRIBES_WITHIN: Duration = Duration::from_secs(30);

/// The engine's file name on this platform.
pub fn exe_name() -> String {
    format!("fast-unsteady{}", std::env::consts::EXE_SUFFIX)
}

/// Finds the engine: the environment variable, then beside this program, then `PATH`.
pub fn locate() -> Option<PathBuf> {
    let beside = std::env::current_exe()
        .ok()
        .and_then(|p| Some(p.parent()?.join(exe_name())));
    let on_path = std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).collect::<Vec<_>>())
        .unwrap_or_default()
        .into_iter()
        .map(|dir| dir.join(exe_name()));
    std::env::var_os(EXE_ENV)
        .map(PathBuf::from)
        .into_iter()
        .chain(beside)
        .chain(on_path)
        .find(|p| p.is_file())
}

/// The engine executable and the files it loads when it starts.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Engine {
    pub exe: PathBuf,
    /// Folder of the oneMKL runtime, for a build that uses it. Otherwise it is found on `PATH`.
    pub mkl_dir: Option<PathBuf>,
    /// The CUDA plugin of the GPU solvers. Otherwise it is found beside the engine or on `PATH`.
    pub gpu_plugin: Option<PathBuf>,
}

impl Engine {
    pub fn new(exe: PathBuf) -> Self {
        Self {
            exe,
            ..Self::default()
        }
    }

    fn command(&self) -> Command {
        let exe = &self.exe;
        #[cfg(windows)]
        let long = (exe.as_os_str().len() >= 260)
            .then(|| exe.canonicalize().ok())
            .flatten();
        #[cfg(windows)]
        let exe = long.as_ref().unwrap_or(exe);
        let mut c = Command::new(exe);
        c.stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if let Some(dir) = &self.mkl_dir {
            let path = std::env::var_os("PATH").unwrap_or_default();
            let dirs = std::iter::once(dir.clone()).chain(std::env::split_paths(&path));
            if let Ok(joined) = std::env::join_paths(dirs) {
                c.env("PATH", joined);
            }
        }
        if let Some(plugin) = &self.gpu_plugin {
            c.env("FAST_UNSTEADY_GPU_AMG_LIB", plugin);
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt as _;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            c.creation_flags(CREATE_NO_WINDOW);
        }
        c
    }

    /// Runs a command that writes nothing to its end and reads its JSON. The engine is ended when it
    /// takes longer than `most`, or once nobody wants its answer any more.
    pub(crate) fn ask(
        &self,
        args: &[String],
        most: Duration,
        wanted: &dyn Fn() -> bool,
    ) -> Result<(Option<i32>, Value, String), String> {
        const GONE: &str = "nobody waits for this";
        if !wanted() {
            return Err(GONE.into());
        }
        let mut child = self
            .command()
            .args(args)
            .spawn()
            .map_err(|e| format!("could not start {}: {e}", self.exe.display()))?;
        // Both pipes are read while it works: a full one would stop it.
        let report = read_to_end(child.stdout.take());
        let stderr = read_to_end(child.stderr.take());
        let started = Instant::now();
        let status = loop {
            let why = match child.try_wait() {
                // A program it started can hold the pipes after its own end.
                Ok(Some(status)) if report.is_finished() && stderr.is_finished() => break status,
                Ok(_) if !wanted() => GONE.into(),
                Ok(_) if started.elapsed() > most => {
                    format!(
                        "the engine did not answer within {} seconds",
                        most.as_secs()
                    )
                }
                Ok(_) => {
                    std::thread::sleep(Duration::from_millis(20));
                    continue;
                }
                Err(e) => format!("lost track of the engine: {e}"),
            };
            let _ = child.kill();
            let _ = child.wait();
            return Err(why);
        };
        let report = report.join().unwrap_or_default();
        let report = serde_json::from_str(&report).unwrap_or(Value::Null);
        let mut end = End::default();
        for line in stderr.join().unwrap_or_default().lines() {
            end.add(line);
            end.line();
        }
        Ok((status.code(), report, end.text()))
    }

    /// What this build can do. An engine from before `describe` gives [`Description::unknown`].
    pub fn describe(&self) -> Result<Description, String> {
        let (code, report, stderr) = self.ask(&["describe".into()], DESCRIBES_WITHIN, &|| true)?;
        if code == Some(0) && report["schema"] == "fast-unsteady-describe/v1" {
            return Ok(Description::read(&report));
        }
        // Exit 2 is the engine's own "unknown command".
        if code == Some(2) {
            return Ok(Description::unknown());
        }
        Err(failure_text(&report, &stderr, code))
    }

    /// What no solver runs of a plan that is not prepared yet, from its text file and geometry. Takes a
    /// moment where the preparation can take hours. Writes nothing. Gives up once it is not `wanted`.
    pub fn early_check(
        &self,
        plan: &Path,
        version: Option<Version>,
        wanted: &dyn Fn() -> bool,
    ) -> Result<Early, String> {
        let mut args = vec!["early-check".to_owned(), plan.display().to_string()];
        if let Some(version) = version {
            args.extend(["--ruleset".to_owned(), version.flag().to_owned()]);
        }
        let (code, report, stderr) = self.ask(&args, Duration::MAX, wanted)?;
        if !matches!(code, Some(0 | 3)) || report["schema"] != "fast-unsteady-early-check/v1" {
            return Err(failure_text(&report, &stderr, code));
        }
        Ok(Early {
            refusals: refused(&report),
            geometry_edited_since: report["geometry_edited_since"] == true,
        })
    }

    /// Asks which of the plan's features the engine supports with these choices. Writes nothing. It
    /// reads the plan's whole HDF, which can take minutes, and gives up once it is not `wanted`.
    pub fn assess(
        &self,
        input: &Path,
        choice: &Choice,
        wanted: &dyn Fn() -> bool,
    ) -> Result<Assessment, String> {
        let mut args = vec!["capabilities".to_owned(), input.display().to_string()];
        args.extend(choice.arguments());
        let (code, report, stderr) = self.ask(&args, Duration::MAX, wanted)?;
        let list = |key: &str| {
            serde_json::from_value::<Vec<Feature>>(report[key].clone()).unwrap_or_default()
        };
        // 0 and 4 are "supported" and 3 is a refusal: three answers. Anything else is a failure.
        let supported = match code {
            Some(0 | WITH_OMISSIONS) => true,
            Some(3) => false,
            _ => {
                let failed = || failure_text(&report, &stderr, code);
                let version = unknown_version(&report).ok_or_else(failed)?;
                return Ok(Assessment::refused(version));
            }
        };
        let mut features = list("features");
        if features.is_empty() {
            // A solver that cannot run at all is refused before the plan is looked at.
            features = list("refusals");
        }
        if features.is_empty() {
            return Err(failure_text(&report, &stderr, code));
        }
        let hint = &report["opt_in"];
        let opt_in = (hint["verdict_with_keys"] == "supported").then(|| OptIn {
            keys: strings(&hint["keys"]),
            ruleset: hint["allow_unqualified_ruleset"] == true,
        });
        let (blocking, cleared_too) = blockers(&features, hint);
        Ok(Assessment {
            supported,
            max_threads: thread_limit(&report),
            features,
            blocking,
            cleared_too,
            opt_in,
            differs: known(&hint["known_differences"]),
            looked_at: None,
            not_compared: {
                let listed = report["run_with_warning"].as_array();
                let listed = listed.into_iter().flatten();
                let feature = |w: &Value| Feature {
                    key: w["key"].as_str().unwrap_or_default().into(),
                    detail: w["known"].as_str().unwrap_or_default().into(),
                    support: String::new(),
                };
                listed.map(feature).collect()
            },
            omitted: omissions(&report).collect(),
        })
    }

    /// The answer for one solver, with the user's permissions and the keys that go with it.
    pub fn assess_solver(
        &self,
        input: &Path,
        description: &Description,
        solver: Solver,
        version: Option<Version>,
        opt_ins: &OptIn,
        wanted: &dyn Fn() -> bool,
    ) -> Result<Assessment, String> {
        let choice = Choice {
            solver,
            version,
            opt_in: description.grants(solver, opt_ins),
            follow_ras: false,
        };
        self.assess(input, &choice, wanted)
    }
}

fn thread_limit(row: &Value) -> Option<u64> {
    match row["threading"].as_str()? {
        "single" | "multi" => row["max_threads"].as_u64().filter(|&n| n > 0),
        _ => None,
    }
}

fn strings(value: &Value) -> Vec<String> {
    let items = value.as_array().into_iter().flatten();
    items.filter_map(Value::as_str).map(Into::into).collect()
}

fn refused(report: &Value) -> Vec<Feature> {
    serde_json::from_value(report["refusals"].clone()).unwrap_or_default()
}

/// What comparisons with HEC-RAS showed, by permission.
fn known(value: &Value) -> Vec<(String, String)> {
    let entries = value.as_object().into_iter().flatten();
    entries
        .filter_map(|(key, what)| Some((key.clone(), what.as_str()?.to_owned())))
        .collect()
}

/// The failed check of the HEC-RAS version that made a plan's files, when that is why an engine that
/// is not told a version does not take them.
fn unknown_version(report: &Value) -> Option<Feature> {
    let mut checks = report["validation"].as_array()?.iter();
    let of_version = |c: &&Value| {
        let item = c["item"].as_str().unwrap_or_default();
        c["ok"] == false && item.starts_with("root: File Version")
    };
    let check = checks.find(of_version)?;
    let text = |key: &str| check[key].as_str().unwrap_or_default();
    Some(Feature {
        key: refusals::FILE_VERSION.into(),
        detail: format!("{}: {}", text("item"), text("detail")),
        support: "refused".into(),
    })
}

/// The engine's name for the DSS file with a plan's results. HEC-RAS has every plan ask for it.
const DSS_FILE: &str = "dss_file";

/// An output the plan asks for that the engine does not write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Omission {
    pub what: String,
    /// What exactly, one thing in a line.
    pub detail: String,
    /// Whether every plan asks for it, so that it says nothing about this one.
    pub usual: bool,
}

/// What most plans do without: how the engine's sentence begins, and what it is, before a run and after.
const OFTEN_LEFT_OUT: [(&str, &str); 3] = [
    (
        "fast-unsteady does not write the project DSS output file",
        "the project's DSS file",
    ),
    (
        "fast-unsteady did not write every record of the project DSS output file",
        "some records of the project's DSS file",
    ),
    (
        "fast-unsteady does not produce the detailed computation output",
        "the detailed computation output",
    ),
];

fn omissions(report: &Value) -> impl Iterator<Item = Omission> {
    let entries = report["omitted_outputs"]["entries"].as_array();
    let entries = entries.into_iter().flatten();
    let reason = |e: &Value| e["reason"].as_str().map(str::to_owned);
    // Another output that is left out can be one of those in the HDF.
    let mut reasons = entries.clone().map(reason);
    let whole = |r: Option<String>| r.is_some_and(|r| r.contains("results HDF is not affected"));
    let whole = reasons.all(whole);
    entries.filter_map(move |e| {
        let what = reason(e).or_else(|| e["output"].as_str().map(str::to_owned))?;
        let often = OFTEN_LEFT_OUT
            .iter()
            .find(|(says, _)| what.starts_with(says));
        let detail = strings(&e["detail"]);
        Some(Omission {
            what: match often {
                Some((_, own)) if whole => format!("{own}. The results HDF is complete."),
                Some((_, own)) => format!("{own}."),
                // The field is in the engine's report, which nobody sees here.
                None => what.replace("; `detail` names what is missing", ""),
            },
            detail: detail.join("\n"),
            usual: e["output"] == DSS_FILE,
        })
    })
}

/// Exit code of a run, or an assessment, whose results hold everything but some outputs the plan
/// asks for (a DSS file, for example).
const WITH_OMISSIONS: i32 = 4;

/// One solver as the engine build describes it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SolverInfo {
    /// `None` when the engine is too old to say.
    pub in_build: Option<bool>,
    pub default: bool,
    pub experimental: bool,
    pub two_d_only: bool,
    pub needs_gpu_plugin: bool,
    pub opt_in_keys: Vec<String>,
}

/// The engine's answer to `describe`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Description {
    /// Empty when the engine is too old to say.
    pub version: String,
    solvers: Vec<(Solver, SolverInfo)>,
    /// Whether the engine said that the CUDA plugin loads.
    pub gpu_plugin_loads: bool,
    /// Why the CUDA plugin does not load; `None` when it does, or when the engine did not say.
    pub gpu_plugin_problem: Option<String>,
    /// Whether `solve` takes `--progress`.
    pub progress: bool,
    /// The kinds of model with which it then says something. Versions before 0.7.2 don't name them.
    routes: Option<Vec<String>>,
    all_routes: bool,
    /// The HEC-RAS versions any plan can be run as. Empty for an engine without `--ruleset`.
    pub versions: Vec<Version>,
    /// Whether a plan can be looked at before it is prepared ([`Engine::early_check`]).
    pub early_check: bool,
    /// Whether `solve` takes `--follow-ras-exactly`. Without it such an engine departs from HEC-RAS
    /// where a step does not converge.
    pub follow_ras: bool,
}

/// Whether an engine is of release 0.7 or later. `describe` does not list the flags of `solve`.
fn from_0_7(version: &str) -> bool {
    let mut parts = version.split('.').map(|n| n.parse::<u32>().ok());
    let release = parts.next().flatten().zip(parts.next().flatten());
    release.is_some_and(|r| r >= (0, 7))
}

impl Description {
    fn read(report: &Value) -> Self {
        let solvers = Solver::ALL
            .into_iter()
            .map(|solver| {
                let entries = report["solvers"].as_array();
                let entry = entries
                    .into_iter()
                    .flatten()
                    .find(|e| e["name"] == solver.flag());
                let Some(e) = entry else {
                    let absent = SolverInfo {
                        in_build: Some(false),
                        ..solver.known()
                    };
                    return (solver, absent);
                };
                let info = SolverInfo {
                    in_build: e["in_build"].as_bool(),
                    default: e["default"] == true,
                    experimental: e["experimental"] == true,
                    two_d_only: e["two_d_only"] == true,
                    needs_gpu_plugin: e["needs_gpu_plugin"] == true,
                    opt_in_keys: strings(&e["opt_in_keys"]),
                };
                (solver, info)
            })
            .collect();
        let plugin = &report["gpu_plugin"];
        let version = report["version"].as_str().unwrap_or_default();
        let commands = report["commands"].as_array();
        Self {
            version: version.into(),
            solvers,
            early_check: {
                let mut commands = commands.into_iter().flatten();
                commands.any(|c| c["name"] == "early-check")
            },
            follow_ras: from_0_7(version),
            gpu_plugin_loads: plugin["loads"] == true,
            gpu_plugin_problem: (plugin["loads"] == false).then(|| {
                let detail = plugin["detail"].as_str();
                detail.unwrap_or("the CUDA plugin does not load").into()
            }),
            progress: report["progress_schema"] == progress::SCHEMA,
            all_routes: report["benchmark_primitives"]["progress_all_routes"] == true,
            routes: report["progress_routes"]
                .is_array()
                .then(|| strings(&report["progress_routes"])),
            versions: {
                let listed = report["rulesets"].as_array();
                let has = |v: &Version| {
                    let mut names = listed.into_iter().flatten();
                    names.any(|r| r["name"] == v.flag())
                };
                Version::ALL.into_iter().filter(has).collect()
            },
        }
    }

    /// For an engine without `describe`: what is true of every build, and no more.
    fn unknown() -> Self {
        Self {
            solvers: Solver::ALL.map(|s| (s, s.known())).into(),
            ..Self::default()
        }
    }

    pub fn solver(&self, solver: Solver) -> SolverInfo {
        let found = self.solvers.iter().find(|(s, _)| *s == solver);
        found.map_or_else(|| solver.known(), |(_, info)| info.clone())
    }

    /// What to pass with a solver: the keys the engine wants for the solver itself, which choosing it
    /// grants, and `opt_ins` without the keys that belong to another solver.
    pub fn grants(&self, solver: Solver, opt_ins: &OptIn) -> OptIn {
        let own = self.solver(solver).opt_in_keys;
        let foreign = |key: &String| {
            let mut all = self.solvers.iter();
            !own.contains(key) && all.any(|(_, info)| info.opt_in_keys.contains(key))
        };
        let mut granted = OptIn {
            keys: own.clone(),
            ruleset: false,
        };
        granted.add(&OptIn {
            keys: opt_ins
                .keys
                .iter()
                .filter(|k| !foreign(k))
                .cloned()
                .collect(),
            ruleset: opt_ins.ruleset,
        });
        granted
    }

    /// Whether a run says how far it is, for a plan with these features. `None` when that is not known.
    pub fn reports(&self, features: &[Feature]) -> Option<bool> {
        if !self.progress {
            return Some(false);
        }
        // Some 1D plans have no engine.* feature.
        if self.all_routes {
            return Some(true);
        }
        let routes = features
            .iter()
            .filter_map(|f| f.key.strip_prefix("engine."));
        let routes: Vec<&str> = routes.collect();
        let says = |route: &&str| match &self.routes {
            Some(named) => named.iter().any(|n| n == route),
            None => *route == "2d_diffusion_wave",
        };
        (!routes.is_empty()).then(|| routes.iter().any(says))
    }

    pub fn default_solver(&self) -> Option<Solver> {
        let found = self.solvers.iter().find(|(_, info)| info.default);
        found.map(|(s, _)| *s)
    }
}

/// One plan feature as the engine classifies it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Feature {
    pub key: String,
    #[serde(default)]
    pub detail: String,
    #[serde(default)]
    pub support: String,
}

/// Permission to run something the engine has not qualified against HEC-RAS.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub struct OptIn {
    /// `--allow-unqualified-feature` keys.
    pub keys: Vec<String>,
    /// `--allow-unqualified-ruleset`.
    pub ruleset: bool,
}

impl OptIn {
    pub fn is_empty(&self) -> bool {
        self.keys.is_empty() && !self.ruleset
    }

    /// Whether `self` already grants everything in `other`.
    pub fn covers(&self, other: &Self) -> bool {
        (self.ruleset || !other.ruleset) && other.keys.iter().all(|k| self.keys.contains(k))
    }

    pub fn add(&mut self, other: &Self) {
        for key in &other.keys {
            if !self.keys.contains(key) {
                self.keys.push(key.clone());
            }
        }
        self.ruleset |= other.ruleset;
    }

    /// The names to show.
    pub fn names(&self) -> Vec<String> {
        let ruleset = self
            .ruleset
            .then(|| "the plan's HEC-RAS version".to_owned());
        self.keys.iter().cloned().chain(ruleset).collect()
    }
}

/// The HEC-RAS version whose solver rules a plan is run under.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Version {
    V66,
    V70,
}

impl Version {
    pub const ALL: [Self; 2] = [Self::V66, Self::V70];

    /// The `--ruleset` value.
    pub fn flag(self) -> &'static str {
        match self {
            Self::V66 => "6.6",
            Self::V70 => "7.0",
        }
    }

    /// The release the engine is compared with.
    pub fn release(self) -> &'static str {
        match self {
            Self::V66 => "6.6",
            Self::V70 => "7.0.2",
        }
    }
}

/// The solver, HEC-RAS version and permissions a plan is checked and run with.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Choice {
    pub solver: Solver,
    /// `None` leaves it to the engine, which then runs only plans of the versions it knows.
    pub version: Option<Version>,
    pub opt_in: OptIn,
    /// Accept a time step that does not converge, as HEC-RAS does. It matters to a run only, not to
    /// whether the plan can run.
    pub follow_ras: bool,
}

const FOLLOW_RAS: &str = "--follow-ras-exactly";

impl Choice {
    fn arguments(&self) -> Vec<String> {
        let mut args = vec!["--solver".to_owned(), self.solver.flag().to_owned()];
        for key in &self.opt_in.keys {
            args.extend(["--allow-unqualified-feature".to_owned(), key.clone()]);
        }
        if let Some(version) = self.version {
            args.extend(["--ruleset".to_owned(), version.flag().to_owned()]);
        }
        // Naming the version is the permission to run under it.
        if self.opt_in.ruleset || self.version.is_some() {
            args.push("--allow-unqualified-ruleset".into());
        }
        if self.follow_ras {
            args.push(FOLLOW_RAS.into());
        }
        args
    }
}

/// What can be said against a plan before HEC-RAS has prepared it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Early {
    /// What no solver runs, whatever is permitted. That there is nothing does not say that the plan
    /// can run.
    pub refusals: Vec<Feature>,
    /// The geometry was edited after the file that was looked at was written.
    pub geometry_edited_since: bool,
}

/// The engine's answer to "can you run this plan?".
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Assessment {
    pub supported: bool,
    /// The limit for this solver on this plan. Missing on older engines and uncapped routes.
    pub max_threads: Option<u64>,
    pub features: Vec<Feature>,
    /// What stops the plan: with a permission in `opt_in`, what that permission is for; without
    /// one, what no permission lifts.
    pub blocking: Vec<Feature>,
    /// Also refused, but only because of what is in `blocking`: the same permission clears them.
    pub cleared_too: Vec<Feature>,
    /// The permission with which a refused plan would run.
    pub opt_in: Option<OptIn>,
    /// How far the makers of the engine found results with a permission to be from those of HEC-RAS,
    /// by its key. That was on models of theirs, not on this one.
    pub differs: Vec<(String, String)>,
    /// The [`contents`](crate::stage::contents) of the files it is about, for who asked with them.
    pub looked_at: Option<u64>,
    /// What runs although it is not qualified against HEC-RAS, and what is known of it.
    pub not_compared: Vec<Feature>,
    /// Outputs the plan asks for that a run would leave out.
    pub omitted: Vec<Omission>,
}

impl Assessment {
    pub fn thread_limit(&self, requested: usize) -> Option<u64> {
        self.max_threads.filter(|&n| n < requested as u64)
    }

    /// One that no permission lifts.
    pub fn refused(why: Feature) -> Self {
        Self {
            features: vec![why.clone()],
            blocking: vec![why],
            ..Self::default()
        }
    }

    /// Whether the plan is 1D finite difference only. The engine has one solver for those, and
    /// the choice of linear solver changes nothing.
    pub fn one_solver_only(&self) -> bool {
        let has = |f: &Feature| f.key == "plan.1d_finite_difference";
        self.features.iter().any(has) && !self.features.iter().any(|f| f.key.contains("2d"))
    }
}

/// Splits the refused features into what blocks the plan and what is refused only along with it,
/// from the engine's own trial of its permissions (`hint`). Without that trial all of them block.
fn blockers(features: &[Feature], hint: &Value) -> (Vec<Feature>, Vec<Feature>) {
    let refused: Vec<Feature> = features
        .iter()
        .filter(|f| f.support == "refused")
        .cloned()
        .collect();
    if hint["verdict_with_keys"] != "supported" {
        // Left over with every permission given. The others would not be enough.
        let mut left = serde_json::from_value::<Vec<Feature>>(hint["remaining_refusals"].clone())
            .unwrap_or_default();
        // The 2D engine says why it rejects the plan. That the 1D engine cannot run a 2D plan is
        // then no news.
        if left.iter().any(|f| f.key == "route.model_rejected") {
            left.retain(|f| !refusals::only_2d(f));
        }
        return if left.is_empty() {
            (refused, Vec::new())
        } else {
            (left, Vec::new())
        };
    }
    // A feature goes along with others when every permission it needs is named after one of them.
    let along = |f: &Feature| {
        let needs = strings(&hint["admits"][&f.key]);
        !needs.is_empty()
            && needs
                .iter()
                .all(|k| *k != f.key && refused.iter().any(|r| r.key == *k))
    };
    let (cleared_too, blocking) = refused.iter().cloned().partition(along);
    (blocking, cleared_too)
}

/// The engine's linear solvers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Solver {
    #[default]
    Mkl,
    Faer,
    Amg,
    GpuAmg,
    GpuAmgVram,
}

impl Solver {
    pub const ALL: [Self; 5] = [
        Self::Mkl,
        Self::Faer,
        Self::Amg,
        Self::GpuAmg,
        Self::GpuAmgVram,
    ];

    /// The `--solver` value.
    pub fn flag(self) -> &'static str {
        match self {
            Self::Mkl => "mkl",
            Self::Faer => "faer",
            Self::Amg => "amg",
            Self::GpuAmg => "gpu-amg",
            Self::GpuAmgVram => "gpu-amg-vram",
        }
    }

    pub fn from_flag(flag: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|s| s.flag() == flag)
    }

    /// Its name wherever a person reads it. The engine, its records and agents have [`Self::flag`].
    pub fn label(self) -> &'static str {
        match self {
            Self::Mkl => "Intel MKL",
            Self::Faer => "Pure Rust",
            Self::Amg => "Multigrid",
            Self::GpuAmg => "GPU-assisted",
            Self::GpuAmgVram => "Full GPU",
        }
    }

    /// Its name in a sentence.
    pub fn in_words(self) -> String {
        format!("the {} solver", self.label())
    }

    /// What it does, for the text under the pointer. The command-line word at the end is what support
    /// and the logs know it by.
    pub fn about(self) -> String {
        let does = match self {
            Self::Mkl => {
                "Solves the equations directly on the processor with Intel's math library."
            }
            Self::Faer => {
                "Solves the equations directly on the processor. Written entirely in Rust."
            }
            Self::Amg => {
                "Nears the solution step by step, with the help of coarser groups of cells. Runs on \
                 the processor."
            }
            Self::GpuAmg => {
                "The NVIDIA graphics card solves the large sets of equations, the processor does the \
                 rest."
            }
            Self::GpuAmgVram => {
                "The 2D time steps run on the NVIDIA graphics card. The processor adds structures \
                 and output."
            }
        };
        format!("{does} ({})", self.flag())
    }

    /// What to pick it for, in a few words beside its name.
    pub fn hint(self) -> &'static str {
        match self {
            Self::Mkl => "closest to HEC-RAS in our tests, often slower",
            Self::Faer => "fast, a good choice for most plans",
            Self::Amg => "experimental, for comparisons",
            Self::GpuAmg => "experimental, for large 2D areas",
            Self::GpuAmgVram => "experimental, for very large 2D areas",
        }
    }

    /// What is true of the solver in every engine version.
    fn known(self) -> SolverInfo {
        let gpu = matches!(self, Self::GpuAmg | Self::GpuAmgVram);
        let amg = gpu || self == Self::Amg;
        SolverInfo {
            experimental: amg,
            two_d_only: amg,
            needs_gpu_plugin: gpu,
            ..SolverInfo::default()
        }
    }
}

/// Something a running engine said.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// The file that the engine is about to read, with its size and when it was written.
    Reads(PathBuf, Option<(u64, SystemTime)>),
    Line(String),
    Progress(Progress),
}

fn size_and_time(file: &Path) -> Option<(u64, SystemTime)> {
    let about = std::fs::metadata(file).ok()?;
    Some((about.len(), about.modified().ok()?))
}

#[derive(Debug, Clone)]
pub struct Request {
    pub engine: Engine,
    /// The plan HDF to read.
    pub input: PathBuf,
    /// The files beside it that the engine also reads.
    pub companions: Companions,
    /// Folder the run's own new folder is made in.
    pub runs_dir: PathBuf,
    /// Private folder for this user, never taken from the project.
    pub notes: PathBuf,
    /// `p04`
    pub plan: String,
    pub choice: Choice,
    pub threads: usize,
    /// Whether this engine takes `--progress` ([`Description::progress`]).
    pub progress: bool,
    /// Whether it says something then, for this plan ([`Description::reports`]).
    pub reports: Option<bool>,
    /// The [`contents`](crate::stage::contents) of the files the run was agreed to for. It does not
    /// start with others.
    pub looked_at: Option<u64>,
    /// The model a person agreed to run from Validate, also checked after waiting in the queue.
    pub approved: Option<Arc<crate::native::Texts>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Written,
    Refused,
    Failed,
    Cancelled,
    Starting,
    Running,
    #[serde(other)]
    Unknown,
}

/// What a run did, kept as `run.json` in its folder.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Record {
    #[serde(skip)]
    owner: Option<Arc<std::fs::File>>,
    #[serde(skip)]
    pub other_window: bool,
    #[serde(flatten)]
    extra: serde_json::Map<String, Value>,
    pub schema: String,
    pub status: Status,
    pub plan: String,
    pub engine: PathBuf,
    pub input: PathBuf,
    /// When `input` was written, as this run read it: milliseconds since 1970.
    #[serde(default)]
    pub input_written_ms: Option<u64>,
    pub arguments: Vec<String>,
    pub started_unix: u64,
    pub wall_seconds: Option<f64>,
    pub exit_code: Option<i32>,
    /// The results HDF, for a run that wrote one.
    pub output: Option<PathBuf>,
    /// SHA-256 of the result read under its final name after the solver exited.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result_sha256: Option<[u8; 32]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result_hash_issue: Option<crate::validate::HashIssue>,
    /// Outputs the plan asks for that this run left out.
    #[serde(default)]
    pub omitted: Vec<String>,
    /// What was done to the input for this run, when it was not read as it is.
    #[serde(default)]
    pub prepared: Option<String>,
    /// Why there is no output.
    pub message: Option<String>,
    /// The engine's own JSON report, unchanged.
    pub report: Value,
    #[serde(skip)]
    pub folder: PathBuf,
    /// What of this record could not be saved, and why.
    #[serde(skip)]
    pub unsaved: Option<String>,
}

impl Record {
    pub(crate) fn parse(bytes: &[u8]) -> Option<Self> {
        serde_json::from_slice(bytes).ok()
    }

    /// Only the person at the window can confirm an unaccounted-for run has ended.
    pub fn settle(mut self, notes: &Path) -> Self {
        if self.unresolved() && !self.other_window {
            recovery::refresh(&mut self, notes, true);
        }
        self
    }
    /// Revisit just this attempt on a worker after another window held its lock.
    pub fn recheck(mut self, notes: &Path) -> Self {
        if self.other_window {
            recovery::refresh(&mut self, notes, false);
        }
        self
    }
    pub fn same_model(&self, model: &crate::native::Texts) -> Option<Result<(), String>> {
        model.matches(&self.extra)
    }

    pub fn prepared_hash(&self) -> Option<std::collections::BTreeMap<PathBuf, [u8; 32]>> {
        serde_json::from_value(self.extra.get("prepared_inputs")?.clone()).ok()
    }

    pub fn requested(&self, choice: &Choice, threads: usize) -> bool {
        let mut expected = vec!["--threads".to_string(), threads.max(1).to_string()];
        expected.extend(choice.arguments());
        let args = self
            .arguments
            .strip_suffix(&["--progress".to_owned()])
            .unwrap_or(&self.arguments);
        args.get(4..) == Some(expected.as_slice())
            && self.solver().is_none_or(|s| s == choice.solver.flag())
    }

    pub fn same_attempt(&self, other: &Self) -> bool {
        self.folder == other.folder && self.extra.get("attempt") == other.extra.get("attempt")
    }
    pub fn unresolved(&self) -> bool {
        self.status == Status::Unknown
            && self.extra.contains_key("attempt")
            && !self.extra.contains_key("ended")
    }
    /// The solver that ran, by the engine's own account.
    pub fn solver(&self) -> Option<&str> {
        self.report["engine_report"]["solver"].as_str()
    }

    pub fn engine_version(&self) -> Option<&str> {
        self.report["engine_report"]["version"]
            .as_str()
            .or_else(|| self.report["version"].as_str())
            .or_else(|| {
                self.report["producer"]
                    .as_str()?
                    .strip_prefix("ras-commander-fast-unsteady ")
            })
            .or_else(|| self.extra.get("engine_version")?.as_str())
    }

    /// The solver the run was asked to use.
    pub fn asked(&self) -> Option<&str> {
        let at = self.arguments.iter().position(|a| a == "--solver")?;
        self.arguments.get(at + 1).map(String::as_str)
    }

    pub fn threads(&self) -> Option<u64> {
        let nested = &self.report["engine_report"]["threads"];
        let n = self.report.get("threads").unwrap_or(nested);
        n.as_u64().filter(|&n| n > 0)
    }

    pub(crate) fn solves(&self, key: &str) -> Option<u64> {
        self.report["gpu_delegation"][key]
            .as_u64()
            .or_else(|| self.report["engine_report"]["gpu_amg"][key].as_u64())
    }

    /// Hybrid means at least one solve reached the card. It can mean all of them.
    pub fn execution(&self) -> Option<String> {
        let cpu = self.solves("cpu_delegated_solves");
        let gpu = self.solves("gpu_solves");
        Some(match self.report["execution_backend"].as_str()? {
            "cpu_delegated" => match cpu {
                Some(0) => "No linear systems were solved.".into(),
                Some(1) => "The processor solved the only system.".into(),
                Some(n) => format!("The processor solved all {n} systems."),
                None => "The processor solved every system.".into(),
            },
            "hybrid" => match (cpu, gpu) {
                (Some(0), Some(1)) => "The graphics card solved the only system.".into(),
                (Some(0), Some(n)) => format!("The graphics card solved all {n} systems."),
                (Some(c), Some(g)) => {
                    let s = if c == 1 { "" } else { "s" };
                    format!("The processor solved {c} system{s} and the graphics card solved {g}.")
                }
                _ => "The graphics card solved systems.".into(),
            },
            "gpu" => "The graphics card solved the systems.".into(),
            _ => return None,
        })
    }

    /// The name of the solver that ran, and of the one asked for when that is another. The
    /// engine's 1D finite-difference solver is its own, and small systems of a GPU solver are
    /// solved on the CPU.
    pub fn solver_text(&self) -> Option<String> {
        let name = |word| match Solver::from_flag(word) {
            Some(solver) => solver.label(),
            None if word == "native-skyline" => "the engine's own 1D solver",
            None => word,
        };
        let ran = self.solver()?;
        Some(match self.asked() {
            Some(asked) if asked != ran => format!("{}, asked for {}", name(ran), name(asked)),
            _ => name(ran).to_owned(),
        })
    }

    /// The HEC-RAS version the run was asked to solve as.
    pub fn solved_as(&self) -> Option<Version> {
        let at = self.arguments.iter().position(|a| a == "--ruleset")?;
        let name = self.arguments.get(at + 1)?;
        Version::ALL.into_iter().find(|v| v.flag() == name)
    }

    /// Whether the run was asked to keep the steps that do not converge, as HEC-RAS does.
    pub fn follows_ras(&self) -> bool {
        self.arguments.iter().any(|a| a == FOLLOW_RAS)
    }

    /// How many time steps did not converge and were taken again in smaller pieces. HEC-RAS does not
    /// do that.
    pub fn steps_redone(&self) -> u64 {
        self.step_counts().0.unwrap_or(0)
    }

    /// How many time steps, or pieces of them, were kept although they did not converge.
    pub fn steps_not_converged(&self) -> u64 {
        self.step_counts().1.unwrap_or(0)
    }

    /// Steps done again and steps kept without convergence, when the engine counted them.
    pub fn step_counts(&self) -> (Option<u64>, Option<u64>) {
        let steps = &self.report["engine_report"]["converged_steps"];
        (
            steps["steps_redone"].as_u64(),
            steps["steps_not_converged"].as_u64(),
        )
    }

    /// Seconds spent computing.
    pub fn compute_seconds(&self) -> Option<f64> {
        self.report["engine_report"]["run_s"].as_f64()
    }

    /// How long its parts took, in words.
    pub fn took(&self) -> Option<String> {
        progress::took(&self.report)
    }

    /// The engine's grade of this kind of run against HEC-RAS (`L1` is bitwise, `L2` within
    /// engineering limits). It is a grade of the route, not a check of this model.
    pub fn accuracy_tier(&self) -> Option<&str> {
        self.report["engine_report"]["accuracy_tier"].as_str()
    }

    /// What this run left out, with what every run does.
    pub fn omissions(&self) -> Vec<Omission> {
        omissions(&self.report).collect()
    }

    /// Short warning and the engine's exact description, including every cell number.
    pub fn warnings(&self) -> Vec<(&'static str, Vec<&str>)> {
        let mut warnings: Vec<(&str, Vec<&str>)> = Vec::new();
        let lines = self.report["warnings"].as_array().into_iter().flatten();
        for detail in lines.filter_map(Value::as_str) {
            if self.steps_redone() > 0
                && detail.contains("computation step(s) did not converge and were taken again")
            {
                continue;
            }
            let what = if detail.contains("same cell") && detail.contains("barrel") {
                "One or more culvert barrels carry no water because both ends lie in the same cell."
            } else {
                "The engine reported a warning."
            };
            match warnings.iter_mut().find(|(s, _)| *s == what) {
                Some((_, lines)) if !lines.contains(&detail) => lines.push(detail),
                None => warnings.push((what, vec![detail])),
                _ => {}
            }
        }
        warnings
    }

    /// What the engine refused.
    pub fn refusals(&self) -> Vec<Feature> {
        refused(&self.report)
    }

    /// Unqualified features the run used.
    pub fn unqualified(&self) -> Vec<String> {
        strings(&self.report["unqualified_features_used"])
    }
}

pub(crate) const SCHEMA: &str = "ras-fast-gui-run/v1";

/// When a file was last written, in milliseconds since 1970.
pub fn written_ms(file: &Path) -> Option<u64> {
    let time = std::fs::metadata(file).ok()?.modified().ok()?;
    let ms = time.duration_since(UNIX_EPOCH).ok()?.as_millis();
    u64::try_from(ms).ok()
}

/// A new folder for one run: never an existing one, so no earlier result is replaced.
fn new_folder(req: &Request, unix: u64) -> Result<PathBuf, String> {
    std::fs::create_dir_all(&req.runs_dir)
        .map_err(|e| format!("could not create {}: {e}", req.runs_dir.display()))?;
    inside(&req.runs_dir).map_err(|e| e.to_string())?;
    for n in 0..1000 {
        let suffix = if n == 0 {
            String::new()
        } else {
            format!("-{n}")
        };
        let dir = req
            .runs_dir
            .join(format!("{}-{}{suffix}", req.plan, stamp(unix)));
        match std::fs::create_dir(&dir) {
            Ok(()) => return Ok(dir),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(format!("could not create {}: {e}", dir.display())),
        }
    }
    Err(format!(
        "too many runs in one second in {}",
        req.runs_dir.display()
    ))
}

/// `20261225T143005Z`, by Howard Hinnant's days-to-civil algorithm.
pub fn stamp(unix: u64) -> String {
    let (days, s) = (unix / 86_400, unix % 86_400);
    let z = days + 719_468;
    let era = z / 146_097;
    let doe = z % 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + u64::from(month <= 2);
    format!(
        "{year:04}{month:02}{day:02}T{:02}{:02}{:02}Z",
        s / 3600,
        s % 3600 / 60,
        s % 60
    )
}

/// `<project>.p##.hdf`, the name HEC-RAS and RAS Commander expect.
fn output_name(input: &Path) -> String {
    let name = input
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    match name.to_ascii_lowercase().strip_suffix(".tmp.hdf") {
        Some(stem) => format!("{}.hdf", &name[..stem.len()]),
        None => name,
    }
}

/// Why the engine failed, from its report or else the [`End`] of its log.
fn failure_text(report: &Value, end: &str, code: Option<i32>) -> String {
    // An invalid bundle's report lists its checks; the failed ones say what is wrong.
    let checks: Vec<String> = report["validation"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|c| c["ok"] == json!(false))
        .map(|c| {
            let item = c["item"].as_str().unwrap_or("?");
            let detail = c["detail"].as_str().unwrap_or("");
            if item.contains("File Version") {
                // An engine without `--ruleset`, which runs only plans of the versions it knows.
                let detail = detail.split(';').next().unwrap_or(detail);
                return format!("Model was authored in {detail}, which this engine does not run.");
            }
            refusals::failed_check(item, detail)
        })
        .collect();
    if !checks.is_empty() {
        let mut lines: Vec<String> = Vec::new();
        for check in checks {
            if !lines.contains(&check) {
                lines.push(check);
            }
        }
        return lines.join("\n");
    }
    if !report["error"].is_null() {
        return report["error"].to_string();
    }
    if !end.is_empty() {
        return end.into();
    }
    match code {
        // STATUS_DLL_NOT_FOUND.
        Some(c) if c as u32 == 0xC000_0135 => "Windows could not start the engine because a \
            library it needs was not found. A oneMKL build needs the folder that holds \
            mkl_rt.3.dll: choose its folder in Engine files (at the top, left of Agent access)."
            .into(),
        Some(_) => "The solver stopped without saying why.".into(),
        None => "the engine was stopped by the system".into(),
    }
}

/// The most lines of a running solver's log that are kept in memory. The run's folder has them all.
pub const LOG_LINES: usize = 2000;
/// A longer line is shown in parts.
const LINE_BYTES: usize = 8 << 10;
/// The most lines of the log that are given as the reason why a run failed.
const WHY_LINES: usize = 12;
/// The characters kept of the beginning of such a line, and as many of its end.
const WHY_CHARS: usize = 500;

/// The last lines of a log that say something. Of a very long one the middle is left out.
#[derive(Default)]
struct End {
    lines: VecDeque<String>,
    /// The line that is being added to.
    start: String,
    rest: VecDeque<char>,
    cut: bool,
    /// Whether there is more on it than blanks, also in what was left out.
    says: bool,
}

impl End {
    /// Adds to the last line.
    fn add(&mut self, text: &str) {
        self.says |= !text.trim().is_empty();
        let room = WHY_CHARS.saturating_sub(self.start.chars().count());
        let mut text = text.chars();
        self.start.extend(text.by_ref().take(room));
        for c in text {
            if self.rest.len() == WHY_CHARS {
                self.rest.pop_front();
                self.cut = true;
            }
            self.rest.push_back(c);
        }
    }

    /// Ends the last line.
    fn line(&mut self) {
        let mut line = std::mem::take(&mut self.start);
        if std::mem::take(&mut self.cut) {
            line.push_str(" [...] ");
        }
        line.extend(self.rest.drain(..));
        if !std::mem::take(&mut self.says) {
            return;
        }
        if self.lines.len() == WHY_LINES {
            self.lines.pop_front();
        }
        self.lines.push_back(line.trim_end().into());
    }

    fn text(mut self) -> String {
        self.line();
        Vec::from(self.lines).join("\n")
    }
}

/// How many bytes at the end are the beginning of a character that is not whole yet.
fn unfinished(bytes: &[u8]) -> usize {
    let last = bytes.utf8_chunks().last();
    let open = last.map_or(&[][..], |c| c.invalid());
    let whole = std::str::from_utf8(open).err().and_then(|e| e.error_len());
    if whole.is_none() { open.len() } else { 0 }
}

/// Passes on what the engine says and writes its log to `file` as it comes. Returns the end of the
/// log, and why the file does not have all of it. The engine is heard out when the file cannot be
/// written: it would stop otherwise.
fn listen(
    engine: impl Read,
    mut file: std::io::Result<impl Write>,
    event: impl Fn(Event),
) -> (String, Option<String>) {
    let mut reader = BufReader::new(engine);
    // What was read and not shown. It is a whole line, or else a part of a longer one.
    let mut bytes = Vec::new();
    let mut part = false;
    let mut end = End::default();
    loop {
        let shown = bytes.len();
        let mut rest = reader.by_ref().take((LINE_BYTES - shown) as u64);
        let mut broken = rest.read_until(b'\n', &mut bytes).err();
        let ended = bytes.ends_with(b"\n");
        let mut last = broken.is_some() || !ended && bytes.len() < LINE_BYTES;
        if !ended && !last && !part {
            // Only what comes next tells whether this is the whole line.
            match reader.fill_buf() {
                Ok(more) => last = more.is_empty(),
                Err(e) => (last, broken) = (true, Some(e)),
            }
        }
        if !part
            && broken.is_none()
            && (ended || last)
            && let Ok(line) = std::str::from_utf8(&bytes)
            && let Some(progress) = Progress::parse(line)
        {
            event(Event::Progress(progress));
            bytes.clear();
        }
        if let Ok(f) = &mut file
            && let Err(e) = f.write_all(&bytes[shown.min(bytes.len())..])
        {
            file = Err(e);
        }
        // The next part begins with the character or the line end that this one ends in the middle
        // of.
        let next = match ended || last {
            true => Vec::new(),
            false if bytes.ends_with(b"\r") => bytes.split_off(bytes.len() - 1),
            false => bytes.split_off(bytes.len() - unfinished(&bytes)),
        };
        if !bytes.is_empty() {
            let mut text = String::from_utf8_lossy(&bytes).into_owned();
            if ended {
                text.truncate(text.trim_end().len());
            }
            end.add(&text);
            if ended {
                end.line();
            }
            if !(part && text.is_empty()) {
                event(Event::Line(text));
            }
        }
        part = !ended;
        bytes = next;
        if last {
            let unsaved = file
                .err()
                .map(|e| format!("The solver's log could not be saved. {}", reason(e)));
            let unheard = broken.map(|e| {
                format!("The solver's log is not whole, because it could not be read on: {e}")
            });
            return (end.text(), both(unsaved, unheard));
        }
    }
}

/// Both messages, when there are two.
fn both(a: Option<String>, b: Option<String>) -> Option<String> {
    match (a, b) {
        (Some(a), Some(b)) => Some(format!("{a}\n{b}")),
        (a, b) => a.or(b),
    }
}

/// The unfinished results and what the engine put beside them (`results.partial.*`).
fn partial_files(folder: &Path) -> Vec<PathBuf> {
    let entries = std::fs::read_dir(folder).into_iter().flatten().flatten();
    entries
        .map(|e| e.path())
        .filter(|p| {
            let name = p.file_name().unwrap_or_default().to_string_lossy();
            name == PARTIAL || name.starts_with(&format!("{PARTIAL}."))
        })
        .collect()
}

/// Gives the finished results, and the files the engine put beside them, their lasting names. The
/// results come last: once they have their name, all is in place.
fn name_results(folder: &Path, partial: &Path, output: &Path) -> std::io::Result<()> {
    let name = output.file_name().unwrap_or_default().to_string_lossy();
    for file in partial_files(folder) {
        let old = file.file_name().unwrap_or_default().to_string_lossy();
        if let Some(rest) = old.strip_prefix(PARTIAL).filter(|rest| !rest.is_empty()) {
            std::fs::rename(&file, folder.join(format!("{name}{rest}")))?;
        }
    }
    std::fs::rename(partial, output)
}

const PARTIAL: &str = "results.partial";

/// The record of a run that starts now.
fn begun(req: &Request) -> Record {
    Record {
        owner: None,
        other_window: false,
        extra: Default::default(),
        schema: SCHEMA.into(),
        status: Status::Failed,
        plan: req.plan.clone(),
        engine: req.engine.exe.clone(),
        input: req.input.clone(),
        input_written_ms: None,
        arguments: req.choice.arguments(),
        started_unix: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs()),
        wall_seconds: None,
        exit_code: None,
        output: None,
        result_sha256: None,
        result_hash_issue: None,
        omitted: Vec::new(),
        prepared: None,
        message: None,
        report: Value::Null,
        folder: PathBuf::new(),
        unsaved: None,
    }
}

/// Carries out one run in a new folder of its own, and saves its record and log there. Whatever goes
/// wrong is in the record.
pub fn run(req: &Request, cancel: &AtomicBool, event: impl Fn(Event) + Send + 'static) -> Record {
    run_versioned(req, cancel, event, "")
}

fn run_versioned(
    req: &Request,
    cancel: &AtomicBool,
    event: impl Fn(Event) + Send + 'static,
    version: &str,
) -> Record {
    let _job = match crate::solvers::solver_job(&req.notes) {
        Ok(job) => job,
        Err(e) => {
            let mut record = begun(req);
            record.message = Some(e);
            return record;
        }
    };
    run_observed(req, cancel, event, version, |_| Ok(()))
}

/// A comparison already holds the job slot. Save its link to this run before the child starts.
pub(crate) fn run_observed(
    req: &Request,
    cancel: &AtomicBool,
    event: impl Fn(Event) + Send + 'static,
    version: &str,
    starting: impl FnOnce(&Record) -> Result<(), String>,
) -> Record {
    let mut record = begun(req);
    if !version.is_empty() {
        record.extra.insert("engine_version".into(), json!(version));
    }
    record.input_written_ms = written_ms(&req.input);
    record.folder = match new_folder(req, record.started_unix) {
        Ok(folder) => folder,
        Err(e) => {
            record.message = Some(e);
            return record;
        }
    };
    #[cfg(all(test, windows))]
    crash_tests::pause("before", req);
    if let Err(e) = starting(&record).and_then(|()| solve(req, cancel, event, &mut record)) {
        record.status = Status::Failed;
        record.message = Some(e);
    }
    #[cfg(all(test, windows))]
    crash_tests::pause("complete", req);
    // Only a run we watched finish can vouch for the output. Recovery cannot.
    if let Some(output) = &record.output {
        match crate::validate::result_hash(output, cancel) {
            Ok(digest) => record.result_sha256 = Some(digest),
            Err(issue) => record.result_hash_issue = Some(issue),
        }
    }
    recovery::finish(&mut record, &req.notes);
    record.owner = None;
    record
}

/// Runs the engine, and notes in the record how that went.
fn solve(
    req: &Request,
    cancel: &AtomicBool,
    event: impl Fn(Event) + Send + 'static,
    record: &mut Record,
) -> Result<(), String> {
    let dir = record.folder.clone();
    let folder = &dir;
    inside(folder).map_err(|e| e.to_string())?;
    let partial = folder.join(PARTIAL);
    if let Some(model) = &req.approved {
        if model.changed() {
            return Err(crate::native::CHANGED.into());
        }
        model.note(&mut record.extra);
    }
    if let Some(hash) = crate::native::Texts::prepared(&req.input, &req.companions, cancel) {
        record.extra.insert("prepared_inputs".into(), json!(hash));
    }
    let stage = Stage::new(&req.input, &req.companions, &folder.join("input"))?;
    let reads = Event::Reads(stage.input().to_owned(), size_and_time(stage.input()));
    // Size and time can be the same for other contents.
    let now = || contents(&req.input, &req.companions);
    if req.looked_at.is_some_and(|seen| seen != now()) {
        return Err(
            "The plan's files changed after the engine looked at them, so it did not start. Run it \
             again."
                .into(),
        );
    }
    let mut arguments = vec![
        "solve".to_owned(),
        stage.input().display().to_string(),
        "--out".into(),
        partial.display().to_string(),
        "--threads".into(),
        req.threads.max(1).to_string(),
    ];
    arguments.append(&mut record.arguments);
    if req.progress {
        arguments.push("--progress".into());
    }
    record.arguments = arguments;
    record.prepared = stage.note();
    let _path = recovery::begin(req, record)?;
    #[cfg(all(test, windows))]
    crash_tests::pause("starting", req);
    let create = |name: &str, what: &str| {
        std::fs::File::create_new(folder.join(name))
            .map_err(|e| format!("The solver's {what} could not be saved. {}", reason(e)))
    };
    let stderr = create("engine.stderr", "log")?;
    let reader = std::fs::File::open(folder.join("engine.stderr")).map_err(reason)?;
    if cancel.load(Ordering::Relaxed) {
        record.status = Status::Cancelled;
        record.message = Some("Stopped before the solver started.".into());
        return Ok(());
    }
    let started = Instant::now();
    let mut child = req
        .engine
        .command()
        .args(&record.arguments)
        .stdout(create("report.json", "report")?)
        .stderr(stderr)
        .spawn()
        .map_err(|e| format!("could not start {}: {e}", req.engine.exe.display()))?;
    #[cfg(all(test, windows))]
    crash_tests::pause("spawned", req);

    #[cfg(windows)]
    if let Err(e) = attempt::identify(child.id())
        .ok_or_else(|| {
            "Windows could not identify the solver. Keep the window open until the run ends."
                .to_owned()
        })
        .and_then(|id| recovery::remember(record, &_path, id))
    {
        record.unsaved = Some(e);
    }
    let file = std::fs::File::create_new(folder.join("engine.log"));
    let done = Arc::new(AtomicBool::new(false));
    let ended = done.clone();
    let log = std::thread::spawn(move || {
        event(reads);
        listen(Tail(reader, ended), file, event)
    });
    #[cfg(all(test, windows))]
    crash_tests::pause("working", req);
    let mut cancelled = false;
    let status = loop {
        if !cancelled && cancel.load(Ordering::Relaxed) {
            cancelled = true;
            let _ = child.kill();
        }
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
            Err(e) => {
                let _ = child.kill();
                done.store(true, Ordering::Release);
                return Err(format!("lost track of the engine: {e}"));
            }
        }
    };
    record.wall_seconds = Some(started.elapsed().as_secs_f64());
    done.store(true, Ordering::Release);
    let (end, unsaved) = match log.join() {
        Ok(heard) => heard,
        Err(_) => {
            let why = "The solver's log is not whole, because reading it broke down.";
            (String::new(), Some(why.into()))
        }
    };
    record.unsaved = both(record.unsaved.take(), unsaved);
    record.exit_code = status.code();
    #[cfg(all(test, windows))]
    crash_tests::pause("reported", req);
    judge(record, cancelled, &end, false)
}

// The same report and files decide a run whether we launched the process or found it again.
fn judge(record: &mut Record, cancelled: bool, end: &str, recovered: bool) -> Result<(), String> {
    let folder = &record.folder;
    way(folder, 2).map_err(|e| e.to_string())?;
    let output = folder.join(output_name(&record.input));
    let partial = folder.join(PARTIAL);
    let report = recovery::read_report(folder);
    let absent = recovered && record.exit_code.is_none();
    let finished = absent || matches!(record.exit_code, Some(0 | WITH_OMISSIONS));
    let written = finished
        && report["verdict"] == "written"
        && (partial.is_file() || recovered && output.is_file());
    (record.status, record.message) = if written {
        if partial.is_file() {
            if output.exists() {
                return Err("Another result already has this name.".into());
            }
            name_results(folder, &partial, &output)
                .map_err(|e| format!("The results could not be named: {e}"))?;
        }
        (
            Status::Written,
            absent.then(|| {
                "The solver wrote the results while the program was closed. Its final status was not recorded."
                    .into()
            }),
        )
    } else if absent {
        recovery::unknown(record);
        return Ok(());
    } else if cancelled {
        (Status::Cancelled, Some("cancelled".into()))
    } else if report["verdict"] == "refused" {
        let why = refusals::reasons(&refused(&report));
        (Status::Refused, Some(why.join("\n")))
    } else {
        (
            Status::Failed,
            Some(failure_text(&report, end, record.exit_code)),
        )
    };
    if !recovered && record.status != Status::Written {
        // Ours, unfinished, and in a folder made for this run.
        for file in partial_files(folder) {
            let _ = std::fs::remove_file(file);
        }
    }
    record.output = (record.status == Status::Written).then_some(output);
    record.omitted = omissions(&report).map(|o| o.what).collect();
    record.report = report;
    Ok(())
}

// The solver must still be able to write both streams after the window disappears.
struct Tail(std::fs::File, Arc<AtomicBool>);
impl Read for Tail {
    fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
        loop {
            let ended = self.1.load(Ordering::Acquire);
            let n = self.0.read(b)?;
            if n > 0 || ended || b.is_empty() {
                return Ok(n);
            }
            std::thread::sleep(Duration::from_millis(25));
        }
    }
}
/// Run history and result inspection both read only bounded, regular records.
pub(crate) fn run_bytes(path: &Path) -> std::io::Result<Vec<u8>> {
    let info = path.symlink_metadata()?;
    if !info.is_file() || info.len() > crate::META_BYTES as u64 {
        return Err(std::io::ErrorKind::InvalidData.into());
    }
    std::fs::read(path)
}

fn read_record(folder: &Path) -> Option<Record> {
    let mut record = Record::parse(&run_bytes(&folder.join("run.json")).ok()?)?;
    // The project may have moved since: the output is in this folder.
    record.output = record
        .output
        .and_then(|p| Some(folder.join(p.file_name()?)))
        .filter(|p| p.is_file());
    record.folder = folder.to_owned();
    record.unsaved = crate::snapshots::Store::problem_in(folder);
    if record.status == Status::Unknown {
        record.wall_seconds = None;
        record.output = None;
        record
            .message
            .get_or_insert_with(|| "This version cannot tell how the run ended.".into());
    }

    Some(record)
}

/// The runs recorded for a project, newest first. Folders without a readable record are left out.
pub fn history(runs_dir: &Path) -> Vec<Record> {
    reopen(runs_dir, Path::new(""))
}
/// Checks unfinished attempts against the user's notes. Call on the project reader thread.
pub fn reopen(runs_dir: &Path, _notes: &Path) -> Vec<Record> {
    let folders: Vec<_> = std::fs::read_dir(runs_dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .collect();
    let read = |folder: &PathBuf| {
        let mut record = read_record(folder)?;
        if matches!(record.status, Status::Starting | Status::Running) {
            #[cfg(windows)]
            recovery::recover(&mut record, _notes, None);
            #[cfg(not(windows))]
            recovery::unknown(&mut record);
        }
        Some(record)
    };
    let batch = |dirs: &[PathBuf]| dirs.iter().filter_map(read).collect::<Vec<_>>();
    let mut runs = if folders.len() < 256 {
        batch(&folders)
    } else {
        std::thread::scope(|scope| {
            let jobs: Vec<_> = folders
                .chunks(folders.len().div_ceil(4))
                .map(|dirs| scope.spawn(move || batch(dirs)))
                .collect();
            jobs.into_iter().flat_map(|j| j.join().unwrap()).collect()
        })
    };
    runs.sort_by(|a, b| b.folder.cmp(&a.folder));
    runs.sort_by_key(|r| std::cmp::Reverse(r.started_unix));
    runs
}

/// What a running engine has said since somebody asked last.
#[derive(Debug, Default)]
pub struct News {
    /// The latest lines of its log, [`LOG_LINES`] at most.
    pub lines: VecDeque<String>,
}

impl News {
    fn add(&mut self, event: Event) {
        if let Event::Line(line) = event {
            if self.lines.len() == LOG_LINES {
                self.lines.pop_front();
            }
            self.lines.push_back(line);
        }
    }
}

/// A run on its own thread.
pub struct Running {
    cancel: Arc<Control>,
    thread: Option<JoinHandle<()>>,
    news: Arc<Mutex<News>>,
    course: Arc<Mutex<Course>>,
    /// `None` once it was asked and answered.
    done: Option<Receiver<Record>>,
    begun: Record,
    pub plan: String,
    pub solver: Solver,
    pub threads: usize,
    pub started: Instant,
}

impl Running {
    /// Starts a run; `wake` is called when there is something new to show.
    pub fn start(req: Request, wake: impl Fn() + Clone + Send + 'static) -> Self {
        Self::observed(req, String::new(), wake, |_| {}, |_| {})
    }

    pub fn observed(
        req: Request,
        version: String,
        wake: impl Fn() + Clone + Send + 'static,
        said: impl Fn(&Event) + Send + 'static,
        ended: impl FnOnce(&Record) + Send + 'static,
    ) -> Self {
        let started = Instant::now();
        let cancel = Arc::new(Control::default());
        let news = Arc::new(Mutex::new(News::default()));
        let course = Arc::new(Mutex::new(Course::new(started, req.reports)));
        let (done_tx, done) = channel();
        let begun = begun(&req);
        let plan = req.plan.clone();
        let solver = req.choice.solver;
        let threads = req.threads.max(1);
        let flag = cancel.clone();
        let told = news.clone();
        let follows = course.clone();
        let thread = std::thread::spawn(move || {
            let on_line = wake.clone();
            let input = Mutex::new(None);
            let work = || {
                let record = run_versioned(
                    &req,
                    &flag.stop,
                    move |e| {
                        if let Event::Reads(file, about) = &e {
                            *input.lock().unwrap() = Some((file.clone(), *about));
                        }
                        if let Event::Progress(p) = &e {
                            follows.lock().unwrap().hear(p, Instant::now());
                            // Only once the engine runs, and beside it: this is for a label, and
                            // nothing that is wrong with it may hold up or end the run.
                            if let Some((file, about)) = input.lock().unwrap().take() {
                                let (course, show) = (follows.clone(), on_line.clone());
                                std::thread::spawn(move || {
                                    let starts = crate::prepared::starts(&file);
                                    // Otherwise the engine may have read something else.
                                    if about.is_some() && size_and_time(&file) == about {
                                        course.lock().unwrap().starts = starts;
                                        show();
                                    }
                                });
                            }
                        }
                        said(&e);
                        told.lock().unwrap().add(e);
                        on_line();
                    },
                    &version,
                );
                ended(&record);
                record
            };
            crate::tell(done_tx, work, wake);
        });
        Self {
            cancel,
            thread: Some(thread),
            news,
            course,
            done: Some(done),
            begun,
            plan,
            solver,
            threads,
            started,
        }
    }

    #[cfg(windows)]
    /// Watches a live solver found when the project was read, without starting another one.
    pub fn resume(record: Record, notes: PathBuf, wake: impl Fn() + Send + 'static) -> Self {
        Self::resume_observed(record, notes, wake, |_| {})
    }
    #[cfg(windows)]
    pub fn resume_observed(
        mut record: Record,
        notes: PathBuf,
        wake: impl Fn() + Send + 'static,
        ended: impl FnOnce(&Record) + Send + 'static,
    ) -> Self {
        let cancel = Arc::new(Control::default());
        let (tx, rx) = channel();
        let started = Instant::now();
        let started = started
            .checked_sub(recovery::elapsed(&record))
            .unwrap_or(started);
        let plan = record.plan.clone();
        let solver = record
            .asked()
            .and_then(Solver::from_flag)
            .unwrap_or_default();
        let threads = record
            .arguments
            .windows(2)
            .find(|pair| pair[0] == "--threads")
            .and_then(|pair| pair[1].parse().ok())
            .unwrap_or(1);
        let flag = cancel.clone();
        let mut begun = record.clone();
        begun.owner = None;
        let thread = std::thread::spawn(move || {
            crate::tell(
                tx,
                || {
                    // The child is already running. Never delay its watcher or Stop.
                    let _job = crate::solvers::solver_job(&notes).ok();
                    recovery::recover(&mut record, &notes, Some(&flag));
                    record.owner = None;
                    ended(&record);
                    record
                },
                wake,
            )
        });
        Self {
            cancel,
            thread: Some(thread),
            news: Arc::default(),
            course: Arc::new(Mutex::new(Course::new(started, None))),
            done: Some(rx),
            begun,
            plan,
            solver,
            threads,
            started,
        }
    }
    pub fn resumed(&self) -> Option<&Record> {
        (!self.begun.folder.as_os_str().is_empty()).then_some(&self.begun)
    }
    pub fn news(&self) -> News {
        std::mem::take(&mut self.news.lock().unwrap())
    }
    /// What it is doing now, and how far it is.
    pub fn standing(&self) -> Standing {
        self.watch()()
    }
    /// The same for whoever looks later and from another thread.
    pub fn watch(&self) -> impl Fn() -> Standing + Send + use<> {
        let course = self.course.clone();
        move || course.lock().unwrap().standing(Instant::now())
    }

    /// How it ended. That is said once.
    pub fn finished(&mut self) -> Option<Record> {
        let end = match self.done.as_ref()?.try_recv() {
            Ok(record) => record,
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => Record {
                status: if self.resumed().is_some() {
                    Status::Unknown
                } else {
                    Status::Failed
                },
                wall_seconds: self
                    .resumed()
                    .is_none()
                    .then(|| self.started.elapsed().as_secs_f64()),
                message: Some(attempt::LOST.into()),
                ..self.begun.clone()
            },
        };
        self.done = None;
        Some(end)
    }

    pub fn cancel(&self) {
        self.cancel.stop.store(true, Ordering::Relaxed);
    }
    pub fn stop_denied(&self) -> bool {
        self.cancel.denied.load(Ordering::Relaxed)
    }
    pub fn close(&self) {
        self.cancel.closing.store(true, Ordering::Relaxed);
        self.cancel();
    }

    /// Whether nothing of it goes on any more.
    pub fn is_done(&self) -> bool {
        self.thread.as_ref().is_none_or(JoinHandle::is_finished)
    }
}

/// Closing the window must not leave a solver running unseen.
impl Drop for Running {
    fn drop(&mut self) {
        self.close();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_engine_is_only_called_silent_about_a_plan_when_it_is() {
        let about = |mut says: Value, keys: &[&str]| {
            says["version"] = "0.7.1".into();
            let feature = |key: &&str| Feature {
                key: (*key).into(),
                detail: String::new(),
                support: "supported".into(),
            };
            let features: Vec<_> = keys.iter().map(feature).collect();
            Description::read(&says).reports(&features)
        };
        let schema = "fast-unsteady-progress/v1";
        let named = json!({"progress_schema": schema, "progress_routes": ["fd1d", "2d_swe_elm"]});
        assert_eq!(
            about(named.clone(), &["plan.breach", "engine.fd1d"]),
            Some(true)
        );
        assert_eq!(
            about(named.clone(), &["engine.2d_diffusion_wave"]),
            Some(false)
        );
        assert_eq!(about(named, &["plan.breach"]), None);
        // 0.7.1 and before.
        let old = json!({"progress_schema": schema});
        assert_eq!(
            about(old.clone(), &["engine.2d_diffusion_wave"]),
            Some(true)
        );
        assert_eq!(about(old, &["engine.fd1d"]), Some(false));
        assert_eq!(about(json!({}), &["engine.2d_diffusion_wave"]), Some(false));
    }

    #[test]
    fn engine_072_progress_without_an_engine_feature() {
        // Excerpts from describe. Neither 1D capabilities report had an engine.* feature.
        let old = json!({"version":"0.7.0","progress_schema":"fast-unsteady-progress/v1"});
        let new = json!({"version":"0.7.2","progress_schema":"fast-unsteady-progress/v1",
            "progress_routes":["fd1d","fv1d","2d_diffusion_wave"],
            "benchmark_primitives":{"progress_all_routes":true}});
        assert_eq!(Description::read(&old).reports(&[]), None);
        assert_eq!(Description::read(&new).reports(&[]), Some(true));
    }

    #[test]
    fn what_is_left_out_names_no_field_of_the_report() {
        let report: Value = serde_json::from_str(
            r#"{"omitted_outputs":{"entries":[{"output":"dss_file",
                "reason":"Not every record of the DSS file; `detail` names what is missing. The results are not affected.",
                "detail":["file: M.dss","not written: lateral structure"]},
                {"output":"restart"}]}}"#,
        )
        .unwrap();
        let left_out: Vec<_> = omissions(&report).collect();
        assert_eq!(
            left_out[0].what,
            "Not every record of the DSS file. The results are not affected."
        );
        assert_eq!(
            left_out[0].detail,
            "file: M.dss\nnot written: lateral structure"
        );
        assert_eq!((&*left_out[1].what, &*left_out[1].detail), ("restart", ""));
    }

    /// The engine's sentences as it says them. Before a run "did not write" would be the wrong tense.
    #[test]
    fn what_is_often_left_out_is_said_in_our_own_words() {
        let say = |reasons: &[&str]| {
            let entries: Vec<Value> = reasons.iter().map(|r| json!({"reason": r})).collect();
            let report = json!({"omitted_outputs": {"entries": entries}});
            omissions(&report).map(|o| o.what).collect::<Vec<_>>()
        };
        let whole = "The results HDF is not affected.";
        let some = format!(
            "fast-unsteady did not write every record of the project DSS output file this plan \
             requests; `detail` names what is missing. {whole}"
        );
        let none = format!(
            "fast-unsteady does not write the project DSS output file this plan requests. {whole}"
        );
        let detailed = format!(
            "fast-unsteady does not produce the detailed computation output this plan requests. {whole}"
        );
        let all = say(&[&some, &none, &detailed]);
        let complete = "The results HDF is complete.";
        assert_eq!(
            all,
            [
                format!("some records of the project's DSS file. {complete}"),
                format!("the project's DSS file. {complete}"),
                format!("the detailed computation output. {complete}"),
            ]
        );
        // Not when something of the HDF is left out too, and what is not known stays as it is.
        let other = "fast-unsteady does not write the additional output variables of this plan.";
        let two = say(&[&some, other]);
        assert_eq!(two, ["some records of the project's DSS file.", other]);
    }

    const PROGRESS: &str = r#"{"schema":"fast-unsteady-progress/v1","sim_hours":3,"total_hours":6,"steps":90,"step_seconds":120,"wall_seconds":1.5,"done":false}"#;

    /// A file that takes this many bytes.
    struct Disk(Vec<u8>, usize);

    impl Write for &mut Disk {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            if self.0.len() + bytes.len() > self.1 {
                return Err(std::io::Error::other("the disk is full"));
            }
            self.0.extend(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    /// A pipe that breaks once these bytes were read.
    struct Breaks<'a>(&'a [u8]);

    impl Read for Breaks<'_> {
        fn read(&mut self, to: &mut [u8]) -> std::io::Result<usize> {
            match self.0.read(to)? {
                0 => Err(std::io::Error::other("the pipe broke")),
                n => Ok(n),
            }
        }
    }

    /// What was saved, what was shown, how much progress was told, the end and what went wrong.
    fn heard(said: impl Read) -> (Vec<u8>, Vec<String>, usize, String, Option<String>) {
        let mut disk = Disk(Vec::new(), usize::MAX);
        let events = Mutex::new(Vec::new());
        let (end, unsaved) = listen(said, Ok(&mut disk), |e| events.lock().unwrap().push(e));
        let mut lines = Vec::new();
        let mut progress = 0;
        for event in events.into_inner().unwrap() {
            match event {
                Event::Line(line) => lines.push(line),
                Event::Progress(_) => progress += 1,
                Event::Reads(..) => panic!("the engine did not say that"),
            }
        }
        (disk.0, lines, progress, end, unsaved)
    }

    #[test]
    fn a_long_line_or_an_empty_one_does_not_hide_why_the_engine_stopped() {
        let why = "no boundary at A";
        let long = format!("{why}\nbegins {} ends", "x".repeat(10 << 20));
        let (saved, lines, _, end, _) = heard(long.as_bytes());
        assert!(saved == long.as_bytes());
        assert!(lines.iter().all(|l| l.len() <= LINE_BYTES));
        assert!(end.starts_with(&format!("{why}\nbegins xx")), "{end}");
        assert!(end.contains("xx [...] xx") && end.ends_with("xx ends"));
        assert!(end.len() < 1100, "{}", end.len());

        let (_, _, _, end, _) = heard(format!("{why}\r\n{}", " \r\n".repeat(14)).as_bytes());
        assert_eq!(end, why);
        let many: String = (0..20).map(|i| format!("line {i}\n\n")).collect();
        let (_, _, _, end, _) = heard(many.as_bytes());
        assert_eq!(end.lines().next(), Some("line 8"));
        assert_eq!(end.lines().count(), WHY_LINES);
        let blank = format!("{why}\n{}", format!("{}\n", " ".repeat(9000)).repeat(13));
        assert_eq!(heard(blank.as_bytes()).3, why);
        // A line that is not cut is given as it is.
        let line = "y".repeat(2 * WHY_CHARS);
        assert_eq!(heard(line.as_bytes()).3, line);
    }

    #[test]
    fn only_a_whole_line_is_progress() {
        let said = format!("a\r\n{PROGRESS}\r\nb\n{PROGRESS}");
        let (saved, lines, progress, end, unsaved) = heard(said.as_bytes());
        assert_eq!((saved, progress), (b"a\r\nb\n".to_vec(), 2));
        assert_eq!((lines.join("|"), end.as_str()), ("a|b".into(), "a\nb"));
        assert_eq!(unsaved, None);
        // The end of a longer line, wherever that line is cut.
        for before in LINE_BYTES - 200..=LINE_BYTES + 1 {
            let said = format!("{}{PROGRESS}\n", "x".repeat(before));
            let (saved, lines, progress, ..) = heard(said.as_bytes());
            assert!(saved == said.as_bytes() && progress == 0, "{before}");
            assert_eq!(lines.concat(), said.trim_end());
        }
        // What a broken pipe leaves of a line may be only a part of it.
        assert_eq!(heard(Breaks(PROGRESS.as_bytes())).2, 0);
        // As long as a line may be, and longer. Its end is not part of what is said.
        let blank = " ".repeat(LINE_BYTES - PROGRESS.len());
        let most = format!("{PROGRESS}{blank}");
        assert_eq!(heard(most.as_bytes()).2, 1);
        assert_eq!(heard(Breaks(most.as_bytes())).2, 0);
        let (saved, lines, progress, ..) = heard(format!("{most} ").as_bytes());
        assert_eq!((saved.len(), progress), (LINE_BYTES + 1, 0));
        assert_eq!(lines.concat(), format!("{most} "));
    }

    #[test]
    fn a_line_end_at_the_limit_is_no_line_of_its_own() {
        for length in LINE_BYTES - 3..LINE_BYTES + 2 {
            for end in ["\n", "\r\n"] {
                let line = "x".repeat(length);
                let said = format!("{line}{end}next{end}");
                let (saved, lines, ..) = heard(said.as_bytes());
                assert!(saved == said.as_bytes());
                assert_eq!(lines.concat(), format!("{line}next"), "{length} {end:?}");
                assert!(!lines.iter().any(String::is_empty), "{length} {end:?}");
            }
        }
        // One that ends no line is kept.
        let said = format!("{}\rnext", "x".repeat(LINE_BYTES - 1));
        assert_eq!(heard(said.as_bytes()).1.concat(), said);
    }

    #[test]
    fn a_character_is_not_cut_in_two() {
        for sign in ["\u{e9}", "\u{20ac}", "\u{1f30a}"] {
            for before in LINE_BYTES - 5..LINE_BYTES + 2 {
                let said = format!("{}{sign} {}", "x".repeat(before), sign.repeat(9000));
                let (saved, lines, _, end, _) = heard(said.as_bytes());
                assert!(saved == said.as_bytes());
                assert!(lines.concat() == said, "{sign} after {before}");
                assert!(end.ends_with(sign));
            }
        }
        // One that never becomes whole, and one that is none, show as what they are.
        for (odd, shown) in [(&b"\xe2\x82"[..], 1), (b"\xff\xff", 2)] {
            let said = [&b"x".repeat(LINE_BYTES - odd.len()), odd].concat();
            let (saved, lines, ..) = heard(&said[..]);
            assert!(saved == said);
            assert_eq!(lines.concat().matches('\u{fffd}').count(), shown);
        }
    }

    #[test]
    fn a_log_that_is_not_whole_says_so() {
        let (saved, lines, _, end, unsaved) = heard(Breaks(b"fatal\nmore"));
        assert_eq!(saved, b"fatal\nmore");
        assert_eq!((lines.len(), end.as_str()), (2, "fatal\nmore"));
        let unsaved = unsaved.unwrap();
        assert!(unsaved.starts_with("The solver's log"), "{unsaved}");
        assert!(unsaved.contains("the pipe broke"), "{unsaved}");
        // Nor can the file take it, and what was said is heard all the same.
        let mut disk = Disk(Vec::new(), 6);
        let (end, unsaved) = listen(Breaks(b"fatal\nmore"), Ok(&mut disk), |_| ());
        assert_eq!(
            (&disk.0[..], end.as_str()),
            (&b"fatal\n"[..], "fatal\nmore")
        );
        let unsaved = unsaved.unwrap();
        assert!(
            unsaved.contains("the disk is full") && unsaved.contains("the pipe broke"),
            "{unsaved}"
        );
    }

    #[test]
    fn snapshot_version_from_a_producer_record() {
        let r: Record = serde_json::from_value(json!({
            "schema":"test", "plan":"p01", "engine":"engine", "input":"p01.hdf",
            "arguments":[], "started_unix":1, "status":"written",
            "report":{"producer":"ras-commander-fast-unsteady 0.7.0"}
        }))
        .unwrap();
        assert_eq!(r.engine_version(), Some("0.7.0"));
    }

    #[test]
    fn a_run_shows_the_solver_that_ran() {
        let record = |ran: &str| Record {
            owner: None,
            other_window: false,
            extra: Default::default(),
            schema: String::new(),
            status: Status::Written,
            plan: String::new(),
            engine: PathBuf::new(),
            input: PathBuf::new(),
            input_written_ms: None,
            arguments: ["solve", "x", "--solver", "gpu-amg"].map(Into::into).into(),
            started_unix: 0,
            wall_seconds: None,
            exit_code: Some(0),
            output: None,
            result_sha256: None,
            result_hash_issue: None,
            omitted: Vec::new(),
            prepared: None,
            message: None,
            report: json!({"engine_report": {"solver": ran}}),
            folder: PathBuf::new(),
            unsaved: None,
        };
        let text = |ran| record(ran).solver_text().unwrap();
        assert_eq!(text("gpu-amg"), "GPU-assisted");
        assert_eq!(text("amg"), "Multigrid, asked for GPU-assisted");
        let own = "the engine's own 1D solver, asked for GPU-assisted";
        assert_eq!(text("native-skyline"), own);
    }

    #[test]
    fn only_what_blocks_a_plan_is_named_as_blocking() {
        let feature = |key: &str, support: &str| Feature {
            key: key.into(),
            detail: String::new(),
            support: support.into(),
        };
        let features = [
            feature("plan.breach", "refused"),
            feature("geometry.structures", "refused"),
            feature("geometry.cross_sections", "supported"),
            feature("bc.odd", "refused"),
        ];
        let keys = |hint: Value| {
            let (a, b) = blockers(&features, &hint);
            let names = |v: Vec<Feature>| v.into_iter().map(|f| f.key).collect::<Vec<_>>();
            (names(a), names(b))
        };
        let of = |v: &[&str]| v.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        // `bc.odd` needs a permission no refused feature is named after, so it is not hidden.
        let hint = json!({"verdict_with_keys": "supported", "admits": {
            "plan.breach": ["plan.breach"], "geometry.structures": ["plan.breach"],
            "bc.odd": ["other.key"]}});
        assert_eq!(
            keys(hint),
            (of(&["plan.breach", "bc.odd"]), of(&["geometry.structures"]))
        );
        // No permission is enough: what is left with all of them given is the reason.
        let hint = json!({"verdict_with_keys": "refused",
            "remaining_refusals": [{"key": "solver.route", "detail": "use mkl"}]});
        assert_eq!(keys(hint), (of(&["solver.route"]), of(&[])));
        // What makes it a 2D plan is not what the 2D engine rejects it for.
        let hint = json!({"verdict_with_keys": "refused", "remaining_refusals": [
            {"key": "plan.2d_only"}, {"key": "geometry.no_cross_sections"},
            {"key": "route.model_rejected", "detail": "no such start"}]});
        assert_eq!(keys(hint), (of(&["route.model_rejected"]), of(&[])));
        // The engine tried nothing: nothing is left out.
        let all = of(&["plan.breach", "geometry.structures", "bc.odd"]);
        assert_eq!(keys(Value::Null), (all, of(&[])));
    }

    #[test]
    fn every_solver_has_a_name_a_short_hint_and_its_command_line_word_under_the_pointer() {
        let hints = [
            (Solver::Faer, "fast, a good choice for most plans"),
            (Solver::Mkl, "closest to HEC-RAS in our tests, often slower"),
            (Solver::Amg, "experimental, for comparisons"),
            (Solver::GpuAmg, "experimental, for large 2D areas"),
            (Solver::GpuAmgVram, "experimental, for very large 2D areas"),
        ];
        for (s, hint) in hints {
            assert_eq!(s.hint(), hint);
            assert!(Solver::from_flag(s.label()).is_none(), "{s:?}");
            assert!(s.about().ends_with(&format!(". ({})", s.flag())), "{s:?}");
        }
        assert_eq!(Solver::GpuAmgVram.in_words(), "the Full GPU solver");
    }

    #[test]
    fn an_opt_in_covers_what_it_grants() {
        let need = OptIn {
            keys: vec!["a".into()],
            ruleset: false,
        };
        let mut have = OptIn::default();
        assert!(!have.covers(&need) && need.covers(&have));
        have.add(&need);
        have.add(&need);
        assert_eq!(have, need);
    }

    #[test]
    fn stamps_are_utc_calendar_times() {
        assert_eq!(stamp(0), "19700101T000000Z");
        assert_eq!(stamp(951_782_400), "20000229T000000Z");
        assert_eq!(stamp(1_798_209_005), "20261225T143005Z");
    }

    #[test]
    fn a_plugin_loads_only_when_the_engine_says_so() {
        let read = |plugin: Value| {
            let d = Description::read(&json!({"version": "1.0", "gpu_plugin": plugin}));
            (d.gpu_plugin_loads, d.gpu_plugin_problem)
        };
        assert_eq!(read(json!({"loads": true})), (true, None));
        let no = json!({"loads": false, "detail": "no card"});
        assert_eq!(read(no), (false, Some("no card".into())));
        assert_eq!(read(Value::Null), (false, None));
    }

    #[test]
    fn output_takes_the_native_results_name() {
        assert_eq!(output_name(Path::new("a/M.p03.tmp.hdf")), "M.p03.hdf");
        assert_eq!(output_name(Path::new("a/M.p03.TMP.HDF")), "M.p03.hdf");
        assert_eq!(output_name(Path::new("a/M.p03.hdf")), "M.p03.hdf");
    }
}

#[cfg(all(test, windows))]
pub(crate) mod crash_tests;

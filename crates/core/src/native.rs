//! Makes the files a plan lacks: with the Rust pre-compute engine when it takes the plan, otherwise
//! with HEC-RAS through RAS Commander. HEC-RAS can also compute a plan in full.
//!
//! HEC-RAS changes the project it works on, so it gets a copy beside the project's folder, where
//! relative paths such as `..\Terrain` still hold. What it writes is kept among the project's runs and
//! the copy is removed. The project's own files stay as they are.

use crate::attempt::{self, Control, inside};
use crate::prepared;
use crate::progress::{self, Course, Stage, Standing};
use crate::project::{Companions, hdf_version};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::fs::File;
use std::io::{ErrorKind, Read, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

mod extras;
mod geometry;
pub use geometry::{GeometryFile, GeometryFiles};
mod job;
mod outside;
mod runs;
mod texts;

use extras::Extras;
pub(crate) use extras::{beside, messages, not_kept};
pub use job::{Job, look, recover};
pub use runs::runs;
pub use runs::{NativeRun, Outcome};
pub use texts::Texts;

const SCRIPT: &str = include_str!("native.py");

/// Names the Python that has RAS Commander.
pub const PYTHON_ENV: &str = "RAS_COMMANDER_PYTHON";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Task {
    /// Builds a geometry's property tables without running the plan.
    Geometry,
    /// Writes what the engine reads, and stops before the solve.
    Prepare,
    /// Computes the plan in HEC-RAS.
    #[default]
    Compute,
}

/// An installed HEC-RAS.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    /// `6.4.1`
    pub name: String,
    pub exe: PathBuf,
}

/// What this computer has for the job.
#[derive(Debug, Clone, Default)]
pub struct Tools {
    /// Oldest first.
    pub releases: Vec<Release>,
    /// The Python that has RAS Commander.
    pub python: Option<PathBuf>,
    /// Whether none was found and one of them did not answer in time, as on a busy computer.
    pub python_too_slow: bool,
    pub mesh_problem: Option<String>,
    /// One that is there and ended without an answer, when none can be used and none that works
    /// only lacks RAS Commander.
    pub python_broken: Option<PathBuf>,
    /// Why the chosen Python is not the one used, in one sentence.
    pub chosen_python_problem: Option<String>,
    /// The Rust pre-compute program beside this one.
    pub precompute: Option<PathBuf>,
    /// Why nothing is known, when the search itself broke down.
    pub broken: Option<String>,
}

/// An installed HEC-RAS and the Python that runs it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HecRas {
    pub release: Release,
    pub python: PathBuf,
}

impl Tools {
    pub fn find() -> Self {
        Self::find_with(None)
    }

    /// Finds HEC-RAS and the Python that runs it. A chosen Python is tried first.
    pub fn find_with(chosen: Option<&Path>) -> Self {
        Self::find_within(chosen, Duration::from_secs(20))
    }

    fn find_within(chosen: Option<&Path>, limit: Duration) -> Self {
        let roots = ["ProgramFiles(x86)", "ProgramFiles"];
        let roots = roots.iter().filter_map(std::env::var_os);
        let releases = installed(roots.map(|p| PathBuf::from(p).join("HEC").join("HEC-RAS")));
        // Known without waiting for any Python to answer.
        let precompute = precompute();
        // Every check runs at once and ends by itself, so one that hangs holds up only those after it.
        let check = |p: PathBuf| {
            let same = p.clone();
            let asked = std::thread::spawn(move || check_python_within(&same, limit));
            (p, move || asked.join().unwrap_or(PythonCheck::NoAnswer))
        };
        let chosen = chosen.map(|p| check(p.to_owned()));
        let candidates: Vec<_> = python_candidates().into_iter().map(check).collect();
        let chosen = chosen.map(|(p, answer)| (p, answer()));
        let candidates = candidates.into_iter().map(|(p, answer)| (p, answer()));
        Self {
            releases,
            precompute,
            ..Self::with_python(chosen, candidates)
        }
    }

    /// What the answers say about Python.
    fn with_python(
        chosen: Option<(PathBuf, PythonCheck)>,
        candidates: impl Iterator<Item = (PathBuf, PythonCheck)>,
    ) -> Self {
        let (mut slow, mut lacks, mut broken) = (false, false, None);
        let mut mesh_problem = None;
        let mut look = |(path, answer): &(PathBuf, PythonCheck)| match answer {
            PythonCheck::Has => mesh_problem = None,
            PythonCheck::Limited(why) => mesh_problem = Some(why.clone()),
            PythonCheck::TooSlow => slow = true,
            PythonCheck::NoRas => lacks = true,
            PythonCheck::NoAnswer if broken.is_none() && is_a_place(path) => {
                broken = Some(path.clone());
            }
            _ => {}
        };
        if let Some(chosen) = &chosen {
            look(chosen);
        }
        let (python, chosen_python_problem) = resolve_from(chosen, candidates.inspect(look));
        Self {
            mesh_problem,
            python_too_slow: slow && python.is_none(),
            python_broken: broken.filter(|_| python.is_none() && !lacks),
            python,
            chosen_python_problem,
            ..Self::default()
        }
    }

    /// The HEC-RAS nearest to this name, or what is missing, in words.
    pub fn hec_ras(&self, name: &str) -> Result<HecRas, String> {
        if let Some(why) = &self.broken {
            return Err(why.clone());
        }
        let release = self.nearest(name).cloned();
        Ok(HecRas {
            release: release.ok_or("HEC-RAS is not installed on this computer")?,
            python: self.python.clone().ok_or_else(|| {
                if let Some(why) = self.python_unusable() {
                    return format!("HEC-RAS is here, but {why}");
                }
                format!(
                    "HEC-RAS is here, but the Python with RAS Commander that runs it is not. Install \
                     Python and run {INSTALL}. If it is in a place of its own, \
                     set {PYTHON_ENV} to its python.exe and start this program again"
                )
            })?,
        })
    }

    /// Whether this very release is installed.
    pub fn has(&self, name: &str) -> bool {
        self.releases.iter().any(|r| r.name == name)
    }

    /// The HEC-RAS of this very name, or what is missing, in words.
    pub fn exactly(&self, name: &str) -> Result<HecRas, String> {
        match self.hec_ras(name) {
            Ok(_) if !self.has(name) => Err(format!("HEC-RAS {name} is not installed")),
            found => found,
        }
    }

    /// What is wrong with a Python that is there, when nothing has to be installed.
    pub fn python_unusable(&self) -> Option<String> {
        if self.python_too_slow {
            return Some(TOO_SLOW.into());
        }
        let broken = self.python_broken.as_ref()?;
        Some(format!(
            "Python at {} ended without an answer when it was asked for RAS Commander. Repair it, or \
             choose another one in Engine files (at the top, left of Agent access)",
            broken.display()
        ))
    }

    /// What is missing for a task, in words.
    pub fn problem(&self, task: Task) -> Option<String> {
        let rust = task == Task::Prepare && self.precompute.is_some();
        self.hec_ras("").err().filter(|_| !rust)
    }

    /// The release of this name, or the nearest later one, or the latest.
    pub fn nearest(&self, name: &str) -> Option<&Release> {
        let wanted = number(name);
        let named = self.releases.iter().find(|r| r.name == name);
        let mut later = self.releases.iter().filter(|r| number(&r.name) >= wanted);
        named.or_else(|| later.next()).or(self.releases.last())
    }
}

/// `[6, 4, 1, 0]`. A beta comes just before its release.
fn number(name: &str) -> Vec<i64> {
    let mut parts = name.split_whitespace();
    let numbers = parts.next().unwrap_or_default().split('.');
    let mut out: Vec<i64> = numbers.map(|n| n.parse().unwrap_or(0)).collect();
    out.resize(3, 0);
    out.push(if parts.next().is_some() { -1 } else { 0 });
    out
}

/// The releases in these folders. The first folder that has a release gives it.
fn installed(roots: impl IntoIterator<Item = PathBuf>) -> Vec<Release> {
    let folders = roots.into_iter().filter_map(|r| std::fs::read_dir(r).ok());
    let mut all: Vec<Release> = folders
        .flatten()
        .flatten()
        .map(|e| Release {
            name: e.file_name().to_string_lossy().into_owned(),
            exe: e.path().join("Ras.exe"),
        })
        .filter(|r| r.name.starts_with(|c: char| c.is_ascii_digit()) && r.exe.is_file())
        .collect();
    all.sort_by_key(|r| number(&r.name));
    all.dedup_by(|a, b| a.name == b.name);
    all
}

/// Every Python the automatic search tries, in order.
fn python_candidates() -> Vec<PathBuf> {
    let named = std::env::var_os(PYTHON_ENV).map(PathBuf::from);
    let usual = ["python", "python3"].map(PathBuf::from);
    // The PATH this program was started with does not know a Python installed since.
    let places = [
        ("LOCALAPPDATA", r"Programs\Python"),
        ("LOCALAPPDATA", "Python"),
        ("ProgramFiles", ""),
    ];
    let places = places
        .into_iter()
        .filter_map(|(root, folder)| Some(PathBuf::from(std::env::var_os(root)?).join(folder)));
    named
        .into_iter()
        .chain(usual)
        .chain(pythons(places))
        .collect()
}

/// What a program said when asked whether it has RAS Commander. Only its printed word is
/// believed; ending well alone proves nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
enum PythonCheck {
    Has,
    Limited(String),
    NoRas,
    NotPython,
    NotThere,
    NoAnswer,
    TooSlow,
}

/// Said where a Python is needed and one of them did not answer in time.
const TOO_SLOW: &str = "Python, which is needed for this, did not answer in time. The computer \
                            may be busy with other work. Look again in a moment";

/// RAS Commander needs psutil to run HEC-RAS, and newer versions bring it only with this part.
const INSTALL: &str = "pip install \"ras-commander[compute]\"";
const PYTHON_HAS: &str = "RAS_COMMANDER_FOUND";
const PYTHON_LACKS: &str = "RAS_COMMANDER_MISSING";
/// No Python prints this much text before the word.
const MUCH: u64 = 32 * 1024 * 1024;

/// Whether this file is one this program may start as Python: its name begins with `python`,
/// however it is capitalised, with or without `.exe`.
fn is_python_program(p: &Path) -> bool {
    let name = p
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .to_lowercase();
    let stem = name.strip_suffix(".exe").unwrap_or(&name);
    stem.starts_with("python")
}

/// Whether a Python must be there. A bare name can be anything, and what Windows puts in this folder
/// for a Python that isn't installed only leads to its shop.
fn is_a_place(p: &Path) -> bool {
    let shop = |part: &std::ffi::OsStr| part.eq_ignore_ascii_case("WindowsApps");
    p.has_root() && !p.iter().any(shop)
}

fn check_python_within(p: &Path, limit: Duration) -> PythonCheck {
    if !is_python_program(p) {
        return PythonCheck::NotPython;
    }
    // Without a folder it is one that Windows looks for itself.
    if p.has_root() && !p.is_file() {
        return PythonCheck::NotThere;
    }
    let mut c = quiet(p);
    // Without a Python, the `python` of the Python install manager would install one now.
    c.env("PYTHON_MANAGER_AUTOMATIC_INSTALL", "false");
    c.args(["-c", include_str!("python_check.py")]);
    c.current_dir(std::env::temp_dir());
    ask(c, limit)
}

/// Keep both Python checks within the same time and output limits.
fn python_output(mut c: Command, limit: Duration) -> Result<Vec<u8>, PythonCheck> {
    // It prints into a file. With a pipe, one that prints much waits for its reader, and the reader
    // waits for every program that the first one leaves behind.
    let Ok(dir) = Temporary::new(&std::env::temp_dir(), "ras-commander-python") else {
        return Err(PythonCheck::NoAnswer);
    };
    let said = dir.0.join("said.txt");
    let Ok(file) = std::fs::File::create(&said) else {
        return Err(PythonCheck::NoAnswer);
    };
    let child = c.stdout(file).stderr(Stdio::null()).spawn();
    drop(c);
    let Ok(mut child) = child else {
        return Err(PythonCheck::NoAnswer);
    };
    let start = Instant::now();
    while !matches!(child.try_wait(), Ok(Some(_))) {
        let late = start.elapsed() >= limit;
        if late || std::fs::metadata(&said).is_ok_and(|m| m.len() > MUCH) {
            let _ = child.kill();
            let _ = child.wait();
            if late {
                return Err(PythonCheck::TooSlow);
            }
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    std::fs::read(said).map_err(|_| PythonCheck::NoAnswer)
}

fn ask(c: Command, limit: Duration) -> PythonCheck {
    let text = match python_output(c, limit) {
        Ok(text) => text,
        Err(why) => return why,
    };
    let has = |word: &str| {
        let mut lines = text.split(|b| *b == b'\n');
        lines.any(|line| line.trim_ascii() == word.as_bytes())
    };
    if has(PYTHON_HAS) {
        let text = String::from_utf8_lossy(&text);
        let issues: Vec<_> = text
            .lines()
            .filter(|s| s.starts_with("Keeping the mesh needs "))
            .collect();
        if issues.is_empty() {
            PythonCheck::Has
        } else {
            PythonCheck::Limited(issues.join(" "))
        }
    } else if has(PYTHON_LACKS) {
        PythonCheck::NoRas
    } else {
        PythonCheck::NoAnswer
    }
}

/// The Python to use: a chosen one first, then the search. A chosen one that cannot be used
/// falls back to the search and says why in one sentence.
fn resolve_from(
    chosen: Option<(PathBuf, PythonCheck)>,
    candidates: impl IntoIterator<Item = (PathBuf, PythonCheck)>,
) -> (Option<PathBuf>, Option<String>) {
    let auto = |skip: Option<&Path>| {
        let mut candidates = candidates.into_iter();
        let found = candidates.find(|(p, v)| {
            matches!(v, PythonCheck::Has | PythonCheck::Limited(_)) && Some(p.as_path()) != skip
        });
        found.map(|(p, _)| p)
    };
    match chosen {
        None => (auto(None), None),
        Some((path, PythonCheck::Has | PythonCheck::Limited(_))) => (Some(path), None),
        Some((path, verdict)) => {
            let found = auto(Some(&path));
            let why = match verdict {
                PythonCheck::NotPython => "is not a Python program",
                PythonCheck::NotThere => "is not there",
                PythonCheck::NoAnswer => "did not answer",
                PythonCheck::TooSlow => "did not answer in time",
                _ => "has no RAS Commander, or not its part for running HEC-RAS",
            };
            let problem = match &found {
                Some(_) => format!(
                    "The Python you chose {why}, so the one found automatically is being used."
                ),
                None => format!(
                    "The Python you chose {why}, and no other Python with RAS Commander was \
                     found."
                ),
            };
            (found, Some(problem))
        }
    }
}

/// Every `python.exe` one folder below these.
fn pythons(places: impl Iterator<Item = PathBuf>) -> impl Iterator<Item = PathBuf> {
    let folders = places.filter_map(|p| std::fs::read_dir(p).ok()).flatten();
    let found = folders.flatten().map(|e| e.path().join("python.exe"));
    found.filter(|p| p.is_file())
}

pub(crate) fn quiet(program: &Path) -> Command {
    let mut c = Command::new(program);
    c.stdin(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        c.creation_flags(CREATE_NO_WINDOW);
    }
    c
}

fn precompute() -> Option<PathBuf> {
    let name = format!("fast-precompute{}", std::env::consts::EXE_SUFFIX);
    let beside = std::env::current_exe().ok()?.parent()?.join(name);
    beside.is_file().then_some(beside)
}

/// Plans of one project to prepare or compute.
#[derive(Debug, Clone)]
pub struct Order {
    /// The project's `.prj`.
    pub project: PathBuf,
    pub runs_dir: PathBuf,
    /// Private folder for this user, never taken from the project.
    pub notes: PathBuf,
    /// The plan files, such as `Model.p02`.
    pub plans: Vec<PathBuf>,
    /// Plan numbers with 2D areas and the choice for HEC-RAS.
    pub mesh: HashMap<String, bool>,
    pub task: Task,
    /// What does it, or what is missing for that.
    pub hec_ras: Result<HecRas, String>,
    /// Tried before HEC-RAS when plans are to be prepared.
    pub precompute: Option<PathBuf>,
    /// The release a person named to prepare the plans, such as `7.0.2`. What the pre-compute program
    /// makes for another one is not taken then.
    pub named: Option<String>,
    /// What a person was asked about. Nothing starts once these hold something else.
    pub texts: Texts,
}

impl Order {
    fn unchanged(&self) -> Result<(), String> {
        match self.texts.changed() {
            true => Err(CHANGED.into()),
            false => Ok(()),
        }
    }
}

/// Only an actual message box, not a period with no progress, needs an answer.
pub const ANSWER_BOX: &str = "Answer it in its window, or stop it. Your project stays as it is.";

#[derive(Debug, Clone, PartialEq)]
pub enum Said {
    /// What is being done now.
    Doing(Doing),
    /// A plan by its number (`p02`), with why there are no files for it, if so.
    Ended(String, Option<String>),
}

/// What is being done in a job. The window, snapshots and agents have the same, and make their words
/// from it when somebody looks.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Doing {
    /// The plan that is worked on, such as `p07`, once one is.
    pub plan: Option<String>,
    /// Who works on it: `HEC-RAS 6.6`
    pub who: String,
    /// `HEC-RAS 6.6 is working on p07`
    what: String,
    /// When it began with the plan, where it says so.
    began: Option<Instant>,
    /// Last activity, when the watcher also sent its timestamp.
    quiet_at: Option<Instant>,
    /// The same in milliseconds since 1970.
    pub since: Option<u64>,
    course: Option<Box<Course>>,
    /// Why it does not go on by itself, and what can be done about that. Whatever else is heard, it stays
    /// until that is over.
    pub stuck: Option<(String, &'static str)>,
}

impl Doing {
    /// Something without a stage.
    pub fn plain(what: impl Into<String>) -> Self {
        Self {
            what: what.into(),
            ..Self::default()
        }
    }

    /// The stage and how far it is by now, unless something is in the way or nobody knows.
    pub fn standing(&self) -> Option<Standing> {
        let course = self.course.as_ref().filter(|_| self.stuck.is_none())?;
        let now = course.standing(Instant::now());
        (now.stage != Stage::Running).then_some(now)
    }

    /// What is being done, or what is in the way of that.
    pub fn what(&self) -> String {
        match &self.stuck {
            Some((why, _)) => format!("{}, but {why}", self.what),
            None => self.what.clone(),
        }
    }

    /// The plan and what is done with it, for where there is little room. The second is for a screen
    /// reader, without what changes all the time.
    pub fn line(&self) -> Option<[String; 2]> {
        let plan = self.plan.as_ref()?;
        if let Some(now) = self.standing() {
            return Some([now.word(), now.read()].map(|n| format!("{plan}: {n}, {}", self.who)));
        }
        let Some(began) = self
            .began
            .filter(|_| self.stuck.is_none() && self.course.is_some())
        else {
            return Some([self.what(), self.what()]);
        };
        let line = format!("{plan}: Running in {}", self.who);
        Some([
            format!("{line}, {}", progress::rough(began.elapsed())),
            line,
        ])
    }

    /// A step whose title and plan already stand beside it.
    pub fn step_word(&self) -> String {
        if self.asks() {
            return "Waiting for an answer".into();
        }
        let elapsed = |at: Instant| match at.elapsed().as_secs() {
            s @ 0..60 => format!("{s} s"),
            s @ 60..7200 => format!("{} min", s / 60),
            s => format!("{} h", s / 3600),
        };
        if let Some((why, _)) = &self.stuck {
            return match self.quiet_at {
                Some(at) => format!("Working · nothing new for {}", elapsed(at)),
                None => why.clone(),
            };
        }
        match self.began {
            Some(at) => format!("Working · {}", elapsed(at)),
            None => "Working".into(),
        }
    }

    /// Whether it waits for a person's answer.
    pub fn asks(&self) -> bool {
        self.stuck.as_ref().is_some_and(|s| s.1 == ANSWER_BOX)
    }

    /// All of it, for a person to read.
    pub fn text(&self) -> String {
        if let (Some(now), Some(plan)) = (self.standing(), &self.plan) {
            return format!("{}, {plan}: {}", self.who, now.text());
        }
        let what = self.what();
        match (&self.stuck, what.chars().last()) {
            (None, _) => what,
            // A message that HEC-RAS shows can end with its own.
            (Some((_, help)), Some('.' | '?' | '!')) => format!("{what} {help}"),
            (Some((_, help)), _) => format!("{what}. {help}"),
        }
    }
}

/// A time in milliseconds since 1970, as a clock that nobody sets has it.
fn then(ms: u64) -> Instant {
    let (now, ago) = (Instant::now(), runs::now_ms().saturating_sub(ms));
    now.checked_sub(Duration::from_millis(ago)).unwrap_or(now)
}

fn plan_number(plan: &Path) -> String {
    let extension = plan.extension().unwrap_or_default().to_string_lossy();
    extension.to_ascii_lowercase()
}

/// How many folders below the project's the one of an attempt is.
const DEEP: usize = 3;

pub(crate) fn prepared_by(input: &Path) -> Option<(String, Option<bool>)> {
    let r = runs::record(input.parent()?)?;
    Some((r.extra.get("prepared_by")?.as_str()?.into(), r.mesh_kept))
}

/// Folder of what HEC-RAS made for a project's plans.
fn made_dir(runs_dir: &Path) -> PathBuf {
    runs_dir.join("hec-ras")
}

/// The files last made for a plan: its HDF for the engine or completed, whichever is there.
pub fn made(runs_dir: &Path, plan: &Path) -> Vec<PathBuf> {
    let Some(name) = plan.file_name().map(|n| n.to_string_lossy()) else {
        return Vec::new();
    };
    let folders = std::fs::read_dir(made_dir(runs_dir)).into_iter().flatten();
    let folders = folders.flatten().map(|e| e.path());
    let start = format!("{name}-").to_ascii_lowercase();
    let mine = folders.filter(|p| {
        let folder = p.file_name().unwrap_or_default().to_string_lossy();
        folder.to_ascii_lowercase().starts_with(&start)
    });
    // Their names end with the time. The latest comes first.
    let time = |p: &Path| p.to_string_lossy().rsplit_once('-')?.1.parse::<u64>().ok();
    let mut mine: Vec<PathBuf> = mine.collect();
    mine.sort_by_cached_key(|p| std::cmp::Reverse((time(p), p.clone())));
    mine.into_iter()
        .flat_map(|p| {
            [
                p.join(format!("{name}.tmp.hdf")),
                p.join(format!("{name}.hdf")),
            ]
        })
        .filter(|p| p.is_file())
        .collect()
}

/// Removed with everything in it when dropped.
pub(crate) struct Temporary(pub(crate) PathBuf);

impl Temporary {
    pub(crate) fn new(parent: &Path, name: &str) -> Result<Self, String> {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        loop {
            let n = NEXT.fetch_add(1, Ordering::Relaxed);
            let dir = parent.join(format!("{name}-{}-{n}", std::process::id()));
            match std::fs::create_dir(&dir) {
                Ok(()) => return Ok(Self(dir)),
                // Windows gives the number of a program that ended to another one, which finds here
                // what the first one could not remove.
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(format!("could not create {}: {e}", dir.display())),
            }
        }
    }
}

impl Drop for Temporary {
    fn drop(&mut self) {
        // A program that was just stopped can hold a file for a moment.
        for _ in 0..20 {
            if std::fs::remove_dir_all(&self.0).is_ok() || !self.0.exists() {
                return;
            }
            std::thread::sleep(Duration::from_millis(250));
        }
    }
}

pub const STOPPED: &str = "stopped";

/// What a person can do with the copy of the project, after its name.
const DELETE: &str = "Delete that folder when you no longer need it.";

/// The end of an order whose [`Order::texts`] hold something else by now.
pub const CHANGED: &str = "The model was changed meanwhile";

fn carry_out(
    order: &Order,
    number: &str,
    control: &Control,
    say: &dyn Fn(Said),
) -> Result<(), String> {
    order.unchanged()?;
    let mut job = Job::begin(order, number, control, say)?;
    let result = job.work(order, control, say);
    // What nobody knows the end of stays as it is until the project is opened again.
    if !matches!(&result, Err(e) if e == crate::attempt::LOST) {
        job.close(job::PATIENT);
    }
    result
}

/// What is against files that are not of the release a person named. They say themselves whose they are.
fn of_another_release(folder: &Path, plan: &Path, wanted: &str) -> Option<String> {
    let name = plan.file_name()?.to_string_lossy();
    let is = hdf_version(&folder.join(format!("{name}.tmp.hdf")));
    let is = is.unwrap_or_else(|| "an unknown version".into());
    (is != wanted).then(|| format!("it makes the files of {is}, not of {wanted}"))
}

/// Why the pre-compute program does not take a plan, from its report.
fn declined(report: &str) -> Option<String> {
    let report: Value = serde_json::from_str(report).ok()?;
    let features = report["features"].as_array()?.iter();
    let why: Vec<&str> = features.filter_map(|f| f["detail"].as_str()).collect();
    (!why.is_empty()).then(|| why.join("; "))
}

/// Reads all a program says on a thread of its own, so the program never waits for a reader.
pub(crate) fn read_to_end(from: Option<impl Read + Send + 'static>) -> JoinHandle<String> {
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        if let Some(mut from) = from {
            let _ = from.read_to_end(&mut bytes);
        }
        String::from_utf8_lossy(&bytes).into_owned()
    })
}

/// A folder for what is made for a plan, not there yet.
fn new_name(runs_dir: &Path, plan: &Path) -> PathBuf {
    let name = plan.file_name().unwrap_or_default().to_string_lossy();
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    let ms = since.map_or(0, |d| d.as_millis());
    let mut names = (ms..).map(|ms| made_dir(runs_dir).join(format!("{name}-{ms}")));
    names.find(|p| !p.exists()).unwrap_or_default()
}

/// Ends a program and those it started.
pub(crate) fn stop(child: &mut Child) {
    #[cfg(windows)]
    {
        let mut c = quiet(Path::new("taskkill"));
        c.args(["/T", "/F", "/PID", &child.id().to_string()]);
        let _ = c.stdout(Stdio::null()).stderr(Stdio::null()).status();
    }
    let _ = child.kill();
    let _ = child.wait();
}

/// The error with the end of what HEC-RAS itself wrote about the plan.
fn with_messages(error: &str, copy: &Path, plan: &Path) -> String {
    let name = plan.file_name().unwrap_or_default().to_string_lossy();
    let files = [".computeMsgs.txt", ".comp_msgs.txt"].map(|e| copy.join(format!("{name}{e}")));
    let text = files.iter().find_map(|f| std::fs::read(f).ok());
    let text = String::from_utf8_lossy(&text.unwrap_or_default()).into_owned();
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    let tail = &lines[lines.len().saturating_sub(8)..];
    if tail.is_empty() {
        error.to_owned()
    } else {
        format!("{error}\nHEC-RAS says:\n{}", tail.join("\n"))
    }
}

/// The plan's `.b##` and `.x##` in a folder. The folder's own copy of the plan says which geometry
/// they belong to: the project's may have been changed or deleted while HEC-RAS was running.
fn companions(folder: &Path, plan: &Path) -> Result<Companions, String> {
    let its_own = folder.join(plan.file_name().unwrap_or_default());
    let geometry = geometry_number(if its_own.is_file() { &its_own } else { plan })
        .ok_or("the plan names no geometry")?;
    let file = |extension: String| {
        let name = plan.with_extension(extension);
        folder.join(name.file_name().unwrap_or_default())
    };
    Ok(Companions {
        boundary: file(format!("b{}", &plan_number(plan)[1..])),
        execution: file(format!("x{geometry}")),
    })
}

/// Why the files of a plan are not kept.
#[derive(Debug)]
enum NotKept {
    Useless(String),
    /// They can be good, and stay where they are for now.
    NotYet(String),
}

/// Something is in the way of a file, or of a folder.
fn not_yet(p: &Path, e: std::io::Error) -> NotKept {
    let of_windows = e.raw_os_error().is_some();
    let why = attempt::reason(e);
    let why = why.trim_end_matches('.');
    // What this program itself says about a link names the file.
    NotKept::NotYet(match of_windows {
        true => format!("{}: {why}.", outside::shown(p)),
        false => format!("{why}."),
    })
}

/// Makes the folder for the files of a plan. Neither it nor the copy may lead elsewhere.
fn make_way(copy: &Path, to: &Path) -> Result<(), NotKept> {
    if copy.symlink_metadata().is_ok() {
        inside(copy).map_err(|e| not_yet(copy, e))?;
    }
    make_folder(to)
}

/// Makes the folder of a run, which can be gone since.
fn make_folder(to: &Path) -> Result<(), NotKept> {
    // Each before the one in it.
    let folders: Vec<&Path> = to.ancestors().take(DEEP).collect();
    for dir in folders.into_iter().rev() {
        std::fs::create_dir_all(dir).map_err(|e| not_yet(dir, e))?;
        inside(dir).map_err(|e| not_yet(dir, e))?;
    }
    Ok(())
}

/// The file with the results of a plan, or with what was prepared for it.
fn hdf_name(plan: &Path, task: Task) -> String {
    let name = plan.file_name().unwrap_or_default().to_string_lossy();
    match task {
        Task::Prepare => format!("{name}.tmp.hdf"),
        _ => format!("{name}.hdf"),
    }
}

/// Whether two files have the same in them. Not when one of them can't be read.
fn same(a: &Path, b: &Path) -> bool {
    let size = |p: &Path| p.metadata().map(|m| m.len()).ok();
    let hash = |p| crate::validate::result_hash(p, &AtomicBool::new(false)).ok();
    size(a) == size(b) && hash(a).is_some_and(|a| hash(b) == Some(a))
}

/// After a failed check, only a file we could read to its end is known to be broken.
fn patient_read(path: &Path) -> std::io::Result<u64> {
    let mut file = None;
    extras::patient(|| {
        // Another try goes on where the last one had to stop.
        let from = file.take().map_or_else(|| File::open(path), Ok)?;
        std::io::copy(file.insert(from), &mut std::io::sink())
    })
}

/// Checks what was made for a plan and moves it out of the copy into the folder of its record, with what
/// else HEC-RAS wrote and whether this was the last plan. Returns what went wrong although the results
/// are kept. After a window was ended by force on the way, the next one does the rest. `moved` says that the
/// results in their place, if there are any, were moved there from the copy.
fn keep(
    copy: &Path,
    plan: &Path,
    to: &Path,
    task: Task,
    moved: bool,
    extras: Option<(&mut Extras, bool)>,
) -> Result<Option<String>, NotKept> {
    make_way(copy, to)?;
    let read = |p: &Path| match patient_read(p) {
        Err(e) if e.kind() != ErrorKind::NotFound => Err(not_yet(p, e)),
        _ => Ok(()),
    };
    let text = read(&copy.join(plan.file_name().unwrap_or_default()));
    let named = text.and_then(|()| companions(copy, plan).map_err(NotKept::Useless));
    let hdf = hdf_name(plan, task);
    let companions = named.iter().flat_map(|c| [&c.boundary, &c.execution]);
    let companions: Vec<_> = companions.filter_map(|p| p.file_name()).collect();
    // What is wrong with the files in one of the two folders.
    let wrong = |folder: &Path| -> Result<Option<String>, NotKept> {
        let hdf = folder.join(&hdf);
        let mut files: Vec<_> = companions.iter().map(|name| folder.join(name)).collect();
        let its_own = match &files[..] {
            [b, x] if task == Task::Prepare => Some(Companions {
                boundary: b.clone(),
                execution: x.clone(),
            }),
            _ => None,
        };
        files.push(hdf.clone());
        for file in files.iter().filter(|f| f.symlink_metadata().is_ok()) {
            inside(file).map_err(|e| not_yet(file, e))?;
        }
        let look = || {
            if !hdf.exists() {
                return Some("No plan HDF was written".to_owned());
            }
            let e = match &its_own {
                Some(its_own) => prepared::problem(&hdf, its_own),
                None => prepared::whole(&hdf).err(),
            };
            e.map(|e| format!("What was made cannot be used: {e}"))
        };
        if look().is_none() {
            return Ok(None);
        }
        // Only what can be read to its end is known to be broken.
        files.iter().try_for_each(|f| read(f))?;
        Ok(look())
    };
    // An earlier window can have brought them. Nothing has to replace them then.
    let source = copy.join(&hdf);
    // Results came after what belongs to them, so nobody needs the plan's text to name that any more.
    let there = (named.is_ok() || task == Task::Compute)
        && wrong(to)?.is_none()
        && match source.try_exists() {
            Ok(false) => moved,
            _ => same(&source, &to.join(&hdf)),
        };
    if !there && let Err(e) = named {
        return Err(e);
    }
    let broken = if there { None } else { wrong(copy)? };
    let mut more = Ok(());
    if broken.is_none() {
        // The results come after the other files. A part that is left of one also says that this had begun.
        let begun = there || !extras::beside(&to.join(&hdf)).is_empty();
        let begun = begun || extras::not_kept(&to.join(&hdf)).is_some();
        for half in std::fs::read_dir(to).into_iter().flatten().flatten() {
            if half.path().extension().is_some_and(|e| e == "part") {
                let _ = std::fs::remove_file(half.path());
            }
        }
        more = match (extras, task) {
            (Some((extras, last)), Task::Compute) => extras.keep(plan, to, last, begun),
            (Some((extras, _)), _) => extras.keep_messages(to),
            (None, _) => Ok(()),
        };
        let take = |name: &Path, stays| {
            let new = to.join(name);
            let taken = extras::take(&copy.join(name), &new, stays, |a, b| std::fs::rename(a, b));
            taken.map_err(|e| not_yet(&new, e))
        };
        if !there {
            for name in companions.iter().filter(|f| copy.join(f).is_file()) {
                take(name.as_ref(), true)?;
            }
            #[cfg(all(test, windows))]
            crash_tests::pause("extras", plan);
            // It comes after them: once it is there, so is what belongs to it.
            take(hdf.as_ref(), false)?;
        }
    } else if let Some((extras, _)) = extras {
        extras.skip();
    }
    #[cfg(all(test, windows))]
    crash_tests::pause("results", plan);
    match (broken, wrong(to)?) {
        (None, None) => {}
        (None, Some(there)) => return Err(NotKept::NotYet(there)),
        (Some(made), there) => {
            let e = match there {
                _ if source.exists() => made,
                Some(there) => there,
                None => format!(
                    "The results that HEC-RAS made are gone. There is a file with their name in {}, but \
                     nothing says that it is of this run.",
                    outside::shown(to)
                ),
            };
            return Err(NotKept::Useless(with_messages(&e, copy, plan)));
        }
    }
    // HEC-RAS makes its own for the next plan.
    for name in &companions {
        let _ = std::fs::remove_file(copy.join(name));
    }
    Ok(more.err().map(|e| {
        let to = outside::shown(to);
        format!("What HEC-RAS made is in {to}, but not everything it wrote or showed with it ({e})")
    }))
}

/// `04` from the plan's `Geom File=g04`.
fn geometry_number(plan: &Path) -> Option<String> {
    let keys = outside::keys(plan, std::fs::read(plan).ok()?).ok()?;
    let name = keys.values("Geom File").next()?;
    name.strip_prefix(['g', 'G']).map(Into::into)
}

type Copied = (HashMap<PathBuf, String>, geometry::Inputs);

/// The project's files, without earlier results the plans do not name. Returns where in the copy the
/// plans write more than their results.
fn copy_project(
    order: &Order,
    from: &Path,
    to: &Path,
    stopped: &dyn Fn() -> bool,
    say: &dyn Fn(Said),
) -> Result<Copied, String> {
    let failed = |p: &Path, e: std::io::Error| outside::unreadable(p, &e);
    // The copy itself is gone by the time somebody reads this.
    let full = |p: &Path, e: std::io::Error| {
        let (file, copy) = (outside::shown(p), outside::shown(to));
        format!(
            "HEC-RAS was not started because a file could not be copied. ({e})\nFrom: {file}\nTo: {copy}"
        )
    };
    let mut files = Vec::new();
    let mut folders = vec![(from.to_owned(), to.to_owned())];
    while let Some((dir, new)) = folders.pop() {
        for entry in std::fs::read_dir(&dir).map_err(|e| failed(&dir, e))? {
            if stopped() {
                return Err(STOPPED.into());
            }
            let path = entry.map_err(|e| failed(&dir, e))?.path();
            let name = path.file_name().unwrap_or_default();
            // It can be gone already.
            if name.to_string_lossy().starts_with(crate::stage::LOOK) {
                continue;
            }
            // HEC-RAS messages from an earlier run must never describe this job.
            if dir == from
                && name.to_str().is_some_and(|s| {
                    let s = s.to_ascii_lowercase();
                    [
                        ".computemsgs.txt",
                        ".comp_msgs.txt",
                        ".data_warnings.txt",
                        ".data_errors.txt",
                    ]
                    .iter()
                    .any(|suffix| s.ends_with(suffix))
                })
            {
                continue;
            }
            let about = std::fs::metadata(&path).map_err(|e| failed(&path, e))?;
            let new = new.join(name);
            if about.is_dir() {
                // A junction can lead back to the project, or even to the copy beside it.
                if path != order.runs_dir
                    && !name.eq_ignore_ascii_case(".git")
                    && !outside::loops_back(&path, from, to).map_err(|e| failed(&path, e))?
                {
                    if order.task == Task::Geometry {
                        geometry::check_parent(to, &new)?;
                    }
                    std::fs::create_dir(&new).map_err(|e| full(&path, e))?;
                    folders.push((path, new));
                }
            } else {
                files.push((path, new, about));
            }
        }
    }
    let mut inputs = geometry::Inputs::new();
    let mut contents = outside::include(order, from, to, &mut files, stopped)?;
    #[cfg(all(test, windows))]
    crash_tests::pause("copying", &order.project);
    let total: u64 = files.iter().map(|(.., about)| about.len()).sum();
    let mut done = 0;
    let mut buffer = vec![0; 4 << 20];
    let mut told: Option<Instant> = None;
    for (path, new, about) in files {
        if stopped() {
            return Err(STOPPED.into());
        }
        // Use the very text we checked, even if someone has since saved the plan again.
        let text = contents.texts.remove(&path);
        let data = text.is_none()
            && ["dss", "hdf", "rst"].iter().any(|e| {
                let extension = path.extension();
                extension.is_some_and(|x| x.eq_ignore_ascii_case(e))
            });
        let mut read: Box<dyn Read> = match text {
            Some(bytes) => Box::new(std::io::Cursor::new(bytes)),
            None => Box::new(std::fs::File::open(&path).map_err(|e| failed(&path, e))?),
        };
        let mut write = if order.task == Task::Geometry {
            let digest = contents.hashes.remove(&path);
            let key = path.strip_prefix(from).unwrap_or(&path);
            geometry::note(&mut inputs, key, &about, digest)?;
            geometry::check_parent(to, &new)?;
            std::fs::File::create_new(&new)
        } else {
            std::fs::File::create(&new)
        }
        .map_err(|e| full(&path, e))?;
        loop {
            if stopped() {
                return Err(STOPPED.into());
            }
            let n = read.read(&mut buffer).map_err(|e| failed(&path, e))?;
            if n == 0 {
                break;
            }
            write.write_all(&buffer[..n]).map_err(|e| full(&path, e))?;
            done += n as u64;
            if told.is_none_or(|t| t.elapsed() > Duration::from_millis(300)) {
                told = Some(Instant::now());
                let mb = |n: u64| n as f64 / 1e6;
                let text = format!(
                    "Copying the project: {:.0} of {:.0} MB",
                    mb(done),
                    mb(total)
                );
                say(Said::Doing(Doing::plain(text)));
            }
        }
        let state = |a: &std::fs::Metadata| (a.len(), a.modified().ok());
        if data && std::fs::metadata(&path).is_ok_and(|now| state(&now) != state(&about)) {
            return Err(format!(
                "Another program changed {} while it was copied, so HEC-RAS was not started. Try \
                 again when that program is done.",
                outside::shown(&path)
            ));
        }
        // HEC-RAS decides by the times of files whether to make them again.
        if let Ok(time) = about.modified() {
            let _ = write.set_modified(time);
        }
    }
    Ok((contents.written, inputs))
}

/// `model.p02.hdf` or `model.p02.tmp.hdf`.
fn is_plan_result(name: &str) -> bool {
    let stem = name.strip_suffix(".hdf");
    let stem = stem.map(|s| s.strip_suffix(".tmp").unwrap_or(s));
    let extension = stem.and_then(|s| s.rsplit_once('.')).map(|(_, e)| e);
    extension.is_some_and(|e| {
        e.len() == 3 && e.starts_with('p') && e[1..].bytes().all(|b| b.is_ascii_digit())
    })
}

/// An order being carried out on its own thread.
pub struct Work {
    /// The number of its job.
    number: String,
    control: Arc<Control>,
    thread: Option<JoinHandle<()>>,
    said: Receiver<Said>,
    /// `None` once it was asked and answered.
    done: Option<Receiver<Result<(), String>>>,
    pub started: Instant,
    /// The plans by number (`p02`) that have not ended yet.
    pub left: Vec<String>,
    pub task: Task,
}

impl Work {
    pub fn start(order: Order, wake: impl Fn() + Clone + Send + 'static) -> Self {
        Self::observed(order, wake, |_, _| {}, |_, _| {})
    }

    /// `report` and `ended` get the number of the job too.
    pub fn observed(
        mut order: Order,
        wake: impl Fn() + Clone + Send + 'static,
        report: impl Fn(&str, &Said) + Send + 'static,
        ended: impl FnOnce(&str, &Result<(), String>) + Send + 'static,
    ) -> Self {
        let selected = geometry::select(&mut order);
        let left = order.plans.iter().map(|p| plan_number(p)).collect();
        let number = attempt::new_key();
        let own = number.clone().unwrap_or_default();
        let job = own.clone();
        let (task, now) = (order.task, Instant::now());
        Self::with(own, task, left, now, wake, move |control, say| {
            let result = crate::solvers::ordinary_job().and_then(|_job| {
                selected?;
                carry_out(&order, &number?, control, &|s| {
                    report(&job, &s);
                    say(s);
                })
            });
            ended(&job, &result);
            result
        })
    }

    /// Looks after a job that goes on without its window, and starts nothing.
    pub fn resume(job: Job, wake: impl Fn() + Clone + Send + 'static) -> Self {
        Self::resume_observed(job, wake, |_, _| {}, |_, _| {})
    }

    /// `report` and `ended` as in [`Work::observed`].
    pub fn resume_observed(
        job: Job,
        wake: impl Fn() + Clone + Send + 'static,
        report: impl Fn(&str, &Said) + Send + 'static,
        ended: impl FnOnce(&str, &Result<(), String>) + Send + 'static,
    ) -> Self {
        let began = job.doing().began;
        let started = began.unwrap_or_else(|| then(job.started_ms()));
        let (number, task, left) = (job.number().to_owned(), job.task, job.left());
        let own = number.clone();
        Self::with(number, task, left, started, wake, move |control, say| {
            // HEC-RAS is already running. Never delay its watcher or Stop.
            let _job = crate::solvers::ordinary_job().ok();
            let result = job.go_on(control, &|s| {
                report(&own, &s);
                say(s);
            });
            ended(&own, &result);
            result
        })
    }

    fn with(
        number: String,
        task: Task,
        left: Vec<String>,
        started: Instant,
        wake: impl Fn() + Clone + Send + 'static,
        work: impl FnOnce(&Control, &dyn Fn(Said)) -> Result<(), String> + Send + 'static,
    ) -> Self {
        let control = Arc::new(Control::default());
        let (said_tx, said) = channel();
        let (done_tx, done) = channel();
        let flag = control.clone();
        let thread = std::thread::spawn(move || {
            let news = wake.clone();
            let work = || {
                work(&flag, &|s| {
                    let _ = said_tx.send(s);
                    news();
                })
            };
            crate::tell(done_tx, work, wake);
        });
        Self {
            number,
            control,
            thread: Some(thread),
            said,
            done: Some(done),
            started,
            left,
            task,
        }
    }

    /// The number of the job ([`NativeRun::is_of`]).
    pub fn number(&self) -> &str {
        &self.number
    }

    pub fn news(&mut self) -> Vec<Said> {
        let news: Vec<Said> = self.said.try_iter().collect();
        for n in &news {
            if let Said::Ended(plan, _) = n {
                self.left.retain(|p| p != plan);
            }
        }
        news
    }

    /// The end, with what went wrong. Being stopped is not an error. That is said once.
    pub fn finished(&mut self) -> Option<Result<(), String>> {
        let result = match self.done.as_ref()?.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => Err(match self.task {
                Task::Geometry => "Making the geometry tables stopped unexpectedly.".into(),
                Task::Prepare => "Preparing the plans stopped unexpectedly. Try again.".into(),
                Task::Compute => {
                    "Computing the plans in HEC-RAS stopped unexpectedly. Try again.".into()
                }
            }),
        };
        self.done = None;
        Some(result.or_else(|e| if e == STOPPED { Ok(()) } else { Err(e) }))
    }

    pub fn cancel(&self) {
        self.control.stop.store(true, Ordering::Relaxed);
    }

    /// Whether Windows refused to stop it.
    pub fn stop_denied(&self) -> bool {
        self.control.denied.load(Ordering::Relaxed)
    }

    /// Stops it for a window that closes, which doesn't wait for one that can't be stopped.
    pub fn close(&self) {
        self.control.closing.store(true, Ordering::Relaxed);
        self.cancel();
    }

    /// Whether nothing of it goes on any more, also no clearing up.
    pub fn is_done(&self) -> bool {
        self.thread.as_ref().is_none_or(JoinHandle::is_finished)
    }
}

/// Closing the window must not leave HEC-RAS running unseen, or the copy behind.
impl Drop for Work {
    fn drop(&mut self) {
        self.close();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

#[cfg(test)]
mod copy_tests;
#[cfg(all(test, windows))]
mod crash_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::made_up;

    /// There is little room at the bottom of the window.
    #[test]
    fn a_line_begins_with_the_plan_and_what_is_done_with_it() {
        let began = Instant::now()
            .checked_sub(Duration::from_secs(190))
            .unwrap();
        let mut doing = Doing::plain("HEC-RAS 6.6 is working on p07");
        assert_eq!(doing.line(), None, "it belongs to no plan");
        (doing.plan, doing.who) = (Some("p07".into()), "HEC-RAS 6.6".into());
        doing.began = Some(began);
        // Its window says nothing that is known.
        let mut course = Course::watched(began, Stage::Running);
        doing.course = Some(course.clone().into());
        let line = "p07: Running in HEC-RAS 6.6";
        assert_eq!(
            doing.line().unwrap(),
            [format!("{line}, 3 min"), line.into()]
        );
        course.see(Stage::Computing, Some(0.137), None, Instant::now());
        doing.course = Some(course.into());
        let exact = "p07: Computing 13 %, HEC-RAS 6.6";
        assert_eq!(
            doing.line().unwrap(),
            [exact, "p07: Computing 10 %, HEC-RAS 6.6"]
        );
        doing.stuck = Some(("nothing has moved since 14:32".into(), "Stop it."));
        let quiet = "HEC-RAS 6.6 is working on p07, but nothing has moved since 14:32";
        assert_eq!(doing.line().unwrap(), [quiet; 2]);
    }

    #[test]
    fn the_nearest_release_is_the_named_one_or_the_next() {
        let release = |name: &str| Release {
            name: name.into(),
            exe: PathBuf::new(),
        };
        let mut releases = ["7.0.2", "6.6", "5.0.7", "6.7 Beta 5", "6.4.1"]
            .map(release)
            .to_vec();
        releases.sort_by_key(|r| number(&r.name));
        let tools = Tools {
            releases,
            ..Tools::default()
        };
        let nearest = |name| tools.nearest(name).unwrap().name.as_str();
        assert_eq!(nearest("6.4.1"), "6.4.1");
        assert_eq!(nearest("6.5"), "6.6");
        assert_eq!(nearest("6.7"), "7.0.2");
        assert_eq!(nearest("7.1"), "7.0.2");
        // Two betas of one release are as near.
        let beta = |n| release(&format!("6.7 Beta {n}"));
        let betas = Tools {
            releases: [4, 5].map(beta).to_vec(),
            ..Tools::default()
        };
        assert_eq!(betas.nearest("6.7 Beta 5").unwrap().name, "6.7 Beta 5");
        let problem = |tools: &Tools, task| tools.problem(task).unwrap_or_default();
        assert!(problem(&tools, Task::Compute).contains("Python"));
        assert!(problem(&tools, Task::Prepare).contains("Python"));
        // The Rust program can prepare plans, and not compute them in HEC-RAS.
        let rust = Tools {
            precompute: Some(PathBuf::new()),
            ..Tools::default()
        };
        assert_eq!(rust.problem(Task::Prepare), None);
        assert!(problem(&rust, Task::Compute).contains("not installed"));
    }

    #[test]
    fn a_python_installed_since_is_found() {
        let dir = Temporary::new(&std::env::temp_dir(), "ras-gui-python").unwrap();
        for folder in ["Python39", "Empty"] {
            std::fs::create_dir(dir.0.join(folder)).unwrap();
        }
        let exe = dir.0.join("Python39").join("python.exe");
        std::fs::write(&exe, "").unwrap();
        let places = [dir.0.join("absent"), dir.0.clone()];
        assert_eq!(pythons(places.into_iter()).collect::<Vec<_>>(), [exe]);
    }

    /// Where none is named, the nearest one does.
    #[test]
    fn a_release_that_is_named_is_that_very_one() {
        let releases = ["6.6", "7.0"].map(|name| Release {
            name: name.into(),
            exe: PathBuf::new(),
        });
        let tools = Tools {
            releases: releases.into(),
            python: Some("python".into()),
            ..Tools::default()
        };
        for (name, nearest) in [("6.5", "6.6"), ("7.0.2", "7.0")] {
            assert_eq!(tools.hec_ras(name).unwrap().release.name, nearest);
            let why = tools.exactly(name).unwrap_err();
            assert_eq!(why, format!("HEC-RAS {name} is not installed"));
        }
        assert_eq!(tools.exactly("6.6").unwrap().release.name, "6.6");
    }

    #[test]
    fn a_python_that_was_too_slow_is_not_called_missing() {
        use PythonCheck::{Has, NoAnswer, NoRas, TooSlow};
        let answers = |chosen: Option<PythonCheck>, others: &[PythonCheck]| {
            let named = |a| (PathBuf::from(format!("{a:?}")), a);
            let mut tools =
                Tools::with_python(chosen.map(named), others.iter().map(|a| named(a.clone())));
            tools.releases = vec![Release {
                name: "6.6".into(),
                exe: PathBuf::new(),
            }];
            tools
        };
        for tools in [
            answers(None, &[NoRas, TooSlow]),
            answers(Some(TooSlow), &[]),
        ] {
            let why = tools.hec_ras("6.6").unwrap_err();
            assert!(why.contains("did not answer in time"), "{why}");
            assert!(!why.contains("pip install"), "{why}");
        }
        let why = answers(None, &[NoRas]).hec_ras("6.6").unwrap_err();
        assert!(why.contains("pip install"), "{why}");
        // One that ends without an answer is there, and installing it again is no advice.
        let place = std::env::temp_dir().join("Python314").join("python.exe");
        let shop = std::env::temp_dir().join("windowsapps").join("python.exe");
        let why = |checks: &[(&Path, PythonCheck)]| {
            let checks = checks.iter().map(|(p, a)| (p.to_path_buf(), a.clone()));
            let mut tools = Tools::with_python(None, checks);
            tools.releases = answers(None, &[]).releases;
            tools.hec_ras("6.6").unwrap_err()
        };
        let broken = why(&[(Path::new("python"), NoAnswer), (&place, NoAnswer)]);
        let named = format!("Python at {} ended without an answer", place.display());
        assert!(broken.contains(&named), "{broken}");
        assert!(!broken.contains("pip install"), "{broken}");
        assert!(why(&[(&place, NoAnswer), (&shop, TooSlow)]).contains("in time"));
        // Neither a name nor what Windows offers shows that there is one, and one that only lacks
        // RAS Commander is the easier way.
        for checks in [
            [(Path::new("python"), NoAnswer), (&*shop, NoAnswer)],
            [(&*place, NoAnswer), (Path::new("python3"), NoRas)],
        ] {
            let why = why(&checks);
            assert!(why.contains("pip install"), "{why}");
        }
        let found = answers(None, &[TooSlow, Has]);
        assert!(!found.python_too_slow && found.hec_ras("6.6").is_ok());
        let chosen = answers(Some(TooSlow), &[Has]).chosen_python_problem;
        assert!(chosen.unwrap().contains("did not answer in time"));
    }

    #[test]
    fn keep_mesh_checks_only_the_selected_python() {
        use PythonCheck::{Has, Limited, NoRas};
        let limited = (PathBuf::from("python-a"), Limited("Shapely 2".into()));
        let usual = (PathBuf::from("python-b"), Has);
        let good = Tools::with_python(Some(usual.clone()), [limited.clone()].into_iter());
        assert_eq!(good.mesh_problem, None);
        let other = Tools::with_python(
            Some(("python-c".into(), NoRas)),
            [limited, usual].into_iter(),
        );
        assert_eq!(other.mesh_problem.as_deref(), Some("Shapely 2"));
    }

    #[test]
    fn a_chosen_python_is_tried_first_and_a_bad_one_falls_back() {
        use PythonCheck::{Has, NoAnswer, NoRas, NotPython, NotThere};
        let dir = Temporary::new(&std::env::temp_dir(), "ras-gui-choice").unwrap();
        let chosen = dir.0.join("python.exe");
        let good = dir.0.join("python3.exe");
        let other = dir.0.join("python-other.exe");
        let candidates = vec![(other.clone(), NoRas), (good.clone(), Has)];
        // The chosen one wins, even though the search would find another.
        let (found, problem) = resolve_from(Some((chosen.clone(), Has)), candidates.clone());
        assert_eq!(found, Some(chosen.clone()));
        assert_eq!(problem, None);
        // One without RAS Commander falls back, and says so in one sentence.
        let (found, problem) = resolve_from(Some((chosen.clone(), NoRas)), candidates.clone());
        assert_eq!(found, Some(good.clone()));
        let problem = problem.expect("a problem");
        assert!(problem.contains("has no RAS Commander"), "{problem}");
        assert!(problem.contains("automatically"), "{problem}");
        assert_eq!(problem.matches('.').count(), 1, "{problem}");
        // One that did not answer is never said to lack RAS Commander.
        let (found, problem) = resolve_from(Some((chosen.clone(), NoAnswer)), candidates.clone());
        assert_eq!(found, Some(good.clone()));
        let problem = problem.expect("a problem");
        assert!(problem.contains("did not answer"), "{problem}");
        assert!(!problem.contains("has no RAS Commander"), "{problem}");
        // A file that is not a Python program says that instead.
        let ras = dir.0.join("Ras.exe");
        let (found, problem) = resolve_from(Some((ras.clone(), NotPython)), candidates.clone());
        assert_eq!(found, Some(good.clone()));
        let problem = problem.expect("a problem");
        assert!(problem.contains("not a Python program"), "{problem}");
        // One that is gone is called that, until the search finds it again.
        let (_, problem) = resolve_from(Some((chosen.clone(), NotThere)), candidates.clone());
        let problem = problem.expect("a problem");
        assert!(problem.contains("you chose is not there"), "{problem}");
        // No other one found: the sentence says so.
        let none = vec![(other.clone(), NoRas)];
        let (found, problem) = resolve_from(Some((chosen.clone(), NoAnswer)), none);
        assert_eq!(found, None);
        let problem = problem.expect("a problem");
        assert!(problem.contains("no other"), "{problem}");
        // No choice: the first of the search that has it.
        let (found, problem) = resolve_from(None, candidates);
        assert_eq!(found, Some(good));
        assert_eq!(problem, None);
    }

    #[test]
    fn only_a_python_name_is_started_and_only_its_word_is_believed() {
        let dir = Temporary::new(&std::env::temp_dir(), "ras-gui-check").unwrap();
        // A name that is not Python is never started, whatever it would say.
        assert_eq!(
            check_python_within(&dir.0.join("Ras.exe"), Duration::from_secs(5)),
            PythonCheck::NotPython
        );
        assert_eq!(
            check_python_within(&dir.0.join("python.exe"), Duration::from_secs(5)),
            PythonCheck::NotThere
        );
        assert!(is_python_program(&dir.0.join("Python.EXE")));
        assert!(is_python_program(&dir.0.join("python3.12")));
        assert!(!is_python_program(&dir.0.join("Ras.exe")));
        assert!(!is_python_program(&dir.0.join("mypython.exe")));
        // A program that only ends well, without the word, is not believed.
        let source = if cfg!(windows) {
            PathBuf::from(std::env::var_os("SystemRoot").unwrap())
                .join("System32")
                .join("cmd.exe")
        } else {
            PathBuf::from("/usr/bin/true")
        };
        let fake = dir.0.join(if cfg!(windows) {
            "python.exe"
        } else {
            "python"
        });
        std::fs::copy(&source, &fake).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        assert_eq!(
            check_python_within(&fake, Duration::from_secs(10)),
            PythonCheck::NoAnswer
        );
    }

    #[test]
    fn a_folder_that_an_earlier_program_left_behind_is_in_nobodys_way() {
        let dir = Temporary::new(&std::env::temp_dir(), "ras-gui-left").unwrap();
        let first = Temporary::new(&dir.0, "work").unwrap();
        let name = first.0.file_name().unwrap().to_str().unwrap();
        let (start, n) = name.rsplit_once('-').unwrap();
        let n: usize = n.parse().unwrap();
        let left: Vec<PathBuf> = (n + 1..n + 50)
            .map(|n| dir.0.join(format!("{start}-{n}")))
            .collect();
        for folder in &left {
            std::fs::create_dir(folder).unwrap();
            std::fs::write(folder.join("said.txt"), "of another").unwrap();
        }
        let next = Temporary::new(&dir.0, "work").unwrap();
        assert!(!left.contains(&next.0));
        assert!(std::fs::read_dir(&next.0).unwrap().next().is_none());
        drop(next);
        assert!(left.iter().all(|folder| folder.join("said.txt").is_file()));
        // What can't be created for another reason is still said.
        assert!(Temporary::new(&dir.0.join("not there"), "work").is_err());
    }

    #[test]
    fn a_python_that_prints_much_before_the_word_is_understood() {
        let dir = Temporary::new(&std::env::temp_dir(), "ras-gui-talks").unwrap();
        let text = dir.0.join("said.txt");
        let say = |last: &str| {
            let much = "a word to begin with ".repeat(50_000);
            let lines = "one\r\n".repeat(9_000);
            std::fs::write(&text, format!("{much}\r\n{lines}{last}\r\n")).unwrap();
            let mut c = quiet(Path::new(if cfg!(windows) { "cmd" } else { "cat" }));
            if cfg!(windows) {
                c.args(["/d", "/c", "type"]);
            }
            c.arg("said.txt").current_dir(&dir.0);
            ask(c, Duration::from_secs(20))
        };
        assert_eq!(say(PYTHON_HAS), PythonCheck::Has);
        let why = "Keeping the mesh needs Shapely 2 or newer, 1.8 is installed.";
        assert_eq!(
            say(&format!("{why}\r\n{PYTHON_HAS}")),
            PythonCheck::Limited(why.into())
        );
        assert_eq!(say(PYTHON_LACKS), PythonCheck::NoRas);
        assert_eq!(say("nothing of it"), PythonCheck::NoAnswer);
        // The word is the whole line, however long that is.
        let wide = " ".repeat(99);
        for last in [
            format!("{PYTHON_HAS}{wide}wrong"),
            format!("{wide}no {PYTHON_HAS}"),
        ] {
            assert_eq!(say(&last), PythonCheck::NoAnswer, "{last}");
        }
    }

    #[test]
    fn a_python_that_leaves_a_program_behind_has_still_answered() {
        let ask = |word: &str| {
            let mut c = quiet(Path::new(if cfg!(windows) { "cmd" } else { "sh" }));
            if cfg!(windows) {
                c.args(["/d", "/c", "start", "/b", "ping", "-n", "9", "127.0.0.1"]);
                c.args(["&", "echo", word]);
            } else {
                c.args(["-c", &format!("sleep 8 & echo {word}")]);
            }
            let start = Instant::now();
            let answer = ask(c, Duration::from_secs(20));
            let took = start.elapsed();
            assert!(took < Duration::from_secs(6), "{word}: {took:?}");
            answer
        };
        assert_eq!(ask(PYTHON_LACKS), PythonCheck::NoRas);
        assert_eq!(ask("nothing"), PythonCheck::NoAnswer);
    }

    #[test]
    fn a_python_that_hangs_is_stopped_after_the_limit() {
        let mut c = quiet(Path::new(if cfg!(windows) { "ping" } else { "sleep" }));
        c.args(match cfg!(windows) {
            true => &["-n", "30", "127.0.0.1"][..],
            false => &["30"],
        });
        let start = Instant::now();
        assert_eq!(ask(c, Duration::from_millis(300)), PythonCheck::TooSlow);
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "it was not stopped"
        );
    }

    #[test]
    fn releases_come_from_every_folder_that_has_some() {
        let dir = Temporary::new(&std::env::temp_dir(), "ras-gui-releases").unwrap();
        let roots = ["empty", "one", "two", "absent"].map(|n| dir.0.join(n));
        std::fs::create_dir(&roots[0]).unwrap();
        for (root, name) in [(1, "7.0.2"), (1, "6.6"), (2, "6.6"), (2, "6.4.1")] {
            let folder = roots[root].join(name);
            std::fs::create_dir_all(&folder).unwrap();
            std::fs::write(folder.join("Ras.exe"), "").unwrap();
        }
        let first = roots[1].clone();
        let found = installed(roots);
        let names: Vec<&str> = found.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, ["6.4.1", "6.6", "7.0.2"]);
        assert!(found[1].exe.starts_with(first));
    }

    #[test]
    fn a_copy_leaves_out_results_the_plan_does_not_name() {
        let dir = Temporary::new(&std::env::temp_dir(), "ras-gui-copy").unwrap();
        let from = dir.0.join("model");
        let write = |name: &str, text: &str| {
            let path = from.join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        };
        write("M.p02", "Geom File= G04 \nFlow File=u01\n");
        write("M.u01", "Prior WS Filename=M.p03.hdf\n");
        for name in [
            "M.p02.hdf",
            "M.p03.hdf",
            "M.p04.tmp.hdf",
            "M.g04.hdf",
            "Terrain/T.hdf",
        ] {
            write(name, "x");
        }
        write("fast-unsteady-runs/run.json", "x");
        let look = format!("{}1-0", crate::stage::LOOK);
        write(&format!("{look}/M.p09.hdf"), "x");
        let to = dir.0.join("copy");
        std::fs::create_dir(&to).unwrap();
        let order = Order {
            mesh: Default::default(),
            project: from.join("M.prj"),
            runs_dir: from.join("fast-unsteady-runs"),
            plans: vec![from.join("M.p02")],
            task: Task::Prepare,
            hec_ras: Err(String::new()),
            precompute: None,
            notes: PathBuf::new(),
            named: None,
            texts: Texts::default(),
        };
        copy_project(&order, &from, &to, &|| false, &|_| ()).unwrap();
        for (name, there) in [
            ("M.u01", true),
            ("M.p03.hdf", true),
            ("M.g04.hdf", true),
            ("Terrain/T.hdf", true),
            ("M.p02.hdf", false),
            ("M.p04.tmp.hdf", false),
            ("fast-unsteady-runs", false),
            (&look, false),
        ] {
            assert_eq!(to.join(name).exists(), there, "{name}");
        }

        // What was made for a plan is found again, and only for that plan.
        std::fs::create_dir(made_dir(&order.runs_dir)).unwrap();
        let kept = new_name(&order.runs_dir, &order.plans[0]);
        let write = |name: &str, bytes: &[u8]| std::fs::write(to.join(name), bytes).unwrap();
        write("M.p02.tmp.hdf", &made_up::hdf("02", ""));
        write("M.x04", made_up::execution("02").as_bytes());
        write("M.b02", b"HEC-RAS 6.6 Sept");
        let useless =
            |to_keep: &Path, task| match keep(&to, &order.plans[0], to_keep, task, false, None) {
                Err(NotKept::Useless(e)) => e,
                other => panic!("{other:?}"),
            };
        let e = useless(&kept, order.task);
        assert!(e.contains("cannot be used: M.b02 is cut off"), "{e}");
        assert!(made(&order.runs_dir, &order.plans[0]).is_empty());
        write("M.b02", made_up::boundary("02").as_bytes());
        keep(&to, &order.plans[0], &kept, order.task, false, None).unwrap();
        let found = made(&order.runs_dir, &order.plans[0]);
        assert_eq!(found.len(), 1);
        for name in ["M.b02", "M.x04"] {
            assert!(found[0].with_file_name(name).is_file(), "{name}");
        }
        assert!(made(&order.runs_dir, &from.join("M.p03")).is_empty());
        let names = [(); 2].map(|()| {
            let name = new_name(&order.runs_dir, &order.plans[0]);
            std::fs::create_dir(&name).unwrap();
            name
        });
        assert_ne!(names[0], names[1], "made in the same moment");
        let e = useless(&names[0], Task::Compute);
        assert!(e.contains("No plan HDF"), "{e}");
    }
}

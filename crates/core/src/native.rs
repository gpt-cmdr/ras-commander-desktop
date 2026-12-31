//! Makes the files a plan lacks: with the Rust pre-compute engine when it takes the plan, otherwise
//! with HEC-RAS through RAS Commander. HEC-RAS can also compute a plan in full.
//!
//! HEC-RAS changes the project it works on, so it gets a copy beside the project's folder, where
//! relative paths such as `..\Terrain` still hold. What it writes is kept among the project's runs and
//! the copy is removed. The project's own files stay as they are.

use crate::prepared;
use crate::progress::{Stage, Standing};
use crate::project::{Companions, hdf_version};
use serde_json::Value;
use std::collections::HashMap;
use std::io::{BufRead as _, BufReader, Read, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

mod extras;
mod outside;
mod runs;
mod texts;

use extras::Extras;
pub(crate) use extras::{beside, messages, not_kept};
pub use runs::NativeRun;
pub use runs::runs;
use runs::{Going, now_ms};
pub use texts::Texts;

const SCRIPT: &str = include_str!("native.py");
const MARK: &str = "RAS-GUI ";

/// Names the Python that has RAS Commander.
pub const PYTHON_ENV: &str = "RAS_COMMANDER_PYTHON";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Task {
    /// Writes what the engine reads, and stops before the solve.
    Prepare,
    /// Computes the plan in HEC-RAS.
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
        let mut look = |(path, answer): &(PathBuf, PythonCheck)| match answer {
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
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PythonCheck {
    Has,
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
    c.args([
        "-c",
        concat!(
            "import importlib.util as u; ",
            "print('RAS_COMMANDER_FOUND' if u.find_spec('ras_commander') and u.find_spec('psutil') ",
            "else 'RAS_COMMANDER_MISSING')"
        ),
    ]);
    c.current_dir(std::env::temp_dir());
    ask(c, limit)
}

/// What a program prints, held to the two words. One that takes longer than `limit` is stopped.
fn ask(mut c: Command, limit: Duration) -> PythonCheck {
    // It prints into a file. With a pipe, one that prints much waits for its reader, and the reader
    // waits for every program that the first one leaves behind.
    let Ok(dir) = Temporary::new(&std::env::temp_dir(), "ras-commander-python") else {
        return PythonCheck::NoAnswer;
    };
    let said = dir.0.join("said.txt");
    let Ok(file) = std::fs::File::create(&said) else {
        return PythonCheck::NoAnswer;
    };
    let child = c.stdout(file).stderr(Stdio::null()).spawn();
    drop(c);
    let Ok(mut child) = child else {
        return PythonCheck::NoAnswer;
    };
    let start = Instant::now();
    while !matches!(child.try_wait(), Ok(Some(_))) {
        let late = start.elapsed() >= limit;
        if late || std::fs::metadata(&said).is_ok_and(|m| m.len() > MUCH) {
            let _ = child.kill();
            let _ = child.wait();
            if late {
                return PythonCheck::TooSlow;
            }
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let text = std::fs::read(&said).unwrap_or_default();
    let has = |word: &str| {
        let mut lines = text.split(|b| *b == b'\n');
        lines.any(|line| line.trim_ascii() == word.as_bytes())
    };
    if has(PYTHON_HAS) {
        PythonCheck::Has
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
        let found = candidates.find(|(p, v)| *v == PythonCheck::Has && Some(p.as_path()) != skip);
        found.map(|(p, _)| p)
    };
    match chosen {
        None => (auto(None), None),
        Some((path, PythonCheck::Has)) => (Some(path), None),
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
    /// The plan files, such as `Model.p02`.
    pub plans: Vec<PathBuf>,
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
    Doing(String),
    /// Who does what with which plan, with the stage it is in.
    At(String, Standing),
    /// The same when it does not go on by itself, and what can be done about it.
    Stuck(String, &'static str),
    /// A plan by its number (`p02`), with why there are no files for it, if so.
    Ended(String, Option<String>),
}

impl Said {
    /// What is being done, for a person to read.
    pub fn doing(&self) -> Option<String> {
        match self {
            Self::Doing(what) | Self::Stuck(what, _) => Some(what.clone()),
            Self::At(who, standing) => Some(format!("{who}: {}", standing.text())),
            Self::Ended(..) => None,
        }
    }
}

fn plan_number(plan: &Path) -> String {
    let extension = plan.extension().unwrap_or_default().to_string_lossy();
    extension.to_ascii_lowercase()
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
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = parent.join(format!("{name}-{}-{n}", std::process::id()));
        std::fs::create_dir(&dir)
            .map_err(|e| format!("could not create {}: {e}", dir.display()))?;
        Ok(Self(dir))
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

/// The end of an order whose [`Order::texts`] hold something else by now.
pub const CHANGED: &str = "The model was changed meanwhile";

fn carry_out(order: &Order, cancel: &AtomicBool, say: &dyn Fn(Said)) -> Result<(), String> {
    std::fs::create_dir_all(made_dir(&order.runs_dir))
        .map_err(|e| format!("could not create {}: {e}", order.runs_dir.display()))?;
    let folder = order.project.parent().ok_or("the project has no folder")?;
    let beside = folder
        .parent()
        .ok_or("the project's folder has no parent")?;
    let stem = order.project.file_stem().unwrap_or_default();
    let stem = stem.to_string_lossy();
    order.unchanged()?;
    let copied = || {
        let copy = Temporary::new(beside, &format!(".hec-ras-copy-of-{stem}"))?;
        let read_ms = now_ms();
        let stopped = || cancel.load(Ordering::Relaxed);
        let written = copy_project(order, folder, &copy.0, &stopped, say)?;
        // It has the texts that a person was asked about. What was copied after them can be newer.
        order.unchanged()?;
        Ok::<_, String>((copy, read_ms, written))
    };
    let rust = order.precompute.as_ref();
    let rust = rust.filter(|_| order.task == Task::Prepare);
    // It does not write into the project's folder, so it works there when nobody was asked.
    let asked = rust.is_some() && !order.texts.is_empty();
    let copy = asked.then(copied).transpose()?;
    let from = copy.as_ref().map_or(folder, |(copy, ..)| &copy.0);
    let mut left = Vec::new();
    for plan in &order.plans {
        if let Some(exe) = rust {
            let who = format!("Rust program, {}", plan_number(plan));
            say(Said::At(who, stands(Stage::PreCompute)));
            let out = Temporary::new(beside, &format!(".pre-compute-of-{stem}"))?;
            let read = from.join(plan.file_name().unwrap_or_default());
            let declined = with_rust(exe, &read, &out.0.join("files"), order, cancel)?;
            match (declined, &order.hec_ras) {
                (None, _) => say(Said::Ended(plan_number(plan), None)),
                (Some(_), Ok(_)) => left.push(plan),
                (Some(why), Err(missing)) => {
                    let why = format!(
                        "The Rust pre-compute program cannot prepare this plan, so it needs HEC-RAS. \
                         {missing}.\nThe pre-compute program says: {why}"
                    );
                    say(Said::Ended(plan_number(plan), Some(why)));
                }
            }
        } else {
            left.push(plan);
        }
    }
    if left.is_empty() {
        return Ok(());
    }
    let HecRas { release, python } = order.hec_ras.as_ref().map_err(Clone::clone)?;
    let (copy, read_ms, written) = copy.map_or_else(copied, Ok)?;
    let mut extras = Extras::new(&copy.0, written);

    let script = Temporary::new(&std::env::temp_dir(), "ras-gui-native")?;
    let run_py = script.0.join("run.py");
    std::fs::write(&run_py, SCRIPT).map_err(|e| format!("{}: {e}", run_py.display()))?;
    let mut command = quiet(python);
    // In its own folder, so no file of the project can stand in for a Python module.
    command.current_dir(&script.0).arg(&run_py);
    // The script works in another folder.
    let project = copy.0.join(order.project.file_name().unwrap_or_default());
    command.arg(std::path::absolute(&project).unwrap_or(project));
    command.arg(&release.exe);
    command.arg(match order.task {
        Task::Prepare => "prepare",
        Task::Compute => "compute",
    });
    command.args(left.iter().map(|p| plan_number(p)[1..].to_owned()));
    command.env("PYTHONUTF8", "1");
    command.stdin(Stdio::piped());
    command.stdout(Stdio::piped()).stderr(Stdio::piped());
    let child = command
        .spawn()
        .map_err(|e| format!("could not start {}: {e}", python.display()))?;
    let from = (release.name.as_str(), read_ms);
    let end = follow(child, &left, &mut extras, order, from, cancel, say);
    if let (Err(why), Some(run)) = (&end, &extras.run) {
        run.failed(&order.runs_dir, why);
    }
    end
}

fn stands(stage: Stage) -> Standing {
    Standing {
        stage,
        ..Standing::default()
    }
}

/// Has the Rust pre-compute program make the plan's files, and says why it did not. Being stopped is
/// an error, so that HEC-RAS is not tried next.
fn with_rust(
    exe: &Path,
    plan: &Path,
    out: &Path,
    order: &Order,
    cancel: &AtomicBool,
) -> Result<Option<String>, String> {
    let mut c = quiet(exe);
    c.arg("build").arg(plan).arg("--out").arg(out);
    c.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = match c.spawn() {
        Ok(child) => child,
        Err(e) => return Ok(Some(format!("it did not start: {e}"))),
    };
    let report = read_to_end(child.stdout.take());
    let error = read_to_end(child.stderr.take());
    loop {
        if cancel.load(Ordering::Relaxed) {
            stop(&mut child);
            return Err(STOPPED.into());
        }
        match child.try_wait() {
            Ok(Some(status)) if status.success() => {
                let of_another = of_another_release(out, plan, order);
                return Ok(of_another.or_else(|| keep(out, plan, order, None).err()));
            }
            Ok(Some(status)) => {
                let error = error.join().unwrap_or_default();
                let error = error.lines().next().map(str::to_owned);
                let why = declined(&report.join().unwrap_or_default()).or(error);
                return Ok(Some(why.unwrap_or(status.to_string())));
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
            Err(e) => {
                stop(&mut child);
                return Ok(Some(format!("lost track of it: {e}")));
            }
        }
    }
}

/// What is against files that are not of the release a person named. They say themselves whose they are.
fn of_another_release(folder: &Path, plan: &Path, order: &Order) -> Option<String> {
    let wanted = order.named.as_ref()?;
    let name = plan.file_name()?.to_string_lossy();
    let is = hdf_version(&folder.join(format!("{name}.tmp.hdf")));
    let is = is.unwrap_or_else(|| "an unknown version".into());
    (is != *wanted).then(|| format!("it makes the files of {is}, not of {wanted}"))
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

/// Reads what the script says, and stops it and HEC-RAS when asked to.
fn follow(
    mut child: Child,
    plans: &[&PathBuf],
    extras: &mut Extras,
    order: &Order,
    (release, read_ms): (&str, u64),
    cancel: &AtomicBool,
    say: &dyn Fn(Said),
) -> Result<(), String> {
    let (tx, lines) = channel();
    if let Some(out) = child.stdout.take() {
        std::thread::spawn(move || {
            for line in BufReader::new(out).lines().map_while(Result::ok) {
                let _ = tx.send(line);
            }
        });
    }
    let log = read_to_end(child.stderr.take());
    let mut go_on = child.stdin.take();
    let (mut ended, mut now) = (0, String::new());
    let (mut who, mut at) = (String::new(), None);
    let mut hear = |line: String| {
        let said = line.strip_prefix(MARK);
        let Some(said) = said.and_then(|l| serde_json::from_str::<Value>(l).ok()) else {
            return;
        };
        if let Some(n) = said["started"].as_str() {
            let doing = match order.task {
                Task::Prepare => "preparing",
                Task::Compute => "computing",
            };
            now = format!("HEC-RAS {release} is {doing} p{n}");
            (who, at) = (format!("HEC-RAS {release}, p{n}"), None);
            say(Said::Doing(now.clone()));
            let plan = plans.iter().find(|p| plan_number(p)[1..] == *n);
            let plan = plan.filter(|_| order.task == Task::Compute);
            extras.run = plan.map(|p| Going::new(p, release, read_ms));
        }
        let stage = serde_json::from_value::<Stage>(said["stage"].clone()).ok();
        // It is ended once its solver starts, when it only prepares a plan.
        if let Some(stage) = stage
            && (order.task == Task::Compute || stage < Stage::Computing)
        {
            let moment = said["at"].as_str().and_then(prepared::minutes);
            let standing = Standing {
                simulated: moment.map(prepared::moment),
                ..stands(stage)
            };
            at = Some(Said::At(who.clone(), standing));
            say(at.clone().unwrap());
        }
        if let Some(since) = said["quiet"].as_str() {
            say(Said::Stuck(
                format!("{now}, but nothing has moved since {since}"),
                "It may be waiting for something that nobody sees. If you stop it, your project \
                 stays as it is.",
            ));
        }
        if let Some(what) = said["asks"].as_str() {
            say(Said::Stuck(
                format!("{now}, but it shows a message that this program can't answer: {what}"),
                ANSWER_BOX,
            ));
        }
        if said["moving"] == true {
            say(at.clone().unwrap_or(Said::Doing(now.clone())));
        }
        if let Some(n) = said["ended"].as_str() {
            ended += 1;
            let number = format!("p{n}");
            let plan = plans.iter().find(|p| plan_number(p) == number);
            let messages = said["messages"].as_array().into_iter().flatten();
            extras.messages = messages
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect();
            let shown = extras.messages.iter().map(|m| format!("\nIt showed: {m}"));
            let shown: String = shown.collect();
            let kept = match (said["error"].as_str(), plan) {
                (Some(e), Some(plan)) => {
                    Err(with_messages(&format!("{e}{shown}"), &extras.copy, plan))
                }
                (None, Some(plan)) => {
                    let copy = extras.copy.clone();
                    let last = ended == plans.len();
                    let kept = keep(&copy, plan, order, Some((extras, last, cancel)));
                    kept.map_err(|e| e + &shown)
                }
                (_, None) => Ok(None),
            };
            if let Err(why) = &kept {
                extras.skip();
                if let Some(run) = &extras.run {
                    run.failed(&order.runs_dir, why);
                }
            }
            extras.run = None;
            // The script waits for this with the next plan, which can write into the same files.
            if !cancel.load(Ordering::Relaxed)
                && let Some(script) = &mut go_on
            {
                let _ = script.write_all(b"\n");
            }
            say(Said::Ended(number, kept.unwrap_or_else(Some)));
        }
    };
    let status = loop {
        if cancel.load(Ordering::Relaxed) {
            stop(&mut child);
            return Err(STOPPED.into());
        }
        while let Ok(line) = lines.try_recv() {
            hear(line);
        }
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => std::thread::sleep(Duration::from_millis(100)),
            Err(e) => {
                stop(&mut child);
                return Err(format!("lost track of HEC-RAS: {e}"));
            }
        }
    };
    // What was still on its way when the script ended.
    while let Ok(line) = lines.recv_timeout(Duration::from_secs(2)) {
        hear(line);
    }
    let Some(next) = plans.get(ended) else {
        return Ok(());
    };
    if order.task == Task::Compute && extras.run.is_none() {
        // It broke down before it said that it begins with this one.
        extras.run = Some(Going::new(next, release, read_ms));
    }
    let log = log.join().unwrap_or_default();
    // RAS Commander logs there too.
    let error = |l: &&str| !l.trim().is_empty() && !l.contains(" - INFO - ");
    let last = log.lines().rev().find(error);
    Err(match last {
        Some(l) => format!("RAS Commander stopped: {l}"),
        None => format!("RAS Commander stopped ({status})"),
    })
}

/// Ends the script and the HEC-RAS it started, and no other HEC-RAS.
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

/// Checks what was made for a plan and moves it out of the copy, with what else HEC-RAS wrote and
/// whether this was the last plan. Returns what went wrong although the results are kept.
fn keep(
    copy: &Path,
    plan: &Path,
    order: &Order,
    mut extras: Option<(&mut Extras, bool, &AtomicBool)>,
) -> Result<Option<String>, String> {
    let hdf = match order.task {
        Task::Prepare => ".tmp.hdf",
        Task::Compute => ".hdf",
    };
    let name = plan.file_name().unwrap_or_default().to_string_lossy();
    let hdf = copy.join(format!("{name}{hdf}"));
    if !hdf.is_file() {
        return Err(with_messages("No plan HDF was written", copy, plan));
    }
    let companions = companions(copy, plan)?;
    let wrong = match order.task {
        Task::Prepare => prepared::problem(&hdf, &companions),
        Task::Compute => prepared::whole(&hdf).err(),
    };
    if let Some(e) = wrong {
        let e = format!("What was made cannot be used: {e}");
        return Err(with_messages(&e, copy, plan));
    }
    let Companions {
        boundary,
        execution,
    } = companions;
    let to = new_name(&order.runs_dir, plan);
    let failed = |e: std::io::Error| format!("could not keep the files in {}: {e}", to.display());
    std::fs::create_dir(&to).map_err(failed)?;
    let more = match (&mut extras, order.task) {
        (Some((extras, last, _)), Task::Compute) => extras.keep(&to, *last),
        (Some((extras, _, _)), Task::Prepare) => extras.keep_messages(&to),
        (None, _) => Ok(()),
    };
    let run = extras
        .and_then(|(extras, _, cancel)| extras.run.as_ref().map(|run| run.finished(&hdf, cancel)));
    // The HDF comes after them: once it is there, so is what belongs to it.
    for file in [boundary, execution, hdf] {
        if file.is_file() {
            let new = to.join(file.file_name().unwrap_or_default());
            extras::take(&file, &new, false).map_err(failed)?;
        }
    }
    // Not before, or a run without results would count as a good one.
    if let Some(run) = run {
        run.note(&to);
    }
    Ok(more.err().map(|e| {
        let to = outside::shown(&to);
        format!("What HEC-RAS made is in {to}, but not everything it wrote or showed with it ({e})")
    }))
}

/// `04` from the plan's `Geom File=g04`.
fn geometry_number(plan: &Path) -> Option<String> {
    let keys = outside::keys(plan, std::fs::read(plan).ok()?).ok()?;
    let name = keys.values("Geom File").next()?;
    name.strip_prefix(['g', 'G']).map(Into::into)
}

/// The project's files, without earlier results the plans do not name. Returns where in the copy the
/// plans write more than their results.
fn copy_project(
    order: &Order,
    from: &Path,
    to: &Path,
    stopped: &dyn Fn() -> bool,
    say: &dyn Fn(Said),
) -> Result<HashMap<PathBuf, String>, String> {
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
            let about = std::fs::metadata(&path).map_err(|e| failed(&path, e))?;
            let new = new.join(name);
            if about.is_dir() {
                // A junction can lead back to the project, or even to the copy beside it.
                if path != order.runs_dir
                    && !name.eq_ignore_ascii_case(".git")
                    && !outside::loops_back(&path, from, to).map_err(|e| failed(&path, e))?
                {
                    std::fs::create_dir(&new).map_err(|e| full(&path, e))?;
                    folders.push((path, new));
                }
            } else {
                files.push((path, new, about));
            }
        }
    }
    let outside::Contents { mut texts, written } =
        outside::include(order, from, to, &mut files, stopped)?;
    let total: u64 = files.iter().map(|(.., about)| about.len()).sum();
    let mut done = 0;
    let mut buffer = vec![0; 4 << 20];
    let mut told: Option<Instant> = None;
    for (path, new, about) in files {
        if stopped() {
            return Err(STOPPED.into());
        }
        // Use the very text we checked, even if someone has since saved the plan again.
        let text = texts.remove(&path);
        let data = text.is_none()
            && ["dss", "hdf", "rst"].iter().any(|e| {
                let extension = path.extension();
                extension.is_some_and(|x| x.eq_ignore_ascii_case(e))
            });
        let mut read: Box<dyn Read> = match text {
            Some(bytes) => Box::new(std::io::Cursor::new(bytes)),
            None => Box::new(std::fs::File::open(&path).map_err(|e| failed(&path, e))?),
        };
        let mut write = std::fs::File::create(&new).map_err(|e| full(&path, e))?;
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
                say(Said::Doing(text));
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
    Ok(written)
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
    cancel: Arc<AtomicBool>,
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
        Self::observed(order, wake, |_| {}, |_| {})
    }

    pub fn observed(
        order: Order,
        wake: impl Fn() + Clone + Send + 'static,
        report: impl Fn(&Said) + Send + 'static,
        ended: impl FnOnce(&Result<(), String>) + Send + 'static,
    ) -> Self {
        let cancel = Arc::new(AtomicBool::new(false));
        let (said_tx, said) = channel();
        let (done_tx, done) = channel();
        let left = order.plans.iter().map(|p| plan_number(p)).collect();
        let task = order.task;
        let flag = cancel.clone();
        let thread = std::thread::spawn(move || {
            let news = wake.clone();
            let work = || {
                let result = crate::solvers::ordinary_job().and_then(|_job| {
                    carry_out(&order, &flag, &|s| {
                        report(&s);
                        let _ = said_tx.send(s);
                        news();
                    })
                });
                ended(&result);
                result
            };
            crate::tell(done_tx, work, wake);
        });
        Self {
            cancel,
            thread: Some(thread),
            said,
            done: Some(done),
            started: Instant::now(),
            left,
            task,
        }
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
        self.cancel.store(true, Ordering::Relaxed);
    }

    /// Whether nothing of it goes on any more, also no clearing up.
    pub fn is_done(&self) -> bool {
        self.thread.as_ref().is_none_or(JoinHandle::is_finished)
    }
}

/// Closing the window must not leave HEC-RAS running unseen, or the copy behind.
impl Drop for Work {
    fn drop(&mut self) {
        self.cancel();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

#[cfg(test)]
mod copy_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::made_up;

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
            let mut tools = Tools::with_python(chosen.map(named), others.iter().map(|a| named(*a)));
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
            let checks = checks.iter().map(|(p, a)| (p.to_path_buf(), *a));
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
        let to = dir.0.join("copy");
        std::fs::create_dir(&to).unwrap();
        let mut order = Order {
            project: from.join("M.prj"),
            runs_dir: from.join("fast-unsteady-runs"),
            plans: vec![from.join("M.p02")],
            task: Task::Prepare,
            hec_ras: Err(String::new()),
            precompute: None,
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
        ] {
            assert_eq!(to.join(name).exists(), there, "{name}");
        }

        // What was made for a plan is found again, and only for that plan.
        std::fs::create_dir(made_dir(&order.runs_dir)).unwrap();
        let write = |name: &str, bytes: &[u8]| std::fs::write(to.join(name), bytes).unwrap();
        write("M.p02.tmp.hdf", &made_up::hdf("02", ""));
        write("M.x04", made_up::execution("02").as_bytes());
        write("M.b02", b"HEC-RAS 6.6 Sept");
        let e = keep(&to, &order.plans[0], &order, None).unwrap_err();
        assert!(e.contains("cannot be used: M.b02 is cut off"), "{e}");
        assert!(made(&order.runs_dir, &order.plans[0]).is_empty());
        write("M.b02", made_up::boundary("02").as_bytes());
        keep(&to, &order.plans[0], &order, None).unwrap();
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
        order.task = Task::Compute;
        let e = keep(&to, &order.plans[0], &order, None).unwrap_err();
        assert!(e.contains("No plan HDF"), "{e}");
    }
}

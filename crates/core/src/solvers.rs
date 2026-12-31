//! Compare solvers on a worker thread. Reading a table never starts or settles a run.
use crate::engine::{self, Description, OptIn, Request, Solver, Status};
use crate::validate::{self, Kind, Numbers, Quantity, Settings};
use crate::{refusals, results};
use ras_commander_fast_hdf::hdf::metadata::MetadataValue;
use serde::{Deserialize, Serialize};
use std::fmt::Write;
use std::fs;
mod table;
#[cfg(all(test, windows))]
mod tests;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{RwLock, RwLockReadGuard, TryLockError, TryLockResult};
use table::{check_reference, date, label, private_paths, seconds};

const SCHEMA: &str = "ras-solver-comparison/v2";
pub(crate) const BUSY: &str = "Another job is running.";
static JOBS: RwLock<()> = RwLock::new(());

pub(crate) fn ordinary_job() -> Result<RwLockReadGuard<'static, ()>, String> {
    slot(JOBS.try_read())
}

// The lock protects no data. A panic releases the slot like any other exit.
fn slot<T>(result: TryLockResult<T>) -> Result<T, String> {
    match result {
        Ok(job) => Ok(job),
        Err(TryLockError::Poisoned(e)) => Ok(e.into_inner()),
        Err(TryLockError::WouldBlock) => Err(BUSY.into()),
    }
}

// Leave the empty file in place so all windows always lock the same file.
fn window_lock(notes: &Path, exclusive: bool) -> Result<fs::File, String> {
    if notes.as_os_str().is_empty() {
        return Err("The settings folder is unavailable.".into());
    }
    fs::create_dir_all(notes).map_err(engine::reason)?;
    let file = fs::File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(notes.join("solvers.lock"))
        .map_err(engine::reason)?;
    let lock = if exclusive {
        file.try_lock()
    } else {
        file.try_lock_shared()
    };
    lock.map_err(|e| match e {
        fs::TryLockError::WouldBlock => BUSY.to_owned(),
        fs::TryLockError::Error(e) => engine::reason(e),
    })?;
    Ok(file)
}

pub(crate) fn solver_job(notes: &Path) -> Result<(RwLockReadGuard<'static, ()>, fs::File), String> {
    Ok((ordinary_job()?, window_lock(notes, false)?))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Availability {
    Ready,
    Needs(OptIn),
    Cannot(String),
}

fn check(r: &Request, desc: &Description, solver: Solver, stop: &AtomicBool) -> Availability {
    let answer = r.engine.assess_solver(
        &r.input,
        desc,
        solver,
        r.choice.version,
        &r.choice.opt_in,
        &|| !stop.load(Ordering::Relaxed),
    );
    match answer {
        Err(e) => Availability::Cannot(e),
        Ok(a) if a.supported => Availability::Ready,
        Ok(a) => match a.opt_in {
            Some(need) if !need.is_empty() => Availability::Needs(need),
            _ => Availability::Cannot(
                refusals::reasons(&a.blocking)
                    .into_iter()
                    .next()
                    .unwrap_or_else(|| "The engine refused this solver.".into()),
            ),
        },
    }
}

/// Each answer belongs to this plan, engine, version and set of permissions only.
pub fn assess(r: &Request, stop: &AtomicBool) -> Result<Vec<(Solver, Availability)>, String> {
    static CHECKS: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _job = ordinary_job()?;
    let _checks = CHECKS.lock().unwrap_or_else(|e| e.into_inner());
    let desc = r.engine.describe()?;
    let mut answers = Vec::new();
    for group in Solver::ALL.chunks(3) {
        let desc = &desc;
        std::thread::scope(|s| {
            let jobs: Vec<_> = group
                .iter()
                .map(|&solver| s.spawn(move || (solver, check(r, desc, solver, stop))))
                .collect();
            for job in jobs {
                answers.push(job.join().map_err(|_| "The engine check failed.")?);
            }
            Ok::<_, String>(())
        })?;
    }
    Ok(answers)
}

#[derive(Clone, Debug)]
pub enum Reference {
    Solver(Solver),
    HecRas(PathBuf),
}

#[derive(Clone, Debug)]
pub struct Options {
    pub solvers: Vec<Solver>,
    /// One or three. Differences use the first successful result of each solver.
    pub repeats: u8,
    pub reference: Option<Reference>,
    pub settings: Option<Settings>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            solvers: vec![],
            repeats: 1,
            reference: None,
            settings: None,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Attempt {
    pub solver: String,
    pub record: Option<String>,
    pub permissions: Vec<String>,
    pub threads: Option<u64>,
    pub mkl_threads: Option<u64>,
    pub status: Status,
    pub computing: Option<f64>,
    pub total: Option<f64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Times {
    pub median: f64,
    pub min: f64,
    pub max: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Largest {
    pub difference: f64,
    pub tolerance: f64,
    pub unit: String,
    pub place: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Count {
    pub outside: u64,
    pub values: u64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Row {
    pub solver: String,
    pub computing: Option<Times>,
    pub total: Option<Times>,
    pub factor: Option<f64>,
    pub largest: Option<Largest>,
    pub highest: Option<Count>,
    pub over_time: Option<Count>,
    pub volume_percent: Option<f64>,
    pub notes: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Comparison {
    #[serde(skip)]
    pub path: PathBuf,
    pub schema: String,
    pub plan: String,
    pub engine_version: String,
    pub engine_hash: String,
    /// Prepared HDF, boundary and execution file, in that order.
    pub input_hashes: Vec<String>,
    pub cores_requested: usize,
    pub started: String,
    pub version: Option<String>,
    pub follow_ras: bool,
    pub permissions: Vec<String>,
    pub reference_file: Option<String>,
    pub finished: bool,
    #[serde(skip)]
    pub unsaved: Option<String>,
    pub processor: String,
    pub graphics_card: Option<String>,
    pub repeats: u8,
    pub reference: Option<String>,
    pub reference_seconds: Option<f64>,
    pub attempts: Vec<Attempt>,
    pub rows: Vec<Row>,
    pub message: Option<String>,
}

// Warm the files before timing, then check the same bytes before and after each run.
fn hash(path: &Path, stop: &AtomicBool) -> Result<String, String> {
    let file = fs::File::open(path).map_err(engine::reason)?;
    let bytes = validate::hash(file, stop).map_err(engine::reason)?;
    let mut result = String::with_capacity(64);
    for b in bytes {
        let _ = write!(result, "{b:02x}");
    }
    Ok(result)
}

fn inputs(r: &Request, stop: &AtomicBool) -> Result<Vec<String>, String> {
    [&r.input, &r.companions.boundary, &r.companions.execution]
        .into_iter()
        .filter(|p| !p.as_os_str().is_empty())
        .map(|p| hash(p, stop))
        .collect()
}

fn hardware(program: &str, args: &[&str]) -> Option<String> {
    #[cfg(windows)]
    let program = PathBuf::from(std::env::var_os("SystemRoot")?)
        .join("System32")
        .join(program);
    let out = crate::native::quiet(Path::new(&program))
        .args(args)
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

fn processor() -> String {
    #[cfg(windows)]
    let name = hardware(
        "reg.exe",
        &[
            "query",
            r"HKLM\HARDWARE\DESCRIPTION\System\CentralProcessor\0",
            "/v",
            "ProcessorNameString",
        ],
    )
    .and_then(|s| Some(s.split_once("REG_SZ")?.1.trim().to_string()));
    #[cfg(not(windows))]
    let name = fs::read_to_string("/proc/cpuinfo").ok().and_then(|s| {
        Some(
            s.lines()
                .find(|l| l.starts_with("model name"))?
                .split_once(':')?
                .1
                .trim()
                .to_string(),
        )
    });
    name.unwrap_or_else(|| "Processor name unavailable".into())
}

const CHANGED: &str = "The inputs or engine changed or could not be read. No more runs started.";

impl Comparison {
    fn unchanged(&self, req: &Request, stop: &AtomicBool) -> bool {
        inputs(req, stop).as_ref() == Ok(&self.input_hashes)
            && hash(&req.engine.exe, stop).as_ref() == Ok(&self.engine_hash)
    }

    fn record(&mut self, i: usize, solver: Solver, record: &engine::Record, changed: bool) {
        let row = &mut self.rows[i];
        if let Some(e) = record.message.as_ref().filter(|s| !s.is_empty()) {
            row.note(private_paths(e));
        } else if record.status != Status::Written {
            row.note(format!("Run {:?}.", record.status));
        }
        if let Some(e) = &record.unsaved {
            row.note(private_paths(e));
        }
        if record.folder.as_os_str().is_empty() {
            return;
        }
        let a = self.attempts.last_mut().unwrap();
        a.status = record.status;
        let report = &record.report["engine_report"];
        a.threads = report["threads"].as_u64();
        a.mkl_threads = report["mkl_threads"].as_u64();
        for (who, n) in [("The engine", a.threads), ("MKL", a.mkl_threads)] {
            if let Some(n) = n
                && n != self.cores_requested as u64
            {
                row.note(format!(
                    "{who} used {n} thread{}.",
                    if n == 1 { "" } else { "s" }
                ));
            }
        }
        if changed {
            row.note(CHANGED.into());
            return;
        }
        if record.status != Status::Written {
            return;
        }
        if self.version.is_none() {
            self.version = record.report["ruleset_label"]
                .as_str()
                .map(|s| s.trim_start_matches("HEC-RAS ").to_owned());
        }
        a.computing = record.compute_seconds().filter(|v| *v >= 0.);
        a.total = record.wall_seconds;
        if a.computing.is_none() {
            row.note("Computing time not reported.".into());
        }
        if a.total.is_none() {
            row.note("Total time not recorded.".into());
        }
        if let Some(actual) = record.solver()
            && actual != solver.flag()
        {
            row.note(format!("The engine used {}.", private_paths(label(actual))));
        }
        if record.solver().is_some_and(|s| s.starts_with("gpu-")) && self.graphics_card.is_none() {
            self.graphics_card = Some(
                report["gpu_name"]
                    .as_str()
                    .map(String::from)
                    .or_else(|| {
                        hardware("nvidia-smi", &["--query-gpu=name", "--format=csv,noheader"])
                            .filter(|names| names.lines().count() == 1)
                    })
                    .unwrap_or_else(|| "Graphics card name unavailable".into()),
            );
        }
    }
}
fn record_name(r: &engine::Record) -> Option<String> {
    Some(r.folder.file_name()?.to_str()?.to_owned())
}

/// The request supplies the prepared files and common choices. Only the solver varies.
/// The callback sees the initial table and each checkpoint. Run this off the window thread.
pub fn run(
    req: &Request,
    opts: &Options,
    stop: &AtomicBool,
    mut show: impl FnMut(&Comparison),
) -> Result<Comparison, String> {
    let _job = slot(JOBS.try_write())?;
    let _window = window_lock(&req.notes, true)?;
    if !matches!(opts.repeats, 1 | 3)
        || opts.solvers.is_empty()
        || opts
            .solvers
            .iter()
            .enumerate()
            .any(|(i, s)| opts.solvers[..i].contains(s))
    {
        return Err("Choose distinct solvers and one or three runs.".into());
    }
    if req.plan.len() != 3
        || !req.plan.starts_with('p')
        || !req.plan[1..].bytes().all(|b| b.is_ascii_digit())
    {
        return Err("The plan number is missing or unreadable.".into());
    }
    fs::create_dir_all(&req.runs_dir).map_err(engine::reason)?;
    engine::inside(&req.runs_dir).map_err(engine::reason)?;
    if engine::reopen(&req.runs_dir, &req.notes).iter().any(|r| {
        r.unresolved() || r.other_window || matches!(r.status, Status::Running | Status::Starting)
    }) {
        return Err("Check the unfinished run before comparing solvers.".into());
    }
    let engine_hash = hash(&req.engine.exe, stop)?;
    let desc = req.engine.describe()?;
    let input_hashes = inputs(req, stop)?;
    let id = getrandom::u64().map_err(|e| e.to_string())?;
    let mut c = Comparison {
        path: req.runs_dir.join(format!("solvers-{id:016x}.json")),
        schema: SCHEMA.into(),
        plan: req.plan.clone(),
        engine_version: desc.version.clone(),
        engine_hash,
        input_hashes,
        cores_requested: req.threads.max(1),
        started: date(std::time::SystemTime::now()),
        version: req.choice.version.map(|v| v.flag().into()),
        follow_ras: req.choice.follow_ras,
        permissions: req.choice.opt_in.names(),
        reference_file: None,
        finished: false,
        unsaved: None,
        processor: processor(),
        graphics_card: None,
        repeats: opts.repeats,
        reference: match &opts.reference {
            Some(Reference::HecRas(_)) => Some("HEC-RAS".into()),
            Some(Reference::Solver(s)) => Some(s.flag().into()),
            None => None,
        },
        reference_seconds: None,
        attempts: vec![],
        rows: vec![],
        message: Some("Comparison unfinished.".into()),
    };
    let mut ready = Vec::new();
    for &solver in &opts.solvers {
        let mut row = Row {
            solver: solver.flag().into(),
            ..Default::default()
        };
        match check(req, &desc, solver, stop) {
            Availability::Ready => ready.push((c.rows.len(), solver)),
            Availability::Needs(keys) => row.notes.push(format!(
                "Permission needed for {}.",
                keys.names().join(", ")
            )),
            Availability::Cannot(e) => row.note(private_paths(&e)),
        }
        c.rows.push(row);
    }
    if let Some(Reference::Solver(s)) = opts.reference
        && !ready.iter().any(|&(_, solver)| solver == s)
    {
        return Err("The reference solver must be selected and able to run.".into());
    }
    let mut reference = None;
    if let Some(Reference::HecRas(path)) = &opts.reference {
        c.reference_file = Some(check_reference(path, req)?);
        c.reference_seconds = seconds(path);
        reference = Some(path.clone());
    }
    c.save()?;
    show(&c);
    let mut live = None;
    let mut outputs = Vec::new();
    let mut reason = None;
    'turns: for turn in 0..opts.repeats {
        for &(i, solver) in &ready {
            if stop.load(Ordering::Relaxed) {
                break 'turns;
            }
            if turn > 0
                && c.attempts
                    .iter()
                    .filter(|a| a.solver == solver.flag() && a.status == Status::Written)
                    .count()
                    != usize::from(turn)
            {
                continue;
            }
            if !c.unchanged(req, stop) {
                reason = Some(CHANGED.into());
                break 'turns;
            }
            let mut r = req.clone();
            r.choice.solver = solver;
            r.choice.opt_in = desc.grants(solver, &req.choice.opt_in);
            let record = engine::run_observed(
                &r,
                stop,
                |_| {},
                |record| {
                    c.attempts.push(Attempt {
                        solver: solver.flag().into(),
                        permissions: r.choice.opt_in.names(),
                        record: record_name(record),
                        status: Status::Running,
                        computing: None,
                        total: None,
                        threads: None,
                        mkl_threads: None,
                    });
                    c.checkpoint(&mut live, &mut show);
                    Ok(())
                },
            );
            let changed = !c.unchanged(req, stop) && !stop.load(Ordering::Relaxed);
            c.record(i, solver, &record, changed);
            c.checkpoint(&mut live, &mut show);
            if changed {
                reason = Some(CHANGED.into());
                break 'turns;
            }
            // Compare first runs as they finish. Keep their original notes so a later
            // successful oneMKL run can replace the provisional reference cleanly.
            if turn != 0 || record.status != Status::Written {
                continue;
            }
            let Some(output) = record.output else {
                continue;
            };
            let choose = match &opts.reference {
                None => reference.is_none() || solver == Solver::Mkl,
                Some(Reference::Solver(s)) => *s == solver,
                Some(Reference::HecRas(_)) => false,
            };
            if choose {
                c.reference = Some(solver.flag().into());
                reference = Some(output.clone());
            }
            outputs.push((i, output, c.rows[i].clone()));
            if let Some(first) = &reference {
                let from = if choose { 0 } else { outputs.len() - 1 };
                for (j, file, original) in &outputs[from..] {
                    let mut row = original.clone();
                    if first == file {
                        row.reference_volume(first);
                    } else {
                        row.compare(first, file, opts, stop);
                    }
                    c.rows[*j] = row;
                }
                c.checkpoint(&mut live, &mut show);
            }
        }
    }
    if reference.is_none() {
        for (j, _, _) in outputs {
            c.rows[j].note("The reference is unavailable.".into());
        }
    }
    c.finished = true;
    c.message = if stop.load(Ordering::Relaxed) {
        Some("Stopped.".into())
    } else {
        reason
    };
    c.checkpoint(&mut live, &mut show);
    Ok(c)
}

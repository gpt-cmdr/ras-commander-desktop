//! Compare solvers on a worker thread. Reading a table never starts or settles a run.
use crate::engine::{self, Description, OptIn, Request, Solver, Status};
use crate::validate::{self, Kind, Numbers, Quantity, Settings};
use crate::{refusals, results};
use ras_commander_fast_hdf::hdf::metadata::MetadataValue;
use serde::{Deserialize, Serialize};
use std::fmt::Write;
use std::fs;
use std::hash::{DefaultHasher, Hasher};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{RwLock, RwLockReadGuard, TryLockError, TryLockResult};

const SCHEMA: &str = "ras-solver-comparison/v1";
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
pub struct Row {
    pub solver: String,
    pub computing: Option<Times>,
    pub total: Option<Times>,
    pub factor: Option<f64>,
    pub largest: Option<Largest>,
    /// All compared water surface values, maxima and time series together.
    pub outside: Option<u64>,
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
    pub cores: usize,
    pub processor: String,
    pub graphics_card: Option<String>,
    pub repeats: u8,
    pub reference: Option<String>,
    pub reference_seconds: Option<f64>,
    pub attempts: Vec<Attempt>,
    pub rows: Vec<Row>,
    pub message: Option<String>,
}

fn why(e: std::io::Error) -> String {
    e.to_string()
}

// Full reads warm the files before timing. These fingerprints are compared within one process.
fn hash(path: &Path, stop: &AtomicBool) -> Result<String, String> {
    let mut file = fs::File::open(path).map_err(why)?;
    let mut hash = DefaultHasher::new();
    let mut block = vec![0; 1 << 20];
    loop {
        if stop.load(Ordering::Relaxed) {
            return Err("Stopped.".into());
        }
        let n = file.read(&mut block).map_err(why)?;
        if n == 0 {
            return Ok(format!("{:016x}", hash.finish()));
        }
        hash.write(&block[..n]);
    }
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

impl Comparison {
    fn save(&self) -> Result<(), String> {
        engine::inside(self.path.parent().unwrap())
            .and_then(|()| engine::replace(&self.path, self))
            .map_err(why)
    }

    pub fn read(path: &Path) -> Result<Self, String> {
        let mut c: Self =
            serde_json::from_slice(&fs::read(path).map_err(why)?).map_err(|e| e.to_string())?;
        if c.schema != SCHEMA {
            return Err("This solver table is from another version.".into());
        }
        c.path = path.into();
        for a in &mut c.attempts {
            if a.status == Status::Running {
                a.status = Status::Unknown;
                c.message = Some(format!(
                    "How the {} run ended is unknown. Check its record.",
                    a.solver
                ));
            }
        }
        Ok(c)
    }

    fn times(&mut self) {
        for row in &mut self.rows {
            let completed: Vec<_> = self
                .attempts
                .iter()
                .filter(|a| a.solver == row.solver && a.status == Status::Written)
                .collect();
            let time = |get: fn(&Attempt) -> Option<f64>| {
                let mut values: Vec<_> = completed.iter().map(|a| get(a)).collect::<Option<_>>()?;
                if values.len() != usize::from(self.repeats) {
                    return None;
                }
                values.sort_by(f64::total_cmp);
                Some(Times {
                    min: values[0],
                    median: values[values.len() / 2],
                    max: *values.last()?,
                })
            };
            row.computing = time(|a| a.computing);
            row.total = time(|a| a.total);
        }
        let reference = self
            .rows
            .iter()
            .find(|r| Some(&r.solver) == self.reference.as_ref())
            .and_then(|r| r.computing.as_ref())
            .map(|t| t.median);
        for row in &mut self.rows {
            row.factor = reference
                .zip(row.computing.as_ref())
                .filter(|(a, b)| *a > 0. && b.median > 0.)
                .map(|(a, b)| a / b.median)
                .filter(|x| x.is_finite());
        }
    }

    pub fn text(&self) -> String {
        let time = |t: &Option<Times>| match t {
            None => String::new(),
            Some(t) if self.repeats == 3 => format!("{} [{}–{}]", t.median, t.min, t.max),
            Some(t) => t.median.to_string(),
        };
        let mut text = format!(
            "{} | reference {}",
            self.plan,
            self.reference.as_deref().unwrap_or("none")
        );
        if let Some(t) = self.reference_seconds {
            let _ = write!(
                text,
                " ({t} s, time from the result file, computer not known)"
            );
        }
        if self.reference.as_deref() == Some("HEC-RAS") && self.reference_seconds.is_none() {
            text.push_str(" (computing time unavailable)");
        }
        text.push_str("\nSolver | Computing s | Total s | Factor | Largest water surface difference | Outside tolerance | Volume error % | Notes\n");
        for row in &self.rows {
            let largest = row
                .largest
                .as_ref()
                .map(|l| {
                    format!(
                        "{} {} at {} (±{} {})",
                        l.difference, l.unit, l.place, l.tolerance, l.unit
                    )
                })
                .unwrap_or_default();
            let _ = writeln!(
                text,
                "{} | {} | {} | {} | {} | {} | {} | {}",
                row.solver,
                time(&row.computing),
                time(&row.total),
                row.factor.map(|v| format!("{v:.3}x")).unwrap_or_default(),
                largest,
                row.outside.map(|v| v.to_string()).unwrap_or_default(),
                row.volume_percent
                    .map(|v| v.to_string())
                    .unwrap_or_default(),
                row.notes.join(" ").replace(['\r', '\n'], " ")
            );
        }
        if let Some(m) = &self.message {
            let _ = writeln!(text, "{m}");
        }
        text
    }
}

fn attribute(path: &Path, group: &str, key: &str) -> Option<String> {
    let file = results::open(path).ok()?;
    let list = file.typed_group_attributes(group).ok()?;
    match &list.iter().find(|a| a.name == key)?.value {
        MetadataValue::Strings(v) => v.first().cloned(),
        _ => None,
    }
}

fn seconds(path: &Path) -> Option<f64> {
    let time = attribute(path, "Results/Unsteady/Summary", "Computation Time Total")?;
    let mut fields = time.trim().split(':');
    let h = fields.next()?.parse::<u32>().ok()?;
    let m = fields.next()?.parse::<u32>().ok()?;
    let s = fields.next()?.parse::<f64>().ok()?;
    (fields.next().is_none() && m < 60 && (0.0..60.).contains(&s))
        .then_some(f64::from(h) * 3600. + f64::from(m) * 60. + s)
}

impl Row {
    fn compare(&mut self, first: &Path, second: &Path, opts: &Options, stop: &AtomicBool) {
        let result = match validate::compare(first, second, opts.settings, stop, &|_| {}) {
            Ok(Some(c)) => c,
            Ok(None) => return,
            Err(e) => {
                self.notes.push(
                    e.reason
                        .replace(&*first.to_string_lossy(), "The reference")
                        .replace(&*second.to_string_lossy(), "The solver result"),
                );
                return;
            }
        };
        for row in result.rows {
            let water = matches!(
                row.quantity,
                Quantity::HighestWaterSurface | Quantity::WaterSurface
            );
            if !(water || row.quantity == Quantity::VolumeError && row.kind == Kind::WholeModel) {
                continue;
            }
            if let Some(reason) = row.reason {
                self.notes
                    .push(format!("{} ({}): {reason}", row.quantity, row.kind));
            }
            match row.numbers {
                Some(Numbers::Volume(v)) => self.volume_percent = v[1].percent,
                Some(Numbers::Differences(d)) if d.values > 0 => {
                    *self.outside.get_or_insert(0) += d.outside;
                    if let Some(l) = d.largest
                        && self
                            .largest
                            .as_ref()
                            .is_none_or(|m| l.difference.abs() > m.difference.abs())
                    {
                        let time = l.times[1].map(|t| format!(", {t}")).unwrap_or_default();
                        self.largest = Some(Largest {
                            difference: l.difference,
                            tolerance: l.tolerance,
                            unit: row.unit.into(),
                            place: format!("{} {}, {}{time}", row.kind, l.place, row.quantity),
                        });
                    }
                }
                _ => {}
            }
        }
        if self.largest.is_none() {
            self.notes.push("No water surfaces were compared.".into());
        }
        if self.volume_percent.is_none() {
            self.notes
                .push("Volume error percentage unavailable.".into());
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
    fs::create_dir_all(&req.runs_dir).map_err(why)?;
    engine::inside(&req.runs_dir).map_err(why)?;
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
        cores: req.threads.max(1),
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
            Availability::Cannot(e) => row.notes.push(e),
        }
        c.rows.push(row);
    }
    c.save()?;
    show(&c);
    let mut outputs = vec![None; c.rows.len()];
    let mut reason = None;
    'turns: for _ in 0..opts.repeats {
        for &(i, solver) in &ready {
            if stop.load(Ordering::Relaxed) {
                break 'turns;
            }
            if inputs(req, stop).as_ref() != Ok(&c.input_hashes)
                || hash(&req.engine.exe, stop).as_ref() != Ok(&c.engine_hash)
            {
                reason = Some(
                    "The inputs or engine changed or could not be read. No more runs started."
                        .into(),
                );
                break 'turns;
            }
            let mut r = req.clone();
            r.choice.solver = solver;
            r.choice.opt_in = desc.grants(solver, &req.choice.opt_in);
            let mut saved = Ok(());
            let record = engine::run_observed(
                &r,
                stop,
                |_| {},
                |record| {
                    c.attempts.push(Attempt {
                        solver: solver.flag().into(),
                        record: record_name(record),
                        status: Status::Running,
                        computing: None,
                        total: None,
                    });
                    saved = c.save();
                    if saved.is_ok() {
                        show(&c);
                    }
                    saved.clone()
                },
            );
            saved?;
            let row = &mut c.rows[i];
            if let Some(e) = record.message.clone().filter(|s| !s.is_empty()) {
                row.notes.push(e);
            } else if record.status != Status::Written {
                row.notes.push(format!("Run {:?}.", record.status));
            }
            if let Some(e) = &record.unsaved {
                row.notes.push(e.clone());
            }
            if !record.folder.as_os_str().is_empty() {
                let a = c.attempts.last_mut().unwrap();
                a.status = record.status;
                if record.status == Status::Written {
                    a.computing = record.compute_seconds().filter(|v| *v >= 0.);
                    a.total = record.wall_seconds;
                    if a.computing.is_none() {
                        row.notes.push("Computing time not reported.".into());
                    }
                    if a.total.is_none() {
                        row.notes.push("Total time not recorded.".into());
                    }
                    if let Some(actual) = record.solver()
                        && actual != solver.flag()
                    {
                        row.notes.push(format!("The engine used {actual}."));
                    }
                    if record.solver().is_some_and(|s| s.starts_with("gpu-"))
                        && c.graphics_card.is_none()
                    {
                        c.graphics_card = Some(
                            record.report["engine_report"]["gpu_name"]
                                .as_str()
                                .map(String::from)
                                .or_else(|| {
                                    hardware(
                                        "nvidia-smi",
                                        &["--query-gpu=name", "--format=csv,noheader"],
                                    )
                                    .filter(|names| names.lines().count() == 1)
                                })
                                .unwrap_or_else(|| "Graphics card name unavailable".into()),
                        );
                    }
                    if outputs[i].is_none() {
                        outputs[i] = record.output;
                    }
                    if opts.reference.is_none() && (c.reference.is_none() || solver == Solver::Mkl)
                    {
                        c.reference = Some(solver.flag().into());
                    }
                }
            }
            c.times();
            c.save()?;
            show(&c);
        }
    }
    let reference = match &opts.reference {
        Some(Reference::HecRas(path)) => {
            let plan = attribute(path, "Plan Data/Plan Information", "Plan Filename");
            let window = attribute(path, "Results/Unsteady/Summary", "Run Time Window");
            if window.is_some_and(|s| s.contains("placeholder")) {
                reason.get_or_insert("This is a solver result. Choose a HEC-RAS result.".into());
                None
            } else if plan.is_some_and(|s| {
                let file = s
                    .rsplit(['/', '\\'])
                    .next()
                    .unwrap_or_default()
                    .to_lowercase();
                let input = req
                    .input
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .to_lowercase();
                input != format!("{file}.hdf") && input != format!("{file}.tmp.hdf")
            }) {
                reason.get_or_insert("The reference is for another plan.".into());
                None
            } else {
                c.reference_seconds = seconds(path);
                Some(path)
            }
        }
        _ => c
            .rows
            .iter()
            .position(|r| Some(&r.solver) == c.reference.as_ref())
            .and_then(|i| outputs[i].as_ref()),
    };
    for (i, output) in outputs.iter().enumerate() {
        if stop.load(Ordering::Relaxed) {
            break;
        }
        if let Some(file) = output {
            let row = &mut c.rows[i];
            match reference {
                Some(first) => row.compare(first, file, opts, stop),
                None => row.notes.push("The reference is unavailable.".into()),
            }
            c.save()?;
            show(&c);
        }
    }
    c.message = if stop.load(Ordering::Relaxed) {
        Some("Stopped.".into())
    } else {
        reason
    };
    c.save()?;
    show(&c);
    Ok(c)
}

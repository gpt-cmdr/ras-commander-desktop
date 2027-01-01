//! One queue per open project. HTTP and job threads put work here directly, even without a frame.
use super::{plans, results_panel, snapshot_picture};
use eframe::egui;
use ras_gui_core::{
    commands::Command,
    engine::{self, Event, Record, Status},
    mcp::{Message, Reply},
    native::{self, NativeRun, Order, Outcome, Said, Task},
    project::{Age, Project},
    snapshots::{
        Facts, Jobs, List, Map, Request, Store, clean, clean_lines, now, started, unchanged,
        visible,
    },
};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        mpsc::{Sender, channel},
    },
};

type HowItEnded = Result<(), String>;
type Report = (String, HowItEnded);
type Work = Box<dyn FnOnce(&mut Worker) + Send>;
/// Says what a run is doing when it is asked.
type Says = Box<dyn Fn() -> String + Send>;
#[derive(Default)]
struct Shared {
    queue: Option<Sender<Work>>,
    opening: bool,
    state: (Option<u64>, usize),
    reports: Vec<Report>,
    generation: u64,
    connection: u64,
    project: Option<PathBuf>,
}
#[derive(Clone, Default)]
pub(super) struct Service(Arc<Mutex<Shared>>);

impl Service {
    pub fn flush(&self, deadline: std::time::Instant) {
        let (done, wait) = channel();
        let queue = self.0.lock().unwrap().queue.take();
        if let Some(tx) = queue {
            let _ = tx.send(Box::new(move |_| {
                let _ = done.send(());
            }));
            drop(tx);
            let _ =
                wait.recv_timeout(deadline.saturating_duration_since(std::time::Instant::now()));
        }
    }
    pub fn opening(&self, on: bool) {
        self.0.lock().unwrap().opening = on;
    }
    pub fn open(
        &self,
        p: &Project,
        runs: &[Record],
        selected: usize,
        notes: PathBuf,
        ctx: &egui::Context,
    ) {
        if self.0.lock().unwrap().project.as_ref() == Some(&p.path) {
            let (p, runs) = (p.clone(), runs.to_vec());
            self.send(move |w| {
                w.project = p;
                w.runs = runs;
                w.selected = selected;
            });
            return;
        }
        let (tx, rx) = channel::<Work>();
        let generation = {
            let mut s = self.0.lock().unwrap();
            s.project = Some(p.path.clone());
            s.queue = Some(tx);
            s.state = (None, 0);
            s.generation += 1;
            s.generation
        };
        let (project, runs, ctx) = (p.clone(), runs.to_vec(), ctx.clone());
        let shared = Arc::downgrade(&self.0);
        std::thread::spawn(move || {
            let store = Store::open(&project.path);
            let mut w = Worker {
                project,
                notes,
                runs,
                store,
                jobs: Jobs::default(),
                selected,
                active: BTreeMap::new(),
                doing: BTreeMap::new(),
                notice: None,
                #[cfg(test)]
                after_save: None,
            };
            let update = |w: &mut Worker| {
                let state = w.store.state();
                if let Some(shared) = shared.upgrade() {
                    let mut s = shared.lock().unwrap();
                    if s.generation == generation {
                        s.state = state;
                        if let Some(why) = w.notice.take() {
                            s.reports.push(("automatic snapshot".into(), Err(why)));
                        }
                    }
                }
            };
            update(&mut w);
            while let Ok(work) = rx.recv() {
                let old = w.store.last_number();
                if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| work(&mut w))).is_err()
                    && let Some(shared) = shared.upgrade()
                {
                    shared.lock().unwrap().reports.push((
                        "snapshot".into(),
                        Err("The snapshot could not be made.".into()),
                    ));
                }
                if old != w.store.last_number() || w.notice.is_some() {
                    update(&mut w);
                }
                ctx.request_repaint();
            }
        });
    }
    fn send(&self, work: impl FnOnce(&mut Worker) + Send + 'static) {
        if let Some(tx) = &self.0.lock().unwrap().queue {
            let _ = tx.send(Box::new(work));
        }
    }
    pub fn select(&self, i: usize) {
        self.send(move |w| w.selected = i);
    }
    pub fn refresh(&self, p: &Project, i: usize) {
        let p = p.clone();
        self.send(move |w| {
            w.project = p;
            w.selected = i;
        });
    }
    pub fn state(&self) -> Value {
        let s = self.0.lock().unwrap();
        json!({"newest":s.state.0,"count":s.state.1})
    }
    pub fn reports(&self) -> Vec<Report> {
        std::mem::take(&mut self.0.lock().unwrap().reports)
    }
    pub fn disconnect(&self) {
        self.0.lock().unwrap().connection += 1;
    }
    pub fn route(&self) -> impl Fn(&Message) -> bool + Send + Sync + 'static + use<> {
        let shared = self.0.clone();
        let connection = shared.lock().unwrap().connection;
        move |message| {
            let Message::Call {
                command: Command::Snapshot(r),
                reply,
                arguments,
                ..
            } = message
            else {
                return false;
            };
            let s = shared.lock().unwrap();
            if s.connection != connection {
                let _ = reply.send(Err("Agent access was switched off.".into()));
                return true;
            }
            let Some(tx) = s.queue.as_ref().filter(|_| !s.opening) else {
                let why = match s.opening {
                    true => "not now: a project is being opened or read again",
                    false => "No project is open in the window.",
                };
                let _ = reply.send(Err(why.into()));
                return true;
            };
            let (request, reply, what, shared, generation) = (
                r.clone(),
                reply.clone(),
                format!("snapshot {arguments}"),
                Arc::downgrade(&shared),
                s.generation,
            );
            let _ = tx.send(Box::new(move |w| {
                let mut answer = w.request(&request);
                if let Some(shared) = shared.upgrade() {
                    let state = w.store.state();
                    let mut s = shared.lock().unwrap();
                    if s.connection != connection {
                        answer = Err("Agent access was switched off.".into());
                    } else if s.generation != generation || s.opening {
                        answer = Err("The open project changed.".into());
                    } else {
                        s.state = state;
                    }
                    s.reports
                        .push((what, answer.as_ref().map(|_| ()).map_err(Clone::clone)));
                    let _ = reply.send(answer);
                }
            }));
            true
        }
    }

    pub fn settled(&self, record: Record) {
        self.send(move |w| {
            if let Some(old) = w.runs.iter_mut().find(|r| r.same_attempt(&record)) {
                *old = record;
            }
        });
    }
    pub fn group(&self, keys: BTreeSet<String>) {
        self.send(move |w| {
            if !keys.is_empty() {
                // Claim the writer before another window saves the first snapshot.
                // A save retries a failed reservation and reports any error.
                let _ = w.store.reserve();
                w.jobs.begin(keys);
            }
        });
    }
    pub fn stopped(&self, key: String) {
        self.send(move |w| w.missing(&key, Status::Cancelled, "Stopped before the run started."));
    }
    pub fn engine(
        &self,
        req: engine::Request,
        version: String,
        ctx: &egui::Context,
    ) -> engine::Running {
        let key = key(&req);
        let (plan, solver) = (req.plan.clone(), req.choice.solver.label());
        let id = key.clone();
        let release = version.clone();
        self.send(move |w| {
            let solver = format!("Requested {solver}");
            w.start(&id, &plan, &solver, &release, now());
        });
        let service = self.clone();
        let id = key.clone();
        let exe = req.engine.exe.clone();
        let ctx = ctx.clone();
        let run = engine::Running::observed(
            req,
            version,
            move || ctx.request_repaint(),
            move |event| {
                let Event::Line(line) = event else { return };
                let (key, line, exe) = (key.clone(), line.clone(), exe.clone());
                service.send(move |w| {
                    let Some(f) = w.active.get_mut(&key) else {
                        return;
                    };
                    let roots = [w.notes.as_path(), exe.parent().unwrap_or(Path::new(""))];
                    f.lines.extend(clean_lines(w.project.dir(), &roots, &line));
                    if f.lines.len() > 8 {
                        f.lines.remove(0);
                    }
                });
            },
            self.ended(),
        );
        self.follow(id, &run);
        run
    }
    /// Has snapshots of this run say what it is doing when they are made.
    fn follow(&self, key: String, run: &engine::Running) {
        let now = run.watch();
        self.send(move |w| w.progress(&key, move || now().text(), false));
    }
    /// A run that goes on although the window that started it is gone.
    #[cfg(windows)]
    pub fn found(&self, record: Record, ctx: &egui::Context, notes: PathBuf) -> engine::Running {
        let key = record_key(&record);
        let id = key.clone();
        let begun = record.clone();
        self.send(move |w| {
            let facts = w.engine_facts(&begun);
            w.active.insert(id, facts);
        });
        let ctx = ctx.clone();
        let wake = move || ctx.request_repaint();
        let run = engine::Running::resume_observed(record, notes, wake, self.ended());
        self.follow(key, &run);
        run
    }
    pub fn ended(&self) -> impl FnOnce(&Record) + Send + 'static + use<> {
        let service = self.clone();
        move |r| {
            let r = r.clone();
            service.send(move |w| w.engine_end(r));
        }
    }
    pub fn native(&self, order: Order, ctx: &egui::Context) -> native::Work {
        let ctx = ctx.clone();
        if order.task != Task::Compute {
            return native::Work::start(order, move || ctx.request_repaint());
        }
        let plans: Vec<_> = order
            .plans
            .iter()
            .filter_map(|p| p.extension())
            .map(|n| n.to_string_lossy().to_lowercase())
            .collect();
        let version = order
            .hec_ras
            .as_ref()
            .map(|h| h.release.name.clone())
            .unwrap_or_default();
        let (report, ended) = self.watch(
            plans,
            version,
            now(),
            order.runs_dir.clone(),
            order.project.clone(),
            order.notes.clone(),
        );
        native::Work::observed(order, move || ctx.request_repaint(), report, ended)
    }
    /// A job of HEC-RAS that goes on although the window that started it is gone.
    pub fn resume(
        &self,
        job: native::Job,
        project: &Project,
        notes: PathBuf,
        ctx: &egui::Context,
    ) -> native::Work {
        let ctx = ctx.clone();
        let wake = move || ctx.request_repaint();
        if job.task != Task::Compute {
            return native::Work::resume(job, wake);
        }
        let (plans, version) = (job.left(), job.version().to_owned());
        // Only the window that began a list knows all of it, and sums it up.
        for plan in &plans {
            self.group([native_key(plan)].into());
        }
        let (runs_dir, project) = (project.runs_dir(), project.path.clone());
        let start = job.since() / 1000;
        let (report, ended) = self.watch(plans, version, start, runs_dir, project, notes);
        native::Work::resume_observed(job, wake, report, ended)
    }
    /// What to do with the news of a job of HEC-RAS that began at `start` and has these plans left, and
    /// with its end.
    fn watch(
        &self,
        plans: Vec<String>,
        version: String,
        start: u64,
        runs_dir: PathBuf,
        project: PathBuf,
        notes: PathBuf,
    ) -> (
        impl Fn(&str, &Said) + Send + use<>,
        impl FnOnce(&str, &HowItEnded) + Send + use<>,
    ) {
        let progress = self.clone();
        let done = self.clone();
        if let Some(plan) = plans.first().cloned() {
            let v = version.clone();
            self.send(move |w| w.start(&native_key(&plan), &plan, "HEC-RAS", &v, start));
        }
        // The plans that have not ended.
        let left = Arc::new(Mutex::new(plans));
        let waiting = left.clone();
        (
            move |job: &str, said: &Said| {
                let mut left = waiting.lock().unwrap();
                let Some(plan) = left.first().cloned() else {
                    return;
                };
                let (job, said) = (job.to_owned(), said.clone());
                if let Said::Ended(n, _) = &said {
                    left.retain(|p| p != n);
                }
                // One whose files can't be kept yet stays when those after it have ended.
                let next = left.first().filter(|n| **n != plan).cloned();
                let v = version.clone();
                progress.send(move |w| {
                    match said {
                        Said::Ended(n, why) => {
                            let runs = listed(&w.project.runs_dir(), &w.project.path, &w.notes);
                            w.native_end(&n, &job, why.as_deref(), runs);
                            if let Some(n) = next {
                                w.start(&native_key(&n), &n, "HEC-RAS", &v, now());
                            }
                        }
                        Said::Doing(doing) => {
                            let plan = doing.plan.clone().unwrap_or(plan);
                            let key = native_key(&plan);
                            // One before it can still wait for its files.
                            if !w.active.contains_key(&key) {
                                w.start(&key, &plan, "HEC-RAS", &v, now());
                            }
                            // Its record can be older than that.
                            if let (Some(ms), Some(f)) = (doing.since, w.active.get_mut(&key)) {
                                f.started = started(ms / 1000);
                            }
                            let asks = doing.asks();
                            w.progress(&key, move || doing.text(), asks);
                        }
                    }
                });
            },
            move |job: &str, result: &HowItEnded| {
                let job = job.to_owned();
                let left = std::mem::take(&mut *left.lock().unwrap());
                let why = result.clone().err();
                // Before the window hears of the end, reads the project again and looks at the same notes.
                let runs = listed(&runs_dir, &project, &notes);
                done.send(move |w| {
                    for plan in left {
                        w.native_end(&plan, &job, why.as_deref(), runs.clone());
                    }
                });
            },
        )
    }
}
/// The runs of HEC-RAS, with what the user's settings know about them.
fn listed(runs_dir: &Path, project: &Path, notes: &Path) -> Vec<NativeRun> {
    let mut runs = native::runs(runs_dir, project);
    native::look(&mut runs, notes);
    runs
}
pub fn key(r: &engine::Request) -> String {
    format!("{}-{}", r.plan, r.choice.solver.flag())
}
pub fn native_key(plan: &str) -> String {
    format!("{plan}-hec-ras")
}
pub(super) fn record_key(r: &Record) -> String {
    format!("{}-{}", r.plan, r.asked().unwrap_or("unknown"))
}
fn name(folder: &Path) -> String {
    folder
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}
fn outcome(status: Status) -> &'static str {
    match status {
        Status::Running | Status::Starting => "The run is in progress.",
        Status::Written => "The run finished.",
        Status::Failed => "The run failed.",
        Status::Refused => "The solver refused this plan.",
        Status::Cancelled => "The run stopped.",
        Status::Unknown => "The outcome is unknown.",
    }
}
fn tail(path: &Path) -> Vec<String> {
    let Ok(mut log) = std::fs::File::open(path.join("engine.log")) else {
        return vec![];
    };
    let mut buf = Vec::new();
    let offset = log.metadata().map_or(0, |m| m.len().saturating_sub(8192));
    if log.seek(SeekFrom::Start(offset)).is_err() || log.take(8192).read_to_end(&mut buf).is_err() {
        return vec!["The solver's log could not be read.".into()];
    }
    let mut lines: Vec<_> = String::from_utf8_lossy(&buf)
        .lines()
        .skip(usize::from(offset > 0))
        .map(String::from)
        .collect();
    lines.drain(..lines.len().saturating_sub(8));
    lines
}

struct Worker {
    project: Project,
    notes: PathBuf,
    runs: Vec<Record>,
    store: Store,
    jobs: Jobs,
    selected: usize,
    active: BTreeMap<String, Facts>,
    /// What those are doing.
    doing: BTreeMap<String, Says>,
    notice: Option<String>,
    #[cfg(test)]
    after_save: Option<Box<dyn FnOnce() + Send>>,
}
impl Worker {
    fn base(
        &self,
        plan: &str,
        run: String,
        solver: &str,
        version: &str,
        unix: u64,
        status: Status,
    ) -> Facts {
        let title = self
            .project
            .plans
            .iter()
            .find(|p| p.number == plan)
            .map_or("not recorded", |p| &p.title);
        let known = |v: &str| {
            if v.is_empty() {
                "not recorded".into()
            } else {
                clean(self.project.dir(), v)
            }
        };
        Facts {
            project: visible(&self.project.title),
            plan: visible(plan),
            title: visible(title),
            run: visible(&run),
            solver: known(solver),
            version: known(version),
            started: started(unix),
            outcome: outcome(status).into(),
            ..Default::default()
        }
    }
    fn engine_facts(&self, r: &Record) -> Facts {
        let run = name(&r.folder);
        let version = r.engine_version().unwrap_or_default();
        let mut f = self.base(
            &r.plan,
            run,
            &r.solver_text()
                .unwrap_or_else(|| "Solver not reported".into()),
            version,
            r.started_unix,
            r.status,
        );
        let roots = [
            self.notes.as_path(),
            r.engine.parent().unwrap_or(Path::new("")),
        ];
        let lines = |s: &str| clean_lines(self.project.dir(), &roots, s);
        let clean = |s: &str| lines(s).join(" ");
        let quoted = |s: &str| format!("“{}”", clean(s));
        if r.status == Status::Written {
            f.notes
                .push("Not checked against HEC-RAS on this model".into());
        }
        if let Some(p) = self.project.plans.iter().find(|p| p.number == r.plan) {
            let age = match p.age_of(r) {
                Age::MadeAgain => Some(results_panel::MADE_AGAIN),
                Age::Edited => Some(results_panel::EDITED_SINCE),
                _ => None,
            };
            if let Some(why) = age {
                f.notes.push(format!("Out of date. {why}"));
            }
        }
        if let Some(t) = r.accuracy_tier() {
            f.notes.push(format!("accuracy tier: {}", quoted(t)));
        }
        if !r.unqualified().is_empty() {
            let what = ras_gui_core::refusals::in_words(&r.unqualified());
            f.notes.push(format!(
                "For testing only, not shown to match HEC-RAS. {}",
                quoted(&what)
            ));
        }
        f.notes.extend(r.execution());
        f.notes.extend(plans::steps_note(r));
        for what in &r.omitted {
            f.notes.push(format!("Left out: {}", quoted(what)));
        }
        for omission in r.omissions() {
            f.notes.extend(omission.detail.lines().map(quoted));
        }
        f.notes
            .extend(r.prepared.iter().chain(&r.unsaved).map(|s| quoted(s)));
        let mut messages = lines(r.message.as_deref().unwrap_or_default());
        if r.status == Status::Failed && messages.len() > 1 {
            f.reason = messages.pop().unwrap();
            f.lines = messages;
        } else {
            f.reason = messages.join(" ");
            if r.status != Status::Written
                && messages.len() <= 1
                && !r.folder.as_os_str().is_empty()
            {
                f.lines = lines(&tail(&r.folder).join("\n"));
            }
        }
        f
    }
    fn hec(&self, r: &NativeRun) -> Facts {
        let mut f = self.base(
            &r.plan,
            format!("hec-ras-{}", r.name()),
            "HEC-RAS",
            &r.hec_ras,
            r.started_ms / 1000,
            r.status(),
        );
        // HEC-RAS did not fail where only its files could not be kept.
        match r.outcome() {
            Outcome::NotKeptYet => f.outcome = "The files of the run could not be kept yet.".into(),
            Outcome::NotKept if r.output.is_none() => {
                f.outcome = "The files of the run were not kept.".into();
            }
            _ => {}
        }
        let clean = |s: &str| clean(self.project.dir(), s);
        f.reason = r.why().map(clean).unwrap_or_default();
        f.notes
            .extend(r.snapshot_error.iter().map(|s| format!("“{}”", clean(s))));
        f.lines = r
            .messages
            .iter()
            .flat_map(|s| s.lines())
            .map(clean)
            .collect();
        f.notes
            .extend(r.not_kept.iter().flat_map(|s| s.lines()).map(|s| {
                match Path::new(s).is_absolute() {
                    // A snapshot names no folders.
                    true => "The folder is named under Runs.".into(),
                    false => format!("“{}”", clean(s)),
                }
            }));
        if self
            .project
            .plans
            .iter()
            .any(|p| p.number == r.plan && p.edited_ms > Some(r.read_ms))
        {
            f.notes
                .push(format!("Out of date. {}", results_panel::EDITED_SINCE));
        }
        f
    }
    fn request(&mut self, r: &Request) -> Result<Reply, String> {
        match r.kind.as_str() {
            "list" => return self.store.list(r.before),
            "get" => return self.store.get(r.number.ok_or("Give a snapshot number.")?),
            _ => {}
        }
        let plan = r
            .plan
            .as_ref()
            .or_else(|| self.project.plans.get(self.selected).map(|p| &p.number));
        let matches = |n: &str, p: &str| {
            r.run.as_ref().map_or_else(
                || plan.is_some_and(|v| v.eq_ignore_ascii_case(p)),
                |v| v == n,
            )
        };
        let mut active = self.active.iter();
        if let Some((key, f)) = active.find(|(_, f)| matches(&f.run, &f.plan)) {
            let mut f = f.clone();
            if let Some(says) = self.doing.get(key) {
                f.reason = clean(self.project.dir(), &says());
            }
            return self.make(f, None, r, true);
        }
        let run = self
            .runs
            .iter()
            .find(|a| matches(&name(&a.folder), &a.plan));
        let native = self
            .project
            .hec_ras_runs
            .iter()
            .find(|a| matches(&format!("hec-ras-{}", a.name()), &a.plan));
        if let Some(n) = native.filter(|n| run.is_none_or(|a| a.started_unix < n.started_ms / 1000))
        {
            return self.make(self.hec(n), n.output.clone(), r, true);
        }
        if let Some(a) = run {
            return self.make(self.engine_facts(a), a.output.clone(), r, true);
        }
        if r.run.is_some() {
            return Err("There is no run with that name in this project.".into());
        }
        let p = self
            .project
            .plans
            .iter()
            .find(|p| plan.is_some_and(|n| n.eq_ignore_ascii_case(&p.number)))
            .ok_or("There is no such plan.")?;
        let path = p
            .native_results
            .clone()
            .ok_or("This plan has no results.")?;
        let mut f = self.base(
            &p.number,
            "HEC-RAS results".into(),
            "HEC-RAS",
            &p.results_from,
            0,
            Status::Written,
        );
        if p.age_of_results() == Age::Edited {
            f.notes
                .push(format!("Out of date. {}", results_panel::OLD_RESULTS));
        }
        self.make(f, Some(path), r, true)
    }
    fn make(
        &mut self,
        mut f: Facts,
        file: Option<PathBuf>,
        r: &Request,
        reply: bool,
    ) -> Result<Reply, String> {
        if file.is_none() && (r.kind == "map" || f.outcome == outcome(Status::Written)) {
            return Err("This run has no results to draw.".into());
        }
        f.number = self.store.number();
        f.made = started(now());
        let png = if let Some(file) = file {
            unchanged(&file, || {
                let mut map = Map::read(&file, r)?;
                if map.sections_omitted {
                    f.notes
                        .insert(0, "Cross sections are left out of the cell map.".into());
                }
                if map.ramp == 1 {
                    f.notes
                        .push("Velocity is the highest speed at any face of each wet cell.".into());
                }
                f.notes.extend(
                    map.notes
                        .iter()
                        .map(|note| format!("“{}”", clean(self.project.dir(), note))),
                );
                snapshot_picture::draw(&mut f, Some(&mut map))
            })
        } else {
            snapshot_picture::draw(&mut f, None)
        }
        .inspect_err(|_| self.store.abandon())?;
        let text = f.text();
        let facts = json!(f);
        let save = f
            .number
            .ok_or_else(|| "not saved — the snapshot folder is unavailable or in use.".to_owned())
            .and_then(|n| self.store.save(n, &text, &facts, &png).map(|_| n));
        #[cfg(test)]
        if save.is_ok()
            && let Some(hook) = self.after_save.take()
        {
            hook();
        }
        match save {
            Ok(n) if reply => self.store.get(n),
            // Automatic snapshots do not return a reply; reading back fails if the project moved.
            Ok(_) => Ok(Reply::from(Value::Null)),
            Err(why) => Ok(Reply {
                png: Some(png),
                value: json!({"number":f.number,"facts":facts,"text":format!("{text}\n{why}"),"saved":false,"picture_file":null,"text_file":null}),
            }),
        }
    }

    fn start(&mut self, key: &str, plan: &str, solver: &str, version: &str, unix: u64) {
        self.doing.remove(key);
        self.active.insert(
            key.into(),
            self.base(plan, key.into(), solver, version, unix, Status::Running),
        );
    }
    fn progress(&mut self, key: &str, doing: impl Fn() -> String + Send + 'static, waiting: bool) {
        let Some(f) = self.active.get_mut(key) else {
            return;
        };
        if !waiting {
            self.jobs.moving(key);
        }
        let text = doing();
        f.reason = clean(self.project.dir(), &text);
        f.outcome = if waiting {
            "HEC-RAS is waiting for an answer.".into()
        } else {
            outcome(Status::Running).into()
        };
        if waiting && self.jobs.waiting(key, &text) {
            let f = f.clone();
            self.auto(f, None, None);
        }
        self.doing.insert(key.into(), Box::new(doing));
    }
    fn auto(&mut self, f: Facts, path: Option<PathBuf>, folder: Option<&Path>) {
        let result = self.make(f, path, &Request::default(), false);
        let why = match result {
            Ok(reply) if reply.value["saved"] == false => reply.value["text"]
                .as_str()
                .and_then(|s| s.lines().last())
                .unwrap_or("not saved")
                .to_owned(),
            Ok(_) => return,
            Err(why) => why,
        };
        let _ = self.store.problem(folder, &why);
        self.notice = Some(format!("Snapshot: {why}"));
    }
    fn finish(
        &mut self,
        key: &str,
        outcome: impl Into<Outcome>,
        mut f: Facts,
        path: Option<PathBuf>,
        folder: Option<&Path>,
    ) {
        let outcome = outcome.into();
        let previous = self.active.remove(key);
        if let Some(active) = previous {
            if f.version == "not recorded" {
                f.version = active.version;
            }
            if f.lines.is_empty() && outcome != Status::Written.into() {
                f.lines = active
                    .lines
                    .into_iter()
                    .filter(|s| !f.reason.contains(s))
                    .collect();
            }
        }
        let (one, summary) = self.jobs.finish(key, outcome, &f.reason);
        if one {
            self.auto(f.clone(), path, folder);
        }
        if let Some(totals) = summary {
            self.list_end(totals, f, folder);
        }
    }
    fn list_end(&mut self, totals: List, mut f: Facts, folder: Option<&Path>) {
        f.plan = "Run list".into();
        f.title = format!("{} plans and solvers", totals.counts.done);
        f.run = "List summary".into();
        f.solver = "All runs".into();
        f.version = "see individual runs".into();
        f.outcome = "The list ended.".into();
        f.reason = totals.summary();
        f.counts = Some(totals.counts);
        f.lines.clear();
        f.notes.clear();
        self.auto(f, None, folder);
    }
    fn engine_end(&mut self, r: Record) {
        let key = record_key(&r);
        self.finish(
            &key,
            r.status,
            self.engine_facts(&r),
            r.output.clone(),
            Some(&r.folder),
        );
        self.runs.retain(|old| !old.same_attempt(&r));
        self.runs.insert(0, r);
    }
    fn missing(&mut self, key: &str, status: Status, why: &str) {
        let plan = key.split('-').next().unwrap_or_default();
        let mut f = self
            .active
            .get(key)
            .cloned()
            .unwrap_or_else(|| self.base(plan, key.into(), "", "", 0, status));
        f.reason = clean(self.project.dir(), why);
        f.outcome = outcome(status).into();
        self.finish(key, status, f, None, None);
    }
    /// `job` is the number of the one that the run was of. Another window can have run the plan too.
    fn native_end(&mut self, plan: &str, job: &str, why: Option<&str>, mut runs: Vec<NativeRun>) {
        let key = native_key(plan);
        if why == Some(native::CHANGED) {
            // It was not begun, and the person is asked about it again. A run that is there by now is
            // of the next time.
            self.active.remove(&key);
            if let Some(totals) = self.jobs.leave(&key) {
                let f = self.base(plan, key, "", "", 0, Status::Unknown);
                self.list_end(totals, f, None);
            }
            return;
        }
        // The plans that wait for their turn have a record too, and one that was not begun still has it.
        runs.retain(|r| !r.is_of(job) || !r.unresolved());
        if let Some(r) = runs.iter().find(|r| r.plan == plan && r.is_of(job)) {
            let outcome = match r.outcome() {
                // With its results it has succeeded, whatever else is missing.
                Outcome::NotKept if r.output.is_some() => Status::Written.into(),
                outcome => outcome,
            };
            self.finish(
                &key,
                outcome,
                self.hec(r),
                r.output.clone(),
                Some(&r.folder),
            );
            self.project.hec_ras_runs = runs;
        } else {
            let status = match why {
                Some(native::STOPPED) => Status::Cancelled,
                Some(_) => Status::Failed,
                None => Status::Unknown,
            };
            self.missing(&key, status, why.unwrap_or("No run record was found."));
        }
    }
}

#[cfg(test)]
#[path = "snapshot_worker_tests.rs"]
mod tests;

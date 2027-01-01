//! A single question, followed by the same orders as on Plans.
use super::*;
use native::{Task, Texts};
use ras_gui_core::refusals;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

const H: usize = 0;
const E: usize = 1;
pub(super) const STOPPED: &str = "Stopped. Nothing else was started.";
const ENGINE: &str = "Fast Unsteady Engine";
const CHANGED: &str = "The files changed. Check the results before comparing.";
const WAITING: &str = "The solver is waiting for your permission.";
pub(super) const BY_DATE: &str = "Inputs compared by date only.";
const AUTO: &str = "The comparison opens here when both results are ready.";
const MANUAL: &str = "Choose the results and press Compare when ready.";
pub(super) const OMITTED: &str = "The solver was not run.";
type Hash = [u8; 32];
type InputsUsed = std::collections::BTreeMap<PathBuf, Hash>;

#[derive(Clone, Default)]
struct ResultOf {
    path: PathBuf,
    hash: Option<Hash>,
    first: Option<(u64, std::time::SystemTime, Arc<[u8]>)>,
    date: u64,
    recorded: bool,
    unknown: bool,
    engine: String,
    version: String,
}
impl ResultOf {
    fn written(path: &Path, hash: Option<Hash>) -> Self {
        Self {
            path: path.into(),
            hash,
            ..Default::default()
        }
    }
}
#[derive(Default)]
struct Line {
    result: Vec<ResultOf>,
    changed: Option<String>,
    time: Option<f64>,
}
impl Line {
    fn consider(
        &mut self,
        e: &mut Entry,
        mut r: ResultOf,
        same: Option<Result<(), String>>,
        fits: bool,
    ) {
        // With no input record, keep the date assessment made by Page::choose.
        r.date = e.date;
        r.unknown = same.is_none();
        e.by_date = r.unknown;
        e.note = if let Some(check) = same {
            e.old = check.is_err();
            check.err()
        } else if e.old {
            Some("The plan has changed since (by date)".into())
        } else {
            None
        };
        e.when = date_text(e.date, e.old);
        if fits && !e.old {
            self.result.push(r)
        } else if fits && self.changed.is_none() {
            self.changed = e.note.clone()
        }
    }
    fn state(&self, hec: bool, release: &str) -> String {
        let Some(r) = self.result.first() else {
            return self.changed.as_deref().unwrap_or("No result yet").into();
        };
        let who = if hec {
            format!("There is one of HEC-RAS {}", r.version)
        } else {
            format!("There is one of the engine {}", r.engine)
        };
        let mut text = steps::dated(who.trim(), (r.date != 0).then_some(r.date), true);
        if hec && release == r.version {
            text += ". One more run shows how far HEC-RAS’s own runs are apart."
        }
        if r.unknown {
            if !text.ends_with('.') {
                text.push('.')
            }
            text += &format!(" {BY_DATE}")
        }
        if let Some(t) = self.time {
            let t = t.max(1.);
            let (value, unit) = if t >= 60. { (t / 60., "min") } else { (t, "s") };
            text += &format!(" · last time {value:.0} {unit}");
        }
        text
    }
}

type Scan = Result<(Texts, Option<v::Run>), String>;
#[derive(Default)]
pub(super) struct Panel {
    scan: Option<Job<Scan>>,
    pending: bool,
    pub(super) hint: Option<&'static str>,
    solver: Option<Solver>,
    ticks: [Option<bool>; 2],
    failed: [Option<String>; 2],
    pub(super) expected: Option<Expected>,
    pub(super) prepared: Option<PathBuf>,
}
impl Panel {
    #[cfg(test)]
    pub(super) fn checked(&self) -> bool {
        self.scan.is_some() && !self.pending
    }
    pub(super) fn refresh(&mut self) {
        self.scan = None;
        self.ticks = [None; 2];
        self.failed = Default::default()
    }
}
#[derive(Clone)]
pub(super) struct Expected {
    model: Arc<Texts>,
    prepared: InputsUsed,
    results: [Vec<ResultOf>; 2],
}
impl Expected {
    pub(super) fn check(&self, c: &v::Comparison) -> Result<(), v::Refused> {
        let same = c.files.iter().all(|f| {
            let matches = |r: &ResultOf| r.path == f.path && r.hash == Some(f.sha256);
            self.results.iter().flatten().any(matches)
        });
        (same && !self.model.changed())
            .then_some(())
            .ok_or_else(|| v::Refused {
                reason: CHANGED.into(),
                detail: None,
            })
    }
}

struct Checking {
    final_check: bool,
    job: Job<Option<Expected>>,
    stop: Arc<AtomicBool>,
    percent: Arc<AtomicUsize>,
}
impl Drop for Checking {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed)
    }
}
pub(crate) struct Batch {
    pub(crate) plan: String,
    project: PathBuf,
    solver: Solver,
    release: String,
    version: String,
    rules: Option<Version>,
    engine: Option<Engine>,
    threads: usize,
    follow: bool,
    request: Option<Request>,
    prepare: bool,
    pub(crate) keep_mesh: Option<bool>,
    prepared_here: bool,
    todo: [bool; 2],
    why: [Option<String>; 2],
    expected: Expected,
    checking: Option<Checking>,
    running: Option<usize>,
    job: Option<String>,
    permission: Option<checks::Said>,
    text: Vec<String>,
}
impl Batch {
    fn automatic(&self, page: &Page, pending: [bool; 2]) -> bool {
        let ready = |j: usize| pending[j] || !self.expected.results[j].is_empty();
        page.pending.contains_key(&self.plan)
            && self.why.iter().all(Option::is_none)
            && ready(H)
            && ready(E)
    }
    pub(crate) fn model(&self) -> &Texts {
        &self.expected.model
    }
    pub(crate) fn asks(&self, plan: &str) -> bool {
        self.plan == plan && self.permission.is_some()
    }
    #[cfg(test)]
    pub(crate) fn permission_mut(&mut self) -> Option<&mut checks::Said> {
        self.permission.as_mut()
    }
    fn permission_identity(&self) -> Option<impl std::hash::Hash + '_> {
        let a = self.permission.as_ref()?.as_ref().ok()?;
        let need = checks::needs(a)?;
        let e = self
            .engine
            .as_ref()
            .map(|e| (&e.exe, &e.mkl_dir, &e.gpu_plugin));
        let input = self.request.as_ref().map(|r| &r.input);
        let run = (
            (&self.plan, self.solver),
            (self.threads, self.follow),
            (self.rules, &self.version),
        );
        Some((run, (e, a.looked_at, &need.keys, need.ruleset, input)))
    }
    pub(crate) fn start_identity(&self) -> impl std::hash::Hash + '_ {
        let looked = self
            .permission
            .as_ref()
            .and_then(|p| p.as_ref().ok()?.looked_at);
        let a = (&self.plan, self.solver, &self.release);
        let b = (self.rules, self.threads, self.follow);
        let c = (self.prepare, self.todo, self.keep_mesh);
        ((a, b), (c, &self.text, looked))
    }
    fn permission(&self, ui: &mut Ui, buttons: impl FnOnce(&mut Ui)) {
        if let Some(said @ Ok(a)) = &self.permission
            && let Some(need) = checks::needs(a)
        {
            let feature = refusals::in_words(&need.keys);
            look::says(
                ui,
                Tone::Warn,
                format!("Needs your permission. {feature} {}", checks::sentence(a)),
            );
            buttons(ui);
            checks::why(ui, &[], &[(String::new(), String::new(), said)]);
        }
    }
    pub(crate) fn explain(&mut self, ui: &mut Ui, app: &App) {
        ui.heading(format!("Run and compare {}?", self.plan));
        egui::ScrollArea::vertical()
            .max_height((ui.ctx().content_rect().height() - 130.).max(60.))
            .show(ui, |ui| {
                let preparing = self.prepare && self.todo[E];
                if let Some(p) = app.plan_named(&self.plan)
                    && (self.todo[H] || preparing && app.mesh_applies(p, Task::Prepare, self.rules))
                {
                    let rust = preparing && app.rust_first(p, Task::Prepare, self.rules);
                    app.mesh_box(ui, &[p], rust, &mut self.keep_mesh);
                }
                for line in &self.text {
                    ui.label(line);
                }
                self.permission(ui, |_| {});
            });
    }
    pub(crate) fn verify(&mut self, ctx: &egui::Context, final_check: bool) {
        self.permission = None;
        let mut files = self.expected.clone();
        let terrain = self.todo[H] || final_check && files.results[H].iter().any(|r| r.recorded);
        let stop = Arc::new(AtomicBool::new(false));
        let percent = Arc::new(AtomicUsize::new(0));
        let (cancel, progress) = (stop.clone(), percent.clone());
        let job = Job::start(ctx, move || {
            if terrain
                && !Arc::make_mut(&mut files.model).check(&cancel, &|n| progress.store(n, Relaxed))
            {
                return None;
            }
            progress.store(101, Relaxed);
            for (p, h) in &files.prepared {
                if Texts::hash(p, &cancel, &|_| {}) != Some(*h) {
                    return None;
                }
            }
            for r in files
                .results
                .iter_mut()
                .flatten()
                .filter(|r| r.hash.is_none())
            {
                // A found result has no recorded hash. Notice a replacement even with the
                // same date, without reading a large result in full before the runs.
                use std::io::Read;
                let file = std::fs::File::open(&r.path).ok()?;
                let meta = file.metadata().ok()?;
                let mut first = Vec::new();
                file.take(64 * 1024).read_to_end(&mut first).ok()?;
                let stamp = (meta.len(), meta.modified().ok()?, Arc::from(first));
                if final_check {
                    if r.first.as_ref().is_some_and(|old| old != &stamp) {
                        return None;
                    }
                    r.hash = Some(Texts::hash(&r.path, &cancel, &|_| {})?);
                } else {
                    r.first = Some(stamp);
                }
            }
            Some(files)
        });
        self.checking = Some(Checking {
            job,
            stop,
            percent,
            final_check,
        })
    }
    pub(crate) fn ended(&mut self, id: &Arc<Texts>, r: &Record) {
        if !Arc::ptr_eq(id, &self.expected.model) {
            return;
        }
        self.running = None;
        if let (Status::Written, Some(path), Some(hash)) = (r.status, &r.output, r.prepared_hash())
            && r.engine_version() == Some(&self.version)
        {
            self.expected.prepared = hash;
            self.expected.results[E].push(ResultOf::written(path, r.result_sha256));
        } else {
            self.why[E] = Some(
                r.message
                    .clone()
                    .unwrap_or_else(|| "The solver did not write the requested result.".into()),
            );
        }
    }
}

fn reason(s: &checks::Said) -> String {
    match s {
        Err(e) => e.clone(),
        Ok(a) if checks::needs(a).is_some() => {
            format!("Needs your permission. {}", checks::sentence(a))
        }
        Ok(a) => refusals::reasons(&a.blocking).join("\n"),
    }
}
impl App {
    pub(super) fn missing(&mut self, ui: &mut Ui, footer: &mut Ui) {
        let ctx = ui.ctx().clone();
        self.ask_about(&ctx);
        let tools = self.tools(&ctx).cloned();
        let project = self.project.clone().unwrap();
        let i = self.validation.plan.unwrap();
        let p = &project.plans[i];
        let n = &p.number;
        let mut panel = std::mem::take(&mut self.validation.missing);
        let old_solver = panel.solver.unwrap_or(Solver::Faer);
        let mut solver = old_solver;
        let scan = panel.scan.get_or_insert_with(|| {
            let project = project.clone();
            Job::start(&ctx, move || {
                let plan = &project.plans[i];
                let result = plan.project_result.as_ref();
                let file = result.and_then(|(p, _)| v::writer(p).ok());
                Ok((Texts::comparison(&project.path, &plan.path)?, file))
            })
        });
        scan.poll_doing("Checking files");
        let read = scan.ready();
        let empty = Texts::default();
        let (model, found) = match read {
            Some(Ok((m, f))) => (m, f.as_ref()),
            _ => (&empty, None),
        };
        let version = self.description().map_or("", |d| &d.version).to_owned();
        let key = self.check_key(p, true);
        let answer = key.as_ref().and_then(|k| {
            self.check(k.clone(), &ctx);
            self.answer(k, solver).cloned()
        });
        let assessment = answer.as_ref().and_then(checks::runs);
        let request = key.and_then(|mut k| {
            if let Some(need) = assessment.and_then(checks::needs) {
                k.allowed.add(need)
            }
            self.request(i, solver, self.threads, self.follow_ras, &k, assessment)
        });
        let mut rows: [Line; 2] = Default::default();
        let chosen = self.make.release.clone();
        let mut stale = false;
        for e in self
            .validation
            .entries
            .iter_mut()
            .filter(|_| matches!(read, Some(Ok(_))))
        {
            let mut file = ResultOf::written(&e.path, None);
            let own = |path: &Option<PathBuf>| path.as_ref() == Some(&e.path);
            if Some(&e.path) == self.validation.project_file.as_ref() {
                let Some(r) = found else { continue };
                let name = match &r.version {
                    Known(v) => v.clone(),
                    _ => String::new(),
                };
                let side = match r.program {
                    Known("HEC-RAS") => {
                        file.version = name;
                        H
                    }
                    Known(ENGINE) if r.solver == Known(solver.label()) => {
                        if let Known(v) = r.rules {
                            file.version = v.into()
                        }
                        file.engine = name;
                        E
                    }
                    _ => continue,
                };
                rows[side].consider(e, file, None, true);
            } else if e.hec
                && let Some(r) = project.hec_ras_runs.iter().find(|r| own(&r.output))
            {
                file.hash = r.result_sha256;
                file.version = r.hec_ras.clone();
                file.recorded = r.recorded_inputs();
                rows[H].time = rows[H].time.or(r.seconds);
                rows[H].consider(e, file, r.same_model(model), true);
            } else if let Some(r) = self.runs.iter().find(|r| own(&r.output) && r.plan == *n) {
                let same = r.same_model(model);
                stale |= matches!(same, Some(Err(_))) && p.input_ms <= r.input_written_ms;
                file.recorded = same.is_some();
                file.hash = r.result_sha256;
                file.version = r.solved_as().map_or("", Version::release).into();
                file.engine = r.engine_version().unwrap_or("").into();
                let fits = r.asked() == Some(solver.flag())
                    && request.as_ref().is_none_or(|req| {
                        let mut choice = req.choice.clone();
                        choice.version = r.solved_as();
                        r.requested(&choice, req.threads) && file.engine == version
                    });
                let line = &mut rows[E];
                if fits {
                    line.time = line.time.or(r.wall_seconds)
                }
                line.consider(e, file, same, fits);
            }
        }
        rows[E]
            .result
            .sort_by_key(|r| std::cmp::Reverse((r.recorded, r.date)));
        rows[E].result.truncate(1);
        let edited = p.edits();
        let prepare = make::lacks_files(p)
            || checks::of_version(&p.written_by, answer.iter())
            || edited.is_some()
            || stale && !rows[E].result.first().is_some_and(|r| !r.unknown);
        let default = self.version_for(p);
        let rules = if prepare {
            let runner = self.runner(p, Task::Prepare, None).0.ok();
            let wanted = chosen
                .as_ref()
                .or_else(|| runner.as_ref().map(|r| &r.release.name));
            Version::ALL
                .into_iter()
                .find(|v| wanted.is_some_and(|s| s == v.release()))
                .or(default)
        } else {
            request.as_ref().map_or(default, |r| r.choice.version)
        };
        let exact = rules
            .filter(|v| chosen.is_none() && tools.as_ref().is_some_and(|t| t.has(v.release())));
        let hec = self.runner(p, Task::Compute, exact).0;
        let release = hec.as_ref().map_or("", |h| h.release.name.as_str());
        let partner = rules.map_or("", Version::release);
        let [refs, solved] = &mut rows;
        let using = solved
            .result
            .first()
            .filter(|_| panel.ticks[E] != Some(true));
        let as_version = using.map_or(partner, |r| r.version.as_str());
        let engine = using.map_or(&version, |r| &r.engine);
        let mut solve = format!("{ENGINE} {engine} · {}", solver.label());
        if !as_version.is_empty() {
            solve += &format!(" as {as_version}")
        }
        if let Some(best) = refs
            .result
            .iter()
            .max_by_key(|r| (r.version == as_version, r.date))
        {
            let run = panel.ticks[H] == Some(true) && !release.is_empty();
            let want = if run {
                release
            } else {
                chosen.as_ref().unwrap_or(&best.version)
            };
            if best.version != want {
                let mut line = format!("There is one of HEC-RAS {}", best.version);
                if panel.ticks[H] != Some(false)
                    && want == release
                    && !refs.result.iter().any(|r| r.version == want)
                {
                    line += &format!(". HEC-RAS {release} makes a new first result.");
                }
                refs.changed = Some(line);
            }
            let want = want.to_owned();
            refs.result.retain(|r| r.version == want);
            refs.result.sort_by_key(|r| r.date);
        }
        let with = refs
            .result
            .first()
            .filter(|_| panel.ticks[H] != Some(true))
            .map_or(release, |r| &r.version);
        let names = [format!("HEC-RAS {with}").trim().into(), solve];
        let difference = versions(with, as_version);
        let plan = if self.can_tick(p) {
            Self::missing_files(p)
        } else {
            Some(p.error.as_deref().unwrap_or("Unsteady plans only").into())
        };
        let native = plan.clone().or_else(|| hec.as_ref().err().cloned());
        let unfit = || self.unfit(solver, [p]).or_else(|| self.gone()[1].clone());
        let mut engine = plan.clone().or_else(unfit);
        if engine.is_none() {
            engine = if self.engine.is_none() {
                Some("The Fast Unsteady Engine was not found.".into())
            } else if let Some(Err(e)) = self.about.as_ref().and_then(Job::ready) {
                Some(e.clone())
            } else if let Some(why) = rules.and_then(|v| self.not_as(v, [p])) {
                Some(why.into())
            } else if prepare {
                let why = self.runner(p, Task::Prepare, rules).0.err();
                self.step_warning(p, Task::Prepare)
                    .or_else(|| why.filter(|_| !self.rust_first(p, Task::Prepare, rules)))
            } else {
                answer.as_ref().filter(|_| assessment.is_none()).map(reason)
            };
        }
        let pending = read.is_none()
            || self.early_waits(p)
            || tools.is_none()
            || self.engine.is_some()
                && (self.about.as_ref().and_then(Job::ready).is_none()
                    || engine.is_none() && !prepare && answer.is_none());
        panel.pending = pending;
        let solver_busy = self.active(n).is_some() || self.waiting(n);
        let batch = self.batch.as_deref().filter(|b| b.plan == *n);
        let running = self.make.working() || solver_busy || self.batch.is_some();
        let mut reading = false;
        let mut problem = plan.clone().or_else(|| read?.as_ref().err().cloned());
        let issues = [native, engine];
        if batch.is_none() && self.before.is_none() {
            if running {
                let who = self
                    .make
                    .stage_of(None, |_| true)
                    .map(|s| s.0)
                    .or_else(|| {
                        self.batch
                            .as_ref()
                            .filter(|b| self.active(&b.plan).is_some())
                            .map(|b| b.plan.as_str())
                    })
                    .or_else(|| solver_busy.then_some(n.as_str()));
                problem = match (who, &self.batch) {
                    (Some(who), _) => Some(format!(
                        "{who} is running. This is possible when it has ended."
                    )),
                    (_, Some(b)) if b.permission.is_some() => {
                        Some(format!("{} needs your permission.", b.plan))
                    }
                    (_, Some(b)) if !self.make.working() => {
                        Some(format!("Waiting for {}.", b.plan))
                    }
                    _ => {
                        reading = true;
                        None
                    }
                };
            } else if let Some(why) = self.not_now(&[p]) {
                problem = Some(why)
            }
        }
        let locked = running || batch.is_some() || pending || problem.is_some();
        let mut ticks: [bool; 2] = std::array::from_fn(|j| match batch {
            Some(b) => b.todo[j] || b.running == Some(j) || j == E && b.permission.is_some(),
            None => issues[j].is_none() && panel.ticks[j].unwrap_or(rows[j].result.is_empty()),
        });
        let waiting = batch.is_some_and(|b| b.permission.is_some());
        let after_hec = batch.is_some_and(|b| b.todo[E] && b.running == Some(H));
        let reveal = waiting && panel.hint != Some(WAITING);
        let failures = batch.map_or(&panel.failed, |b| &b.why).clone();
        let progress = batch
            .and_then(|b| b.checking.as_ref())
            .map(|c| (c.stop.clone(), c.percent.load(Relaxed)));
        if let Some(b) = batch {
            self.validation.notice = None;
            let auto = b.automatic(&self.validation, ticks);
            panel.hint = Some(if waiting {
                WAITING
            } else if auto {
                AUTO
            } else {
                MANUAL
            });
        } else if matches!(panel.hint, Some(AUTO | WAITING)) {
            panel.hint = Some(MANUAL)
        }
        let page = &self.validation;
        let valid = page.limits.is_none() || page.edit.valid();
        let compare = page.entries.len() >= 2 && page.work.is_none() && valid;
        let button = look::button(ui, compare, "Compare", !ticks.contains(&true));
        if button.gained_focus() {
            button.scroll_to_me(None)
        }
        if button.clicked() {
            panel.hint = None;
            self.validation.disarm();
            self.validation.start(&ctx, None, false)
        }
        ui.separator();
        ui.heading("Run what is missing");
        if let Some(why) = problem {
            ui.small(why);
        }
        let mut changed = false;
        let mut stop = None;
        let mut allow = None;
        let states = [rows[H].state(true, release), rows[E].state(false, release)];
        let difference = difference.filter(|_| plan.is_none());
        let native_side = usize::from(self.native_step(p, Task::Prepare).is_some());
        let work = self.make.stage(n);
        let mut now = [None, self.active(n).map(|a| a.run.standing())];
        if work.is_some() {
            now[native_side] = self.make.standing(n)
        }
        for (j, title) in ["HEC-RAS", ENGINE].into_iter().enumerate() {
            ui.add_space(4.);
            let busy = j == E && solver_busy || native_side == j && work.is_some();
            let enabled = !locked && issues[j].is_none();
            ui.horizontal(|ui| {
                let left = ui.cursor().left();
                let tick = egui::Checkbox::new(&mut ticks[j], title);
                let response = ui.add_enabled(enabled, tick);
                if response.gained_focus() {
                    response.scroll_to_me(None)
                }
                if response.changed() {
                    panel.ticks[j] = Some(ticks[j]);
                    changed = true
                }
                ui.add_space((left + 140. - ui.cursor().left()).max(0.));
                ui.add_enabled_ui(!locked, |ui| {
                    if j == H
                        && let Some(t) = &tools
                        && !t.releases.is_empty()
                    {
                        ui.add_enabled_ui(
                            t.python.is_some()
                                && (t.releases.len() > 1
                                    || chosen.as_ref().is_some_and(|v| !t.has(v))),
                            |ui| self.release_list(ui, &ctx, &[p], t, Some(release.into())),
                        );
                    }
                    if j == E && self.description().is_some() {
                        egui::ComboBox::from_id_salt("solver")
                            .width(94.)
                            .selected_text(solver.label())
                            .show_ui(ui, |ui| {
                                for s in checks::OFFERED {
                                    let name = checks::solver_text(s.label().into(), s);
                                    look::choose(ui, &mut solver, s, name).on_hover_text(s.about());
                                }
                            })
                            .response
                            .accessible_name("Solver")
                            .on_hover_text(solver.about());
                    }
                });
                if busy {
                    let rust = j == E && solver_busy;
                    let label = match (j, rust) {
                        (H, _) => "Stop HEC-RAS",
                        (_, true) => "Stop solver",
                        _ => "Stop Pre-compute",
                    };
                    if ui
                        .button("Stop")
                        .accessible_name(label)
                        .on_hover_text(label)
                        .clicked()
                    {
                        stop = Some(rust)
                    }
                }
            });
            ui.indent(j, |ui| {
                if j == E
                    && let Some(b) = self.batch.as_ref().filter(|b| b.asks(n))
                {
                    b.permission(ui, |ui| {
                        ui.horizontal(|ui| {
                            for (label, yes) in [("Allow and run", true), ("Leave it out", false)] {
                                let button = crate::frame::approve_button(
                                    ui,
                                    label,
                                    false,
                                    b.permission_identity(),
                                );
                                if button.clicked() {
                                    allow = Some(yes)
                                }
                                if button.gained_focus()
                                    || reveal && yes && !ui.clip_rect().contains_rect(button.rect)
                                {
                                    button.scroll_to_me(None)
                                }
                            }
                        });
                    });
                } else if waiting && j == H {
                    let status = if let Some(s) = &now[j] {
                        s.text()
                    } else if busy {
                        self.make.doing.text()
                    } else if let Some(why) = &failures[j] {
                        why.clone()
                    } else if let Some(b) = &self.batch
                        && b.job.is_some()
                    {
                        format!("HEC-RAS {} finished.", b.release)
                    } else {
                        states[j].clone()
                    };
                    ui.add(egui::Label::new(RichText::new(&status).small()).truncate())
                        .on_hover_text(status);
                } else if let Some(s) = &now[j] {
                    let label = ui.label(Tone::Going.text(ui, &s.text()).small());
                    look::read_as(&label, &s.read())
                } else if busy {
                    ui.small(self.make.doing.text());
                } else if j == E && after_hec {
                    ui.small("Starts after HEC-RAS");
                } else if pending {
                    ui.small("Checking files…");
                } else if plan.is_none() {
                    if issues[j].is_some() && !rows[j].result.is_empty() {
                        ui.small(&states[j]);
                    }
                    let why = failures[j]
                        .as_ref()
                        .or(issues[j].as_ref())
                        .unwrap_or(&states[j]);
                    let short = if j == H && failures[H].is_some() {
                        why.lines().next().unwrap_or(why)
                    } else {
                        before::first_reason(why)
                    };
                    ui.small(short);
                    if short != why {
                        ui.collapsing(format!("Why? · {title}"), |ui| ui.label(why));
                    }
                }
            });
        }
        if let Some(s) = &difference {
            ui.add_space(4.);
            ui.small(s);
        }
        if let Some((cancel, pct)) = progress {
            ui.horizontal(|ui| {
                if pct > 100 {
                    ui.label("Checking results…");
                } else {
                    ui.label(format!("Checking terrain, {pct} %"));
                }
                if ui.button("Stop").clicked() {
                    cancel.store(true, Relaxed)
                }
            });
        }
        if old_solver != solver || chosen != self.make.release {
            panel.solver = Some(solver);
            panel.ticks = [None; 2];
            panel.failed = Default::default();
            changed = true
        }
        if changed {
            self.validation.disarm()
        }
        let free = self.batch.is_none() && self.before.is_none() && self.validation.work.is_none();
        let ready = free && !locked && !changed;
        let run = ticks.contains(&true);
        let start = footer.horizontal(|ui| {
            let button = look::button(ui, ready && run, "Run and compare", !compare || run);
            if reading {
                ui.small("Reading the project…");
            }
            button.clicked()
        });
        if start.inner {
            let mut text = Vec::new();

            if prepare && ticks[E] {
                text.extend(edited);
                let with = self.with_version(p, Task::Prepare, rules);
                text.push(format!("Pre-compute with {with} first"));
                text.push("The engine can ask for a permission after Pre-compute.".into());
            }
            for j in [E, H] {
                let label = &names[j];
                if ticks[j] {
                    text.push(format!("Run {label}"));
                } else if let Some(r) = rows[j].result.first() {
                    let date = i64::try_from(r.date)
                        .ok()
                        .filter(|&ms| ms > 0)
                        .and_then(chrono::DateTime::from_timestamp_millis)
                        .map(|t| {
                            t.with_timezone(&chrono::Local)
                                .format(" of %d %b %Y %H:%M")
                                .to_string()
                        })
                        .unwrap_or_default();
                    text.push(format!("Use the {label} result{date}."));
                } else if let Some(s) = &issues[j] {
                    text.push(format!("{label} left out · {s}"));
                }
            }
            text.extend(difference);
            if ticks[E] {
                rows[E].result.clear();
                if self.threads > 1 {
                    text.push(format!("Solver threads · {}", self.threads))
                }
                if request.as_ref().is_some_and(|r| r.choice.follow_ras) {
                    text.push("Follow HEC-RAS exactly".into())
                }
            }

            let b = Batch {
                plan: n.clone(),
                project: project.path.clone(),
                solver,
                release: release.into(),
                version,
                rules,
                engine: self.engine.clone(),
                threads: self.threads,
                follow: self.follow_ras,
                request,
                prepare,
                keep_mesh: None,
                prepared_here: prepare && ticks[E],
                todo: ticks,
                why: Default::default(),
                expected: Expected {
                    model: Arc::new(model.clone()),
                    prepared: Default::default(),
                    results: rows.map(|r| r.result),
                },
                checking: None,
                running: None,
                job: None,
                permission: answer.filter(|_| ticks[E] && !prepare),
                text,
            };
            panel.failed = Default::default();
            self.validation.pending.insert(n.clone(), None);
            self.ask_before(&[], &[], Some(Box::new(b)), None, &ctx)
        }
        self.validation.missing = panel;
        if let Some(yes) = allow
            && let Some(b) = &mut self.batch
        {
            if yes {
                b.permission = None;
                b.todo[E] = true;
            } else {
                self.stop_batch();
            }
        }
        match stop {
            Some(true) => self.stop_solver(n),
            Some(false) => self.stop_hec_ras(),
            None => (),
        }
    }

    pub(crate) fn batch_check(&self) -> Option<(String, &'static str)> {
        let b = self.batch.as_ref()?;
        if let Some(check) = &b.checking {
            if self.mode == Mode::Validate && self.validation.number == b.plan {
                return None;
            }
            let pct = check.percent.load(Relaxed);
            return Some(if pct > 100 {
                ("Checking results…".into(), "Stop checking results")
            } else {
                (
                    format!("Checking terrain, {pct} %"),
                    "Stop checking terrain",
                )
            });
        }
        (b.running == Some(E) && b.prepared_here && !self.make.working() && !self.busy()).then(
            || {
                (
                    format!("Checking files for {}", b.plan),
                    "Stop checking files",
                )
            },
        )
    }

    pub(crate) fn stop_batch(&mut self) {
        let page = &mut self.validation;
        if let Some(b) = self.batch.take().filter(|b| b.plan == page.number) {
            page.missing.failed = b.why;
            page.missing.hint = Some(if b.permission.is_some() {
                OMITTED
            } else {
                STOPPED
            })
        }
    }
    pub(crate) fn poll_batch(&mut self, ctx: &egui::Context) {
        self.batch = self.batch.take().and_then(|b| self.advance_batch(b, ctx));
        let page = &mut self.validation;
        if self.mode == Mode::Validate
            && page.work.is_none()
            && let Some(b) = page.pending.get_mut(&page.number).and_then(Option::take)
        {
            page.disarm();
            self.finish_batch(*b, ctx);
        }
        let pending = &self.validation.pending;
        self.notices
            .retain(|(kind, _)| !matches!(kind, Notice::Comparison(n) if !pending.contains_key(n)));
    }

    pub(crate) fn show_comparison(&mut self, plan: &str) {
        let page = &mut self.validation;
        if let Some(project) = &self.project
            && let Some(i) = project.plans.iter().position(|p| p.number == plan)
        {
            if page.plan != Some(i) {
                page.choose(project, &self.runs, i);
            }
            self.mode = Mode::Validate;
        }
    }
    fn advance_batch(&mut self, mut b: Box<Batch>, ctx: &egui::Context) -> Option<Box<Batch>> {
        let project = self.project.clone().filter(|p| p.path == b.project)?;
        let i = project.plans.iter().position(|p| p.number == b.plan)?;
        let p = &project.plans[i];
        let here = self.validation.number == b.plan;
        if here && self.validation.limits.is_some() {
            self.validation.disarm()
        }
        ctx.request_repaint_after(Duration::from_millis(100));
        if self.being_read().is_some() || self.before.is_some() {
            return Some(b);
        }
        if let Some(check) = &mut b.checking {
            check.job.poll_or(|| None);
            let Some(done) = check.job.ready() else {
                return Some(b);
            };
            if check.stop.load(Relaxed) {
                self.validation.missing.hint = Some(STOPPED);
                return None;
            }
            let current = |files: &&Expected| {
                let selected = files.results.iter().flatten();
                let used =
                    |p: &Option<PathBuf>| selected.clone().any(|r| Some(&r.path) == p.as_ref());
                let ok = |x| !matches!(x, Some(Err(_)));
                let mut solver = self.runs.iter().filter(|r| used(&r.output));
                let mut native = project.hec_ras_runs.iter().filter(|r| used(&r.output));
                solver.all(|r| ok(r.same_model(&files.model)))
                    && native.all(|r| ok(r.same_model(&files.model)))
            };
            let Some(files) = done.as_ref().filter(current) else {
                self.changed_files(&b.plan);
                return None;
            };
            b.expected = files.clone();
            if check.final_check {
                if let Some(slot) = self.validation.pending.get_mut(&b.plan) {
                    b.checking = None;
                    let plan = b.plan.clone();
                    *slot = Some(b);
                    self.report(
                        Notice::Comparison(plan.clone()),
                        format!("The results for {plan} are ready to compare."),
                    );
                }
                return None;
            }
            b.checking = None;
        }
        if self.make.working()
            || self.active(&b.plan).is_some()
            || self.waiting(&b.plan)
            || (b.todo[H] || b.prepare) && self.tools(ctx).is_none()
        {
            return Some(b);
        }
        if let Some(side) = b.running {
            if self.make.changed.contains(&b.plan) {
                self.changed_files(&b.plan);
                return None;
            }
            if side == H {
                let run = project
                    .hec_ras_runs
                    .iter()
                    .find(|r| r.plan == b.plan && b.job.as_ref().is_some_and(|id| r.is_of(id)));
                if let Some(r) = run
                    && r.status() == Status::Written
                    && r.hec_ras == b.release
                    && let Some(path) = &r.output
                {
                    let mut result = ResultOf::written(path, r.result_sha256);
                    result.recorded = true;
                    b.expected.results[H].push(result)
                } else {
                    let why = self
                        .make
                        .problem_for(&b.plan)
                        .map(String::as_str)
                        .or_else(|| run?.why());
                    b.why[H] = Some(
                        why.unwrap_or("HEC-RAS did not write the requested result.")
                            .into(),
                    );
                }
            } else if let Some(s) = self.make.problem_for(&b.plan) {
                b.why[E] = Some(s.clone())
            } else if let Some(mut key) = self.check_key(p, true)
                && key.version == b.rules
                && b.rules.is_some_and(|v| v.release() == p.written_by)
            {
                self.check(key.clone(), ctx);
                let Some(said) = self.answer(&key, b.solver) else {
                    return Some(b);
                };
                if let Some(a) = checks::runs(said) {
                    if let Some(need) = checks::needs(a) {
                        key.allowed.add(need);
                        b.permission = Some(said.clone());
                    } else {
                        b.todo[E] = true;
                    }
                    b.request = self.request(i, b.solver, b.threads, b.follow, &key, Some(a));
                } else {
                    b.why[E] = Some(reason(said));
                }
            } else {
                b.why[E] = Some("Pre-compute did not make the requested files.".into())
            }
            b.running = None;
        }
        if let Some(s) = self.not_now(&[p]) {
            self.report(Notice::General, s);
            return None;
        }
        if std::mem::take(&mut b.todo[E]) {
            if self.engine != b.engine
                || self.description().is_none_or(|d| d.version != b.version)
                || self.threads != b.threads
                || self.follow_ras != b.follow
            {
                b.why[E] = Some("The solver settings changed.".into())
            } else if std::mem::take(&mut b.prepare) {
                let keep = b.keep_mesh == Some(true);
                self.order(&[p], Task::Prepare, b.rules, b.model(), keep, ctx);
                b.running = Some(E)
            } else if let Some(mut req) = b.request.take() {
                req.approved = Some(b.expected.model.clone());
                self.enqueue([req], &[], b.model(), false, ctx);
                b.running = Some(E);
            } else {
                b.why[E] = Some("The engine is not ready".into())
            }
        } else if std::mem::take(&mut b.todo[H]) {
            let old = self.make.release.replace(b.release.clone());
            self.enqueue([], &[p], b.model(), b.keep_mesh.unwrap_or(false), ctx);
            self.make.release = old;
            b.job = self.make.jobs.get(&b.plan).cloned();
            b.running = Some(H);
        } else if b.permission.is_none() {
            if here {
                self.validation.missing.failed = b.why.clone();
            }
            if !b.automatic(&self.validation, [false; 2]) {
                if here {
                    self.validation.notice = Some(MANUAL);
                }
                return None;
            }
            b.verify(ctx, true)
        }
        Some(b)
    }
    fn changed_files(&mut self, plan: &str) {
        if self.validation.number == plan {
            self.validation.notice = Some(CHANGED);
        } else {
            self.report(Notice::General, format!("{plan}: {CHANGED}"));
        }
    }
    fn finish_batch(&mut self, b: Batch, ctx: &egui::Context) {
        let page = &mut self.validation;
        let results = &b.expected.results;
        let entries = &mut page.entries;
        let at = |j: usize| entries.iter().position(|e| e.path == results[j][0].path);
        let [Some(i), Some(j)] = [H, E].map(at) else {
            page.notice = Some(CHANGED);
            return;
        };
        // Put the actual pair ahead of newer repeats.
        entries.swap(0, i);
        entries.swap(1, if j == 0 { i } else { j });
        page.pair = [0, 1];
        page.show_first = true;
        for e in entries.iter_mut() {
            e.repeat = results[H][1..].iter().any(|r| r.path == e.path)
        }
        if entries.iter().filter(|e| e.repeat).count() + 1 != results[H].len() {
            page.notice = Some(CHANGED);
            return;
        }
        page.missing.prepared = b.prepared_here.then(|| results[E][0].path.clone());
        page.missing.expected = Some(b.expected);
        page.start(ctx, None, false);
    }
}

#[cfg(test)]
#[path = "missing_tests.rs"]
mod missing_tests;

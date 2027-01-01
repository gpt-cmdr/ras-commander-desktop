//! A single question, followed by the same orders as on Plans.
use super::*;
use native::{Task, Texts};
use ras_gui_core::refusals;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

const H: usize = 0;
const E: usize = 1;
const STOPPED: &str = "Stopped. Nothing else was started.";
const ENGINE: &str = "Fast Unsteady Engine";
const CHANGED: &str = "The files changed. Check the results before comparing.";
const AUTO: &str = "The comparison opens here when both results are ready.";
const MANUAL: &str = "Choose the results and press Compare when ready.";
const UNKNOWN: &str = "Which inputs were used isn’t known.";
type Hash = [u8; 32];
type InputsUsed = std::collections::BTreeMap<PathBuf, Hash>;

#[derive(Clone, Default)]
struct ResultOf {
    path: PathBuf,
    hash: Option<Hash>,
    date: u64,
    recorded: bool,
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
        old: bool,
    ) {
        r.date = e.date;
        e.old = match &same {
            Some(s) => s.is_err(),
            None => old,
        };
        e.when = date_text(e.date, e.old);
        e.note = match same {
            Some(Ok(())) => None,
            Some(Err(file)) => Some(file),
            None if old => Some("The plan has changed since (by date)".into()),
            None => Some(format!("{UNKNOWN} {}", e.when)),
        };
        if e.old {
            self.changed = self.changed.take().or_else(|| e.note.clone())
        } else {
            self.result.push(r)
        }
    }
    fn state(&self, hec: bool) -> String {
        let mut text = match self.result.first() {
            Some(r) if !r.recorded => {
                format!("There is one · {UNKNOWN} {}", date_text(r.date, false))
            }
            Some(r) => steps::dated("There is one", Some(r.date).filter(|t| *t != 0), true),
            None => self.changed.as_deref().unwrap_or("No result yet").into(),
        };
        if hec && !self.result.is_empty() {
            text += ". One more run shows how far HEC-RAS’s own runs are apart.";
        } else if let Some(t) = self.time {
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
    intent: Arc<()>,
    pub(super) expected: Option<Expected>,
}
impl Panel {
    #[cfg(test)]
    pub(super) fn checked(&self) -> bool {
        self.scan.is_some() && !self.pending
    }
    pub(super) fn disarm(&mut self) {
        self.intent = Arc::new(())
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
    intent: Arc<()>,
    solver: Solver,
    release: String,
    version: String,
    rules: Option<Version>,
    engine: Option<Engine>,
    threads: usize,
    follow: bool,
    request: Option<Request>,
    prepare: bool,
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
    fn automatic(&self, intent: &Arc<()>, pending: [bool; 2]) -> bool {
        let ready = |j: usize| pending[j] || !self.expected.results[j].is_empty();
        let same = Arc::ptr_eq(intent, &self.intent);
        same && self.why.iter().all(Option::is_none) && ready(H) && ready(E)
    }
    pub(crate) fn model(&self) -> &Texts {
        &self.expected.model
    }
    pub(crate) fn explain(&self, ui: &mut Ui) {
        ui.heading(format!("Run and compare {}?", self.plan));
        egui::ScrollArea::vertical()
            .max_height((ui.ctx().content_rect().height() - 130.).max(60.))
            .show(ui, |ui| {
                for line in &self.text {
                    ui.label(line);
                }
                if let Some(said @ Ok(a)) = &self.permission
                    && let Some(need) = checks::needs(a)
                {
                    let feature = refusals::in_words(&need.keys);
                    let why = checks::consequence(a);
                    let message = format!("Needs your permission. {feature} {why}");
                    look::says(ui, Tone::Warn, message);
                    checks::why(ui, &[], &[(String::new(), String::new(), said)]);
                }
            });
    }
    pub(crate) fn verify(&mut self, ctx: &egui::Context, final_check: bool) {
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
            for r in files.results.iter_mut().flatten() {
                if r.hash.is_none() {
                    r.hash = Some(Texts::hash(&r.path, &cancel, &|_| {})?);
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
            format!("Needs your permission. {}", checks::consequence(a))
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
        for e in &mut self.validation.entries {
            let mut file = ResultOf::written(&e.path, None);
            let own = |path: &Option<PathBuf>| path.as_ref() == Some(&e.path);
            let old = |ms| p.edited_ms.is_some_and(|t| t > ms);
            if Some(&e.path) == self.validation.project_file.as_ref() {
                let Some(r) = found else { continue };
                let side = if r.program == Known("HEC-RAS") {
                    if let Known(v) = &r.version {
                        file.version = v.clone()
                    }
                    H
                } else if r.program == Known(ENGINE) && r.solver == Known(solver.label()) {
                    if let Known(v) = r.rules {
                        file.version = v.into()
                    }
                    if let Known(v) = &r.version {
                        file.engine = v.clone()
                    }
                    E
                } else {
                    continue;
                };
                rows[side].consider(e, file, None, e.date > 0 && old(e.date));
            } else if e.hec
                && let Some(r) = project.hec_ras_runs.iter().find(|r| own(&r.output))
            {
                file.hash = r.result_sha256;
                file.version = r.hec_ras.clone();
                file.recorded = r.recorded_inputs();
                rows[H].time = rows[H].time.or(r.seconds);
                rows[H].consider(e, file, r.same_model(model), old(r.read_ms));
            } else if let Some(r) = self
                .runs
                .iter()
                .find(|r| own(&r.output) && r.plan == *n && r.asked() == Some(solver.flag()))
            {
                if let Some(req) = &request {
                    let mut choice = req.choice.clone();
                    if r.input != req.input {
                        choice.version = r.solved_as()
                    }
                    if !r.requested(&choice, req.threads) || r.engine_version() != Some(&version) {
                        continue;
                    }
                }
                let same = r.same_model(model);
                stale |= matches!(same, Some(Err(_))) && p.input_ms <= r.input_written_ms;
                file.recorded = same.is_some();
                file.hash = r.result_sha256;
                file.version = r.solved_as().map_or("", Version::release).into();
                file.engine = r.engine_version().unwrap_or("").into();
                rows[E].time = rows[E].time.or(r.wall_seconds);
                rows[E].consider(e, file, same, old(r.input_written_ms.unwrap_or(e.date)));
            }
        }
        rows[E]
            .result
            .sort_by_key(|r| std::cmp::Reverse((r.recorded, r.date)));
        rows[E].result.truncate(1);
        let edited = p.edits();
        let prepare = make::lacks_files(p)
            || checks::of_version(&p.written_by, answer.iter())
            || (stale || edited.is_some()) && !rows[E].result.first().is_some_and(|r| r.recorded);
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
        let refs = &mut rows[H];
        if let Some(best) = refs
            .result
            .iter()
            .max_by_key(|r| (r.version == partner, r.date))
        {
            let want = chosen.as_ref().unwrap_or(&best.version).clone();
            if best.version != want {
                refs.changed = Some(format!("There is one of HEC-RAS {}", best.version))
            }
            refs.result.retain(|r| r.version == want);
            refs.result.sort_by_key(|r| r.date);
        }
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
        let active = self.active(n);
        let solver_busy = active.is_some() || self.waiting(n);
        let batch = self.batch.as_deref().filter(|b| b.plan == *n);
        let running = self.make.working() || solver_busy;
        let mut problem = plan
            .clone()
            .or_else(|| read.and_then(|s| s.as_ref().err()).cloned());
        let mut issues = [native, engine];
        if batch.is_none() && self.before.is_none() {
            if running {
                let who = self
                    .make
                    .stage_of(None, |_| true)
                    .map_or(n.as_str(), |s| s.0);
                problem = Some(format!(
                    "{who} is running. This is possible when it has ended."
                ));
            } else if let Some(why) = self.not_now(&[p]) {
                let j = usize::from(self.unresolved_in_hec_ras(n).is_none());
                issues[j] = Some(why.clone());
                if self.runs.iter().any(|r| r.plan == *n && r.unresolved())
                    || self.unresolved_in_hec_ras(n).is_some()
                {
                    issues[1 - j] = Some(why)
                } else {
                    problem = Some(why)
                }
            }
        }
        let locked = running || batch.is_some() || pending;
        let mut ticks: [bool; 2] = std::array::from_fn(|j| match batch {
            Some(b) => b.todo[j] || b.running == Some(j),
            None => issues[j].is_none() && panel.ticks[j].unwrap_or(rows[j].result.is_empty()),
        });
        let failures = batch.map_or(&panel.failed, |b| &b.why).clone();
        let progress = batch
            .and_then(|b| b.checking.as_ref())
            .map(|c| (c.stop.clone(), c.percent.load(Relaxed)));
        if let Some(b) = batch {
            self.validation.notice = None;
            let auto = b.automatic(&panel.intent, ticks);
            panel.hint = Some(if auto { AUTO } else { MANUAL });
        } else if panel.hint == Some(AUTO) {
            panel.hint = Some(MANUAL)
        }
        let page = &self.validation;
        let valid = page.limits.is_none() || page.edit.valid();
        let compare = page.entries.len() >= 2 && page.work.is_none() && valid;
        if look::button(ui, compare, "Compare", !ticks.contains(&true)).clicked() {
            panel.intent = Arc::new(());
            self.validation.start(&ctx, None, false)
        }
        ui.separator();
        ui.heading("Run what is missing");
        let mut changed = false;
        let mut stop = None;
        let states = [rows[H].state(true), rows[E].state(false)];
        let existing = |j: usize| rows[j].result.first().filter(|_| !ticks[j]);
        let as_version = existing(E).map_or(partner, |r| &r.version);
        let with = existing(H).map_or(release, |r| &r.version);
        let difference = versions(with, as_version).filter(|_| plan.is_none());
        let engine = existing(E).map_or(&version, |r| &r.engine);
        let mut solve = format!("{ENGINE} {engine} · {}", solver.label());
        if !as_version.is_empty() {
            solve += &format!(" as {as_version}")
        }
        let names = [format!("HEC-RAS {with}").trim().into(), solve];
        let native_side = if self
            .make
            .work
            .as_ref()
            .is_some_and(|w| w.task == Task::Prepare)
        {
            E
        } else {
            H
        };
        let work = self.make.stage(n);
        let now = [
            self.make.standing(n),
            self.active(n).map(|a| a.run.standing()),
        ];
        for (j, title) in ["HEC-RAS", ENGINE].into_iter().enumerate() {
            ui.add_space(4.);
            let busy = j == E && solver_busy || native_side == j && work.is_some();
            let enabled = !locked && issues[j].is_none();
            ui.horizontal(|ui| {
                let left = ui.cursor().left();
                let tick = egui::Checkbox::new(&mut ticks[j], title);
                if ui.add_enabled(enabled, tick).changed() {
                    panel.ticks[j] = Some(ticks[j]);
                    changed = true
                }
                ui.add_space((left + 140. - ui.cursor().left()).max(0.));
                ui.add_enabled_ui(enabled, |ui| {
                    if j == H
                        && let Some(t) = &tools
                        && !t.releases.is_empty()
                    {
                        ui.add_enabled_ui(t.releases.len() > 1, |ui| {
                            self.release_list(ui, &ctx, &[p], t, Some(release.into()))
                        });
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
                    let label = if rust {
                        "Stop solver"
                    } else if j == E {
                        "Stop Pre-compute"
                    } else {
                        "Stop HEC-RAS"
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
                if let Some(s) = &now[j] {
                    let label = ui.label(Tone::Going.text(ui, &s.text()).small());
                    look::read_as(&label, &s.read())
                } else if busy {
                    ui.small(self.make.doing.text());
                } else if pending {
                    ui.small("Checking files…");
                } else if plan.is_none() {
                    let why = failures[j]
                        .as_ref()
                        .or(issues[j].as_ref())
                        .unwrap_or(&states[j]);
                    let short = before::first_reason(why);
                    ui.small(short);
                    if short != why {
                        ui.collapsing(format!("Why? · {title}"), |ui| ui.label(why));
                    }
                }
            });
        }
        for s in problem.iter().chain(&difference) {
            ui.add_space(4.);
            ui.small(s);
        }
        let checking = progress.is_some();
        if let Some((cancel, pct)) = progress {
            footer.horizontal(|ui| {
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
            panel.intent = Arc::new(())
        }
        let free = self.batch.is_none() && self.before.is_none() && self.validation.work.is_none();
        let ready = free && !locked && !changed && problem.is_none() && self.being_read().is_none();
        let run = ticks.contains(&true);
        if !checking
            && look::button(footer, ready && run, "Run and compare", !compare || run).clicked()
        {
            let mut text = Vec::new();
            let mut why: [Option<String>; 2] = Default::default();
            if prepare && ticks[E] {
                text.extend(edited);
                let with = self.with_version(p, Task::Prepare, rules);
                text.push(format!("Pre-compute with {with} first"));
            }
            for j in [E, H] {
                let label = &names[j];
                if ticks[j] {
                    text.push(format!("Run {label}"));
                    if j == H && !rows[H].result.is_empty() {
                        text.push(states[H].clone())
                    }
                } else if !rows[j].result.is_empty() {
                    text.push(format!("Use the existing {label} result · {}", states[j]));
                } else if let Some(s) = &issues[j] {
                    text.push(format!("{label} left out · {s}"));
                    why[j] = Some(s.clone());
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
                intent: panel.intent.clone(),
                solver,
                release: release.into(),
                version,
                rules,
                engine: self.engine.clone(),
                threads: self.threads,
                follow: self.follow_ras,
                request,
                prepare,
                todo: ticks,
                why,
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
            self.ask_before(&[], &[], Some(Box::new(b)), &ctx)
        }
        self.validation.missing = panel;
        match stop {
            Some(true) => self.stop_solver(n),
            Some(false) => self.stop_hec_ras(),
            None => (),
        }
    }

    pub(crate) fn stop_batch(&mut self) {
        if self
            .batch
            .take()
            .is_some_and(|b| b.plan == self.validation.number)
        {
            self.validation.missing.hint = Some(STOPPED)
        }
    }
    pub(crate) fn poll_batch(&mut self, ctx: &egui::Context) {
        self.batch = self.batch.take().and_then(|b| self.advance_batch(b, ctx))
    }
    fn advance_batch(&mut self, mut b: Box<Batch>, ctx: &egui::Context) -> Option<Box<Batch>> {
        let project = self.project.clone().filter(|p| p.path == b.project)?;
        let i = project.plans.iter().position(|p| p.number == b.plan)?;
        let p = &project.plans[i];
        let here = self.mode == Mode::Validate && self.validation.number == b.plan;
        if !here || self.validation.limits.is_some() {
            self.validation.missing.disarm()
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
                self.validation.notice = Some(CHANGED);
                return None;
            };
            b.expected = files.clone();
            if check.final_check {
                self.finish_batch(*b, ctx);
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
                self.validation.notice = Some(CHANGED);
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
            } else if let Some(key) = self.check_key(p, true)
                && key.version == b.rules
                && b.rules.is_some_and(|v| v.release() == p.written_by)
            {
                self.check(key.clone(), ctx);
                let Some(said) = self.answer(&key, b.solver) else {
                    return Some(b);
                };
                if let Ok(a) = said
                    && a.supported
                {
                    b.request = self.request(i, b.solver, b.threads, b.follow, &key, Some(a));
                    b.todo[E] = true;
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
                self.order(&[p], Task::Prepare, b.rules, b.model(), ctx);
                b.running = Some(E)
            } else if let Some(mut req) = b.request.take() {
                req.approved = Some(b.expected.model.clone());
                self.enqueue([req], &[], b.model(), ctx);
                b.running = Some(E);
            } else {
                b.why[E] = Some("The engine is not ready".into())
            }
        } else if std::mem::take(&mut b.todo[H]) {
            let old = self.make.release.replace(b.release.clone());
            self.enqueue([], &[p], b.model(), ctx);
            self.make.release = old;
            b.job = self.make.work.as_ref().map(|w| w.number().to_owned());
            b.running = Some(H);
        } else {
            if self.validation.number != b.plan {
                return None;
            }
            self.validation.missing.failed = b.why.clone();
            if !b.automatic(&self.validation.missing.intent, [false; 2]) {
                self.validation.notice = Some(MANUAL);
                return None;
            }
            b.verify(ctx, true)
        }
        Some(b)
    }
    fn finish_batch(&mut self, b: Batch, ctx: &egui::Context) {
        let page = &mut self.validation;
        if !Arc::ptr_eq(&page.missing.intent, &b.intent) || page.work.is_some() {
            return;
        }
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
        page.missing.expected = Some(b.expected);
        page.start(ctx, None, false);
    }
}

#[cfg(test)]
#[path = "missing_tests.rs"]
mod missing_tests;

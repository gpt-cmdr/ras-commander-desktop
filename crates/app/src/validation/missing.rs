//! A single question, followed by the same orders as on Plans.
use super::*;
use native::{Task, Texts};
use ras_gui_core::refusals;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

const H: usize = 0;
const E: usize = 1;
const AGAIN: usize = 2;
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
    known: bool,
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
    fn consider(&mut self, p: &PlanRow, mut r: ResultOf, model: Option<Result<(), String>>) {
        r.known = model == Some(Ok(()));
        if let Some(Err(file)) = model {
            self.changed = Some(format!("{file} has changed since"));
            return;
        }
        if !r.known && r.date > 0 && p.source_dates.iter().any(|(_, t)| *t > Some(r.date)) {
            self.changed = Some("The plan has changed since (by date)".into());
            return;
        }
        if r.known || self.result.is_empty() {
            self.result.push(r)
        }
    }
    fn state(&self) -> String {
        let mut text = match self.result.first() {
            Some(r) if !r.known => format!("There is one · {UNKNOWN}"),
            Some(r) => steps::dated("There is one", Some(r.date).filter(|t| *t != 0), true),
            None => self.changed.as_deref().unwrap_or("No result yet").into(),
        };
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
    ticks: [Option<bool>; 3],
    failed: [Option<String>; 3],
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
        self.ticks = [None; 3];
        self.failed = Default::default()
    }
}
#[derive(Clone)]
pub(super) struct Expected {
    model: Texts,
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
    todo: [bool; 3],
    why: [Option<String>; 3],
    expected: Expected,
    checking: Option<Checking>,
    waiting: bool,
    ended: Option<Record>,
    native: Option<usize>,
    job: Option<String>,
    permission: Option<checks::Said>,
    text: Vec<String>,
}
impl Batch {
    fn automatic(&self, intent: &Arc<()>, pending: [bool; 3]) -> bool {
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
                    let message = format!("Start runs allows {feature} · {why}");
                    look::says(ui, Tone::Warn, message);
                    checks::why(ui, &[], &[(String::new(), String::new(), said)]);
                }
            });
    }
    pub(crate) fn verify(&mut self, ctx: &egui::Context, final_check: bool) {
        let mut files = self.expected.clone();
        let terrain = self.todo[H] || self.native.is_some() || !files.results[H].is_empty();
        let stop = Arc::new(AtomicBool::new(false));
        let percent = Arc::new(AtomicUsize::new(0));
        let (cancel, progress) = (stop.clone(), percent.clone());
        let job = Job::start(ctx, move || {
            if terrain && !files.model.check(&cancel, &|n| progress.store(n, Relaxed)) {
                return None;
            }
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
    pub(crate) fn ended(&mut self, r: &Record) {
        if self.waiting && r.plan == self.plan && r.asked() == Some(self.solver.flag()) {
            self.ended = Some(r.clone())
        }
    }
    fn solver_end(&mut self) {
        self.waiting = false;
        if let Some(r) = self.ended.take() {
            if let (Some(req), Some(path), Some(inputs)) =
                (&self.request, &r.output, r.prepared_hash())
                && r.status == Status::Written
                && r.requested(&req.choice, self.threads)
                && r.engine_version() == Some(&self.version)
                && r.input == req.input
                && !matches!(r.same_model(self.model()), Some(Err(_)))
            {
                self.expected.prepared = inputs;
                self.expected.results[E].push(ResultOf::written(path, r.result_sha256));
                return;
            }
            self.why[E] = r.message;
        }
        self.why[E].get_or_insert("The solver did not write the requested result.".into());
    }
    fn native_end(&mut self, app: &App, side: usize) {
        let n = &self.plan;
        let id = self.job.take().or_else(|| app.make.jobs.get(n).cloned());
        let run = app.project.as_ref().unwrap().hec_ras_runs.iter().find(|r| {
            r.plan == *n && r.task == Task::Compute && id.as_ref().is_some_and(|id| r.is_of(id))
        });
        if let Some(r) = run
            && r.status() == Status::Written
            && let Some(path) = &r.output
            && r.hec_ras == self.release
            && !matches!(r.same_model(self.model()), Some(Err(_)))
        {
            self.expected.results[H].push(ResultOf::written(path, r.result_sha256));
        } else {
            let problem = app.make.problem_for(n).map(String::as_str);
            let why = problem.or_else(|| run?.why());
            let missing = "HEC-RAS did not write the requested result.";
            self.why[side] = Some(why.unwrap_or(missing).into());
            if std::mem::take(&mut self.todo[AGAIN]) {
                self.why[AGAIN] =
                    Some("Left out because the first HEC-RAS run did not finish.".into());
            }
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
    pub(super) fn missing(&mut self, ui: &mut Ui) {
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
        let mut rules = self.version_for(p);
        let mut key = self.key_of(p);
        let release_of = |name: &str| Version::ALL.into_iter().find(|v| v.release() == name);
        if let Some(k) = &mut key {
            k.version = release_of(&p.written_by).or(k.version)
        }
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
        let mut rows: [Line; 3] = Default::default();
        let mut prepared = InputsUsed::new();
        let mut stale = false;
        for r in self.runs.iter().filter(|r| {
            r.plan == *n
                && r.status == Status::Written
                && r.asked() == Some(solver.flag())
                && r.report["placeholder"] != true
                && r.report["solution"] != "placeholder"
        }) {
            let Some(path) = &r.output else { continue };
            rows[E].time = rows[E].time.or(r.wall_seconds);
            if let Some(req) = &request {
                let mut choice = req.choice.clone();
                if req.input != r.input {
                    choice.version = r.solved_as()
                }
                if !r.requested(&choice, req.threads) || r.engine_version() != Some(&version) {
                    continue;
                }
            }
            let same = r.same_model(model);
            stale |= matches!(same, Some(Err(_))) && p.input_ms <= r.input_written_ms;
            let mut file = ResultOf::written(path, r.result_sha256);
            file.date = r.started_unix * 1000;
            file.version = r.solved_as().map_or("", |v| v.release()).into();
            rows[E].consider(p, file, same);
            if rows[E].result.last().is_some_and(|r| r.known) {
                prepared = r.prepared_hash().unwrap_or_default();
                break;
            }
        }
        rows[E].result.reverse();
        rows[E].result.truncate(1);
        let edited = p.edits();
        let prepare = make::lacks_files(p)
            || checks::of_version(&p.written_by, answer.iter())
            || (stale || edited.is_some()) && !rows[E].result.first().is_some_and(|r| r.known);
        let chosen = self.make.release.clone();
        if prepare {
            let (runner, _) = self.runner(p, Task::Prepare, None);
            let recommended = runner.as_ref().ok().map(|h| h.release.name.as_str());
            let name = chosen.as_deref().or(recommended);
            rules = name.and_then(release_of).or(rules);
        } else if let Some(r) = &request {
            rules = r.choice.version
        }
        let exact = rules
            .filter(|v| chosen.is_none() && tools.as_ref().is_some_and(|t| t.has(v.release())));
        let hec = self.runner(p, Task::Compute, exact).0;
        let release = hec.as_ref().map_or("", |h| h.release.name.as_str());
        let fits = |v: &str| release.is_empty() || v.is_empty() || release == v;
        for r in project
            .hec_ras_runs
            .iter()
            .filter(|r| r.plan == *n && r.task == Task::Compute && r.status() == Status::Written)
        {
            rows[H].time = rows[H].time.or(r.seconds);
            if let Some(path) = &r.output
                && fits(&r.hec_ras)
            {
                let mut file = ResultOf::written(path, r.result_sha256);
                file.date = r.started_ms;
                file.version = r.hec_ras.clone();
                rows[H].consider(p, file, r.same_model(model));
            }
        }
        if let (Some(file), Some((path, date))) = (found, &p.project_result) {
            let mut r = ResultOf::written(path, None);
            r.date = date.unwrap_or_default();
            if file.program == Known("HEC-RAS") {
                if let Known(v) = &file.version {
                    r.version = v.clone()
                }
                if fits(&r.version) {
                    rows[H].consider(p, r, None)
                }
            } else if file.program == Known(ENGINE) && file.solver == Known(solver.label()) {
                if let Known(s) = file.rules {
                    r.version = s.into()
                }
                rows[E].consider(p, r, None)
            }
        }
        let references = &mut rows[H].result;
        if references.iter().any(|r| r.known) {
            references.retain(|r| r.known);
            references.sort_by_key(|r| r.date);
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
            || tools.is_none()
            || self.engine.is_some()
                && (self.about.as_ref().and_then(Job::ready).is_none()
                    || engine.is_none() && !prepare && answer.is_none());
        panel.pending = pending;
        let active = self.active(n);
        let waiting = active.is_some() || self.waiting(n);
        let same = request.as_ref().is_some_and(|r| {
            let queued = |q: &Request| {
                q.plan == *n && q.input == r.input && q.choice == r.choice && q.threads == r.threads
            };
            let matches = active.is_some_and(|a| a.run.requested(&r.choice, r.threads, &version));
            matches || self.queue.iter().any(queued)
        });
        let computing = self.make.computing_with(p);
        let batch = self.batch.as_ref().filter(|b| b.plan == *n);
        let mut problem = read.and_then(|s| s.as_ref().err()).cloned();
        if batch.is_none() && self.before.is_none() {
            problem = problem.or_else(|| match computing {
                Some(v) if !fits(v) => Some(format!("HEC-RAS {v} is running.")),
                _ if waiting && !same && !pending => {
                    Some("Another solver or other settings are in use.".into())
                }
                None if !waiting => self.not_now(&[p]),
                _ => None,
            });
        }
        let native_side = if computing.is_some() { H } else { E };
        let doing = batch.and_then(|b| b.native).unwrap_or(native_side);
        let work = self
            .make
            .stage(n)
            .filter(|_| computing.is_some() || self.native_step(p, Task::Prepare).is_some());

        let single = |w: &native::Work| w.left.len() == 1 && w.left.contains(n);
        let only = self.make.work.as_ref().is_some_and(single);
        let watch = [computing.is_some(), waiting, false];
        let issues = [native.clone(), engine, native];
        let mut ticks: [bool; 3] = std::array::from_fn(|j| {
            if let Some(b) = batch {
                b.todo[j] || b.native == Some(j) || j == E && b.waiting
            } else if watch[j] {
                j != E || same
            } else {
                issues[j].is_none()
                    && panel.ticks[j].unwrap_or(j != AGAIN && rows[j].result.is_empty())
            }
        });
        let repeat = ticks[H] || rows[H].result.first().is_some_and(|r| r.known);
        ticks[AGAIN] &= repeat || batch.is_some();
        let mut now = [None, active.map(|a| a.run.standing()), None];
        let failures = batch.map_or(&panel.failed, |b| &b.why).clone();
        let checking = batch.and_then(|b| b.checking.as_ref());
        let progress = checking.map(|c| (c.stop.clone(), c.percent.load(Relaxed)));
        let locked = batch.is_some();
        if let Some(b) = batch {
            self.validation.notice = None;
            let auto = b.automatic(&panel.intent, ticks);
            panel.hint = Some(if auto { AUTO } else { MANUAL });
        } else if panel.hint.is_some() {
            panel.hint = Some(MANUAL);
        }
        ui.spacing_mut().interact_size.y = 24.;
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
        let mut states = rows.each_ref().map(Line::state);
        states[AGAIN] = "Shows how far HEC-RAS’s own runs are apart.".into();
        let mut running = [false, waiting, false];
        if work.is_some() {
            running[doing] = true;
            now[doing] = self.make.standing(n);
        }
        let existing = |j: usize| {
            let first = rows[j].result.first()?;
            (!ticks[j]).then_some(first.version.as_str())
        };
        let as_version = existing(E).unwrap_or_else(|| rules.map_or("", |v| v.release()));
        let with = existing(H).unwrap_or(release);
        let difference = versions(with, as_version);
        let name = format!("HEC-RAS {with}");
        let engine = format!("{ENGINE} {version}");
        let mut solve = format!("{} · {}", engine.trim(), solver.label());
        if !as_version.is_empty() {
            solve += &format!(" as {as_version}")
        }
        let names = [name.trim().into(), solve, format!("{name} once more")];
        egui::ScrollArea::vertical()
            .id_salt("missing")
            .max_height((ui.available_height() - 28.).clamp(40., 155.))
            .min_scrolled_height(32.)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.spacing_mut().interact_size.y = 20.;
                ui.spacing_mut().item_spacing.y = 1.;
                let titles = ["HEC-RAS", ENGINE, "HEC-RAS once more"];
                for (j, title) in titles.into_iter().enumerate() {
                    if j > 0 {
                        ui.add_space(4.)
                    }
                    let can = issues[j].is_none() && (j != AGAIN || repeat);
                    ui.horizontal(|ui| {
                        let left = ui.cursor().left();
                        let enabled = can && !pending && !locked && !watch[j];
                        let tick = egui::Checkbox::new(&mut ticks[j], title);
                        if ui.add_enabled(enabled, tick).changed() {
                            panel.ticks[j] = Some(ticks[j]);
                            changed = true
                        }
                        ui.add_space((left + 140. - ui.cursor().left()).max(0.));
                        if j == H
                            && plan.is_none()
                            && let Some(t) = &tools
                            && !t.releases.is_empty()
                        {
                            self.release_list(ui, &ctx, &[p], t, Some(release.into()));
                        }
                        if j == E && plan.is_none() && self.engine.is_some() {
                            egui::ComboBox::from_id_salt("solver")
                                .width(94.)
                                .selected_text(solver.label())
                                .show_ui(ui, |ui| {
                                    for s in checks::OFFERED {
                                        let name = checks::solver_text(s.label().into(), s);
                                        look::choose(ui, &mut solver, s, name)
                                            .on_hover_text(s.about());
                                    }
                                })
                                .response
                                .accessible_name("Solver")
                                .on_hover_text(solver.about());
                        }
                        if running[j] {
                            let rust = j == E && waiting;
                            let label = match (rust, only, j) {
                                (true, _, _) => "Stop solver",
                                (_, false, _) => "Stop all HEC-RAS runs",
                                (_, _, E) => "Stop Pre-compute",
                                _ => "Stop HEC-RAS",
                            };
                            let button = ui.button("Stop").accessible_name(label);
                            if button.on_hover_text(label).clicked() {
                                stop = Some(rust)
                            }
                        }
                    });
                    ui.indent(j, |ui| {
                        if let Some(s) = &now[j] {
                            let label = ui.label(Tone::Going.text(ui, &s.text()).small());
                            look::read_as(&label, &s.read())
                        } else if running[j] {
                            let going = j == doing && work == Some(true);
                            ui.small(if going {
                                self.make.doing.text()
                            } else {
                                "Waiting".into()
                            });
                        } else if pending {
                            ui.small("Checking files…");
                        } else if let Some(s) = failures[j]
                            .as_ref()
                            .or(issues[j].as_ref().filter(|_| rows[j].result.is_empty()))
                        {
                            ui.small(before::first_reason(s));
                            if s.lines().count() > 1 {
                                ui.collapsing(format!("Why? · {title}"), |ui| {
                                    ui.label(s);
                                });
                            }
                        } else {
                            ui.small(&states[j]);
                        }
                    });
                }
                for s in problem.iter().chain(&difference) {
                    ui.add_space(4.);
                    ui.small(s);
                }
            });
        if let Some((cancel, pct)) = progress {
            ui.horizontal(|ui| {
                ui.label(format!("Checking terrain, {pct} %"));
                if ui.button("Stop").clicked() {
                    cancel.store(true, Relaxed)
                }
            });
            self.validation.missing = panel;
            return;
        }
        if old_solver != solver || chosen != self.make.release {
            panel.solver = Some(solver);
            panel.ticks = [None; 3];
            panel.failed = Default::default();
            changed = true
        }
        if changed {
            panel.intent = Arc::new(())
        }
        match stop {
            Some(true) => self.stop_solver(p),
            Some(false) if only => self.make.work.as_ref().unwrap().cancel(),
            Some(false) => self.stop_hec_ras(),
            None => (),
        }
        let free = self.batch.is_none() && self.before.is_none() && self.validation.work.is_none();
        let ready =
            free && !pending && !changed && problem.is_none() && self.being_read().is_none();
        let can = ready && ticks.contains(&true);
        let leads = !compare || ticks.contains(&true);
        if look::button(ui, can, "Run and compare", leads).clicked() {
            let mut text = Vec::new();
            let mut why: [Option<String>; 3] = Default::default();
            let mut results: [Vec<ResultOf>; 2] = Default::default();
            let mut todo = ticks;
            if prepare && ticks[E] && !waiting {
                text.extend(edited);
                let with = self.with_version(p, Task::Prepare, rules);
                text.push(format!("Pre-compute with {with} first"));
            }
            for j in [E, H, AGAIN] {
                let label = &names[j];
                if ticks[j] {
                    todo[j] = !watch[j];
                    let action = if watch[j] { "Wait for" } else { "Run" };
                    text.push(format!("{action} {label}"));
                } else if j != AGAIN {
                    if !rows[j].result.is_empty() {
                        text.push(format!("Use the existing {label} result · {}", states[j]));
                        results[j] = std::mem::take(&mut rows[j].result);
                    } else if let Some(s) = &issues[j] {
                        text.push(format!("{label} left out · {s}"));
                        why[j] = Some(s.clone());
                    }
                }
            }
            text.extend(difference);
            if ticks[E] {
                prepared.clear();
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
                todo,
                why,
                expected: Expected {
                    model: model.clone(),
                    prepared,
                    results,
                },
                checking: None,
                waiting,
                ended: None,
                native: watch[H].then_some(H),
                job: self.make.jobs.get(n).cloned(),
                permission: answer.filter(|_| todo[E] && !prepare),
                text,
            };
            panel.failed = Default::default();
            self.ask_before(&[], &[], Some(Box::new(b)), &ctx)
        }
        self.validation.missing = panel
    }

    pub(crate) fn poll_batch(&mut self, ctx: &egui::Context) {
        self.batch = self.batch.take().and_then(|b| self.advance_batch(b, ctx))
    }
    fn advance_batch(&mut self, mut b: Box<Batch>, ctx: &egui::Context) -> Option<Box<Batch>> {
        let project = self.project.clone().filter(|p| p.path == b.project)?;
        let i = project.plans.iter().position(|p| p.number == b.plan)?;
        let p = &project.plans[i];
        if self.mode != Mode::Validate
            || self.validation.number != b.plan
            || self.validation.limits.is_some()
        {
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
        if self.active(&b.plan).is_none() && !self.waiting(&b.plan) && self.make.over(&b.plan) {
            if b.waiting {
                b.solver_end()
            }
            if let Some(side) = b.native {
                if self.make.changed.contains(&b.plan) {
                    self.validation.notice = Some(CHANGED);
                    return None;
                }
                if side != E {
                    b.native_end(self, side)
                } else if let Some(s) = self.make.problem_for(&b.plan) {
                    b.why[E] = Some(s.clone())
                } else if let Some(mut key) = self.key_of(p)
                    && b.rules.is_some_and(|v| v.release() == p.written_by)
                {
                    key.version = b.rules;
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
                b.native = None;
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
                    b.native = Some(E)
                } else if let Some(mut req) = b.request.clone() {
                    req.approved = Some(b.model().clone());
                    self.enqueue([req], &[], b.model(), ctx);
                    b.waiting = true;
                } else {
                    b.why[E] = Some("The engine is not ready".into())
                }
            } else if let Some(j) = [H, AGAIN].into_iter().find(|&j| b.todo[j]) {
                b.todo[j] = false;
                let old = self.make.release.replace(b.release.clone());
                self.enqueue([], &[p], b.model(), ctx);
                self.make.release = old;
                b.job = self.make.jobs.get(&b.plan).cloned();
                b.native = Some(j);
            } else {
                if self.validation.number != b.plan {
                    return None;
                }
                self.validation.missing.failed = b.why.clone();
                if !b.automatic(&self.validation.missing.intent, [false; 3]) {
                    self.validation.notice = Some(MANUAL);
                    return None;
                }
                b.verify(ctx, true)
            }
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

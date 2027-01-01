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
const UNKNOWN: &str = "Which inputs were used isn’t known.";
type Hash = [u8; 32];
type InputsUsed = std::collections::BTreeMap<PathBuf, Hash>;

#[derive(Clone)]
struct ResultOf {
    path: PathBuf,
    hash: Option<Hash>,
    date: u64,
    known: bool,
    version: String,
}
#[derive(Default)]
struct Line {
    result: Option<ResultOf>,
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
        if self
            .result
            .as_ref()
            .is_none_or(|old| r.known && (!old.known || r.date < old.date))
        {
            self.result = Some(r)
        }
    }
    fn state(&self) -> String {
        let mut text = match &self.result {
            Some(r) if !r.known => format!("There is one · {UNKNOWN}"),
            Some(r) => steps::dated("There is one", Some(r.date).filter(|t| *t != 0), true),
            None => self
                .changed
                .clone()
                .unwrap_or_else(|| "No result yet".into()),
        };
        if let Some(t) = self.time {
            text += &if t >= 60. {
                format!(" · last time {:.0} min", t / 60.)
            } else {
                format!(" · last time {:.0} s", t.max(1.))
            };
        }
        text
    }
}

type Scan = Result<(Texts, Option<v::Run>), String>;
#[derive(Default)]
pub(super) struct Panel {
    scan: Option<Job<Scan>>,
    pending: bool,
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
    results: [Option<ResultOf>; 3],
}
impl Expected {
    pub(super) fn check(&self, c: &v::Comparison) -> Result<(), v::Refused> {
        let same = c.files.iter().zip(&self.results).all(|(f, r)| {
            r.as_ref()
                .is_some_and(|r| r.path == f.path && r.hash == Some(f.sha256))
        });
        if !same || self.model.changed() {
            return Err(v::Refused {
                reason: CHANGED.into(),
                detail: None,
            });
        }
        Ok(())
    }
}

struct Checking {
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
    started: bool,
    checking: Option<Checking>,
    waiting: bool,
    ended: Option<Record>,
    native: Option<usize>,
    job: Option<String>,
    permission: Option<checks::Said>,
    text: Vec<String>,
}
impl Batch {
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
                    look::says(
                        ui,
                        Tone::Warn,
                        format!(
                            "Allow {} · {}",
                            refusals::in_words(&need.keys),
                            checks::consequence(a)
                        ),
                    );
                    checks::why(ui, &[], &[(String::new(), String::new(), said)]);
                }
            });
    }
    fn verify(&mut self, ctx: &egui::Context) {
        let mut files = self.expected.clone();
        let terrain = self.todo[H] || self.native.is_some() || files.results[H].is_some();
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
            for r in files
                .results
                .iter_mut()
                .flatten()
                .filter(|r| r.hash.is_none())
            {
                r.hash = Some(Texts::hash(&r.path, &cancel, &|_| {})?);
            }
            Some(files)
        });
        self.checking = Some(Checking { job, stop, percent })
    }
    pub(crate) fn ended(&mut self, r: &Record) {
        if self.waiting && r.plan == self.plan {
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
                self.expected.results[E] = Some(ResultOf {
                    path: path.clone(),
                    hash: r.result_sha256,
                    date: 0,
                    known: true,
                    version: self.version.clone(),
                });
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
            self.expected.results[side] = Some(ResultOf {
                path: path.clone(),
                hash: r.result_sha256,
                date: r.started_ms,
                known: true,
                version: r.hec_ras.clone(),
            });
        } else {
            self.why[side] = Some(
                app.make
                    .problem_for(n)
                    .cloned()
                    .or_else(|| run.and_then(|r| r.why().map(String::from)))
                    .unwrap_or_else(|| "HEC-RAS did not write the requested result.".into()),
            );
            if self.todo[AGAIN] {
                self.todo[AGAIN] = false;
                self.why[AGAIN] =
                    Some("Left out because the first HEC-RAS run did not finish.".into());
            }
        }
    }
}

fn reason(s: &checks::Said) -> String {
    match s {
        Err(e) => e.clone(),
        Ok(a) if checks::needs(a).is_some() => checks::consequence(a),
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
        let mut solver = panel.solver.unwrap_or(Solver::Faer);
        let scan = panel.scan.get_or_insert_with(|| {
            let (project, plan, result) = (
                project.path.clone(),
                p.path.clone(),
                p.project_result.clone(),
            );
            Job::start(&ctx, move || {
                Ok((
                    Texts::comparison(&project, &plan)?,
                    result.and_then(|(path, _)| v::writer(&path).ok()),
                ))
            })
        });
        scan.poll_doing("Checking files");
        let read = scan.ready();
        let empty = Texts::default();
        let (model, found) = match read {
            Some(Ok((m, f))) => (m, f.as_ref()),
            _ => (&empty, None),
        };
        let version = self
            .description()
            .map(|d| d.version.clone())
            .unwrap_or_default();
        let mut rules = self.version_for(p);
        let key = self.key_of(p);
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
            rows[E].consider(
                p,
                ResultOf {
                    path: path.clone(),
                    date: r.started_unix * 1000,
                    hash: r.result_sha256,
                    known: false,
                    version: r.solved_as().map_or("", |v| v.release()).into(),
                },
                same,
            );
            if rows[E].result.as_ref().is_some_and(|f| f.path == *path) {
                prepared = r.prepared_hash().unwrap_or_default()
            }
        }
        let edited = p.edits();
        let prepare = make::lacks_files(p)
            || checks::of_version(&p.written_by, answer.iter())
            || (stale || edited.is_some()) && !rows[E].result.as_ref().is_some_and(|r| r.known);
        let chosen = self.make.release.clone();
        if prepare
            && let Some(v) = Version::ALL
                .into_iter()
                .find(|v| Some(v.release()) == chosen.as_deref())
        {
            rules = Some(v)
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
                rows[H].consider(
                    p,
                    ResultOf {
                        path: path.clone(),
                        date: r.started_ms,
                        hash: r.result_sha256,
                        known: false,
                        version: r.hec_ras.clone(),
                    },
                    r.same_model(model),
                );
            }
        }
        if let (Some(file), Some((path, date))) = (found, &p.project_result) {
            let mut add = |j: usize, v: &Fact<String>| {
                let version = if let Known(s) = v {
                    s.clone()
                } else {
                    String::new()
                };
                if j == E || fits(&version) {
                    rows[j].consider(
                        p,
                        ResultOf {
                            path: path.clone(),
                            date: date.unwrap_or_default(),
                            hash: None,
                            known: false,
                            version,
                        },
                        None,
                    );
                }
            };
            if file.program == Known("HEC-RAS") {
                add(H, &file.version)
            } else if file.program == Known(ENGINE) && file.solver == Known(solver.label()) {
                add(
                    E,
                    &if let Known(s) = file.rules {
                        Known(s.to_string())
                    } else {
                        Fact::Missing
                    },
                )
            }
        }
        let plan = p
            .error
            .clone()
            .or_else(|| (!self.can_tick(p)).then(|| "Unsteady plans only".into()))
            .or_else(|| {
                (!p.missing_files().is_empty())
                    .then(|| format!("Missing: {}", p.missing_files().join(", ")))
            });
        let native = plan.clone().or_else(|| hec.as_ref().err().cloned());
        let mut engine = plan
            .clone()
            .or_else(|| self.unfit(solver, [p]))
            .or_else(|| self.gone()[1].clone());
        if engine.is_none() {
            engine = if self.engine.is_none() {
                Some("The Fast Unsteady Engine was not found.".into())
            } else if let Some(Err(e)) = self.about.as_ref().and_then(Job::ready) {
                Some(e.clone())
            } else if let Some(why) = rules.and_then(|v| self.not_as(v, [p])) {
                Some(why.into())
            } else if prepare {
                self.step_warning(p, Task::Prepare).or_else(|| {
                    self.runner(p, Task::Prepare, rules)
                        .0
                        .err()
                        .filter(|_| !self.rust_first(p, Task::Prepare, rules))
                })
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
            active.is_some_and(|a| a.run.requested(&r.choice, r.threads, &version))
                || self.queue.iter().any(|q| {
                    q.plan == *n
                        && q.input == r.input
                        && q.choice == r.choice
                        && q.threads == r.threads
                })
        });
        let computing = self.make.computing_with(n);
        let batch = self.batch.as_ref().filter(|b| b.plan == *n);
        let mut problem = read.and_then(|s| s.as_ref().err()).cloned().or_else(|| {
            self.not_now(&[p]).filter(|_| {
                self.before.is_none() && batch.is_none() && !waiting && computing.is_none()
            })
        });
        if batch.is_none() {
            if let Some(v) = computing
                && !fits(v)
            {
                problem = Some(format!("HEC-RAS {v} is running. Wait for that run to end."))
            }
            if waiting && !same && !pending {
                problem = Some(
                    "Another solver or other settings are in use. Wait for that run to end.".into(),
                )
            }
        }
        let doing = batch
            .and_then(|b| b.native)
            .unwrap_or(if computing.is_some() { H } else { E });
        let work = self.make.stage(n);
        let only = self
            .make
            .work
            .as_ref()
            .is_some_and(|w| w.left.len() == 1 && w.left.contains(n));
        let watch = [computing.is_some(), waiting, false];
        let issues = [native.clone(), engine, native];
        let mut ticks = [false; 3];
        for j in 0..3 {
            ticks[j] = if let Some(b) = batch {
                b.todo[j] || b.native == Some(j) || j == E && b.waiting
            } else if watch[j] {
                j != E || same
            } else {
                issues[j].is_none()
                    && panel.ticks[j].unwrap_or(j != AGAIN && rows[j].result.is_none())
            };
        }
        let repeat = ticks[H] || rows[H].result.as_ref().is_some_and(|r| r.known);
        ticks[AGAIN] &= repeat || batch.is_some();
        let engine_status = active.map(|a| a.run.standing().text());
        let failures = batch.map_or(&panel.failed, |b| &b.why).clone();
        let progress = batch
            .and_then(|b| b.checking.as_ref())
            .map(|c| (c.stop.clone(), c.percent.load(Relaxed)));
        let locked = batch.is_some();
        let page = &self.validation;
        let compare = page.entries.len() >= 2
            && page.work.is_none()
            && (page.limits.is_none() || page.edit.valid());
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
        let mut running = [None, None, None];
        if let Some(now) = work {
            running[doing] = Some(if now {
                self.make
                    .standing(n)
                    .map_or_else(|| self.make.doing.text(), |s| s.text())
            } else {
                "Waiting".into()
            });
        }
        if waiting {
            running[E] = Some(engine_status.unwrap_or_else(|| "Waiting".into()));
        }
        let mut names = [
            format!("HEC-RAS {release}").trim().to_owned(),
            format!("{ENGINE} {version}").trim().to_owned(),
            String::new(),
        ];
        let mut as_version = rules.map_or("", |v| v.release());
        if !ticks[E]
            && let Some(r) = &rows[E].result
        {
            as_version = &r.version
        }
        let mut with = release;
        if !ticks[H]
            && let Some(r) = &rows[H].result
        {
            with = &r.version;
            names[H] = format!("HEC-RAS {with}").trim().into()
        }
        let difference = versions(with, as_version);
        names[E] += &format!(" · {}", solver.label());
        if !as_version.is_empty() {
            names[E] += &format!(" as {as_version}")
        }
        names[AGAIN] = format!("{} once more", names[H]);
        egui::ScrollArea::vertical()
            .id_salt("missing")
            .max_height((ui.available_height() - 30.).max(40.))
            .min_scrolled_height(32.)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 2.;
                for (j, title) in ["HEC-RAS", ENGINE, "HEC-RAS once more"]
                    .into_iter()
                    .enumerate()
                {
                    if j > 0 {
                        ui.add_space(4.)
                    }
                    ui.push_id(j, |ui| {
                        ui.horizontal(|ui| {
                            let left = ui.cursor().left();
                            let enabled = !pending
                                && !locked
                                && !watch[j]
                                && issues[j].is_none()
                                && (j != AGAIN || repeat);
                            if ui
                                .add_enabled(enabled, egui::Checkbox::new(&mut ticks[j], title))
                                .changed()
                            {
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
                                            look::choose(
                                                ui,
                                                &mut solver,
                                                s,
                                                checks::solver_text(s.label().into(), s),
                                            )
                                            .on_hover_text(s.about());
                                        }
                                    })
                                    .response
                                    .accessible_name("Solver")
                                    .on_hover_text(solver.about());
                            }
                            if running[j].is_some() {
                                let rust = j == E && waiting;
                                let label = if rust {
                                    "Stop solver"
                                } else if only {
                                    "Stop HEC-RAS"
                                } else {
                                    "Stop all HEC-RAS runs"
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
                            if let Some(status) = &running[j] {
                                let response = ui.small(status);
                                if let Some(now) = if j == E && waiting {
                                    self.active(n).map(|a| a.run.standing())
                                } else {
                                    self.make.standing(n)
                                } {
                                    look::read_as(&response, &now.read())
                                }
                            } else if pending {
                                ui.small("Checking files…");
                            } else if let Some(s) = failures[j]
                                .as_ref()
                                .or(issues[j].as_ref().filter(|_| rows[j].result.is_none()))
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
                    });
                }
                if let Some(s) = &problem {
                    ui.label(s);
                }
                if let Some(s) = &difference {
                    ui.small(s);
                }
                if let Some((cancel, pct)) = progress {
                    ui.horizontal(|ui| {
                        ui.label(format!("Checking terrain, {pct} %"));
                        if ui.button("Stop").clicked() {
                            cancel.store(true, Relaxed)
                        }
                    });
                }
            });

        if panel.solver.unwrap_or(Solver::Faer) != solver || chosen != self.make.release {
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
        let can = !pending
            && !changed
            && problem.is_none()
            && ticks.contains(&true)
            && self.batch.is_none()
            && self.before.is_none()
            && self.validation.work.is_none()
            && self.being_read().is_none();
        if look::button(
            ui,
            can,
            "Run and compare",
            !compare || ticks.contains(&true),
        )
        .clicked()
        {
            let mut text = Vec::new();
            let mut why: [Option<String>; 3] = Default::default();
            let mut results: [Option<ResultOf>; 3] = Default::default();
            let mut todo = ticks;
            if prepare && ticks[E] && !waiting {
                if let Some(s) = edited {
                    text.push(s)
                }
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
                    if let Some(r) = rows[j].result.take() {
                        text.push(format!("Use the existing {label} result · {}", states[j]));
                        results[j] = Some(r);
                    } else if let Some(s) = &issues[j] {
                        text.push(format!("{label} left out · {s}"));
                        why[j] = Some(s.clone());
                    }
                }
            }
            if let Some(s) = difference {
                text.push(s)
            }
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
                started: false,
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
        let Some(mut b) = self.batch.take() else {
            return;
        };
        let Some(project) = self.project.clone().filter(|p| p.path == b.project) else {
            return;
        };
        let Some(i) = project.plans.iter().position(|p| p.number == b.plan) else {
            return;
        };
        let p = &project.plans[i];
        if self.mode != Mode::Validate
            || self.validation.number != b.plan
            || self.validation.limits.is_some()
        {
            self.validation.missing.disarm()
        }
        ctx.request_repaint_after(Duration::from_millis(100));
        if self.being_read().is_some() || self.before.is_some() {
            self.batch = Some(b);
            return;
        }
        if let Some(check) = &mut b.checking {
            check.job.poll_or(|| None);
            let Some(done) = check.job.ready() else {
                self.batch = Some(b);
                return;
            };
            if check.stop.load(Relaxed) {
                return;
            }
            let Some(files) = done else {
                self.validation.notice = Some(CHANGED);
                return;
            };
            b.expected = files.clone();
            b.checking = None;
            if b.started {
                self.finish_batch(*b, ctx);
                return;
            }
            b.started = true;
        }
        if !b.started {
            b.verify(ctx)
        } else if self.active(&b.plan).is_none()
            && !self.waiting(&b.plan)
            && self.make.over(&b.plan)
        {
            if b.waiting {
                b.solver_end()
            }
            if let Some(side) = b.native {
                if self.make.changed.contains(&b.plan) {
                    self.validation.notice = Some(CHANGED);
                    return;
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
                        self.batch = Some(b);
                        return;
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
                return;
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
                    return;
                }
                self.validation.missing.failed = b.why.clone();
                if b.why.iter().any(Option::is_some)
                    || !Arc::ptr_eq(&self.validation.missing.intent, &b.intent)
                    || b.expected.results[..2].iter().any(Option::is_none)
                {
                    self.validation.notice =
                        Some("Choose the results and press Compare when ready.");
                    return;
                }
                b.verify(ctx)
            }
        }
        self.batch = Some(b);
    }
    fn finish_batch(&mut self, b: Batch, ctx: &egui::Context) {
        let page = &mut self.validation;
        if !Arc::ptr_eq(&page.missing.intent, &b.intent)
            || page.number != b.plan
            || page.work.is_some()
            || self.mode != Mode::Validate
        {
            return;
        }
        let index = |side: usize| {
            page.entries.iter().position(|e| {
                b.expected.results[side]
                    .as_ref()
                    .is_some_and(|r| r.path == e.path)
            })
        };
        let (Some(first), Some(second)) = (index(H), index(E)) else {
            page.notice = Some(CHANGED);
            return;
        };
        let repeat = index(AGAIN);
        if repeat.is_none() && b.expected.results[AGAIN].is_some() {
            page.notice = Some(CHANGED);
            return;
        }
        page.pair = [first, second];
        for (i, e) in page.entries.iter_mut().enumerate() {
            e.repeat = Some(i) == repeat;
        }
        page.missing.expected = Some(b.expected);
        page.start(ctx, None, false);
    }
}

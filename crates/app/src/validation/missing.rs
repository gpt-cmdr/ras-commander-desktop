//! What the comparison still needs. The question owns the proposed work until the click.
//! Only this window remembers that a comparison should follow it.
use super::*;
use native::{Task, Texts};
use ras_gui_core::refusals;

const H: usize = 0;
const E: usize = 1;
const AGAIN: usize = 2;
const CHANGED: &str = "The files changed. Check the results before comparing.";
const FOUND: &str = "There is one, but which files it was made from isn’t recorded.";
const ENGINE: &str = "Fast Unsteady Engine";

type Hash = [u8; 32];

#[derive(Clone)]
struct ResultOf {
    path: PathBuf,
    hash: Option<Hash>,
    certain: bool,
    date: u64,
}

#[derive(Default)]
struct Line {
    result: Option<ResultOf>,
    changed: bool,
    time: Option<f64>,
    why: Option<String>,
    running: Option<String>,
}

impl Line {
    fn state(&self) -> String {
        if let Some(s) = &self.running {
            return s.clone();
        }
        let mut text = if let Some(r) = &self.result {
            if r.certain {
                format!(
                    "There is one from {}",
                    date_text(r.date, false)
                        .split(' ')
                        .next()
                        .unwrap_or_default()
                )
            } else {
                FOUND.into()
            }
        } else if let Some(why) = &self.why {
            before::first_reason(why).into()
        } else if self.changed {
            "The plan has changed since".into()
        } else {
            "No result yet".into()
        };
        if self.result.is_some()
            && let Some(why) = &self.why
        {
            text += &format!(" · {}", before::first_reason(why));
        }
        if let Some(s) = self.time {
            text += &if s >= 60. {
                format!(" · last time {:.0} min", s / 60.)
            } else {
                format!(" · last time {:.0} s", s.max(1.))
            };
        }
        text
    }

    fn consider(&mut self, r: ResultOf, old: bool) {
        self.changed |= old;
        if !old
            && self
                .result
                .as_ref()
                .is_none_or(|other| r.certain && !other.certain)
        {
            self.result = Some(r)
        }
    }
}

struct Scan {
    model: Texts,
    prepared: Option<Hash>,
    found: Option<v::ResultFile>,
}

#[derive(Default)]
pub(super) struct Panel {
    scan: Option<Job<Result<Scan, String>>>,
    look: Option<Look<checks::Said>>,
    checked_for: Option<(Engine, checks::Key)>,
    solver: Option<Solver>,
    ticks: [Option<bool>; 3],
    failed: [Option<String>; 3],
    intent: Arc<()>,
    pub(super) expected: Option<Expected>,
}

impl Panel {
    #[cfg(test)]
    pub(super) fn checked(&self) -> bool {
        self.scan.as_ref().and_then(Job::ready).is_some()
            && self.look.as_ref().is_some_and(|l| l.job.ready().is_some())
    }

    pub(super) fn disarm(&mut self) {
        self.intent = Arc::new(());
    }
    pub(super) fn refresh(&mut self) {
        self.scan = None;
        self.look = None;
        self.ticks = [None; 3];
    }
    fn poll(&mut self, app: &App, p: &PlanRow, ctx: &egui::Context) {
        let scan = self.scan.get_or_insert_with(|| {
            let project = app.project.as_ref().unwrap().path.clone();
            let plan = p.path.clone();
            let result = p.project_result.clone();
            let input = p.input.clone();
            Job::start(ctx, move || {
                let model = Texts::comparison(&project, &plan)?;
                let prepared = match input {
                    Input::Ready {
                        path, companions, ..
                    } => Texts::prepared(&path, &companions),
                    _ => None,
                };
                let found = match result {
                    Some((path, _)) => {
                        v::inspect(&path, &AtomicBool::new(false)).map_err(|e| e.reason)?
                    }
                    None => None,
                };
                Ok(Scan {
                    model,
                    prepared,
                    found,
                })
            })
        });
        scan.poll_doing("Checking the inputs");
        let current = app.engine.clone().zip(app.key_of(p));
        if self.checked_for != current {
            self.look = None;
            self.checked_for = current;
        }
        if self.look.is_none()
            && let Some((_, key)) = &self.checked_for
        {
            let s = self.solver.unwrap_or(Solver::Faer);
            if app.unfit(s, [p]).is_none() {
                self.look = app.look(key, false, ctx, move |ask| ask(s));
            }
        }
        if let Some(l) = &mut self.look {
            l.job.poll_doing("Checking the solver");
        }
    }
}

#[derive(Clone)]
pub(crate) struct Expected {
    model: Texts,
    prepared: Option<(PathBuf, ras_gui_core::project::Companions, Hash)>,
    results: [Option<ResultOf>; 3],
}
impl Expected {
    fn unchanged(&self) -> bool {
        !self.model.changed()
            && self
                .prepared
                .as_ref()
                .is_none_or(|(path, files, hash)| Texts::prepared(path, files) == Some(*hash))
    }
    pub(super) fn check(&self, c: &v::Comparison) -> Result<(), v::Refused> {
        let same = |(i, f): (usize, &v::ResultFile)| {
            self.results[i]
                .as_ref()
                .is_some_and(|r| r.path == f.path && r.hash == Some(f.sha256) && hec(f) == (i != E))
        };
        if !self.unchanged() || !c.files.iter().enumerate().all(same) {
            return Err(v::Refused {
                reason: CHANGED.into(),
                detail: None,
            });
        }
        Ok(())
    }
}

enum Waiting {
    None,
    Engine,
    Native(usize),
    Prepare,
    Look(Look<checks::Said>),
    Check(Job<bool>),
}

pub(crate) struct Batch {
    pub(crate) plan: String,
    project: PathBuf,
    intent: Arc<()>,
    solver: Solver,
    release: Option<native::HecRas>,
    version: String,
    rules: Option<Version>,
    engine: Option<Engine>,
    threads: usize,
    follow: bool,
    request: Option<Request>,
    prepare: Option<Version>,
    remaining: [bool; 3],
    why: [Option<String>; 3],
    expected: Expected,
    waiting: Waiting,
    job: Option<String>,
    permission: Option<String>,
    text: Vec<String>,
}

impl Batch {
    pub(crate) fn ended(&mut self, r: &Record) {
        if !matches!(self.waiting, Waiting::Engine) || r.plan != self.plan {
            return;
        }
        self.waiting = Waiting::None;
        let matches = self.request.as_ref().is_some_and(|req| {
            r.requested(&req.choice, self.threads)
                && r.engine_version() == Some(&self.version)
                && r.prepared_hash().is_some()
                && self
                    .expected
                    .prepared
                    .as_ref()
                    .is_none_or(|(_, _, h)| Some(*h) == r.prepared_hash())
                && r.input == req.input
                && r.same_model(&self.expected.model) != Some(false)
        });
        if r.status == Status::Written
            && matches
            && let Some(path) = &r.output
        {
            if let (Some(req), Some(hash)) = (&self.request, r.prepared_hash()) {
                self.expected.prepared = Some((req.input.clone(), req.companions.clone(), hash));
            }
            self.expected.results[E] = Some(ResultOf {
                path: path.clone(),
                hash: r.result_sha256,
                certain: true,
                date: r.started_unix.saturating_mul(1000),
            });
        } else {
            self.why[E] = Some(r.message.clone().unwrap_or_else(|| {
                if r.status == Status::Cancelled {
                    "Stopped".into()
                } else {
                    "The solver did not write the requested result.".into()
                }
            }))
        }
    }

    fn native_end(&mut self, app: &App, side: usize) {
        let n = &self.plan;
        let job = self.job.as_ref().or_else(|| app.make.jobs.get(n));
        let run =
            app.project.as_ref().unwrap().hec_ras_runs.iter().find(|r| {
                r.plan == *n && r.task == Task::Compute && job.is_some_and(|id| r.is_of(id))
            });
        if let Some(r) = run
            && r.status() == Status::Written
            && let Some(path) = &r.output
            && self
                .release
                .as_ref()
                .is_some_and(|h| h.release.name == r.hec_ras)
            && r.same_model(&self.expected.model) == Some(true)
        {
            self.expected.results[side] = Some(ResultOf {
                path: path.clone(),
                hash: r.result_sha256,
                certain: true,
                date: r.started_ms,
            });
        } else {
            self.why[side] = Some(
                app.make
                    .problem_for(n)
                    .cloned()
                    .or_else(|| run.and_then(|r| r.why().map(String::from)))
                    .unwrap_or_else(|| "HEC-RAS did not write the requested result.".into()),
            );
        }
        self.job = None;
    }
}

impl App {
    fn comparison_request(
        &self,
        i: usize,
        s: Solver,
        rules: Option<Version>,
        a: &Assessment,
    ) -> Option<Request> {
        let mut key = self.key_of(&self.project.as_ref()?.plans[i])?;
        key.version = rules;
        if let Some(need) = checks::needs(a) {
            key.allowed.add(need);
        }
        self.request(i, s, self.threads, self.follow_ras, &key, Some(a))
    }

    fn run_lines(
        &self,
        p: &PlanRow,
        scan: &Scan,
        release: Option<&native::HecRas>,
        solver: Solver,
        request: Option<&Request>,
    ) -> [Line; 3] {
        let mut rows = [Line::default(), Line::default(), Line::default()];
        let model = &scan.model;
        let project = self.project.as_ref().unwrap();
        for r in project.hec_ras_runs.iter().filter(|r| {
            r.plan == p.number && r.task == Task::Compute && r.status() == Status::Written
        }) {
            let row = &mut rows[H];
            row.time = row.time.or(r.seconds);
            if let Some(path) = &r.output
                && release.is_none_or(|h| r.hec_ras.is_empty() || r.hec_ras == h.release.name)
            {
                row.consider(
                    ResultOf {
                        path: path.clone(),
                        date: r.started_ms,
                        hash: r.result_sha256,
                        certain: r.same_model(model) == Some(true) && r.result_sha256.is_some(),
                    },
                    r.same_model(model) == Some(false),
                );
            }
        }
        for r in self.runs.iter().filter(|r| {
            r.plan == p.number
                && r.status == Status::Written
                && r.asked() == Some(solver.flag())
                && r.report["placeholder"] != true
                && r.report["solution"] != "placeholder"
        }) {
            let row = &mut rows[E];
            row.time = row.time.or(r.wall_seconds);
            let Some(path) = &r.output else {
                continue;
            };
            if let Some(req) = request
                && (!r.requested(&req.choice, req.threads)
                    || self
                        .description()
                        .is_some_and(|d| r.engine_version() != Some(&d.version)))
            {
                continue;
            }
            let old = r.same_model(model) == Some(false)
                || r.prepared_hash().is_some_and(|h| Some(h) != scan.prepared);
            row.consider(
                ResultOf {
                    path: path.clone(),
                    date: r.started_unix.saturating_mul(1000),
                    hash: r.result_sha256,
                    certain: r.same_model(model) == Some(true) && r.result_sha256.is_some(),
                },
                old,
            );
        }
        if let Some(f) = &scan.found {
            let file = &f.origin.file;
            let side = if hec(f) {
                Some(H)
            } else if file.program == Known(ENGINE) && file.solver == Known(solver.label()) {
                Some(E)
            } else {
                None
            };
            if let Some(i) = side {
                rows[i].consider(
                    ResultOf {
                        path: f.path.clone(),
                        date: millis(f.modified),
                        hash: Some(f.sha256),
                        certain: false,
                    },
                    false,
                );
            }
        }
        rows[AGAIN].time = rows[H].time;
        rows
    }

    pub(super) fn missing(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        self.ask_about(&ctx);
        self.tools(&ctx);
        let project = self.project.clone().unwrap();
        let i = self.validation.plan.unwrap();
        let p = &project.plans[i];
        let mut panel = std::mem::take(&mut self.validation.missing);
        panel.poll(self, p, &ctx);
        let mut solver = panel.solver.unwrap_or(Solver::Faer);
        let release = self.runner(p, Task::Compute, None).0;
        let rules = self.version_for(p);
        let answer = panel.look.as_ref().and_then(|l| l.job.ready()).cloned();
        let answer = answer.as_ref();
        let assessment = answer.and_then(checks::runs);
        let request = assessment.and_then(|a| self.comparison_request(i, solver, rules, a));
        let old = answer.is_some_and(|s| checks::of_version(&p.written_by, std::iter::once(s)));
        let scan = panel.scan.as_ref().and_then(Job::ready);
        let mut rows = match scan {
            Some(Ok(scan)) => {
                self.run_lines(p, scan, release.as_ref().ok(), solver, request.as_ref())
            }
            _ => Default::default(),
        };
        let mut prepare = None;
        let plan_issue = if !self.can_tick(p) {
            Some("Unsteady plans only".into())
        } else if !p.missing_files().is_empty() {
            Some(format!("Missing: {}", p.missing_files().join(", ")))
        } else {
            None
        };
        let native = plan_issue
            .clone()
            .or_else(|| release.as_ref().err().cloned());
        let mut engine = plan_issue
            .or_else(|| self.unfit(solver, [p]))
            .or_else(|| self.gone()[1].clone());
        if self.engine.is_none() && engine.is_none() {
            engine = Some("The Fast Unsteady Engine was not found.".into())
        } else if let Some(Err(e)) = self.about.as_ref().and_then(Job::ready) {
            engine = Some(e.clone())
        } else if let Some(why) = rules.and_then(|v| self.not_as(v, [p])) {
            engine = Some(why.into())
        } else if engine.is_none()
            && (make::lacks_files(p)
                || old
                || rows[..AGAIN]
                    .iter()
                    .any(|row| row.changed && row.result.is_none()))
        {
            prepare = self
                .preprocesses(false, &ctx)
                .into_iter()
                .find(|v| self.not_as(*v, [p]).is_none() && (!old || v.release() != p.written_by));
            if prepare.is_none() {
                engine = Some(
                    self.runner(p, Task::Prepare, None)
                        .0
                        .err()
                        .unwrap_or_else(|| "Pre-compute needs HEC-RAS 6.6 or 7.0.2".into()),
                );
            } else if let Some(why) = self.step_warning(p, Task::Prepare) {
                engine = Some(why);
            }
        } else if engine.is_none()
            && request.is_none()
            && let Some(said) = answer
        {
            engine = Some(match said {
                Ok(a) => refusals::reasons(&a.blocking).join("\n"),
                Err(e) => e.clone(),
            });
        }
        let n = &p.number;
        let active = self.active(n);
        let queued = self.queue.iter().find(|r| r.plan == *n);
        let computing = self
            .make
            .stage_of(Some(Task::Compute), |p| p == n)
            .map(|(_, now)| now);
        let waiting_engine = active.is_some() || queued.is_some();
        let same_engine = request.as_ref().is_some_and(|r| {
            active.is_some_and(|a| {
                a.run
                    .requested(&r.choice, r.threads, &self.description().unwrap().version)
            }) || queued.is_some_and(|q| {
                q.choice == r.choice && q.threads == r.threads && q.input == r.input
            })
        });
        let blocked = self.not_now(&[p]).filter(|_| {
            self.before.is_none() && self.batch.is_none() && !waiting_engine && computing.is_none()
        });
        let pending = scan.is_none()
            || self.make.tools.as_ref().and_then(Job::ready).is_none()
            || self.engine.is_some()
                && (self.about.as_ref().and_then(Job::ready).is_none()
                    || engine.is_none() && answer.is_none() && prepare.is_none());
        let problem = scan
            .and_then(|r| r.as_ref().err())
            .cloned()
            .or(blocked)
            .or_else(|| {
                (waiting_engine && !same_engine && !pending && self.batch.is_none()).then(|| {
                    "Another solver or other settings are in use. Wait for that run to end.".into()
                })
            });
        let batch = self.batch.as_ref().filter(|b| b.plan == *n);
        let native_side = if batch.is_some_and(|b| matches!(b.waiting, Waiting::Native(AGAIN))) {
            AGAIN
        } else {
            H
        };
        let failures = batch.map_or(&panel.failed, |b| &b.why).clone();
        let batch = batch.map(|b| b.remaining);
        let work = self.make.stage(n);
        let native_row = if computing.is_some() { native_side } else { E };
        if let Some(now) = work {
            rows[native_row].running = Some(if now {
                self.make
                    .standing(n)
                    .map_or_else(|| self.make.doing.text(), |s| s.text())
            } else {
                "Waiting".into()
            });
        }
        if waiting_engine {
            rows[E].running =
                Some(active.map_or_else(|| "Waiting".into(), |a| a.run.standing().text()));
        }
        let issues = [native.clone(), engine, native];
        let mut ticks = [false; 3];
        let reference = rows[H].result.as_ref().is_some_and(|r| r.certain);
        let mut stop = None;
        let mut changed = false;

        let only_this = self
            .make
            .work
            .as_ref()
            .is_some_and(|w| w.left.len() == 1 && w.left.contains(n));
        let before_release = self.make.release.clone();
        ui.separator();
        ui.heading("Run what is missing");
        let available = (ui.available_height() - 31.).max(40.);
        egui::ScrollArea::vertical()
            .id_salt("missing")
            .max_height(available)
            .min_scrolled_height(32.)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 2.;
                for (j, title) in ["HEC-RAS", ENGINE, "HEC-RAS once more"]
                    .into_iter()
                    .enumerate()
                {
                    let row = &mut rows[j];
                    let repeat = j != AGAIN || ticks[H] || reference;
                    let can = repeat && issues[j].is_none();
                    let mut tick =
                        panel.ticks[j].unwrap_or(j != AGAIN && row.result.is_none() && can);
                    if !can {
                        tick = false;
                    }
                    let watching = (j == E && waiting_engine) || (j == H && computing.is_some());
                    if watching {
                        tick = j == H || same_engine;
                    }
                    if let Some(b) = batch {
                        tick = b[j] || row.running.is_some();
                    }
                    ui.push_id(j, |ui| {
                        ui.horizontal(|ui| {
                            let left = ui.cursor().left();
                            if ui
                                .add_enabled(
                                    !pending && batch.is_none() && can && !watching,
                                    egui::Checkbox::new(&mut tick, title),
                                )
                                .changed()
                            {
                                panel.ticks[j] = Some(tick);
                                changed = true;
                            }
                            ui.add_space((left + 138. - ui.cursor().left()).max(0.));
                            if j == H {
                                self.release_choice(ui, &ctx, &[p]);
                            }
                            if j == E {
                                egui::ComboBox::from_id_salt("solver")
                                    .width(96.)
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
                                    .accessible_name("Solver");
                            }
                        });
                        ticks[j] = tick;
                        row.why = failures[j].clone().or_else(|| issues[j].clone());
                        let status = if let Some(why) = &failures[j]
                            && row.running.is_none()
                        {
                            before::first_reason(why).into()
                        } else if pending && row.running.is_none() {
                            "Checking files…".into()
                        } else if j == AGAIN
                            && let Some(why) = &problem
                        {
                            why.clone()
                        } else if j == AGAIN && row.running.is_none() && row.why.is_none() {
                            "Shows how far HEC-RAS’s own runs are apart.".into()
                        } else {
                            row.state()
                        };
                        if row.running.is_some() {
                            ui.horizontal_wrapped(|ui| {
                                let is_engine = j == E && waiting_engine;
                                if ui
                                    .button(if is_engine || only_this {
                                        "Stop"
                                    } else {
                                        "Stop all HEC-RAS runs"
                                    })
                                    .accessible_name(if is_engine {
                                        "Stop solver"
                                    } else if !only_this {
                                        "Stop all HEC-RAS runs"
                                    } else {
                                        "Stop HEC-RAS"
                                    })
                                    .clicked()
                                {
                                    stop = Some(is_engine);
                                }
                                ui.small(&status);
                            });
                        } else {
                            if j == AGAIN && problem.is_some() {
                                ui.small(&status);
                            } else {
                                ui.add(egui::Label::new(RichText::new(&status).small()).truncate())
                                    .on_hover_text(&status);
                            }
                            if (j != AGAIN || failures[j].is_some())
                                && let Some(why) = &row.why
                            {
                                ui.collapsing("Why?", |ui| {
                                    ui.label(why);
                                });
                            }
                        }
                        if j == E {
                            ui.label(RichText::new(solver.hint()).small().weak());
                        }
                    });
                }
            });
        if solver != panel.solver.unwrap_or(Solver::Faer) || before_release != self.make.release {
            panel.solver = Some(solver);
            panel.look = None;
            panel.ticks = [None; 3];
            panel.failed = Default::default();
            changed = true;
        }
        if changed {
            panel.disarm();
        }
        if let Some(engine) = stop {
            if engine {
                if let Some(a) = self.active(n) {
                    a.run.cancel();
                } else {
                    self.queue.retain(|r| r.plan != *n);
                }
            } else if only_this {
                self.make.work.as_ref().unwrap().cancel();
            } else {
                self.stop_hec_ras();
            }
        }
        let can = !pending
            && !changed
            && problem.is_none()
            && ticks.contains(&true)
            && self.batch.is_none()
            && self.before.is_none()
            && self.validation.work.is_none()
            && self.being_read().is_none()
            && (!waiting_engine || same_engine);
        ui.spacing_mut().item_spacing.x = 8.;
        let launch = ui
            .horizontal(|ui| {
                let launch = primary(ui, can, "Run and compare").clicked();
                let page = &mut self.validation;
                if primary(
                    ui,
                    page.entries.len() >= 2
                        && page.work.is_none()
                        && (page.limits.is_none() || page.edit.valid()),
                    "Compare",
                )
                .clicked()
                {
                    panel.disarm();
                    page.start(ui.ctx(), None, false)
                }

                launch
            })
            .inner;
        if launch && let Some(Ok(scan)) = panel.scan.as_ref().and_then(Job::ready) {
            let mut remaining = ticks;
            let mut waiting = Waiting::None;
            if waiting_engine {
                waiting = Waiting::Engine;
                remaining[E] = false;
            }
            if computing.is_some() {
                waiting = Waiting::Native(H);
                remaining[H] = false;
            }
            let mut why: [Option<String>; 3] = Default::default();
            let version = self
                .description()
                .map(|d| d.version.clone())
                .unwrap_or_default();
            let mut text = Vec::new();
            let name = release.as_ref().map_or("HEC-RAS".to_owned(), |h| {
                format!("HEC-RAS {}", h.release.name)
            });
            let solve_as = prepare
                .or(rules)
                .map(|v| format!(" as {}", v.release()))
                .unwrap_or_default();
            let engine = format!("{ENGINE} {version} · {}{solve_as}", solver.label());
            let mut results: [Option<ResultOf>; 3] = Default::default();
            // Compute on the prepared input before HEC-RAS can supply a newer one.
            for (j, label) in [
                (E, engine),
                (H, name.clone()),
                (AGAIN, format!("{name} once more")),
            ] {
                if ticks[j] {
                    if !remaining[j] {
                        text.push(format!("Wait for {label}"));
                    } else {
                        if j == E
                            && let Some(v) = prepare
                        {
                            let with = if self.rust_first(p, Task::Prepare, Some(v)) {
                                "Rust or HEC-RAS"
                            } else {
                                "HEC-RAS"
                            };
                            text.push(format!("Pre-compute with {with} {} first", v.release()));
                        }
                        text.push(format!("Run {label}"));
                    }
                } else if j != AGAIN {
                    if let Some(result) = rows[j].result.take() {
                        let label = if result.certain {
                            label
                        } else if j == H {
                            "HEC-RAS".to_owned()
                        } else {
                            format!("{ENGINE} · {}", solver.label())
                        };
                        let details = if result.certain {
                            date_text(result.date, false)
                        } else {
                            FOUND.into()
                        };
                        text.push(format!("Use the existing {label} result · {details}"));
                        if let Some(reason) = &issues[j] {
                            text.push(format!("No new run · {reason}"));
                        }
                        results[j] = Some(result);
                    } else {
                        let reason = issues[j].clone().unwrap_or_else(|| "not selected".into());
                        text.push(format!("{label} left out · {reason}"));
                        why[j] = Some(reason);
                    }
                }
            }
            if ticks[E] && !waiting_engine && self.threads > 1 {
                text.push(format!("Solver threads · {}", self.threads));
            }
            if request
                .as_ref()
                .is_some_and(|r| ticks[E] && r.choice.follow_ras)
            {
                text.push("Follow HEC-RAS exactly".into());
            }
            panel.failed = Default::default();
            let batch = Batch {
                plan: n.clone(),
                project: project.path.clone(),
                intent: panel.intent.clone(),
                solver,
                release: release.ok(),
                version,
                rules: prepare.or(rules),
                engine: self.engine.clone(),
                threads: self.threads,
                follow: self.follow_ras,
                request,
                prepare,
                remaining,
                why,
                expected: Expected {
                    model: scan.model.clone(),
                    prepared: match (&p.input, scan.prepared) {
                        (
                            Input::Ready {
                                path, companions, ..
                            },
                            Some(hash),
                        ) if prepare.is_none() => Some((path.clone(), companions.clone(), hash)),
                        _ => None,
                    },
                    results,
                },
                waiting,
                job: self.make.jobs.get(n).cloned(),
                permission: assessment
                    .filter(|a| ticks[E] && prepare.is_none() && checks::needs(a).is_some())
                    .map(checks::consequence),
                text,
            };
            self.ask_before(&[], &[], Some(Box::new(batch)), &ctx);
        }
        self.validation.missing = panel;
    }

    pub(crate) fn confirm_batch(
        &mut self,
        batch: Box<Batch>,
        ctx: &egui::Context,
    ) -> Option<Box<Batch>> {
        let mut yes = false;
        let mut cancel = ctx.input(|i| i.key_pressed(egui::Key::Escape));
        let screen = ctx.content_rect();
        look::question(ctx, "before").show(ctx, |ui| {
            ui.set_width((screen.width() - 60.).min(520.));
            ui.heading(format!("Run and compare {}?", batch.plan));
            egui::ScrollArea::vertical()
                .max_height((screen.height() - 130.).max(60.))
                .show(ui, |ui| {
                    for text in &batch.text {
                        ui.label(text);
                    }
                    if let Some(why) = &batch.permission {
                        look::says(ui, Tone::Warn, why);
                    }
                });
            ui.horizontal(|ui| {
                yes = primary(ui, self.being_read().is_none(), "Start runs").clicked();
                cancel |= ui.button("Cancel").on_hover_text("Esc").clicked();
            });
        });
        if yes {
            self.batch = Some(batch);
            ctx.request_repaint();
            None
        } else if cancel {
            None
        } else {
            Some(batch)
        }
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
            self.validation.missing.disarm();
        }
        ctx.request_repaint_after(Duration::from_millis(100));
        if self.being_read().is_some() || self.before.is_some() {
            self.batch = Some(b);
            return;
        }
        let pending = match &mut b.waiting {
            Waiting::None => false,
            Waiting::Engine => {
                if self.active(&b.plan).is_none() && !self.waiting(&b.plan) {
                    b.why[E] = Some("The solver stopped.".into());
                    false
                } else {
                    true
                }
            }
            Waiting::Native(side) => {
                let side = *side;
                if self.make.over(&b.plan) {
                    b.native_end(self, side);
                    false
                } else {
                    true
                }
            }
            Waiting::Prepare => {
                if !self.make.over(&b.plan) {
                    true
                } else if let Some(why) = self.make.problem_for(&b.plan) {
                    b.why[E] = Some(why.clone());
                    false
                } else if let Some(mut key) = self.key_of(p)
                    && !self.make.changed.contains(&b.plan)
                    && b.rules.is_some_and(|v| v.release() == p.written_by)
                {
                    key.version = b.rules;
                    let solver = b.solver;
                    if let Some(look) = self.look(&key, true, ctx, move |ask| ask(solver)) {
                        b.waiting = Waiting::Look(look);
                        true
                    } else {
                        b.why[E] = Some("The engine is not ready".into());
                        false
                    }
                } else {
                    b.why[E] = Some("Pre-compute did not make the requested files.".into());
                    false
                }
            }
            Waiting::Look(l) => {
                l.job.poll_doing("Checking the prepared files");
                if let Some(said) = l.job.ready() {
                    match said {
                        Ok(a) if a.supported => {
                            b.request = self.comparison_request(i, b.solver, b.rules, a);
                            b.remaining[E] = true;
                        }
                        Ok(a) => {
                            b.why[E] = Some(if checks::needs(a).is_some() {
                                checks::consequence(a)
                            } else {
                                refusals::reasons(&a.blocking).join("\n")
                            })
                        }
                        Err(e) => b.why[E] = Some(e.clone()),
                    }
                    false
                } else {
                    true
                }
            }
            Waiting::Check(check) => {
                check.poll_or(|| false);
                if let Some(ok) = check.ready() {
                    if *ok {
                        self.finish_batch(*b, ctx);
                    } else if self.validation.number == b.plan {
                        self.validation.notice = Some(CHANGED);
                    }
                    return;
                }
                true
            }
        };
        if pending {
            self.batch = Some(b);
            return;
        }
        if matches!(b.waiting, Waiting::Prepare | Waiting::Native(_))
            && self.make.changed.contains(&b.plan)
        {
            if self.validation.number == b.plan {
                self.validation.notice = Some(CHANGED);
            }
            return;
        }
        b.waiting = Waiting::None;
        if let Some(why) = self.not_now(&[p]) {
            if self.active(&b.plan).is_some()
                || self.waiting(&b.plan)
                || self.make.stage(&b.plan).is_some()
            {
                self.batch = Some(b);
                return;
            }
            self.report(Notice::General, why);
            return;
        }
        if std::mem::take(&mut b.remaining[E]) {
            if self.engine != b.engine
                || self.description().is_none_or(|d| d.version != b.version)
                || self.threads != b.threads
                || self.follow_ras != b.follow
            {
                b.why[E] = Some("The solver settings changed.".into());
            } else if let Some(v) = b.prepare.take() {
                self.order(&[p], Task::Prepare, Some(v), &b.expected.model, ctx);
                b.waiting = Waiting::Prepare;
            } else if let Some(mut req) = b.request.clone() {
                req.approved = Some(b.expected.model.clone());
                self.enqueue([req], &[], &b.expected.model, ctx);
                b.waiting = Waiting::Engine;
            } else {
                b.why[E] = Some("The engine is not ready".into());
            }
        } else if let Some(side) = [H, AGAIN].into_iter().find(|&j| b.remaining[j]) {
            b.remaining[side] = false;
            if self.runner(p, Task::Compute, None).0.ok() != b.release || b.release.is_none() {
                b.why[side] = Some("The HEC-RAS version changed.".into());
            } else {
                self.enqueue([], &[p], &b.expected.model, ctx);
                b.job = self.make.jobs.get(&b.plan).cloned();
                b.waiting = Waiting::Native(side);
            }
        } else {
            if self.validation.number != b.plan {
                return;
            }
            self.validation.missing.failed = b.why.clone();
            if b.why.iter().any(Option::is_some)
                || !Arc::ptr_eq(&self.validation.missing.intent, &b.intent)
            {
                self.validation.notice = Some("Choose the results and press Compare when ready.");
                return;
            }
            let model = b.expected.clone();
            b.waiting = Waiting::Check(Job::start(ctx, move || model.unchanged()));
        }
        self.batch = Some(b);
        ctx.request_repaint();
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
